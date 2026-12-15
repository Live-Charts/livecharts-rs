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

/// An easing function. The plain ones are variants; a custom one (an elastic easing, or any easing with the spec's
/// per-point delay) is interned in a per-thread table and `Custom` keeps its index. That keeps `Easing`, `Anim` and
/// Motion::get as they were before custom easings: the motion properties of a 10k-point series are read every
/// frame, and a larger get no longer inlines (perf/Lines.10k measured 10 to 30% slower with the parameters inline).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Easing {
    ExponentialOut,
    QuadraticOut,
    Custom(u32),
}

/// An interned custom easing: `base`, with the per-point `delay` when there is one.
#[derive(Clone, Copy, PartialEq, Debug)]
struct CustomEasing {
    base: BaseEasing,
    delay: Option<f32>,
}

/// The C# easing functions' names, kept.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, PartialEq, Debug)]
enum BaseEasing {
    ExponentialOut,
    QuadraticOut,
    /// EasingFunctions.BuildCustomElasticOut(amplitude, period).
    ElasticOut(f32, f32),
    /// CubicBezierEasingFunction.BuildBezierEasingFunction(x1, y1, x2, y2): its lookup table, by index.
    Bezier(u32),
}

thread_local! {
    static CUSTOM_EASINGS: std::cell::RefCell<Vec<CustomEasing>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The index of each interned easing, by its bits: a delayed series interns one per point on every measure.
    static CUSTOM_INDEX: std::cell::RefCell<std::collections::HashMap<EasingKey, u32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

type EasingKey = (u8, u32, u32, Option<u32>);

fn bits(c: &CustomEasing) -> EasingKey {
    let (k, a, p) = match c.base {
        BaseEasing::ExponentialOut => (0, 0, 0),
        BaseEasing::QuadraticOut => (1, 0, 0),
        BaseEasing::ElasticOut(a, p) => (2, a.to_bits(), p.to_bits()),
        BaseEasing::Bezier(i) => (3, i, 0),
    };
    (k, a, p, c.delay.map(f32::to_bits))
}

fn intern(c: CustomEasing) -> Easing {
    let i = CUSTOM_INDEX.with(|m| {
        *m.borrow_mut().entry(bits(&c)).or_insert_with(|| {
            CUSTOM_EASINGS.with(|t| {
                let mut t = t.borrow_mut();
                t.push(c);
                (t.len() - 1) as u32
            })
        })
    });
    Easing::Custom(i)
}

thread_local! {
    /// The cubic bezier easings' lookup tables (EaseOut is built once, as the C# Lazy).
    static BEZIER_LUTS: std::cell::RefCell<Vec<([u32; 4], Vec<f32>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// CubicBezierEasingFunction.BuildBezierEasingFunction: the 257-entry table of y over x (its x in [0, 1] solved
/// by Newton steps with bisection).
fn bezier_lut(mx1: f32, my1: f32, mx2: f32, my2: f32) -> Vec<f32> {
    const LUT_INTERVALS: usize = 256;
    const BUILD_SOLVE_ITERATIONS: usize = 24;
    const MIN_SLOPE: f32 = 1e-6;
    const SOLVE_TOLERANCE: f32 = 1e-6;
    let ax = 1.0 - 3.0 * mx2 + 3.0 * mx1;
    let bx = 3.0 * mx2 - 6.0 * mx1;
    let cx = 3.0 * mx1;
    let ay = 1.0 - 3.0 * my2 + 3.0 * my1;
    let by = 3.0 * my2 - 6.0 * my1;
    let cy = 3.0 * my1;
    let calc = |t: f32, a: f32, b: f32, c: f32| ((a * t + b) * t + c) * t;
    let slope = |t: f32, a: f32, b: f32, c: f32| (3.0 * a * t + 2.0 * b) * t + c;
    let solve_t = |x: f32| {
        let (mut lo, mut hi, mut t) = (0.0f32, 1.0f32, x);
        for _ in 0..BUILD_SOLVE_ITERATIONS {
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
        }
        t
    };
    (0..=LUT_INTERVALS)
        .map(|i| {
            let x = i as f32 / LUT_INTERVALS as f32;
            calc(solve_t(x), ay, by, cy)
        })
        .collect()
}

impl Easing {
    /// A cubic bezier easing (EasingFunctions.EaseOut is (0, 0, 0.58, 1)).
    pub fn bezier(mx1: f32, my1: f32, mx2: f32, my2: f32) -> Easing {
        let key = [mx1.to_bits(), my1.to_bits(), mx2.to_bits(), my2.to_bits()];
        let i = BEZIER_LUTS.with(|t| {
            let mut t = t.borrow_mut();
            match t.iter().position(|(k, _)| *k == key) {
                Some(i) => i,
                None => {
                    t.push((key, bezier_lut(mx1, my1, mx2, my2)));
                    t.len() - 1
                }
            }
        });
        intern(CustomEasing { base: BaseEasing::Bezier(i as u32), delay: None })
    }

    /// EasingFunctions.EaseOut.
    pub fn ease_out() -> Easing {
        Easing::bezier(0.0, 0.0, 0.58, 1.0)
    }

    /// EasingFunctions.BuildCustomElasticOut(amplitude, period).
    pub fn elastic_out(amplitude: f32, period: f32) -> Easing {
        intern(CustomEasing { base: BaseEasing::ElasticOut(amplitude, period), delay: None })
    }

    /// The spec's per-point delay (Ext.Animation.cs, "pointAnimation"): this easing becomes
    /// `t <= delay ? 0 : easing(Math.Clamp((t - delay) / (1f - delay), 0f, 1f))`.
    pub fn delayed(self, delay: f32) -> Easing {
        let base = match self {
            Easing::ExponentialOut => BaseEasing::ExponentialOut,
            Easing::QuadraticOut => BaseEasing::QuadraticOut,
            Easing::Custom(i) => CUSTOM_EASINGS.with(|t| t.borrow()[i as usize].base),
        };
        intern(CustomEasing { base, delay: Some(delay) })
    }

    pub fn apply(self, t: f32) -> f32 {
        match self {
            // ExponentialEasingFunction.Out: 1 - Tpmt(t), Tpmt(x) = (float)((Math.Pow(2, -10 * x) - 0.0009765625) * 1.0009775171065494)
            Easing::ExponentialOut => {
                let x = -10.0f32 * t; // float
                1.0 - ((2f64.powf(x as f64) - 0.0009765625) * 1.0009775171065494) as f32
            }
            // QuadraticEasingFunction.Out: t * (2 - t)
            Easing::QuadraticOut => t * (2.0 - t),
            Easing::Custom(i) => custom(t, i),
        }
    }
}

#[cold]
#[inline(never)]
fn custom(t: f32, i: u32) -> f32 {
    let c = CUSTOM_EASINGS.with(|tb| tb.borrow()[i as usize]);
    match c.delay {
        None => c.base.apply(t),
        // Math.Clamp lets NaN pass, as f32::clamp
        Some(wait) => {
            if t <= wait {
                0.0
            } else {
                c.base.apply(((t - wait) / (1.0 - wait)).clamp(0.0, 1.0))
            }
        }
    }
}

impl BaseEasing {
    fn apply(self, t: f32) -> f32 {
        match self {
            BaseEasing::ExponentialOut => 1.0 - tpmt(t),
            BaseEasing::QuadraticOut => t * (2.0 - t),
            // ElasticEasingFunction.Out(t, a, p): s = Math.Asin(1 / (a = Math.Max(1, a))) * (p /= tau);
            // (float)(1 - a * Tpmt(t) * Math.Sin((t + s) / p)), `a * Tpmt(t)` in float
            BaseEasing::ElasticOut(a, p) => {
                let a = if a > 1.0 { a } else { 1.0 }; // Math.Max(1, a) (no NaN here)
                let p = p / tau();
                let s = (1.0f32 / a) as f64;
                let s = s.asin() * p as f64;
                let at = a * tpmt(t);
                (1.0 - at as f64 * ((t as f64 + s) / p as f64).sin()) as f32
            }
            BaseEasing::Bezier(i) => {
                if t <= 0.0 {
                    return 0.0;
                }
                if t >= 1.0 {
                    return 1.0;
                }
                BEZIER_LUTS.with(|tb| {
                    let lut = &tb.borrow()[i as usize].1;
                    let f = t * 256.0;
                    let k = f as i32 as usize;
                    lut[k] + (lut[k + 1] - lut[k]) * (f - k as f32)
                })
            }
        }
    }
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

/// MotionProperty<T>.
#[derive(Clone, Copy)]
pub struct Motion<T: Lerp> {
    from: T,
    to: T,
    start: f32,
    end: f32,
    completed: bool,
    anim: Option<Anim>,
}

impl<T: Lerp> Motion<T> {
    pub fn new(v: T) -> Motion<T> {
        Motion { from: v, to: v, start: 0.0, end: 0.0, completed: true, anim: None }
    }

    /// GetMovement(animatable) at `now` (CoreMotionCanvas.ElapsedMilliseconds): `valid` is the owner's IsValid
    /// flag (set to false while the transition runs).
    #[inline]
    pub fn get(&mut self, now: i64, valid: &mut bool) -> T {
        let anim = match self.anim {
            Some(a) if a.easing.is_some() => a,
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
        T::lerp(self.from, self.to, anim.easing.unwrap().apply(p))
    }

    /// SetMovement(value, animatable) at `now`.
    pub fn set(&mut self, value: T, now: i64, valid: &mut bool) {
        let from = self.get(now, valid);
        self.from = from;
        self.to = value;
        // SetTimeLine
        if let Some(a) = self.anim {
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

    pub fn set_anim(&mut self, a: Option<Anim>) {
        self.anim = a;
    }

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
