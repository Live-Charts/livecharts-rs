//! livecharts-core (an experiment): a port of LiveChartsCore + LiveChartsCore.SkiaSharpView to Rust, driven by the
//! LiveCharts JSON spec (spec/SPEC.md) and recording buffer v2 frames (spec/BUFFER.md). This is the spike's slice:
//! the cartesian chart with line and column series, axes, a title, the light theme and LiveCharts' animations.
//! PLAN.md lists the steps that port the rest.
//!
//! The engine is a value ([`Engine`]) that owns everything it uses: a Rust host holds one and calls its methods.
//! [`api`] is the FFI edge: one engine per thread behind the same operations, which the wasm package
//! (crates/livecharts-wasm) exports as the `lvc_*` functions. Text measurement and the real-time clock come from the
//! host ([`host::Host`]) the engine owns.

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
pub mod behaviors;
pub mod chart;
pub mod drawing;
pub mod elements;
pub mod engine;
pub mod error;
pub mod expr;
pub mod financial;
pub mod format;
pub mod functions;
pub mod geo;
pub mod heat;
pub mod host;
pub mod hover;
pub mod json;
pub mod legend;
pub mod map;
pub mod markers;
pub mod motion;
pub mod netset;
pub mod netsort;
pub mod path;
pub mod pathops;
pub mod pie;
pub mod polar;
pub mod program;
pub mod recorder;
pub mod sankey;
pub mod scene;
pub mod section;
pub mod series;
pub mod spec;
pub mod states;
pub mod template;
pub mod text;
pub mod tooltip;
pub mod treemap;
pub mod visual;
pub mod zoom;

pub use engine::{Document, Engine};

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

thread_local! {
    /// The FFI edge's engine: one per thread, for hosts that cannot hold an [`Engine`] value (the wasm exports,
    /// later the C API). The only `RefCell` around the engine; Rust hosts own an [`Engine`] instead.
    static ENGINE: std::cell::RefCell<Engine> = std::cell::RefCell::new(Engine::default());
}

/// Runs `f` on the edge's engine. For a Rust caller re-entrancy is structural (an engine call holds
/// `&mut Engine`, and a host function gets only its immutable `Args`); at the edge, where a host function written in
/// another language can still reach the exports, a call made while the engine is already running is refused with
/// an error instead of a second borrow, which would panic (and abort the process in release builds).
///
/// No panic leaves the edge: a panic inside the call (a bug in the engine, or in a host function it called) is
/// caught here and becomes an error, "the engine panicked: <message>". The panic may have left a chart half
/// updated, so the engine drops every document and chart ([`Engine::drop_documents`]); it keeps the host, the host
/// functions, the clock and its handle counters, so a handle of a dropped chart addresses nothing and the next load
/// works. Catching needs unwinding: the tests, the conformance runner (profile bench-native) and native builds of
/// the exports (profile native) unwind; the wasm build aborts, and its exports record the message before the trap
/// instead (crates/livecharts-wasm).
pub fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> Result<R, Error> {
    ENGINE.with(|e| match e.try_borrow_mut() {
        Ok(mut e) => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut e))) {
            Ok(r) => Ok(r),
            Err(payload) => {
                e.drop_documents();
                Err(Error::other(format!(
                    "the engine panicked: {} (every document was dropped; load again)",
                    panic_message(payload.as_ref())
                )))
            }
        },
        Err(_) => Err(Error::other(
            "the engine is busy: a host function or a callback called back into the engine while it was running \
             (call it after the engine call returns)",
        )),
    })
}

/// The text of a panic's payload (`panic!` with a literal or a formatted message), for the error that reports it.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "a panic without a message".to_string()
    }
}

/// The FFI edge (the same operations as the `lvc_*` exports of the spike's engines): each call runs the [`Engine`]
/// method of the same name on the thread's engine ([`with`]).
pub mod api {
    use super::*;

    /// [`Engine::load`].
    pub fn load(json: &str, animations: bool) -> Result<usize, Error> {
        with(|e| e.load(json, animations))?
    }

