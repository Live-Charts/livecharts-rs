//! The conformance driver, Rust side: the same engine calls, in the same order, as the oracle's
//! (oracle/Oracle/Conformance.cs; described in oracle/README.md), compared frame by frame, float by float.

use crate::refs::Reference;
use crate::table::TableHost;
use livecharts_core::{api, Error};

pub const WIDTH: f32 = 900.0;
pub const HEIGHT: f32 = 600.0;

#[derive(Debug, Clone)]
pub enum Outcome {
    /// Every frame equal, bit for bit.
    Pass { frames: usize },
    /// Some frame differs: how many matched, and the first difference.
    Fail { frames: usize, passed: usize, first: String },
    /// The engine does not support something the spec uses (load, an operation, pointer input).
    NotPorted(String),
    /// The oracle could not produce this suite (the spec cannot be judged on it).
    OracleError(String),
}

impl Outcome {
    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Pass { .. } => "pass",
            Outcome::Fail { .. } => "FAIL",
            Outcome::NotPorted(_) => "not ported yet",
            Outcome::OracleError(_) => "oracle error",
        }
    }
}

/// Runs one suite of a spec and compares it with the reference.
pub fn run(r: &Reference, suite: &str, spec_json: &str, table: &TableHost) -> Outcome {
    if let Some(e) = r.error(suite) {
        return Outcome::OracleError(e);
    }
    if let Err(e) = api::reset() {
        return Outcome::Fail { frames: 0, passed: 0, first: e.message };
    }
    table.take_misses();
    let mut frames: Vec<(String, Vec<f32>)> = Vec::new();
    let result = match suite {
        "anim" => animated(r, spec_json, &mut frames).map(|_| ()),
        "steps" => stepped(r, spec_json, &mut frames).map(|_| ()),
        _ => settled(r, suite, spec_json, &mut frames),
    };
    api::set_clock(-1.0).expect("the engine is idle");
    let misses = table.take_misses();
    if let Err(e) = result {
        return if e.not_ported {
            Outcome::NotPorted(e.message)
        } else {
            Outcome::Fail { frames: 0, passed: 0, first: e.message }
        };
    }
    if !misses.is_empty() {
        return Outcome::Fail {
            frames: frames.len(),
            passed: 0,
            first: format!("text question not in the oracle's table: {}", misses[0]),
        };
    }
    let outcome = compare(r, suite, &frames);
    if let (Outcome::Fail { .. }, Some(dir)) = (&outcome, std::env::var_os("LVC_DUMP")) {
        let _ = dump(&std::path::Path::new(&dir).join(format!("{}.{suite}.frames", r.name)), &frames);
    }
    outcome
}

/// Writes frames in the references' .frames format (LVC_DUMP=<dir>: the Rust frames of every failing suite).
pub fn dump(path: &std::path::Path, frames: &[(String, Vec<f32>)]) -> std::io::Result<()> {
    let mut b = Vec::new();
    for (k, f) in frames {
        let mut n = k.len();
        loop {
            let c = (n & 0x7f) as u8;
            n >>= 7;
            b.push(if n > 0 { c | 0x80 } else { c });
            if n == 0 {
                break;
            }
        }
        b.extend_from_slice(k.as_bytes());
        b.extend_from_slice(&(f.len() as i32).to_le_bytes());
        for x in f {
            b.extend_from_slice(&x.to_le_bytes());
        }
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, b)
}

/// A forced update (a globe rotating: one measure per validated frame) is measured at once, at the frame's time.
fn forced(h: usize) -> Result<(), Error> {
    if api::forced(h)? {
        api::measure(h)?;
    }
    Ok(())
}

fn frame(h: usize) -> Result<Vec<f32>, Error> {
    Ok(api::frame(h, |f| f.to_vec())?.unwrap_or_default())
}

fn open(json: &str, animations: bool) -> Result<(usize, Vec<usize>), Error> {
    let doc = api::load(json, animations)?;
    let charts = api::charts(doc)?;
    for &h in &charts {
        api::resize(h, WIDTH, HEIGHT)?;
    }
    for &h in &charts {
        api::measure(h)?;
    }
    Ok((doc, charts))
}

fn point(v: &serde_json::Value) -> Option<(f32, f32)> {
    let a = v.as_array()?;
    Some((a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32))
}

/// The hover pipeline at a position, without the chart's pointer handler (Internals.MovePointer in the oracle).
fn hover(h: usize, p: (f32, f32)) -> Result<(), Error> {
    api::hover(h, p.0, p.1)
}

