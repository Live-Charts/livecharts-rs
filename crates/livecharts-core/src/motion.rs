//! LiveChartsCore/Motion: MotionProperty<T> (GetMovement / SetMovement / Finish / CopyFrom), the easing
//! functions the slice uses, and CoreMotionCanvas.ElapsedMilliseconds (the controlled clock or real time).
//! Float types and operation order follow the C# source: the time arithmetic is float, the progress is float,
//! DoubleMotionProperty interpolates in double with a float progress.

/// The engine's clock: CoreMotionCanvas.ElapsedMilliseconds, which is DebugElapsedMilliseconds while a host
/// controls it (`lvc_set_clock`), else a stopwatch started at the engine's first reading. The engine reads it once
/// per call ([`Clock::read`]) and every property of that call sees the same [`Time`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    /// DebugElapsedMilliseconds: Some while controlled.
    controlled: Option<i64>,
    /// The host's real time at the stopwatch's start.
    real_start: Option<f64>,
}

impl Clock {
    /// `ms >= 0` freezes the clock there; a negative value (or NaN) = real time.
    pub fn set(&mut self, ms: f64) {
        self.controlled = if ms >= 0.0 && !ms.is_nan() { Some(ms as i64) } else { None };
    }

    pub fn frozen(&self) -> bool {
        self.controlled.is_some()
    }

    /// The time of an engine call. The host's clocks (real time, local date and time) are read only while the clock
    /// is not controlled.
    pub fn read(&mut self, host: &dyn crate::host::Host) -> Time {
        match self.controlled {
            Some(ms) => Time { elapsed: ms, controlled: true, ticks: 0 },
            None => {
                let t = host.now_ms();
                let start = *self.real_start.get_or_insert(t);
                // Stopwatch.ElapsedMilliseconds: whole milliseconds, truncated
                Time { elapsed: (t - start) as i64, controlled: false, ticks: host.now_ticks() }
            }
        }
    }
}

/// One reading of the clock: what every motion property and every `now()` of an engine call sees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Time {
    /// CoreMotionCanvas.ElapsedMilliseconds.
    pub elapsed: i64,
    /// Whether the host controls the clock.
    pub controlled: bool,
    /// DateTime.Now as ticks (100 ns since 0001-01-01, local time), when not controlled.
    pub ticks: i64,
}

impl Time {
    /// Outside an engine (formatting a value on its own): elapsed 0, DateTime.Now from the system clock.
    pub fn system() -> Time {
        Time { elapsed: 0, controlled: false, ticks: crate::host::system_ticks() }
    }

    /// The expressions' `now()` as DateTime ticks: under a controlled clock the Unix epoch plus the clock's
    /// milliseconds (the oracle's HostEngine.SetClock), else the host's local wall clock.
    pub fn now_ticks(&self) -> i64 {
        if self.controlled {
            621_355_968_000_000_000 + self.elapsed * 10_000
        } else {
            self.ticks
        }
    }
}

/// An easing function, stored inline: a custom easing (an elastic easing, EaseOut, or any easing with the spec's
/// per-point delay) carries its parameters, so nothing outside the motion property holds it and nothing has to
/// reclaim it. 16 bytes; Motion::get stays small enough to inline because the custom easings are applied out of
/// line ([`Easing::apply`]).
#[derive(Clone, Copy, Debug)]
pub enum Easing {
    ExponentialOut,
    QuadraticOut,
    /// EasingFunctions.EaseOut: CubicBezierEasingFunction (0, 0, 0.58, 1), its lookup table built at compile time.
    EaseOut,
    /// EasingFunctions.BuildCustomElasticOut(amplitude, period).
    ElasticOut(f32, f32),
    /// The spec's per-point delay on each base easing: `(delay)` or `(amplitude, period, delay)`.
    DelayedExponentialOut(f32),
    DelayedQuadraticOut(f32),
    DelayedEaseOut(f32),
    DelayedElasticOut(f32, f32, f32),
    /// EasingFunctions.QuadraticInOut (a globe's RotateTo).
    QuadraticInOut,
    /// EasingFunctions.BounceOut (BounceEasingFunction.Out).
    BounceOut,
}