    /// [`Engine::charts`].
    pub fn charts(doc: usize) -> Result<Vec<usize>, Error> {
        with(|e| e.charts(doc))?
    }

    /// [`Engine::chart_id`].
    pub fn chart_id(h: usize) -> Result<String, Error> {
        with(|e| e.chart_id(h))?
    }

    /// [`Engine::resize`].
    pub fn resize(h: usize, width: f32, height: f32) -> Result<(), Error> {
        with(|e| e.resize(h, width, height))?
    }

    /// [`Engine::measure`].
    pub fn measure(h: usize) -> Result<(), Error> {
        with(|e| e.measure(h))?
    }

    /// [`Engine::pending`].
    pub fn pending(h: usize) -> Result<bool, Error> {
        with(|e| e.pending(h))?
    }

    /// [`Engine::update_requests`].
    pub fn update_requests(h: usize) -> Result<u64, Error> {
        with(|e| e.update_requests(h))?
    }

    /// [`Engine::forced`].
    pub fn forced(h: usize) -> Result<bool, Error> {
        with(|e| e.forced(h))?
    }

    /// [`Engine::register_map`].
    pub fn register_map(name: &str, geojson: &str) -> Result<(), Error> {
        with(|e| e.register_map(name, geojson))?
    }

    /// [`Engine::frame`].
    pub fn frame<R>(h: usize, f: impl FnOnce(&[f32]) -> R) -> Result<Option<R>, Error> {
        with(|e| e.frame(h, f))?
    }

    /// [`Engine::apply`].
    pub fn apply(doc: usize, json: &str) -> Result<(), Error> {
        with(|e| e.apply(doc, json))?
    }

    /// [`Engine::pointer`].
    pub fn pointer(h: usize, kind: i32, x: f32, y: f32, value: f32) -> Result<(), Error> {
        with(|e| e.pointer(h, kind, x, y, value))?
    }

    /// [`Engine::zoom_fit_pending`].
    pub fn zoom_fit_pending(h: usize) -> Result<bool, Error> {
        with(|e| e.zoom_fit_pending(h))?
    }

    /// [`Engine::zoom_fit`].
    pub fn zoom_fit(h: usize) -> Result<(), Error> {
        with(|e| e.zoom_fit(h))?
    }

    /// [`Engine::apply_result`].
    pub fn apply_result(doc: usize, json: &str) -> Result<json::Json, Error> {
        with(|e| e.apply_result(doc, json))?
    }

    /// [`Engine::hover`].
    pub fn hover(h: usize, x: f32, y: f32) -> Result<(), Error> {
        with(|e| e.hover(h, x, y))?
    }

    /// [`Engine::pointer_event`].
    pub fn pointer_event(h: usize, kind: &str, x: f32, y: f32, pressed: bool) -> Result<(), Error> {
        with(|e| e.pointer_event(h, kind, x, y, pressed))?
    }

    /// [`Engine::detach`].
    pub fn detach(h: usize) -> Result<(), Error> {
        with(|e| e.detach(h))?
    }

    /// [`Engine::attach`].
    pub fn attach(h: usize) -> Result<(), Error> {
        with(|e| e.attach(h))?
    }

    /// [`Engine::events`].
    pub fn events(doc: usize) -> Result<Vec<String>, Error> {
        with(|e| e.events(doc))?
    }

    /// [`Engine::remove`].
    pub fn remove(doc: usize) -> Result<(), Error> {
        with(|e| e.remove(doc))?
    }

    /// [`Engine::set_gc_stress`].
    pub fn set_gc_stress(on: bool) -> Result<(), Error> {
        with(|e| e.set_gc_stress(on))
    }

    /// [`Engine::collect_all`].
    pub fn collect() -> Result<(), Error> {
        with(|e| e.collect_all())
    }

