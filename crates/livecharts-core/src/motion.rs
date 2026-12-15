//! LiveChartsCore/Motion: MotionProperty<T> (GetMovement / SetMovement / Finish / CopyFrom), the easing
//! functions the slice uses, and CoreMotionCanvas.ElapsedMilliseconds (the controlled clock or real time).
//! Float types and operation order follow the C# source: the time arithmetic is float, the progress is float,
//! DoubleMotionProperty interpolates in double with a float progress.

use std::cell::Cell;

thread_local! {
    static DEBUG_ELAPSED: Cell<i64> = const { Cell::new(-1) };
    static REAL_START: Cell<f64> = const { Cell::new(f64::NAN) };
}

/// CoreMotionCanvas.ElapsedMilliseconds: DebugElapsedMilliseconds when set (>= 0), else the stopwatch.
pub fn now() -> i64 {
    let d = DEBUG_ELAPSED.with(|c| c.get());
    if d > -1 {
        return d;
    }
    real_ms()
}

/// Stopwatch.ElapsedMilliseconds since the engine started (whole milliseconds, truncated).
pub fn real_ms() -> i64 {
    let t = crate::host::now_ms();
    let s = REAL_START.with(|c| {
        if c.get().is_nan() {
            c.set(t);
        }
        c.get()
    });
    (t - s) as i64
}

pub fn set_clock(ms: f64) {
    DEBUG_ELAPSED.with(|c| c.set(if ms < 0.0 { -1 } else { ms as i64 }));
}

pub fn clock_frozen() -> bool {
    DEBUG_ELAPSED.with(|c| c.get()) > -1
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Easing {
    ExponentialOut,
    QuadraticOut,
}

impl Easing {
    pub fn apply(self, t: f32) -> f32 {
        match self {
            // ExponentialEasingFunction.Out: 1 - Tpmt(t), Tpmt(x) = (float)((Math.Pow(2, -10 * x) - 0.0009765625) * 1.0009775171065494)
            Easing::ExponentialOut => {
                let x = -10.0f32 * t; // float
                1.0 - ((2f64.powf(x as f64) - 0.0009765625) * 1.0009775171065494) as f32
            }
            // QuadraticEasingFunction.Out: t * (2 - t)
            Easing::QuadraticOut => t * (2.0 - t),
        }
    }
}

/// LiveChartsCore.Drawing.Animation (RepeatTimes = 0 in this slice, so the repeat bookkeeping has no effect).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Anim {
    pub duration: i64,
    pub easing: Option<Easing>,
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
pub struct Motion<T: Lerp> {
    from: Cell<T>,
    to: Cell<T>,
    start: Cell<f32>,
    end: Cell<f32>,
    completed: Cell<bool>,
    anim: Cell<Option<Anim>>,
}

impl<T: Lerp> Motion<T> {
    pub fn new(v: T) -> Motion<T> {
        Motion {
            from: Cell::new(v),
            to: Cell::new(v),
            start: Cell::new(0.0),
            end: Cell::new(0.0),
            completed: Cell::new(true),
            anim: Cell::new(None),
        }
    }

    /// GetMovement(animatable): `valid` is the owner's IsValid flag (set to false while the transition runs).
    pub fn get(&self, valid: &Cell<bool>) -> T {
        let anim = match self.anim.get() {
            Some(a) if a.easing.is_some() => a,
            _ => {
                if !self.completed.get() {
                    self.completed.set(true);
                }
                return self.to.get();
            }
        };
        let global_time = now();
        let delta = self.end.get() - self.start.get();
        let mut p = (global_time as f32 - self.start.get()) / delta;
        if delta <= 0.0 || p > 1.0 {
            if !self.completed.get() {
                self.completed.set(true);
            }
            return self.to.get();
        }
        valid.set(false);
        if p >= 1.0 {
            p = 1.0;
        }
        T::lerp(self.from.get(), self.to.get(), anim.easing.unwrap().apply(p))
    }

    /// SetMovement(value, animatable).
    pub fn set(&self, value: T, valid: &Cell<bool>) {
        let from = self.get(valid);
        self.from.set(from);
        self.to.set(value);
        // SetTimeLine
        if let Some(a) = self.anim.get() {
            let t = now();
            self.completed.set(false);
            self.start.set(t as f32);
            self.end.set((t + a.duration) as f32);
        }
        valid.set(false);
    }

    pub fn finish(&self) {
        self.end.set(0.0);
    }

    pub fn set_anim(&self, a: Option<Anim>) {
        self.anim.set(a);
    }

    pub fn copy_from(&self, o: &Motion<T>) {
        self.from.set(o.from.get());
        self.to.set(o.to.get());
        self.start.set(o.start.get());
        self.end.set(o.end.get());
        self.anim.set(o.anim.get());
    }

    pub fn to_value(&self) -> T {
        self.to.get()
    }
}