impl Easing {
    /// The variant and its parameters' bits: two easings are the same function when these are equal (a NaN delay
    /// is a delay, and equal to itself).
    fn bits(self) -> (u8, [u32; 3]) {
        let b = f32::to_bits;
        match self {
            Easing::ExponentialOut => (0, [0; 3]),
            Easing::QuadraticOut => (1, [0; 3]),
            Easing::EaseOut => (2, [0; 3]),
            Easing::ElasticOut(a, p) => (3, [b(a), b(p), 0]),
            Easing::DelayedExponentialOut(d) => (4, [b(d), 0, 0]),
            Easing::DelayedQuadraticOut(d) => (5, [b(d), 0, 0]),
            Easing::DelayedEaseOut(d) => (6, [b(d), 0, 0]),
            Easing::DelayedElasticOut(a, p, d) => (7, [b(a), b(p), b(d)]),
            Easing::QuadraticInOut => (8, [0; 3]),
            Easing::BounceOut => (9, [0; 3]),
        }
    }
}

/// BounceEasingFunction.Out, its constants computed in float as the static fields are.
fn bounce_out(t: f32) -> f32 {
    const B1: f32 = 4.0 / 11.0;
    const B2: f32 = 6.0 / 11.0;
    const B3: f32 = 8.0 / 11.0;
    const B4: f32 = 3.0 / 4.0;
    const B5: f32 = 9.0 / 11.0;
    const B6: f32 = 10.0 / 11.0;
    const B7: f32 = 15.0 / 16.0;
    const B8: f32 = 21.0 / 22.0;
    const B9: f32 = 63.0 / 64.0;
    const B0: f32 = 1.0 / B1 / B1;
    if t < B1 {
        B0 * t * t
    } else if t < B3 {
        let t = t - B2;
        B0 * t * t + B4
    } else if t < B6 {
        let t = t - B5;
        B0 * t * t + B7
    } else {
        let t = t - B8;
        B0 * t * t + B9
    }
}

impl PartialEq for Easing {
    fn eq(&self, other: &Easing) -> bool {
        self.bits() == other.bits()
    }
}

/// CubicBezierEasingFunction's lookup table intervals.
const LUT_INTERVALS: usize = 256;

/// EasingFunctions.EaseOut's lookup table (C# builds it once, lazily; here at compile time, with the same float
/// operations, so the same bits).
static EASE_OUT_LUT: [f32; LUT_INTERVALS + 1] = bezier_lut(0.0, 0.0, 0.58, 1.0);

/// CubicBezierEasingFunction.BuildBezierEasingFunction: the 257-entry table of y over x (its x in [0, 1] solved
/// by Newton steps with bisection).
const fn bezier_lut(mx1: f32, my1: f32, mx2: f32, my2: f32) -> [f32; LUT_INTERVALS + 1] {
    const BUILD_SOLVE_ITERATIONS: usize = 24;
    const MIN_SLOPE: f32 = 1e-6;
    const SOLVE_TOLERANCE: f32 = 1e-6;
    const fn calc(t: f32, a: f32, b: f32, c: f32) -> f32 {
        ((a * t + b) * t + c) * t
    }
    const fn slope(t: f32, a: f32, b: f32, c: f32) -> f32 {
        (3.0 * a * t + 2.0 * b) * t + c
    }
    let ax = 1.0 - 3.0 * mx2 + 3.0 * mx1;
    let bx = 3.0 * mx2 - 6.0 * mx1;
    let cx = 3.0 * mx1;
    let ay = 1.0 - 3.0 * my2 + 3.0 * my1;
    let by = 3.0 * my2 - 6.0 * my1;
    let cy = 3.0 * my1;
    let mut lut = [0.0f32; LUT_INTERVALS + 1];
    let mut i = 0;
    while i <= LUT_INTERVALS {
        let x = i as f32 / LUT_INTERVALS as f32;
        // solve t for x
        let (mut lo, mut hi, mut t) = (0.0f32, 1.0f32, x);
        let mut n = 0;
        while n < BUILD_SOLVE_ITERATIONS {
            let fx = calc(t, ax, bx, cx) - x;
            if fx.abs() < SOLVE_TOLERANCE {
                break;
            }
            if fx > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            let sl = slope(t, ax, bx, cx);
            let next = if sl.abs() < MIN_SLOPE { f32::NAN } else { t - fx / sl };
            t = if next > lo && next < hi { next } else { 0.5 * (lo + hi) };
            n += 1;
        }
        lut[i] = calc(t, ay, by, cy);
        i += 1;
    }
    lut
}