    /// [`Engine::scene_stats`].
    pub fn scene_stats(h: usize) -> Result<(usize, usize, usize, u32), Error> {
        with(|e| e.scene_stats(h))?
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

    /// [`Engine::set_host`].
    pub fn set_host(host: Box<dyn host::Host>) -> Result<(), Error> {
        with(|e| e.set_host(host))
    }

    /// LiveCharts' animation clock: `ms >= 0` freezes it there, a negative value (or NaN) = real time.
    pub fn set_clock(ms: f64) -> Result<(), Error> {
        with(|e| e.set_clock(ms))
    }

    /// [`Engine::measure_stats`].
    pub fn measure_stats(h: usize) -> Result<(f64, i32, i32), Error> {
        with(|e| e.measure_stats(h))?
    }

    /// [`Engine::reset`], and the animation clock back to real time.
    pub fn reset() -> Result<(), Error> {
        with(|e| {
            e.reset();
            e.set_clock(-1.0);
        })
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
            api::set_clock(0.0).unwrap();
            let doc = api::load(spec, true).unwrap();
            let h = api::charts(doc).unwrap()[0];
            let mut frames = Vec::new();
            api::measure(h).unwrap();
            frames.push(api::frame(h, |f| f.to_vec()).unwrap());
            api::apply(doc, r#"{"op": "remove", "target": "s", "index": 0}"#).unwrap();
            api::measure(h).unwrap();
            for t in [100.0, 2000.0] {
                api::set_clock(t).unwrap();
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
    /// The kinds of step 7, a heat legend and error bars under GC stress: their paints and visuals stay alive while
    /// drawn, and hovering and removing the series draw the same frames with and without collections.
    #[test]
    fn financial_box_heat_and_error_series_survive_collections() {
        let specs = [
            r#"{"id": "chart", "series": [{"type": "candlesticks", "id": "s", "values": [
                {"date": "2021-01-01", "high": 5, "open": 4, "close": 2, "low": 1},
                {"date": "2021-01-02", "high": 6, "open": 2, "close": 5, "low": 1}]}],
                "xAxes": [{"type": "dateTimeAxis", "interval": "1.00:00:00", "dateFormatter": "{value:MMM dd}"}]}"#,
            r#"{"id": "chart", "series": [{"type": "box", "id": "s", "values": [
                {"max": 9, "thirdQuartile": 7, "firstQuartile": 3, "min": 1, "median": 5}]}]}"#,
            r#"{"id": "chart", "legendPosition": "right", "legend": {"type": "heatLegend"}, "series": [{"type": "heat", "id": "s",
                "values": [[0, 0, 1], [0, 1, 5], [1, 0, 9], [1, 1, 3]]}]}"#,
            r#"{"id": "chart", "series": [{"type": "line", "id": "s", "modelType": "errorValue", "showError": true, "values": [
                {"y": 3, "yError": 1}, {"y": 5, "yErrorI": 2, "yErrorJ": 1}]},
                {"type": "scatter", "modelType": "errorPoint", "showError": true, "values": [
                {"x": 1, "y": 2, "xError": 0.5, "yError": 1}]}]}"#,
        ];
        for spec in specs {
            let run = |stress: bool| {
                api::reset().unwrap();
                api::set_gc_stress(stress).unwrap();
                api::set_clock(0.0).unwrap();
                let doc = api::load(spec, true).unwrap();
                let h = api::charts(doc).unwrap()[0];
                api::resize(h, 600.0, 400.0).unwrap();
                let mut frames = Vec::new();
                api::measure(h).unwrap();
                frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                api::pointer(h, 0, 300.0, 200.0, 0.0).unwrap();
                for t in [100.0, 2000.0] {
                    api::set_clock(t).unwrap();
                    frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                }
                api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "s"}"#).unwrap();
                api::measure(h).unwrap();
                for t in [2100.0, 4000.0] {
                    api::set_clock(t).unwrap();
                    frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                }
                api::set_gc_stress(false).unwrap();
                api::reset().unwrap();
                frames
            };
            assert_eq!(run(false), run(true), "{spec}");
        }
    }

    /// The kinds of step 9 under GC stress: the nodes the series' maps and links hold stay alive (a removed sankey
    /// node lives on in its links), hovering reports the node's model, and changing the nodes while hovered draws the
    /// same frames with and without collections.
    /// A map: the world map comes from the host (a load fails until it is registered); a globe's lands, heat
    /// paints, markers and tooltip stay alive while drawn, a hovered land raises hoveredPointsChanged with its short
    /// name, and a rotateTo asks for one forced measure per validated frame until it ends. The same frames with and
    /// without collections.
    #[test]
    fn maps_rotate_hover_and_survive_collections() {
        const WORLD: &str = r#"{"type": "FeatureCollection", "features": [
            {"type": "Feature", "properties": {"name": "Big Square", "shortName": "big"}, "geometry": {"type": "Polygon",
             "coordinates": [[[-40, -40], [40, -40], [40, 40], [-40, 40], [-40, -40]]]}},
            {"type": "Feature", "properties": {"name": "far", "shortName": "far"}, "geometry": {"type": "MultiPolygon",
             "coordinates": [[[[150, 0], [170, 0], [170, 20], [150, 20], [150, 0]]]]}}]}"#;
        let spec = r##"{"id": "chart", "chart": "map", "mapProjection": "orthographic",
            "series": [{"type": "heatLand", "id": "lands", "lands": [{"name": "big", "value": 3}, {"name": "far", "value": 9}]}],
            "visualElements": [{"type": "geoVisual", "longitude": 0, "latitude": 0, "visual": {"type": "visual",
                "element": {"type": "circleGeometry", "width": 10, "height": 10, "fill": "#ff0000"}}}]}"##;
        api::reset().unwrap();
        api::register_map("world", "{}").unwrap_err();
        let err = api::load(spec, true).unwrap_err();
        assert!(err.message.contains("world map is not registered"), "{}", err.message);
        api::register_map("world", WORLD).unwrap();
        let run = |stress: bool| {
            api::reset().unwrap();
            api::set_gc_stress(stress).unwrap();
            api::set_clock(0.0).unwrap();
            let doc = api::load(spec, true).unwrap();
            let h = api::charts(doc).unwrap()[0];
            api::resize(h, 600.0, 400.0).unwrap();
            api::measure(h).unwrap();
            let mut frames = vec![api::frame(h, |f| f.to_vec()).unwrap()];
            api::hover(h, 300.0, 200.0).unwrap();
            let events = api::events(doc).unwrap();
            assert!(events.iter().any(|e| e.contains("hoveredPointsChanged") && e.contains("\"land\":\"big\"")));
            frames.push(api::frame(h, |f| f.to_vec()).unwrap());
            api::apply(doc, r#"{"op": "command", "target": "chart", "name": "rotateTo", "args": {"longitude": 160, "latitude": 10, "durationMs": 400}}"#).unwrap();
            assert!(api::forced(h).unwrap());
            api::measure(h).unwrap();
            let mut measures = 0;
            for t in (50..=1000).step_by(50) {
                api::set_clock(t as f64).unwrap();
                frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                if api::forced(h).unwrap() {
                    api::measure(h).unwrap();
                    measures += 1;
                }
            }
            // a frame validates only once the hovered land's tooltip, which follows the land, stops moving
            assert!(measures > 0 && !api::forced(h).unwrap(), "{measures} forced measures, then none");
            api::apply(
                doc,
                r#"{"op": "set", "target": "lands", "path": "lands", "value": [{"name": "far", "value": 1}]}"#,
            )
            .unwrap();
            api::apply(doc, r#"{"op": "set", "target": "chart", "path": "visualElements", "value": []}"#).unwrap();
            api::measure(h).unwrap();
            api::collect().unwrap();
            frames.push(api::frame(h, |f| f.to_vec()).unwrap());
            api::set_gc_stress(false).unwrap();
            frames
        };
        assert_eq!(run(false), run(true));
        api::reset().unwrap();
    }

    #[test]
    fn treemap_and_sankey_nodes_survive_collections() {
        let cases = [
            (
                r##"{"id": "chart", "chart": "treemap", "series": [{"type": "treemap", "id": "s", "modelType": "treemapNode",
                    "dataLabelsPaint": "#ffffff", "values": [{"name": "a", "value": 5},
                    {"name": "g", "children": [{"name": "g1", "value": 3}, {"name": "g2", "value": 4}]}]}]}"##,
                r#"[{"op": "update", "target": "s", "index": 1, "fields": {"value": 2, "children": null}},
                    {"op": "append", "target": "s", "values": [{"name": "n", "children": [{"name": "n1", "value": 6}]}]},
                    {"op": "remove", "target": "s", "index": 0}]"#,
            ),
            (
                r##"{"id": "chart", "chart": "sankey", "series": [{"type": "sankey", "id": "s", "dataLabelsPaint": "#000000",
                    "values": [{"name": "a"}, {"name": "b"}, {"name": "c"}],
                    "links": [{"source": "a", "target": "b", "weight": 3}, {"source": "b", "target": "c", "weight": 2},
                        {"source": "a", "target": "c", "weight": 1}]}]}"##,
                r#"[{"op": "remove", "target": "s", "index": 0}, {"op": "append", "target": "s", "values": [{"name": "d"}]},
                    {"op": "update", "target": "s", "index": 0, "fields": {"name": "b2"}}]"#,
            ),
        ];
        for (spec, ops) in cases {
            let run = |stress: bool| {
                api::reset().unwrap();
                api::set_gc_stress(stress).unwrap();
                api::set_clock(0.0).unwrap();
                let doc = api::load(spec, true).unwrap();
                let h = api::charts(doc).unwrap()[0];
                api::resize(h, 600.0, 400.0).unwrap();
                let mut frames = Vec::new();
                api::measure(h).unwrap();
                frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                let mut hovered = false;
                for x in [100.0, 300.0, 500.0] {
                    api::pointer(h, 0, x, 200.0, 0.0).unwrap();
                    hovered |=
                        api::events(doc).unwrap().iter().any(|e| e.contains("\"model\":{") && e.contains("\"name\""));
                }
                assert!(hovered, "a node was hovered: {spec}");
                for t in [100.0, 2000.0] {
                    api::set_clock(t).unwrap();
                    frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                }
                api::apply(doc, ops).unwrap();
                api::measure(h).unwrap();
                api::collect().unwrap();
                for t in [2100.0, 4000.0] {
                    api::set_clock(t).unwrap();
                    frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                }
                api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "s"}"#).unwrap();
                api::measure(h).unwrap();
                for t in [4100.0, 6000.0] {
                    api::set_clock(t).unwrap();
                    frames.push(api::frame(h, |f| f.to_vec()).unwrap());
                }
                api::set_gc_stress(false).unwrap();
                api::reset().unwrap();
                frames
            };
            assert_eq!(run(false), run(true), "{spec}");
        }
    }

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
            // the registry is the engine's too
            log.push(api::register_function("inner", |_| Ok(Val::Null)).unwrap_err().message);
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

    /// Messages in, state out: pointer input runs the chart's handler, then the spec's behaviors for the events it
    /// raised, before the call returns; the host takes the same events afterwards, oldest first, from a queue that
    /// keeps at most EVENT_CAPACITY of them.
    #[test]
    fn behaviors_run_before_the_call_returns_and_events_are_drained_after() {
        let spec = r#"{"id": "chart", "series": [{"type": "line", "id": "points", "values": [[0, 5], [3, 8], [7, 9]]}],
            "state": {"clicks": 0},
            "on": {"pointerDown": [
                {"op": "append", "target": "points", "values": [["=event.data.0", "=event.data.1"]]},
                {"op": "state", "set": {"clicks": "=state.clicks + 1"}}],
              "pointerUp": [{"op": "set", "if": "=state.clicks > 1", "target": "points", "path": "name", "value": "two"}]}}"#;
        api::reset().unwrap();
        let doc = api::load(spec, false).unwrap();
        let h = api::charts(doc).unwrap()[0];
        api::resize(h, 600.0, 400.0).unwrap();
        api::measure(h).unwrap();
        let take = |doc| -> Vec<(String, String)> {
            api::events(doc)
                .unwrap()
                .into_iter()
                .map(|e| {
                    (crate::json::parse(&e).unwrap().get("event").and_then(|x| x.as_str()).unwrap().to_string(), e)
                })
                .collect()
        };
        let names = |events: &[(String, String)]| events.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(names(&take(doc)), ["updateStarted"]);
        for _ in 0..2 {
            api::pointer(h, 1, 300.0, 200.0, 0.0).unwrap();
            api::pointer(h, 2, 300.0, 200.0, 0.0).unwrap();
            api::measure(h).unwrap();
        }
        let events = take(doc);
        // the hover the pointer down runs, and the measure's (the tooltip is open), raise hoveredPointsChanged when
        // the hovered points change: the appended point is under the pointer
        assert_eq!(
            names(&events),
            [
                "dataPointerDown",
                "hoveredPointsChanged",
                "pointerDown",
                "pointerUp",
                "hoveredPointsChanged",
                "updateStarted",
                "dataPointerDown",
                "pointerDown",
                "pointerUp",
                "updateStarted"
            ]
        );
        assert!(api::events(doc).unwrap().is_empty());
        // the first click's behavior appended a point under the pointer: the second click hits it (index 3)
        assert!(events[6].1.contains("\"index\":3"), "{}", events[6].1);
        let data = api::apply_result(
            doc,
            r#"{"op": "command", "target": "chart", "name": "pixelsToData", "args": {"point": [300, 200]}}"#,
        )
        .unwrap();
        let mut text = String::new();
        data.write(&mut text);
        assert!(text.starts_with('['), "{text}");
        // a host that never drains keeps the newest EVENT_CAPACITY events
        for i in 0..crate::engine::EVENT_CAPACITY + 10 {
            api::pointer(h, 0, 100.0 + (i % 400) as f32, 200.0, 0.0).unwrap();
        }
        assert_eq!(api::events(doc).unwrap().len(), crate::engine::EVENT_CAPACITY);
        api::reset().unwrap();
    }

    /// A panic inside an engine call (here a host function's, while the chart measures) never leaves the edge: the
    /// call returns "the engine panicked" with the panic's message, the engine drops its documents (a chart may be
    /// half updated), and it keeps working: the dropped handles address nothing, the host functions are kept, and
    /// the next load gets a new handle.
    #[test]
    fn a_panic_is_an_error_and_drops_the_documents() {
        let spec = r#"{"series": [{"type": "line", "values": [1, 2, 3]}],
            "yAxes": [{"type": "axis", "labeler": "@boom"}]}"#;
        api::reset().unwrap();
        api::register_function("boom", |_| panic!("a host function failed")).unwrap();
        let other = api::load(r#"{"series": [{"type": "column", "values": [1, 2]}]}"#, false).unwrap();
        let doc = api::load(spec, false).unwrap();
        let h = api::charts(doc).unwrap()[0];
        api::resize(h, 600.0, 400.0).unwrap();
        let err = api::measure(h).unwrap_err();
        assert!(!err.not_ported);
        assert!(err.message.starts_with("the engine panicked: a host function failed"), "{err}");

        // every document went, the panicking one and the others
        assert!(api::charts(doc).unwrap_err().message.contains("no document"));
        assert!(api::charts(other).unwrap_err().message.contains("no document"));
        assert!(api::measure(h).unwrap_err().message.contains("no chart"));
        // the engine works: a new load gets a new handle, and the registry kept the function
        let again = api::load(r#"{"series": [{"type": "line", "values": [1, 2, 3]}]}"#, false).unwrap();
        assert!(again > doc);
        let h2 = api::charts(again).unwrap()[0];
        api::resize(h2, 600.0, 400.0).unwrap();
        api::measure(h2).unwrap();
        assert!(api::frame(h2, |f| f.len()).unwrap().is_some());
        assert!(api::unregister_function("boom").unwrap());
        api::reset().unwrap();
    }
}
