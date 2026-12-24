//! The client's effect parameter objects.
//!
//! Every effect node property is stored as a string, and the client turns
//! each string into a parameter object. The first character of the string
//! picks the kind of object:
//! - `[` builds a keyed time curve.
//! - `P` builds a Perlin noise parameter.
//! - `~` builds a sine parameter.
//! - Any other string builds a value parameter. A value parameter is either a
//!   plain number or a `<min,max,spread,bias>` Gaussian range.
//!
//! A colour property works the same way. A `[` string builds a keyed colour
//! curve, a `2[` string builds a two-stage colour curve, and any other string
//! is a constant colour.
//!
//! The behaviour of each object, including the time range a keyed curve keeps
//! and how it reads outside its keys, is described in
//! `docs/FX-LIGHTNING-SPEC.md`.

use crate::fxspec::{
    CurveLoopMode, Interp, Keyframe, PerlinParameter, Range, TrigonometricParameter, eval_curve,
    parse_color, parse_color_curve, parse_color_curve_2d, parse_range, parse_scalar_curve,
    parse_vec3_curve,
};

/// A keyed scalar curve over a time range.
///
/// The curve keeps a time range from `lo` to `hi`. A read maps the time into
/// that range and evaluates the keys there. A read never wraps around, so a
/// looping curve only loops when its range is set again for each read.
#[derive(Debug, Clone, PartialEq)]
pub struct TvScalar {
    pub keys: Vec<Keyframe<f32>>,
    pub mode: CurveLoopMode,
    /// The cycle length in seconds after the `;`, or 0 when the string has none.
    pub cycle: f32,
    lo: f32,
    hi: f32,
    /// For a once-only curve, this marks that the range is already set. For a
    /// ping-pong curve, it marks a period that plays backwards.
    flag: bool,
}

impl TvScalar {
    pub fn new(keys: Vec<Keyframe<f32>>, mode: CurveLoopMode, cycle: Option<f32>) -> Self {
        Self {
            keys,
            mode,
            cycle: cycle.unwrap_or(0.0),
            lo: 0.0,
            hi: 0.0,
            flag: false,
        }
    }

    /// Sets the time range to `start..start + duration`.
    pub fn set_range(&mut self, start: f32, duration: f32) {
        self.lo = start;
        self.hi = start + duration;
    }

    /// Reads the curve at time `t` inside its current range.
    pub fn get(&self, t: f32) -> f32 {
        self.eval_in(t, self.lo, self.hi, self.flag)
    }

    /// Reads the curve the way a ranged read does, without keeping the range.
    pub fn read_ranged(&self, t: f32, start: f32, duration: f32) -> f32 {
        let (mut lo, mut hi, mut flag) = (self.lo, self.hi, false);
        let t = range_for_read(
            self.mode, self.cycle, &mut lo, &mut hi, &mut flag, t, start, duration,
        );
        self.eval_in(t, lo, hi, flag)
    }

    fn eval_in(&self, t: f32, lo: f32, hi: f32, flag: bool) -> f32 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 0.0;
        };
        let (a, b) = if flag && self.mode != CurveLoopMode::Once {
            (hi, lo)
        } else {
            (lo, hi)
        };
        let tn = if a == b { 1.0 } else { (t - a) / (b - a) };
        if tn <= 0.0 {
            return first.value;
        }
        if tn >= 1.0 {
            return last.value;
        }
        let Some(i) = self.keys.iter().rposition(|k| k.t <= tn) else {
            return first.value;
        };
        let Some(next) = self.keys.get(i + 1) else {
            return last.value;
        };
        let prev = self.keys[i];
        let span = next.t - prev.t;
        let u = if span > 0.0 {
            (tn - prev.t) / span
        } else {
            1.0
        };
        eval_curve(prev.interp, prev.value, next.value, u)
    }

    /// Sets the time range from `start` and `duration` the way the client does
    /// before a ranged read, then reads the curve at `t`.
    pub fn get_ranged(&mut self, t: f32, start: f32, duration: f32) -> f32 {
        let t = range_for_read(
            self.mode,
            self.cycle,
            &mut self.lo,
            &mut self.hi,
            &mut self.flag,
            t,
            start,
            duration,
        );
        self.get(t)
    }
}