impl Easing {
    /// EasingFunctions.EaseOut.
    pub fn ease_out() -> Easing {
        Easing::EaseOut
    }

    /// EasingFunctions.BuildCustomElasticOut(amplitude, period).
    pub fn elastic_out(amplitude: f32, period: f32) -> Easing {
        Easing::ElasticOut(amplitude, period)
    }

    /// The spec's per-point delay (Ext.Animation.cs, "pointAnimation"): this easing becomes
    /// `t <= delay ? 0 : easing(Math.Clamp((t - delay) / (1f - delay), 0f, 1f))`. A delayed easing's delay is
    /// replaced (the spec delays the series' easing, never a delayed one).
    pub fn delayed(self, delay: f32) -> Easing {
        match self {
            Easing::ExponentialOut | Easing::DelayedExponentialOut(_) => Easing::DelayedExponentialOut(delay),
            Easing::QuadraticOut | Easing::DelayedQuadraticOut(_) => Easing::DelayedQuadraticOut(delay),
            Easing::EaseOut | Easing::DelayedEaseOut(_) => Easing::DelayedEaseOut(delay),
            Easing::ElasticOut(a, p) | Easing::DelayedElasticOut(a, p, _) => Easing::DelayedElasticOut(a, p, delay),
            // no series animates with them
            Easing::QuadraticInOut => Easing::QuadraticInOut,
            Easing::BounceOut => Easing::BounceOut,
        }
    }

    #[inline]
    pub fn apply(&self, t: f32) -> f32 {
        match *self {
            // ExponentialEasingFunction.Out: 1 - Tpmt(t), Tpmt(x) = (float)((Math.Pow(2, -10 * x) - 0.0009765625) * 1.0009775171065494)
            Easing::ExponentialOut => exponential_out(t),
            // QuadraticEasingFunction.Out: t * (2 - t)
            Easing::QuadraticOut => t * (2.0 - t),
            _ => self.custom(t),
        }
    }

    #[cold]
    #[inline(never)]
    fn custom(&self, t: f32) -> f32 {
        let (base, wait) = match *self {
            Easing::DelayedExponentialOut(d) => (Easing::ExponentialOut, d),
            Easing::DelayedQuadraticOut(d) => (Easing::QuadraticOut, d),
            Easing::DelayedEaseOut(d) => (Easing::EaseOut, d),
            Easing::DelayedElasticOut(a, p, d) => (Easing::ElasticOut(a, p), d),
            undelayed => return undelayed.base(t),
        };
        // Math.Clamp lets NaN pass, as f32::clamp
        if t <= wait {
            0.0
        } else {
            base.base(((t - wait) / (1.0 - wait)).clamp(0.0, 1.0))
        }
    }

    /// An undelayed easing.
    fn base(self, t: f32) -> f32 {
        match self {
            Easing::BounceOut => bounce_out(t),
            Easing::ExponentialOut => 1.0 - tpmt(t),
            Easing::QuadraticOut => t * (2.0 - t),
            // ((t *= 2) <= 1 ? t * t : --t * (2 - t) + 1) / 2f
            Easing::QuadraticInOut => {
                let t = t * 2.0;
                if t <= 1.0 {
                    t * t / 2.0
                } else {
                    let t = t - 1.0;
                    (t * (2.0 - t) + 1.0) / 2.0
                }
            }
            // ElasticEasingFunction.Out(t, a, p): s = Math.Asin(1 / (a = Math.Max(1, a))) * (p /= tau);
            // (float)(1 - a * Tpmt(t) * Math.Sin((t + s) / p)), `a * Tpmt(t)` in float
            Easing::ElasticOut(a, p) => {
                let a = if a > 1.0 { a } else { 1.0 }; // Math.Max(1, a) (no NaN here)
                let p = p / tau();
                let s = (1.0f32 / a) as f64;
                let s = s.asin() * p as f64;
                let at = a * tpmt(t);
                (1.0 - at as f64 * ((t as f64 + s) / p as f64).sin()) as f32
            }
            Easing::EaseOut => {
                if t <= 0.0 {
                    return 0.0;
                }
                if t >= 1.0 {
                    return 1.0;
                }
                let lut = &EASE_OUT_LUT;
                let f = t * 256.0;
                let k = f as i32 as usize;
                lut[k] + (lut[k + 1] - lut[k]) * (f - k as f32)
            }
            delayed => unreachable!("{delayed:?} is not a base easing"),
        }
    }
}

