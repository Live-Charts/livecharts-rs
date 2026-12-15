//! livecharts-core (an experiment): a port of LiveChartsCore + LiveChartsCore.SkiaSharpView to Rust, driven by the
//! LiveCharts JSON spec (spec/SPEC.md) and recording buffer v2 frames (spec/BUFFER.md). This is the spike's slice:
//! the cartesian chart with line and column series, axes, a title, the light theme and LiveCharts' animations.
//! PLAN.md lists the steps that port the rest.
//!
//! The engine is single-threaded (one per thread, [`ENGINE`]). [`api`] is the host-facing surface: the wasm
//! package (crates/livecharts-wasm) exports it as the `lvc_*` functions, the conformance runner calls it directly.
//! Text measurement and the real-time clock come from the host ([`host::Host`]).

// The port keeps the C# code's shape so it can be reviewed against LiveCharts line by line, and must stay bit-exact:
// `!(a < b)` is not `a >= b` for NaN, and LiveCharts' signatures and loops are kept as they are.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::new_without_default,
    clippy::field_reassign_with_default,
    clippy::too_many_arguments,
    clippy::explicit_counter_loop,
    clippy::type_complexity
)]

pub mod axis;
pub mod chart;
pub mod drawing;
pub mod elements;
pub mod expr;
pub mod format;
pub mod functions;
pub mod host;
pub mod hover;
pub mod json;
pub mod legend;
pub mod motion;
pub mod netset;
pub mod recorder;
pub mod scene;
pub mod section;
pub mod series;
pub mod spec;
pub mod states;
pub mod template;
pub mod text;
pub mod tooltip;

use chart::Chart;
use recorder::Recorder;
use std::cell::RefCell;

pub struct Document {
    pub charts: Vec<usize>,                      // chart handles
    pub ids: Vec<(String, usize, spec::Target)>, // spec id -> (chart handle, the object in the chart)
}

pub struct Engine {
    pub documents: Vec<Option<Document>>,
    pub charts: Vec<Option<Chart>>,
    pub recorder: Recorder,
    /// Collect every chart's scene after every engine call (a test switch, [`api::set_gc_stress`]).
    pub gc_stress: bool,
    /// The host: text measurement and the clocks. An immutable trait object the engine shares with each chart's
    /// text backend (`Rc`: it only answers questions).
    pub host: std::rc::Rc<dyn host::Host>,
    /// The host functions ("@name" in a spec) the specs loaded from now on bind.
    pub functions: functions::Functions,
}

impl Default for Engine {
    fn default() -> Self {
        Engine {
            documents: Vec::new(),
            charts: Vec::new(),
            recorder: Recorder::default(),
            gc_stress: false,
            host: std::rc::Rc::new(host::FakeHost),
            functions: functions::Functions::default(),
        }
    }
}

impl Engine {
    /// Installs the host. Charts loaded from now on measure their text with it; loaded charts keep theirs.
    pub fn set_host(&mut self, host: Box<dyn host::Host>) {
        self.host = std::rc::Rc::from(host);
    }

    /// The start of an engine call: the host's clocks are read once, when the animation clock is not controlled.
    fn enter(&self) {
        if !motion::clock_frozen() {
            motion::set_wall(self.host.now_ms(), self.host.now_ticks());
        }
    }

    /// The end of an engine call on a chart: its scene collects what it no longer reaches (always under the
    /// stress switch, otherwise when it allocated enough since the last collection).
    fn collect(&mut self, h: usize) {
        let force = self.gc_stress;
        if let Some(Some(c)) = self.charts.get_mut(h) {
            c.collect(force);
        }
    }

    /// The end of an engine call on a document: every chart of it collects.
    fn collect_document(&mut self, doc: usize) {
        let charts = match self.documents.get(doc).and_then(|d| d.as_ref()) {
            Some(d) => d.charts.clone(),
            None => return,
        };
        for h in charts {
            self.collect(h);
        }
    }
}

thread_local! {
    pub static ENGINE: RefCell<Engine> = RefCell::new(Engine::default());
}

/// Runs `f` on the engine. A call made while the engine is already running (a host function, or later an event
/// handler, calling back into the engine from inside a measure) is refused with an error instead of a second
/// borrow of the engine, which would panic (and abort the process in release builds).
pub fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> Result<R, Error> {
    ENGINE.with(|e| match e.try_borrow_mut() {
        Ok(mut e) => Ok(f(&mut e)),
        Err(_) => Err(Error::other(
            "the engine is busy: a host function or a callback called back into the engine while it was running \
             (call it after the engine call returns)",
        )),
    })
}

/// An engine call that failed: the message, and whether it failed because the engine does not support something
/// yet (the conformance runner reports those as "not ported yet", not as wrong output).
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub message: String,
    pub not_ported: bool,
}