/// Sets a keyed curve's range before a ranged read and returns the time to
/// read at. Scalar and colour curves share this rule.
#[allow(clippy::too_many_arguments)]
fn range_for_read(
    mode: CurveLoopMode,
    cycle: f32,
    lo: &mut f32,
    hi: &mut f32,
    flag: &mut bool,
    t: f32,
    start: f32,
    duration: f32,
) -> f32 {
    match mode {
        CurveLoopMode::Once => {
            if cycle <= 0.0 {
                *lo = start;
                *hi = start + duration;
                t
            } else {
                if !*flag {
                    *lo = start;
                    *hi = start + cycle;
                    *flag = true;
                }
                t.min(*hi)
            }
        }
        CurveLoopMode::Loop | CurveLoopMode::PingPong => {
            *lo = 0.0;
            let period = if cycle > 0.0 {
                cycle
            } else if duration > 0.0 {
                duration
            } else {
                1.0
            };
            *hi = period;
            let k = (t / period).floor();
            *flag =
                mode == CurveLoopMode::PingPong && (k * 0.5).floor() == ((k + 1.0) * 0.5).floor();
            t - k * period
        }
    }
}

/// A keyed colour curve over a time range.
///
/// It keeps its range like [`TvScalar`], but it reads differently outside its
/// keys. Before the first key it fades in from black with zero alpha. After
/// the last key it fades out to black with zero alpha at time 1.
#[derive(Debug, Clone, PartialEq)]
pub struct TvColor {
    pub keys: Vec<Keyframe<[f32; 4]>>,
    pub mode: CurveLoopMode,
    pub cycle: f32,
    lo: f32,
    hi: f32,
    flag: bool,
}

const CLEAR: [f32; 4] = [0.0; 4];

fn mix4(mode: Interp, a: [f32; 4], b: [f32; 4], u: f32) -> [f32; 4] {
    [
        eval_curve(mode, a[0], b[0], u),
        eval_curve(mode, a[1], b[1], u),
        eval_curve(mode, a[2], b[2], u),
        eval_curve(mode, a[3], b[3], u),
    ]
}

impl TvColor {
    pub fn new(keys: Vec<Keyframe<[f32; 4]>>, mode: CurveLoopMode, cycle: Option<f32>) -> Self {
        Self {
            keys,
            mode,
            cycle: cycle.unwrap_or(0.0),
            lo: 0.0,
            hi: 0.0,
            flag: false,
        }
    }

    pub fn set_range(&mut self, start: f32, duration: f32) {
        self.lo = start;
        self.hi = start + duration;
    }

    /// Reads the colour at time `t` inside the curve's current range.
    pub fn get(&self, t: f32) -> [f32; 4] {
        self.eval_in(t, self.lo, self.hi, self.flag)
    }

    /// Reads the colour the way a ranged read does, without keeping the range.
    pub fn read_ranged(&self, t: f32, start: f32, duration: f32) -> [f32; 4] {
        let (mut lo, mut hi, mut flag) = (self.lo, self.hi, false);
        let t = range_for_read(
            self.mode, self.cycle, &mut lo, &mut hi, &mut flag, t, start, duration,
        );
        self.eval_in(t, lo, hi, flag)
    }

    fn eval_in(&self, t: f32, lo: f32, hi: f32, flag: bool) -> [f32; 4] {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return CLEAR;
        };
        if self.keys.len() == 1 {
            return first.value;
        }
        let (a, b) = if flag && self.mode != CurveLoopMode::Once {
            (hi, lo)
        } else {
            (lo, hi)
        };
        let mut tn = if a == b { 0.0 } else { (t - a) / (b - a) };
        if self.mode == CurveLoopMode::Once {
            tn = tn.max(0.0);
            if tn >= 1.0 {
                return if last.t == 1.0 { last.value } else { CLEAR };
            }
        }
        if first.t > tn {
            let u = if first.t == 0.0 { 0.0 } else { tn / first.t };
            return mix4(Interp::Linear, CLEAR, first.value, u);
        }
        for (i, k) in self.keys.iter().enumerate() {
            if k.t == tn {
                return k.value;
            }
            if let Some(next) = self.keys.get(i + 1)
                && next.t > tn
            {
                let span = next.t - k.t;
                let u = if span > 0.0 { (tn - k.t) / span } else { 1.0 };
                return mix4(k.interp, k.value, next.value, u);
            }
        }
        let span = 1.0 - last.t;
        let u = if span > 0.0 {
            (tn - last.t) / span
        } else {
            1.0
        };
        mix4(last.interp, last.value, CLEAR, u)
    }

    pub fn get_ranged(&mut self, t: f32, start: f32, duration: f32) -> [f32; 4] {
        let t = range_for_read(
            self.mode,
            self.cycle,
            &mut self.lo,
            &mut self.hi,
            &mut self.flag,
            t,
            start,
            duration,
        );
        self.get(t)
    }
}