fn settled(r: &Reference, suite: &str, json: &str, out: &mut Vec<(String, Vec<f32>)>) -> Result<(), Error> {
    api::set_clock(0.0).expect("the engine is idle");
    let (_, charts) = open(json, false)?;
    let pointer = if suite == "hover" { Some((WIDTH / 2.0, HEIGHT / 2.0)) } else { point(&r.doc["settledPointer"]) };
    if let Some(p) = pointer {
        for &h in &charts {
            hover(h, p)?;
        }
    }
    for (i, &h) in charts.iter().enumerate() {
        out.push((format!("{suite}.c{i}"), frame(h)?));
    }
    Ok(())
}

/// The anim suite: loads the spec with animations, runs the schedule's operations and pointer input, and records
/// its frames; returns the document (still loaded).
pub fn animated(r: &Reference, json: &str, out: &mut Vec<(String, Vec<f32>)>) -> Result<usize, Error> {
    let s = &r.doc["schedule"];
    let (from, to, step) =
        (s["from"].as_i64().unwrap_or(0), s["to"].as_i64().unwrap_or(0), s["step"].as_i64().unwrap_or(50));
    let empty = vec![];
    let events = s["events"].as_array().unwrap_or(&empty);
    let oracle_log: Vec<&str> =
        r.suite("anim")["log"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();

    api::set_clock(0.0).expect("the engine is idle");
    let (doc, charts) = open(json, true)?;
    let mut next = 0;
    let mut time = from;
    while time <= to {
        while next < events.len() && events[next]["at"].as_i64().unwrap_or(0) <= time {
            let e = &events[next];
            next += 1;
            let at = e["at"].as_i64().unwrap_or(0);
            api::set_clock(at as f64).expect("the engine is idle");
            for op in e["ops"].as_array().into_iter().flatten() {
                if let Err(err) = api::apply(doc, &op.to_string()) {
                    // an operation the oracle also rejected is skipped on both sides
                    let prefix = format!("t={at} op failed");
                    if !oracle_log.iter().any(|l| l.starts_with(&prefix)) {
                        return Err(err);
                    }
                }
            }
            let click = point(&e["click"]);
            if let Some(c) = click {
                // the hover pipeline at the point, then the spec's pointer events (the oracle's Runtime.Pointer,
                // which runs the "on" behaviors), without the chart's handlers
                hover(charts[0], c)?;
                api::pointer_event(charts[0], "move", c.0, c.1, false)?;
                api::pointer_event(charts[0], "down", c.0, c.1, true)?;
                api::pointer_event(charts[0], "up", c.0, c.1, false)?;
            }
            for &h in &charts {
                api::measure(h)?;
            }
            if let Some(m) = point(&e["move"]) {
                for &h in &charts {
                    hover(h, m)?;
                }
            }
            if let Some(c) = click {
                hover(charts[0], c)?;
            }
        }
        api::set_clock(time as f64).expect("the engine is idle");
        for (i, &h) in charts.iter().enumerate() {
            out.push((format!("anim.c{i}.t{time}"), frame(h)?));
            forced(h)?;
        }
        time += step;
    }
    Ok(doc)
}

/// Pointer input as a host forwards it (`lvc_pointer`): 0 move, 1 down, 2 up; a drag is a move while the button is
/// down (the engine knows it is pressed).
fn gesture(h: usize, kind: &str, x: f32, y: f32, value: f32) -> Result<(), Error> {
    let k = match kind {
        "move" | "drag" => 0,
        "down" => 1,
        "up" => 2,
        "leave" => 3,
        "wheel" => 4,
        "pinch" => 5,
        _ => return Err(Error::other(format!("unknown gesture '{kind}'"))),
    };
    api::pointer(h, k, x, y, value)
}

/// How long the zoom's fit waits after the last zoom (CartesianChartEngine's debouncer; the oracle's
/// Conformance.ZoomFitDelay).
const ZOOM_FIT_DELAY: i64 = 300;

/// The steps suite: the dynamic test's steps as a host forwards them (oracle/README.md): at each step, its pointer
/// input on its chart (the first by default), its operations, a reattach, then one measure per chart; a zoom's fit
/// 300 ms after the step that left it waiting (then a measure of the charts it updated); a frame every step of
/// the clock. Returns the document (still loaded).
pub fn stepped(r: &Reference, json: &str, out: &mut Vec<(String, Vec<f32>)>) -> Result<usize, Error> {
    let s = &r.doc["steps"];
    let (from, to, step) =
        (s["from"].as_i64().unwrap_or(0), s["to"].as_i64().unwrap_or(0), s["step"].as_i64().unwrap_or(50));
    let empty = vec![];
    let events = s["events"].as_array().unwrap_or(&empty);
    let oracle_log: Vec<&str> =
        r.suite("steps")["log"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();

    api::set_clock(0.0).expect("the engine is idle");
    let (doc, charts) = open(json, true)?;
    let mut next = 0;
    let mut time = from;
    let mut fits: Vec<Option<i64>> = vec![None; charts.len()]; // when each chart's debounced zoom fit runs
    while time <= to {
        for i in 0..charts.len() {
            let Some(due) = fits[i].filter(|&due| due <= time) else { continue };
            fits[i] = None;
            api::set_clock(due as f64).expect("the engine is idle");
            let calls: Vec<u64> = charts.iter().map(|&h| api::update_requests(h)).collect::<Result<_, _>>()?;
            api::zoom_fit(charts[i])?;
            // the updates the fit requested (its axes' limits, a shared axis' limits in another chart), in chart
            // order, as the oracle counts the update throttler's calls: an update still pending from an earlier
            // measure (a shared axis' range) is not the fit's
            for (k, &h) in charts.iter().enumerate() {
                if api::update_requests(h)? != calls[k] {
                    api::measure(h)?;
                }
            }
            api::events(doc)?;
        }
        while next < events.len() && events[next]["at"].as_i64().unwrap_or(0) <= time {
            let e = &events[next];
            next += 1;
            let at = e["at"].as_i64().unwrap_or(0);
            api::set_clock(at as f64).expect("the engine is idle");
            let target = e["chart"].as_u64().unwrap_or(0) as usize;
            let h = *charts.get(target).ok_or_else(|| Error::other(format!("no chart {target}")))?;
            for g in e["pointer"].as_array().into_iter().flatten() {
                let (kind, x, y) =
                    (g[0].as_str().unwrap_or(""), g[1].as_f64().unwrap_or(0.0), g[2].as_f64().unwrap_or(0.0));
                let value = g.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0);
                gesture(h, kind, x as f32, y as f32, value as f32)?;
            }
            if api::zoom_fit_pending(h)? {
                fits[target] = Some(at + ZOOM_FIT_DELAY);
            }
            for op in e["ops"].as_array().into_iter().flatten() {
                if let Err(err) = api::apply(doc, &op.to_string()) {
                    let prefix = format!("t={at} op failed");
                    if !oracle_log.iter().any(|l| l.starts_with(&prefix)) {
                        return Err(err);
                    }
                }
            }
            if e["reattach"].as_bool() == Some(true) {
                for &h in &charts {
                    api::detach(h)?;
                    api::attach(h)?;
                }
            }
            for &h in &charts {
                api::measure(h)?;
            }
            api::events(doc)?; // a host drains them
        }
        api::set_clock(time as f64).expect("the engine is idle");
        for (i, &h) in charts.iter().enumerate() {
            out.push((format!("steps.c{i}.t{time}"), frame(h)?));
        }
        time += step;
    }
    Ok(doc)
}

fn compare(r: &Reference, suite: &str, frames: &[(String, Vec<f32>)]) -> Outcome {
    let keys = r.keys(suite);
    if keys.len() != frames.len() {
        return Outcome::Fail {
            frames: keys.len(),
            passed: 0,
            first: format!("{} frames, the reference has {}", frames.len(), keys.len()),
        };
    }
    let mut passed = 0;
    let mut first: Option<String> = None;
    for (key, (rkey, mine)) in keys.iter().zip(frames) {
        let Some(theirs) = r.frames.get(key) else {
            first.get_or_insert_with(|| format!("{key}: missing in the .frames file"));
            continue;
        };
        if key != rkey {
            first.get_or_insert_with(|| format!("frame {rkey}, the reference has {key}"));
            continue;
        }
        match diff(theirs, mine) {
            None => passed += 1,
            Some(d) => {
                first.get_or_insert_with(|| format!("{key}: {d}"));
            }
        }
    }
    match first {
        None => Outcome::Pass { frames: keys.len() },
        Some(first) => Outcome::Fail { frames: keys.len(), passed, first },
    }
}

/// The first difference between two buffers, float for float (bit patterns, so -0 and NaN count).
fn diff(theirs: &[f32], mine: &[f32]) -> Option<String> {
    let n = theirs.len().min(mine.len());
    for i in 0..n {
        if theirs[i].to_bits() != mine[i].to_bits() {
            return Some(format!("float {i} of {}: {} expected, {} found", theirs.len(), theirs[i], mine[i]));
        }
    }
    if theirs.len() != mine.len() {
        return Some(if theirs.is_empty() {
            format!("the oracle's chart did not change (no frame), Rust recorded {} floats", mine.len())
        } else if mine.is_empty() {
            format!("Rust recorded no frame (unchanged), the oracle recorded {} floats", theirs.len())
        } else {
            format!("{} floats expected, {} found (equal up to there)", theirs.len(), mine.len())
        });
    }
    None
}