impl Error {
    pub fn not_ported(message: impl Into<String>) -> Self {
        Error { message: message.into(), not_ported: true }
    }
    pub fn other(message: impl Into<String>) -> Self {
        Error { message: message.into(), not_ported: false }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.not_ported {
            write!(f, "not ported yet: {}", self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

/// The host-facing API (the same operations as the `lvc_*` exports of the spike's engines).
pub mod api {
    use super::*;

    /// Loads a spec (one chart or a layout); returns the document id. `animations: false` = every frame is the
    /// final state. A spec that uses something this engine has not ported fails here.
    pub fn load(json: &str, animations: bool) -> Result<usize, Error> {
        with(|e| {
            e.enter();
            let doc = spec::load(e, json, animations).map_err(Error::not_ported)?;
            e.collect_document(doc);
            Ok(doc)
        })?
    }

    /// The chart handles of a document, in spec order.
    pub fn charts(doc: usize) -> Result<Vec<usize>, Error> {
        with(|e| {
            e.documents
                .get(doc)
                .and_then(|d| d.as_ref())
                .map(|d| d.charts.clone())
                .ok_or_else(|| Error::other(format!("no document {doc}")))
        })?
    }

    fn chart(e: &mut Engine, h: usize) -> Result<&mut Chart, Error> {
        e.charts.get_mut(h).and_then(|c| c.as_mut()).ok_or_else(|| Error::other(format!("no chart {h}")))
    }

    /// The chart's id in the spec ("id", or "chart{index}").
    pub fn chart_id(h: usize) -> Result<String, Error> {
        with(|e| chart(e, h).map(|c| c.spec_id.clone()))?
    }

    /// The control's size changed (OnDrawnViewSizeChanged: an update is requested).
    pub fn resize(h: usize, width: f32, height: f32) -> Result<(), Error> {
        with(|e| {
            e.enter();
            let c = chart(e, h)?;
            if c.width != width || c.height != height {
                c.width = width;
                c.height = height;
                c.pending = true;
            }
            e.collect(h);
            Ok(())
        })?
    }

    /// Measures the chart now (what the update throttler runs after its delay). Clears the pending update.
    pub fn measure(h: usize) -> Result<(), Error> {
        with(|e| {
            e.enter();
            let c = chart(e, h)?;
            c.pending = false;
            c.measure();
            let crosshair = c.crosshair_not_ported;
            e.collect(h);
            if crosshair {
                return Err(Error::not_ported("crosshairs (a measure with the pointer in the chart draws them)"));
            }
            Ok(())
        })?
    }

    /// Whether an update was requested since the last measure (a host's throttle timer runs [`measure`] for it).
    pub fn pending(h: usize) -> Result<bool, Error> {
        with(|e| chart(e, h).map(|c| c.pending))?
    }

    /// Records a frame of the chart if anything changed since the last one: calls `f` with its floats and returns
    /// true; returns false (and does not call `f`) when the last frame is still valid.
    pub fn frame<R>(h: usize, f: impl FnOnce(&[f32]) -> R) -> Result<Option<R>, Error> {
        with(|e| {
            e.enter();
            let Engine { charts, recorder, .. } = e;
            let c = charts.get_mut(h).and_then(|c| c.as_mut()).ok_or_else(|| Error::other(format!("no chart {h}")))?;
            let r = if c.frame(recorder) { Some(f(&recorder.data)) } else { None };
            e.collect(h);
            Ok(r)
        })?
    }

    /// Applies update operations (one JSON object, or an array applied in order).
    pub fn apply(doc: usize, json: &str) -> Result<(), Error> {
        with(|e| {
            e.enter();
            let r = spec::apply(e, doc as i32, json).map_err(Error::not_ported);
            e.collect_document(doc);
            r
        })?
    }

    /// Pointer input as a host forwards it (0 move, 1 down, 2 up, 3 leave, 4 wheel). A move runs the hover pipeline
    /// (tooltips, hover states); the pointer events, zooming and panning are not ported yet (PLAN.md steps 8 and 12).
    pub fn pointer(h: usize, kind: i32, x: f32, y: f32, _value: f32) -> Result<(), Error> {
        if kind != 0 {
            return Err(Error::not_ported("pointer events (down, up, leave, wheel)"));
        }
        with(|e| {
            e.enter();
            chart(e, h)?.move_pointer(x, y);
            e.collect(h);
            Ok(())
        })?
    }

    /// Unloads a document and its charts.
    pub fn remove(doc: usize) -> Result<(), Error> {
        with(|e| {
            let d = e
                .documents
                .get_mut(doc)
                .and_then(|x| x.take())
                .ok_or_else(|| Error::other(format!("no document {doc}")))?;
            for h in d.charts {
                e.charts[h] = None;
            }
            Ok(())
        })?
    }

    /// The collector's stress switch: every chart's scene collects after every engine call (instead of when it
    /// allocated enough), so an object the chart still uses but does not reach fails the next call. A test switch:
    /// slower, same output.
    pub fn set_gc_stress(on: bool) -> Result<(), Error> {
        with(|e| e.gc_stress = on)
    }

    /// Collects every chart's scene now (what a leak test runs before it reads the heap, as a .NET one runs
    /// GC.Collect).
    pub fn collect() -> Result<(), Error> {
        with(|e| {
            for c in e.charts.iter_mut().flatten() {
                c.collect(true);
            }
        })
    }

    /// Scene statistics of a chart: (live geometries, live paints, live segments, collections run).
    pub fn scene_stats(h: usize) -> Result<(usize, usize, usize, u32), Error> {
        with(|e| {
            chart(e, h).map(|c| {
                let s = &c.st.scene;
                (s.geoms.len(), s.paints.len(), s.segments.len(), s.collections)
            })
        })?
    }

    /// Registers a host function as `"@name"` for the specs loaded from now on ([`functions::Functions::register`]).
    pub fn register_function(
        name: &str,
        f: impl Fn(&functions::Args) -> Result<expr::Val, String> + 'static,
    ) -> Result<(), Error> {
        with(|e| e.functions.register(name, f).map_err(Error::other))?
    }

    /// Removes a host function; returns whether it was registered. Specs already loaded keep the function they bound.
    pub fn unregister_function(name: &str) -> Result<bool, Error> {
        with(|e| e.functions.unregister(name))
    }

    /// Installs the host (text measurement and the clocks) for the charts loaded from now on.
    pub fn set_host(host: Box<dyn host::Host>) -> Result<(), Error> {
        with(|e| e.set_host(host))
    }

    /// LiveCharts' animation clock: `ms >= 0` freezes it there, a negative value (or NaN) = real time.
    pub fn set_clock(ms: f64) {
        motion::set_clock(if ms >= 0.0 && !ms.is_nan() { ms } else { -1.0 });
    }

    /// Measure statistics of a chart: (time in measures, ms; throttled measures run; measures started).
    pub fn measure_stats(h: usize) -> Result<(f64, i32, i32), Error> {
        with(|e| chart(e, h).map(|c| (c.measure_ms, c.measure_count, c.measures)))?
    }

    /// Drops every document and chart, and with them their text caches (a fresh engine that keeps its host; the
    /// conformance runner calls it between specs).
    pub fn reset() -> Result<(), Error> {
        with(|e| {
            let (gc_stress, host, functions) = (e.gc_stress, e.host.clone(), std::mem::take(&mut e.functions));
            *e = Engine { gc_stress, host, functions, ..Engine::default() };
        })?;
        motion::set_clock(-1.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::api;
    use crate::expr::Val;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The stress switch collects after every engine call; without it, a small chart that only animates never
    /// collects. Removed points' visuals go once their animation ends, and the frames stay the same.
    #[test]
    fn gc_stress_collects_after_every_call() {
        let spec = r#"{"series": [{"type": "column", "id": "s", "values": [1, 2, 3]}]}"#;
        let run = |stress: bool| {
            api::reset().unwrap();
            api::set_gc_stress(stress).unwrap();
            api::set_clock(0.0);
            let doc = api::load(spec, true).unwrap();
            let h = api::charts(doc).unwrap()[0];
            let mut frames = Vec::new();
            api::measure(h).unwrap();
            frames.push(api::frame(h, |f| f.to_vec()).unwrap());
            api::apply(doc, r#"{"op": "remove", "target": "s", "index": 0}"#).unwrap();
            api::measure(h).unwrap();
            for t in [100.0, 2000.0] {
                api::set_clock(t);
                frames.push(api::frame(h, |f| f.to_vec()).unwrap());
            }
            let stats = api::scene_stats(h).unwrap();
            api::set_gc_stress(false).unwrap();
            api::reset().unwrap();
            (frames, stats)
        };
        let (plain, (geoms, _, _, collections)) = run(false);
        let (stressed, (stressed_geoms, _, _, stressed_collections)) = run(true);
        assert_eq!(plain, stressed);
        assert_eq!(collections, 0);
        assert!(stressed_collections >= 6, "{stressed_collections} collections");
        assert!(stressed_geoms < geoms, "the removed bar's geometry is collected: {stressed_geoms} vs {geoms}");
    }

    /// A host function as an axis labeler ("@name", SPEC.md 4a tier 3): the load fails until the host registers it,
    /// then the engine calls it per label with the label's value and draws the text it returns.
    #[test]
    fn host_function_labeler() {
        let spec = r#"{"series": [{"type": "line", "values": [1, 2, 3]}],
            "yAxes": [{"type": "axis", "labeler": "@hosted"}]}"#;
        api::reset().unwrap();
        let err = api::load(spec, false).unwrap_err();
        assert!(err.message.contains("the host function '@hosted' is not registered"), "{err}");

        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        api::register_function("hosted", move |a| {
            log.borrow_mut().push(a.get("value")?.num()?);
            Ok(Val::Str("hosted".into()))
        })
        .unwrap();
        let doc = api::load(spec, false).unwrap();
        let h = api::charts(doc).unwrap()[0];
        api::resize(h, 600.0, 400.0).unwrap();
        api::measure(h).unwrap();
        let frame = api::frame(h, |d| d.to_vec()).unwrap().unwrap();
        api::unregister_function("hosted").unwrap();

        // the label text in the frame: its length, then its UTF-16 code units (BUFFER.md)
        let text: Vec<f32> = std::iter::once(6.0).chain("hosted".encode_utf16().map(|c| c as f32)).collect();
        assert!(frame.windows(text.len()).any(|w| w == text.as_slice()), "no 'hosted' label drawn");
        let seen = seen.borrow();
        assert!(seen.len() > 1 && seen.iter().all(|v| v.is_finite()), "{seen:?}");
        api::reset().unwrap();
    }

    /// A host function that calls back into the engine while it measures gets an error, never a panic (a second
    /// borrow of the engine would abort the process in release builds), and the measure it interrupted finishes.
    #[test]
    fn host_function_reentry_is_an_error() {
        let spec = r#"{"series": [{"type": "line", "values": [1, 2, 3]}],
            "yAxes": [{"type": "axis", "labeler": "@reenter"}]}"#;
        api::reset().unwrap();
        let errors = Rc::new(RefCell::new(Vec::new()));
        let log = errors.clone();
        api::register_function("reenter", move |_| {
            let mut log = log.borrow_mut();
            log.push(api::load(r#"{"series": []}"#, false).map(|_| ()).unwrap_err().message);
            log.push(api::charts(0).map(|_| ()).unwrap_err().message);
            log.push(api::measure(0).unwrap_err().message);
            log.push(api::reset().unwrap_err().message);
            Ok(Val::Str("ok".into()))
        })
        .unwrap();
        let doc = api::load(spec, false).unwrap();
        let h = api::charts(doc).unwrap()[0];
        api::resize(h, 600.0, 400.0).unwrap();
        api::measure(h).unwrap();
        let frame = api::frame(h, |d| d.to_vec()).unwrap().unwrap();
        api::unregister_function("reenter").unwrap();

        let errors = errors.borrow();
        assert!(!errors.is_empty(), "the host function was not called");
        assert!(errors.iter().all(|e| e.contains("the engine is busy")), "{errors:?}");
        let text: Vec<f32> = std::iter::once(2.0).chain("ok".encode_utf16().map(|c| c as f32)).collect();
        assert!(frame.windows(text.len()).any(|w| w == text.as_slice()), "the interrupted measure did not finish");
        // the engine works again once the call returned
        assert_eq!(api::charts(doc).unwrap(), vec![h]);
        api::reset().unwrap();
    }

    /// The pointer path calls host code too (a tooltip formatter): a call back into the engine from there is an
    /// error, and the tooltip it interrupted still shows.
    #[test]
    fn tooltip_host_function_reentry_is_an_error() {
        let spec = r#"{"series": [{"type": "column", "values": [1, 2, 3], "yToolTipLabelFormatter": "@reenterTip"}]}"#;
        api::reset().unwrap();
        let errors = Rc::new(RefCell::new(Vec::new()));
        let log = errors.clone();
        api::register_function("reenterTip", move |_| {
            let mut log = log.borrow_mut();
            log.push(api::pointer(0, 0, 300.0, 200.0, 0.0).unwrap_err().message);
            log.push(api::measure(0).unwrap_err().message);
            Ok(Val::Str("tip".into()))
        })
        .unwrap();
        let doc = api::load(spec, false).unwrap();
        let h = api::charts(doc).unwrap()[0];
        api::resize(h, 600.0, 400.0).unwrap();
        api::measure(h).unwrap();
        api::frame(h, |_| ()).unwrap();
        api::pointer(h, 0, 300.0, 200.0, 0.0).unwrap();
        let frame = api::frame(h, |d| d.to_vec()).unwrap().unwrap();
        api::unregister_function("reenterTip").unwrap();

        let errors = errors.borrow();
        assert!(!errors.is_empty(), "the tooltip formatter was not called");
        assert!(errors.iter().all(|e| e.contains("the engine is busy")), "{errors:?}");
        let text: Vec<f32> = std::iter::once(3.0).chain("tip".encode_utf16().map(|c| c as f32)).collect();
        assert!(frame.windows(text.len()).any(|w| w == text.as_slice()), "the tooltip was not drawn");
        assert_eq!(api::charts(doc).unwrap(), vec![h]);
        api::reset().unwrap();
    }
}