/// A scalar effect property, built the way the client builds it.
#[derive(Debug, Clone, PartialEq)]
pub enum ScalarParam {
    /// A plain number or a Gaussian range, drawn again on every read.
    Value(Range),
    Tv(TvScalar),
    Perlin(PerlinParameter),
    Sine(TrigonometricParameter),
}

impl ScalarParam {
    /// Builds the parameter from its property string. An empty string, or a
    /// string the client could not read, gives no parameter.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        match s.chars().next()? {
            '[' => {
                let c = parse_scalar_curve(s)?;
                Some(Self::Tv(TvScalar::new(
                    c.keys,
                    c.loop_mode,
                    c.cycle_duration,
                )))
            }
            'P' => parse_perlin(s).map(Self::Perlin),
            '~' => parse_sine(s).map(Self::Sine),
            _ => parse_range(s).map(Self::Value),
        }
    }

    /// Reads the parameter at time `t`. `clock` is the game clock in seconds,
    /// which a noise parameter reads instead of `t`.
    pub fn get(&self, t: f32, seed: &mut u32, clock: f32) -> f32 {
        match self {
            Self::Value(r) => r.sample_gaussian(seed),
            Self::Tv(c) => c.get(t),
            Self::Perlin(p) => p.get(clock, None),
            Self::Sine(p) => p.get(t),
        }
    }

    /// Reads the parameter at `t` inside `start..start + duration` without
    /// keeping any state. Particles share one parameter object, and every
    /// particle read passes a start of 0, so the kept range never differs
    /// from the one this read sets.
    pub fn read_ranged(
        &self,
        t: f32,
        start: f32,
        duration: f32,
        seed: &mut u32,
        clock: f32,
    ) -> f32 {
        match self {
            Self::Tv(c) => c.read_ranged(t, start, duration),
            other => other.get(t, seed, clock),
        }
    }

    /// True for a value parameter, which the client draws once per particle
    /// for some properties.
    pub fn is_value(&self) -> bool {
        matches!(self, Self::Value(_))
    }

    pub fn get_ranged(
        &mut self,
        t: f32,
        start: f32,
        duration: f32,
        seed: &mut u32,
        clock: f32,
    ) -> f32 {
        match self {
            Self::Tv(c) => c.get_ranged(t, start, duration),
            other => other.get(t, seed, clock),
        }
    }

    pub fn set_range(&mut self, start: f32, duration: f32) {
        if let Self::Tv(c) = self {
            c.set_range(start, duration);
        }
    }
}

/// A colour effect property, built the way the client builds it.
#[derive(Debug, Clone, PartialEq)]
pub enum ColorParam {
    Value([f32; 4]),
    Tv(TvColor),
}

impl ColorParam {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        if s.starts_with('2') && s[1..].trim_start().starts_with('[') {
            // A two-stage colour curve read with one time value acts as a
            // plain colour curve. Each outer key's colour is its inner curve
            // read at time 0.
            let c2 = parse_color_curve_2d(s)?;
            let keys = c2
                .slices
                .iter()
                .map(|sl| {
                    let inner = TvColor::new(
                        sl.value.keys.clone(),
                        sl.value.loop_mode,
                        sl.value.cycle_duration,
                    );
                    Keyframe {
                        t: sl.t,
                        value: inner.get(0.0),
                        interp: sl.interp,
                    }
                })
                .collect();
            return Some(Self::Tv(TvColor::new(keys, c2.loop_mode, None)));
        }
        if s.starts_with('[') {
            let c = parse_color_curve(s)?;
            return Some(Self::Tv(TvColor::new(
                c.keys,
                c.loop_mode,
                c.cycle_duration,
            )));
        }
        let body = s
            .strip_prefix('<')
            .and_then(|b| b.strip_suffix('>'))
            .unwrap_or(s);
        parse_color(body).map(Self::Value)
    }

    pub fn get(&self, t: f32) -> [f32; 4] {
        match self {
            Self::Value(c) => *c,
            Self::Tv(c) => c.get(t),
        }
    }

    pub fn get_ranged(&mut self, t: f32, start: f32, duration: f32) -> [f32; 4] {
        match self {
            Self::Value(c) => *c,
            Self::Tv(c) => c.get_ranged(t, start, duration),
        }
    }

    pub fn set_range(&mut self, start: f32, duration: f32) {
        if let Self::Tv(c) = self {
            c.set_range(start, duration);
        }
    }
}

