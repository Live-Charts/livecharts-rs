//! The benchmark, Rust side: the same measurements as the oracle's (oracle/Oracle/Bench.cs), on the same specs, with
//! text answered from the same table. Per spec and run: firstChartMs (load + resize + measure + first frame,
//! animations off, warm), frameMs (one measure plus one frame: "layout + record"), introFrameMs (one intro frame on
//! the controlled clock, no measure); from the last run, the bytes allocated by the first chart and per frame, and the
//! live heap the chart keeps. Once per process: coldFirstChartMs and the peak resident memory.

use crate::alloc;
use crate::drive::{HEIGHT, WIDTH};
use livecharts_core::api;
use serde_json::{json, Map, Value};
use std::time::Instant;

pub const ITERATIONS: usize = 20;

fn open(json: &str, animations: bool) -> Vec<usize> {
    let doc = api::load(json, animations).expect("bench specs load");
    let charts = api::charts(doc).unwrap();
    for &h in &charts {
        api::resize(h, WIDTH, HEIGHT).unwrap();
    }
    for &h in &charts {
        api::measure(h).unwrap();
    }
    charts
}

fn record(h: usize) -> usize {
    api::frame(h, |f| f.len()).unwrap().unwrap_or(0)
}

/// (ms, allocated bytes, retained bytes, charts)
fn first_chart(json: &str) -> (f64, u64, i64, Vec<usize>) {
    api::reset().expect("the engine is idle between benchmark runs");
    let live0 = alloc::live() as i64;
    let alloc0 = alloc::allocated();
    let t = Instant::now();
    api::set_clock(0.0).expect("the engine is idle");
    let charts = open(json, false);
    for &h in &charts {
        record(h);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    (ms, alloc::allocated() - alloc0, alloc::live() as i64 - live0, charts)
}

fn frames(charts: &[usize]) -> (f64, u64) {
    let alloc0 = alloc::allocated();
    let t = Instant::now();
    for _ in 0..ITERATIONS {
        for &h in charts {
            api::measure(h).unwrap();
            record(h);
        }
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / ITERATIONS as f64;
    ((ms), (alloc::allocated() - alloc0) / ITERATIONS as u64)
}

fn intro(json: &str) -> f64 {
    api::reset().expect("the engine is idle between benchmark runs");
    api::set_clock(0.0).expect("the engine is idle");
    let charts = open(json, true);
    for &h in &charts {
        record(h);
    }
    let t = Instant::now();
    for i in 1..=ITERATIONS {
        api::set_clock(16.0 * i as f64).expect("the engine is idle");
        for &h in &charts {
            record(h);
        }
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / ITERATIONS as f64;
    api::reset().expect("the engine is idle between benchmark runs");
    ms
}

/// Peak resident memory of the process (Linux: VmHWM), if the platform reports it.
pub fn peak_rss() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

pub fn run(specs: &[(String, String)], runs: usize) -> Value {
    let mut out = Map::new();
    let mut cold = -1.0;
    for (name, json) in specs {
        if cold < 0.0 {
            cold = first_chart(json).0;
        }
        first_chart(json); // warm-up
        let (mut first, mut frame, mut intro_ms) = (vec![], vec![], vec![]);
        let (mut first_alloc, mut frame_alloc, mut retained) = (0, 0, 0);
        for _ in 0..runs {
            let (ms, a, r, charts) = first_chart(json);
            first.push(ms);
            first_alloc = a;
            retained = r;
            let (fms, fa) = frames(&charts);
            frame.push(fms);
            frame_alloc = fa;
            api::reset().expect("the engine is idle between benchmark runs");
            intro_ms.push(intro(json));
        }
        out.insert(
            name.clone(),
            json!({
                "firstChartMs": first,
                "frameMs": frame,
                "introFrameMs": intro_ms,
                "firstChartAllocBytes": first_alloc,
                "frameAllocBytes": frame_alloc,
                "retainedBytes": retained,
            }),
        );
    }
    json!({
        "engine": "rust",
        "runtime": format!("rustc, profile bench-native, {}", std::env::consts::ARCH),
        "runs": runs,
        "iterations": ITERATIONS,
        "coldFirstChartMs": cold,
        "peakRssBytes": peak_rss(),
        "peakHeapBytes": alloc::peak(),
        "specs": out,
    })
}