/// The last ExponentialOut computed: its input's bits (high half) and its value's bits (low half). The animations
/// started by one measure share their progress, so a frame computes the same `t` once per property; the power is
/// the costly part. One word, so a reader sees a whole pair; the function is pure, so any pair it holds is right.
static LAST_EXPONENTIAL_OUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// ExponentialEasingFunction.Out: 1 - Tpmt(t), Tpmt(x) = (float)((Math.Pow(2, -10 * x) - 0.0009765625) * 1.0009775171065494)
#[inline]
fn exponential_out(t: f32) -> f32 {
    use std::sync::atomic::Ordering::Relaxed;
    let last = LAST_EXPONENTIAL_OUT.load(Relaxed);
    if (last >> 32) as u32 == t.to_bits() && last != u64::MAX {
        return f32::from_bits(last as u32);
    }
    let x = -10.0f32 * t; // float
    let v = 1.0 - ((2f64.powf(x as f64) - 0.0009765625) * 1.0009775171065494) as f32;
    LAST_EXPONENTIAL_OUT.store(((t.to_bits() as u64) << 32) | v.to_bits() as u64, Relaxed);
    v
}

/// ElasticEasingFunction's tau: (float)(2 * Math.PI).
fn tau() -> f32 {
    (2.0 * std::f64::consts::PI) as f32
}

/// Tpmt(x) = (float)((Math.Pow(2, -10 * x) - 0.0009765625) * 1.0009775171065494), `-10 * x` in float.
fn tpmt(x: f32) -> f32 {
    let e = -10.0f32 * x;
    ((2f64.powf(e as f64) - 0.0009765625) * 1.0009775171065494) as f32
}

/// LiveChartsCore.Drawing.Animation (RepeatTimes = 0 in this port, so the repeat bookkeeping has no effect).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Anim {
    pub duration: i64,
    pub easing: Option<Easing>,
}

impl Anim {
    pub const fn new(duration: i64, easing: Easing) -> Anim {
        Anim { duration, easing: Some(easing) }
    }
}

pub trait Lerp: Copy + PartialEq {
    fn lerp(from: Self, to: Self, p: f32) -> Self;
}

impl Lerp for f32 {
    // FloatMotionProperty: FromValue + progress * (ToValue - FromValue)
    fn lerp(from: f32, to: f32, p: f32) -> f32 {
        from + p * (to - from)
    }
}

impl Lerp for f64 {
    // DoubleMotionProperty: FromValue + progress * (ToValue - FromValue), progress promoted to double
    fn lerp(from: f64, to: f64, p: f32) -> f64 {
        from + p as f64 * (to - from)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Pt {
        Pt { x, y }
    }
}

impl Lerp for Pt {
    // PointMotionProperty
    fn lerp(from: Pt, to: Pt, p: f32) -> Pt {
        Pt { x: from.x + p * (to.x - from.x), y: from.y + p * (to.y - from.y) }
    }
}

/// LvcColor (r, g, b, a bytes).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }
}

impl Lerp for Color {
    // ColorMotionProperty / SKColorMotionProperty: (byte)(From.X + progress * (To.X - From.X)), per channel
    fn lerp(from: Color, to: Color, p: f32) -> Color {
        let c = |f: u8, t: u8| (f as f32 + p * (t as i32 - f as i32) as f32) as u8;
        Color { r: c(from.r, to.r), g: c(from.g, to.g), b: c(from.b, to.b), a: c(from.a, to.a) }
    }
}

/// A label's background: an LvcColor with its IsEmpty flag (LvcColor.Empty is white, transparent and empty; a
/// color the motion interpolates is never empty, as LvcColor.FromArgb).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Background {
    pub color: Color,
    pub empty: bool,
}