/// Reads a `P(octaves)<min,max,A(scale),B(scale),C(scale),start>` noise string.
///
/// Each lettered field sets one noise axis. The letter `T` drives that axis
/// by time, and `X`, `Y` or `Z` drives it by the world position on that axis.
/// The number in brackets scales the axis.
fn parse_perlin(s: &str) -> Option<PerlinParameter> {
    let rest = s.strip_prefix('P')?;
    let (oct, rest) = rest.strip_prefix('(')?.split_once(')')?;
    let body = rest.trim().strip_prefix('<')?.strip_suffix('>')?;
    let parts: Vec<&str> = body.split(',').map(str::trim).collect();
    if parts.len() < 6 {
        return None;
    }
    let axis = |p: &str| -> Option<f32> {
        let (_, v) = p.split_once('(')?;
        v.strip_suffix(')')?.trim().parse().ok()
    };
    let by_time = |p: &str| p.trim_start().starts_with(['T', 't']);
    Some(PerlinParameter {
        octaves: oct.trim().parse().ok()?,
        min: parts[0].parse().ok()?,
        max: parts[1].parse().ok()?,
        scale: [axis(parts[2])?, axis(parts[3])?, axis(parts[4])?],
        use_time: [by_time(parts[2]), by_time(parts[3]), by_time(parts[4])],
        start_time: parts[5].parse().ok()?,
    })
}

/// Reads a `~SINE(min=,max=,off=,amp=,frq=,cyc=,pha=)` string. `cyc` is the
/// period that divides the angle.
fn parse_sine(s: &str) -> Option<TrigonometricParameter> {
    let body = s.strip_prefix("~SINE(")?.strip_suffix(')')?;
    let mut p = TrigonometricParameter::default();
    for field in body.split(',') {
        let (k, v) = field.split_once('=')?;
        let v: f32 = v.trim().parse().ok()?;
        match k.trim() {
            "min" => p.min = v,
            "max" => p.max = v,
            "off" => p.offset = v,
            "amp" => p.amplitude = v,
            "frq" => p.frequency = v,
            "cyc" => p.period = v,
            "pha" => p.phase = v,
            _ => {}
        }
    }
    Some(p)
}

/// A vector property. A `(x,y,z)` string holds one scalar parameter per axis,
/// and each axis may be a number or a range. A `[` string is a keyed vector
/// curve, read on each axis like a keyed scalar curve.
#[derive(Debug, Clone, PartialEq)]
pub enum VectorParam {
    Axes(Box<[Option<ScalarParam>; 3]>),
    Tv(Box<[TvScalar; 3]>),
}

