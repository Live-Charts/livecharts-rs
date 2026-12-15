//! The leak test: create, update and remove charts repeatedly, and check that the heap returns to its baseline.
//!
//! One cycle of a spec is its anim suite (drive.rs): load the spec with animations, run the schedule (the updates
//! of the dynamic specs add, change and remove data; the pointer moves run the hover pipeline), record every frame,
//! then remove the document. The engine is not reset between cycles, so whatever a removed document leaves behind
//! stays on the heap. Two warm-up cycles fill the engine's caches (text shapes, easings, the frame buffer), then
//! the live heap (the counting allocator, alloc.rs) is the baseline, and every later cycle must end on it, byte for
//! byte.

use crate::alloc;
use crate::drive;
use crate::refs;
use livecharts_core::api;
use serde_json::{json, Value};
use std::path::Path;

/// Warm-up cycles: the first fills the caches, the second checks they are full.
const WARM_UP: usize = 2;

pub struct SpecLeak {
    pub name: String,
    /// Live bytes after each measured cycle, minus the baseline.
    pub growth: Vec<i64>,
    /// The cycle could not run (the spec does not load, an operation is not ported).
    pub error: Option<String>,
}

impl SpecLeak {
    pub fn leaks(&self) -> bool {
        self.error.is_none() && self.growth.iter().any(|&g| g != 0)
    }
}

fn cycle(r: &refs::Reference, json: &str) -> Result<(), String> {
    let mut frames = Vec::new();
    let doc = drive::animated(r, json, &mut frames).map_err(|e| e.to_string())?;
    drop(frames);
    api::remove(doc).map_err(|e| e.to_string())?;
    api::set_clock(-1.0).expect("the engine is idle");
    Ok(())
}

pub fn run(refs_dir: &Path, corpus: &Path, names: &[String], cycles: usize) -> Vec<SpecLeak> {
    let mut out = Vec::new();
    for name in names {
        let r = refs::load(refs_dir, name).unwrap_or_else(|e| crate::fail(e));
        let json = refs::spec_json(corpus, name).unwrap_or_else(|e| crate::fail(e));
        api::reset().expect("the engine is idle between specs");
        // the growth list is allocated before the baseline: it must not count as the engine's
        let mut leak = SpecLeak { name: name.clone(), growth: Vec::with_capacity(cycles), error: None };
        for _ in 0..WARM_UP {
            if let Err(e) = cycle(&r, &json) {
                leak.error = Some(e);
                break;
            }
        }
        if leak.error.is_none() {
            let baseline = alloc::live() as i64;
            for _ in 0..cycles {
                if let Err(e) = cycle(&r, &json) {
                    leak.error = Some(e);
                    break;
                }
                leak.growth.push(alloc::live() as i64 - baseline);
            }
        }
        out.push(leak);
    }
    api::reset().expect("the engine is idle after the leak test");
    out
}

/// A chart that lives on while it changes: each step applies its operations, measures, and draws until the
/// animations end. The steps repeat with a period of 10, so after the warm-up (two periods) every checkpoint (one
/// period later each) must end on the same live heap: whatever the removed points, visuals and series held is gone.
pub const STREAM: &str = r#"{"id": "chart", "series": [
    {"type": "line", "id": "line", "values": [3, 5, 2, 6, 4, 7, 5, 8, 6, 9, 3, 5, 2, 6, 4, 7, 5, 8, 6, 9]},
    {"type": "column", "id": "columns", "values": [2, 4, 3, 5, 4, 6, 5, 7, 6, 8, 2, 4, 3, 5, 4, 6, 5, 7, 6, 8]}],
    "xAxes": [{"type": "axis", "id": "x"}], "yAxes": [{"type": "axis", "id": "y"}]}"#;

/// The streams: (name, what a step does).
pub const STREAMS: [(&str, &str); 4] = [
    ("stream/data", "a value appended to and the oldest removed from a line and a column series"),
    ("stream/series", "a scatter series added, drawn, then removed"),
    ("stream/hover", "the pointer moves over the chart (tooltips, hover states)"),
    (
        "stream/delays",
        "a column series with per-point delays and an elastic easing, one more point each period: every delay is new",
    ),
];