impl Background {
    pub const EMPTY: Background = Background { color: Color { r: 255, g: 255, b: 255, a: 0 }, empty: true };
}

impl Lerp for Background {
    fn lerp(from: Background, to: Background, p: f32) -> Background {
        Background { color: Color::lerp(from.color, to.color, p), empty: false }
    }
}

/// Padding (float left, top, right, bottom).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Padding {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Padding {
    pub const fn all(v: f32) -> Padding {
        Padding { l: v, t: v, r: v, b: v }
    }
}

impl Lerp for Padding {
    fn lerp(f: Padding, t: Padding, p: f32) -> Padding {
        Padding {
            l: f.l + p * (t.l - f.l),
            t: f.t + p * (t.t - f.t),
            r: f.r + p * (t.r - f.r),
            b: f.b + p * (t.b - f.b),
        }
    }
}

/// The transitions (C# Animation objects) the motion properties of one object use. A motion keeps the index of
/// its transition (0: none), so a 16-byte easing and its duration are stored once per object, not once per
/// property; the table is the object's own, so it goes when the object goes, and a slot no property uses any more
/// is taken by the next new transition ([`Transitions::index`]): it never holds more transitions than the object
/// has properties.
#[derive(Default, Debug)]
pub struct Transitions {
    /// Index 1.
    first: Option<Anim>,
    /// Index 2 and on.
    more: Vec<Anim>,
}

impl Clone for Transitions {
    fn clone(&self) -> Transitions {
        Transitions { first: self.first, more: self.more.clone() }
    }

    /// A segment takes the transitions of the segment it follows, per point and measure: no work when neither has
    /// more than one.
    #[inline]
    fn clone_from(&mut self, o: &Transitions) {
        self.first = o.first;
        if !self.more.is_empty() || !o.more.is_empty() {
            self.more.clone_from(&o.more);
        }
    }
}

impl Transitions {
    #[inline]
    pub fn get(&self, i: u8) -> Option<&Anim> {
        if i == 1 {
            self.first.as_ref()
        } else {
            self.other(i)
        }
    }

    #[cold]
    #[inline(never)]
    fn other(&self, i: u8) -> Option<&Anim> {
        if i == 0 {
            None
        } else {
            self.more.get(i as usize - 2)
        }
    }

    /// Every property takes `a`: the table holds it alone.
    pub fn reset(&mut self, a: Option<Anim>) -> u8 {
        self.more.clear();
        self.first = a;
        a.is_some() as u8
    }

    /// The index of `a`, added when the table does not have it: into a slot no property uses (`used()`: bit `i`
    /// set when a property has index `i`), else at the end.
    pub fn index(&mut self, a: Option<Anim>, used: impl FnOnce() -> u64) -> u8 {
        let Some(a) = a else { return 0 };
        if self.first == Some(a) {
            return 1;
        }
        if let Some(i) = self.more.iter().position(|m| *m == a) {
            return (i + 2) as u8;
        }
        let used = used();
        if used & (1 << 1) == 0 {
            self.first = Some(a);
            return 1;
        }
        for (i, m) in self.more.iter_mut().enumerate() {
            if used & (1 << (i + 2)) == 0 {
                *m = a;
                return (i + 2) as u8;
            }
        }
        self.more.push(a);
        // an object has fewer than 64 motion properties, so a free slot is found before the index reaches 64
        debug_assert!(self.more.len() + 1 < 64);
        (self.more.len() + 1) as u8
    }