impl VectorParam {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        if s.starts_with('[') {
            let c = parse_vec3_curve(s)?;
            let axis = |i: usize| {
                let keys = c
                    .keys
                    .iter()
                    .map(|k| Keyframe {
                        t: k.t,
                        value: k.value[i],
                        interp: k.interp,
                    })
                    .collect();
                TvScalar::new(keys, c.loop_mode, c.cycle_duration)
            };
            return Some(Self::Tv(Box::new([axis(0), axis(1), axis(2)])));
        }
        let inner = s.strip_prefix('(')?.strip_suffix(')')?;
        // Split on the commas that are not inside a `<...>` range.
        let mut parts = Vec::new();
        let (mut depth, mut start) = (0i32, 0usize);
        for (i, ch) in inner.char_indices() {
            match ch {
                '<' | '(' | '[' => depth += 1,
                '>' | ')' | ']' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(&inner[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        parts.push(&inner[start..]);
        if parts.len() != 3 {
            return None;
        }
        Some(Self::Axes(Box::new([
            ScalarParam::parse(parts[0]),
            ScalarParam::parse(parts[1]),
            ScalarParam::parse(parts[2]),
        ])))
    }

    /// Reads the vector at `t` inside `start..start + duration`. An axis
    /// with no parameter reads 0.
    pub fn read_ranged(
        &self,
        t: f32,
        start: f32,
        duration: f32,
        seed: &mut u32,
        clock: f32,
    ) -> [f32; 3] {
        match self {
            Self::Axes(a) => [0, 1, 2].map(|i| {
                a[i].as_ref()
                    .map_or(0.0, |p| p.read_ranged(t, start, duration, seed, clock))
            }),
            Self::Tv(c) => [0, 1, 2].map(|i| c[i].read_ranged(t, start, duration)),
        }
    }

    /// True for a vector of plain numbers or ranges, with no curve or noise.
    /// The client draws such a vector once and keeps it.
    pub fn is_value(&self) -> bool {
        match self {
            Self::Axes(a) => a
                .iter()
                .all(|p| p.as_ref().is_none_or(ScalarParam::is_value)),
            Self::Tv(_) => false,
        }
    }

    /// Reads the vector directly at `t`, with the curve range left at zero.
    pub fn get(&self, t: f32, seed: &mut u32, clock: f32) -> [f32; 3] {
        match self {
            Self::Axes(a) => {
                [0, 1, 2].map(|i| a[i].as_ref().map_or(0.0, |p| p.get(t, seed, clock)))
            }
            Self::Tv(c) => [0, 1, 2].map(|i| c[i].get(t)),
        }
    }
}

impl ColorParam {
    /// Reads the colour at `t` inside `start..start + duration` without
    /// keeping any state.
    pub fn read_ranged(&self, t: f32, start: f32, duration: f32) -> [f32; 4] {
        match self {
            Self::Value(c) => *c,
            Self::Tv(c) => c.read_ranged(t, start, duration),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_curve_without_cycle_reads_its_last_key_after_a_zero_range() {
        let mut p = ScalarParam::parse("[.0:-1.0:I][1.0:1.0:S]").unwrap();
        let mut seed = 1;
        // The lightning node gives time curves a zero-length range at start.
        p.get_ranged(100.0, 0.0, 0.0, &mut seed, 0.0);
        assert_eq!(p.get(0.2, &mut seed, 0.0), 1.0);
    }

    #[test]
    fn loop_curve_with_cycle_plays_once_then_holds_on_direct_reads() {
        let mut p = ScalarParam::parse("[.0:-1.0:I][1.0:1.0:S]L;.4").unwrap();
        let mut seed = 1;
        p.get_ranged(1234.5, 0.0, 0.0, &mut seed, 0.0);
        assert_eq!(p.get(0.0, &mut seed, 0.0), -1.0);
        let mid = p.get(0.2, &mut seed, 0.0);
        assert!(mid > -1.0 && mid < 1.0);
        assert_eq!(p.get(0.4, &mut seed, 0.0), 1.0);
        assert_eq!(p.get(5.0, &mut seed, 0.0), 1.0);
    }

    #[test]
    fn colour_curve_fades_to_clear_after_a_last_key_before_one() {
        let mut c = ColorParam::parse("[.0:#1,1,1,1:L][.5:#1,1,1,1:L]O").unwrap();
        c.set_range(0.0, 1.0);
        assert_eq!(c.get(0.25), [1.0; 4]);
        let late = c.get(0.75);
        assert!((late[3] - 0.5).abs() < 1e-5);
        assert_eq!(c.get(1.0), [0.0; 4]);
    }

    #[test]
    fn two_stage_colour_uses_each_inner_curve_at_zero() {
        let c = ColorParam::parse(
            "2[.0:[.0:#.0,.0,.0,1.0:L][1.0:#.5,.5,.5,1.0:L]O:L][1.0:[.0:#1.0,.0,.0,1.0:L][1.0:#.0,1.0,.0,1.0:L]O:L]O",
        )
        .unwrap();
        let ColorParam::Tv(tv) = &c else { panic!() };
        assert_eq!(tv.keys.len(), 2);
        assert_eq!(tv.keys[0].value, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(tv.keys[1].value, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn value_strings_build_value_parameters() {
        assert!(matches!(
            ScalarParam::parse("<.1,.2,1.0,.0>"),
            Some(ScalarParam::Value(_))
        ));
        assert!(matches!(
            ScalarParam::parse("0.5"),
            Some(ScalarParam::Value(_))
        ));
        assert_eq!(ScalarParam::parse(""), None);
        assert_eq!(
            ColorParam::parse("<1,1,1>"),
            Some(ColorParam::Value([1.0; 4]))
        );
        assert!(matches!(
            ScalarParam::parse("P(1)<.0,.1,X(.1),Y(.1),Z(.1),.0>"),
            Some(ScalarParam::Perlin(_))
        ));
    }
}