const PERIOD: usize = 10;

pub fn stream(name: &str, checkpoints: usize) -> SpecLeak {
    let mut leak = SpecLeak { name: name.to_string(), growth: Vec::with_capacity(checkpoints), error: None };
    api::reset().expect("the engine is idle between specs");
    let result = (|| -> Result<(), livecharts_core::Error> {
        let mut clock = 0.0;
        api::set_clock(clock).expect("the engine is idle");
        let doc = api::load(STREAM, true)?;
        let h = api::charts(doc)?[0];
        api::resize(h, drive::WIDTH, drive::HEIGHT)?;
        api::measure(h)?;
        api::frame(h, |_| ())?;
        let settle = |clock: &mut f64| -> Result<(), livecharts_core::Error> {
            api::measure(h)?;
            for _ in 0..3 {
                *clock += 600.0;
                api::set_clock(*clock).expect("the engine is idle");
                api::frame(h, |_| ())?;
            }
            Ok(())
        };
        let mut baseline = None;
        for i in 0..PERIOD * (checkpoints + WARM_UP) {
            let v = (i % PERIOD) as f64;
            match name {
                "stream/data" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "append", "target": "line", "values": [{v}]}}, {{"op": "remove", "target": "line", "index": 0}},
                               {{"op": "append", "target": "columns", "values": [{v}]}}, {{"op": "remove", "target": "columns", "index": 0}}]"#
                        ),
                    )?;
                    settle(&mut clock)?;
                }
                "stream/series" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"{{"op": "addSeries", "target": "chart", "value": {{"type": "scatter", "name": "extra", "values": [1, {v}, 3]}}}}"#
                        ),
                    )?;
                    settle(&mut clock)?;
                    api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": -1}"#)?;
                    settle(&mut clock)?;
                }
                "stream/delays" => {
                    // each period adds the series with one point more than the last, so the delays (index / count)
                    // differ from every earlier period's: custom easings kept anywhere but in the visuals would grow
                    if v == 0.0 {
                        let count = 3 + i / PERIOD;
                        let values: Vec<String> = (0..count).map(|k| (k % 7 + 1).to_string()).collect();
                        api::apply(
                            doc,
                            &format!(
                                r#"{{"op": "addSeries", "target": "chart", "value": {{"type": "column", "id": "delayed",
                                    "values": [{}], "pointAnimation": {{"duration": 500,
                                    "easing": "customElasticOut(1.1, 0.4)", "delay": "=index / count"}}}}}}"#,
                                values.join(", ")
                            ),
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": -1}"#)?;
                    } else {
                        // the count changes within the period too (a point is appended)
                        api::apply(doc, &format!(r#"{{"op": "append", "target": "delayed", "values": [{v}]}}"#))?;
                    }
                    settle(&mut clock)?;
                }
                _ => {
                    api::pointer(h, 0, v as f32 * 90.0 + 10.0, 300.0, 0.0)?;
                    settle(&mut clock)?;
                }
            }
            if (i + 1) % PERIOD == 0 && i + 1 >= PERIOD * WARM_UP {
                // what the chart no longer reaches is garbage, not a leak: collect it before reading the heap
                api::collect()?;
                let live = alloc::live() as i64;
                match baseline {
                    None => baseline = Some(live),
                    Some(b) => leak.growth.push(live - b),
                }
            }
        }
        api::remove(doc)?;
        Ok(())
    })();
    api::set_clock(-1.0).expect("the engine is idle");
    if let Err(e) = result {
        leak.error = Some(e.to_string());
    }
    api::reset().expect("the engine is idle after the leak test");
    leak
}

pub fn to_json(leaks: &[SpecLeak], cycles: usize) -> Value {
    let specs: serde_json::Map<String, Value> =
        leaks.iter().map(|l| (l.name.clone(), json!({ "growthBytes": l.growth, "error": l.error }))).collect();
    json!({ "cycles": cycles, "warmUp": WARM_UP, "specs": specs })
}