    /// The transitions kept (a test of the bound).
    pub fn len(&self) -> usize {
        self.first.is_some() as usize + self.more.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// MotionProperty<T>. Its transition is an index into its owner's [`Transitions`].
#[derive(Clone, Copy)]
pub struct Motion<T: Lerp> {
    from: T,
    to: T,
    start: f32,
    end: f32,
    completed: bool,
    anim: u8,
}

impl<T: Lerp> Motion<T> {
    pub fn new(v: T) -> Motion<T> {
        Motion { from: v, to: v, start: 0.0, end: 0.0, completed: true, anim: 0 }
    }

    /// GetMovement(animatable) at `now` (CoreMotionCanvas.ElapsedMilliseconds), with the owner's transitions:
    /// `valid` is the owner's IsValid flag (set to false while the transition runs).
    #[inline]
    pub fn get(&mut self, now: i64, transitions: &Transitions, valid: &mut bool) -> T {
        let easing = match transitions.get(self.anim) {
            Some(Anim { easing: Some(e), .. }) => e,
            _ => {
                self.completed = true;
                return self.to;
            }
        };
        let global_time = now;
        let delta = self.end - self.start;
        let mut p = (global_time as f32 - self.start) / delta;
        if delta <= 0.0 || p > 1.0 {
            self.completed = true;
            return self.to;
        }
        *valid = false;
        if p >= 1.0 {
            p = 1.0;
        }
        T::lerp(self.from, self.to, easing.apply(p))
    }

    /// SetMovement(value, animatable) at `now`.
    pub fn set(&mut self, value: T, now: i64, transitions: &Transitions, valid: &mut bool) {
        let from = self.get(now, transitions, valid);
        self.from = from;
        self.to = value;
        // SetTimeLine
        if let Some(a) = transitions.get(self.anim) {
            let t = now;
            self.completed = false;
            self.start = t as f32;
            self.end = (t + a.duration) as f32;
        }
        *valid = false;
    }

    pub fn finish(&mut self) {
        self.end = 0.0;
    }

    /// SetTransition: the index of the transition in the owner's [`Transitions`].
    pub fn set_anim(&mut self, i: u8) {
        self.anim = i;
    }

    /// The index of the property's transition.
    pub fn anim(&self) -> u8 {
        self.anim
    }

    /// The motion state and the transition index of `o`, a property of an object with the same transitions.
    pub fn copy_from(&mut self, o: &Motion<T>) {
        self.from = o.from;
        self.to = o.to;
        self.start = o.start;
        self.end = o.end;
        self.anim = o.anim;
    }

    pub fn to_value(&self) -> T {
        self.to
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::{Geom, Kind};

    /// The compile-time EaseOut table is the one the runtime builds (the same float operations).
    #[test]
    fn ease_out_table_is_built_at_compile_time_with_the_same_bits() {
        let runtime = std::hint::black_box(bezier_lut)(0.0, 0.0, 0.58, 1.0);
        assert!(runtime.iter().zip(EASE_OUT_LUT.iter()).all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    /// A per-point delay makes a new easing for every point and every count; an object keeps only the transitions
    /// its properties use, so its table stays as small as its properties make it however many easings it saw.
    #[test]
    fn transitions_stay_bounded() {
        let mut g = Geom::new(Kind::Circle);
        for i in 0..10_000 {
            let delay = i as f32 / 10_000.0;
            let a = Anim::new(500, Easing::elastic_out(1.1, 0.4).delayed(delay));
            if i % 3 == 0 {
                // every property takes it: the table holds it alone
                g.set_transition_all(Some(a));
                assert_eq!(g.transitions.len(), 1);
            } else {
                // X and Y take it, the others keep theirs: the slot X and Y used before is reused
                g.animate_xy(a);
                assert!(g.transitions.len() <= 2, "{} transitions", g.transitions.len());
            }
            assert_eq!(g.transitions.get(g.x.anim()).copied(), Some(a));
        }

        // three properties taking a new transition in turn: the table never holds more than the three transitions
        // in use and the new one
        let mut t = Transitions::default();
        let mut props = [0u8; 3];
        for i in 0..100 {
            let a = Some(Anim::new(i as i64, Easing::QuadraticOut));
            let k = t.index(a, || props.iter().fold(0, |used, &p| used | 1 << p));
            props[i % 3] = k;
            assert!(t.len() <= 4, "{} transitions", t.len());
            assert_eq!(t.get(k).copied(), a);
        }
    }

    /// Two easings are equal when their parameters' bits are (a NaN delay equals itself; 0 and -0 differ).
    #[test]
    fn easings_compare_by_bits() {
        let nan = Easing::ExponentialOut.delayed(f32::NAN);
        assert_eq!(nan, nan);
        assert_ne!(Easing::QuadraticOut.delayed(0.0), Easing::QuadraticOut.delayed(-0.0));
        assert_eq!(
            Easing::elastic_out(1.1, 0.4).delayed(0.5).delayed(0.25),
            Easing::elastic_out(1.1, 0.4).delayed(0.25)
        );
    }
}
