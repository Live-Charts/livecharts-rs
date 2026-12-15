//! The C API's edge: the process-wide engine behind one lock, the per-thread last error and outputs, the event
//! queue, the log queue and the host functions. None of it is in the engine: the engine is a plain value
//! ([`livecharts_core::Engine`]) that this module owns, and the C API's own state (frames per chart, pixels, timers,
//! handles) sits next to it in [`Edge`].
//!
//! - **One engine per process, no thread affinity** (lvc.h THREADS 2, 7): the engine lives in a `Mutex`, so calls
//!   from several threads are serialized. The engine holds `Rc`s and is not `Send`; [`Global`] asserts it is,
//!   because the lock is the only way to reach it and nothing it holds ever leaves the lock.
//! - **Re-entry is an error, never a crash** (`LVC_ERR_BUSY`): a thread that is inside an engine call (a host
//!   function, a text-host callback) and calls again gets the error, instead of a deadlock on its own lock.
//! - **No panic crosses the API**: every engine call runs under `catch_unwind`; a panic drops every document (a
//!   chart may be half updated) and becomes `LVC_ERR_INTERNAL`. The library keeps working.
//! - **Callbacks run outside the lock** (events and logs, THREADS 4 and 5), at the end of a call, so they may call
//!   back; what those calls raise is delivered after the callback returns, never recursively.

use crate::ffi::*;
use livecharts_core::{Engine, Error};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::os::raw::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A failed call: its status and message.
#[derive(Debug)]
pub struct Fail {
    pub status: lvc_status,
    pub message: String,
}

impl Fail {
    pub fn new(status: lvc_status, message: impl Into<String>) -> Fail {
        Fail { status, message: message.into() }
    }
    pub fn arg(message: impl Into<String>) -> Fail {
        Fail::new(LVC_ERR_INVALID_ARGUMENT, message)
    }
    pub fn handle(message: impl Into<String>) -> Fail {
        Fail::new(LVC_ERR_INVALID_HANDLE, message)
    }
}

pub type R<T> = Result<T, Fail>;

/// An engine error raised by an update or an event's behaviors (an operation that failed).
pub fn update(e: Error) -> Fail {
    Fail::new(LVC_ERR_UPDATE, e.to_string())
}

// ------------------------------------------------------------------------------------------------ handles

/// Handles are tagged integers, never addresses: (engine handle + 1) << 2 | kind. The engine never reuses a handle,
/// so a destroyed one stays invalid.
const DOCUMENT: usize = 1;
const CHART: usize = 2;

pub fn doc_ptr(h: usize) -> *mut lvc_document {
    (((h + 1) << 2) | DOCUMENT) as *mut lvc_document
}

pub fn chart_ptr(h: usize) -> *mut lvc_chart {
    (((h + 1) << 2) | CHART) as *mut lvc_chart
}

fn untag(p: usize, kind: usize, what: &str) -> R<usize> {
    if p & 3 != kind || p >> 2 == 0 {
        return Err(Fail::handle(format!("{p:#x} is not a {what} handle")));
    }
    Ok((p >> 2) - 1)
}

pub fn doc_handle(p: *mut lvc_document) -> R<usize> {
    if p.is_null() {
        return Err(Fail::arg("the document is NULL"));
    }
    untag(p as usize, DOCUMENT, "document")
}

pub fn chart_handle(p: *mut lvc_chart) -> R<usize> {
    if p.is_null() {
        return Err(Fail::arg("the chart is NULL"));
    }
    untag(p as usize, CHART, "chart")
}

// ------------------------------------------------------------------------------------------------ the edge's state

/// A chart's state at the C API: its frame (lvc_chart_buffer), its pixels, its size and scale, its timers.
pub struct ChartEdge {
    pub doc: usize,
    pub spec_id: std::ffi::CString,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub measured: bool,
    /// The latest recorded frame, and its version (incremented by every new frame).
    pub frame: Vec<f32>,
    pub version: u64,
    /// Real clock: when its pending update was requested (the 50 ms throttle starts there).
    pub requested: Option<Instant>,
    /// Real clock: when the zoom's fit is due (300 ms after the last WHEEL or PINCH).
    pub fit_due: Option<Instant>,
    pub frames: i32,
    pub paints: i32,
    pub frame_ms: f64,
    pub paint_ms: f64,
    #[cfg(feature = "skia")]
    pub pixels: crate::paint::Pixels,
}

pub struct DocEdge {
    pub charts: Vec<usize>,
    /// The folder its relative resources resolve against (lvc_load_options.base_dir, else resource_dir).
    pub base_dir: Option<PathBuf>,
}

pub struct Edge {
    pub engine: Engine,
    pub docs: BTreeMap<usize, DocEdge>,
    pub charts: BTreeMap<usize, ChartEdge>,
    /// lvc_set_clock: frozen (the host runs the timers) or real time.
    pub frozen: bool,
    pub resource_dir: Option<PathBuf>,
    pub pixel_format: i32,
    #[cfg(feature = "skia")]
    pub fonts: Option<livecharts_skia::Fonts>,
}

/// The update throttle (LiveCharts' UpdaterThrottler) and the zoom's fit debouncer, on the real clock.
pub const THROTTLE: Duration = Duration::from_millis(50);
pub const FIT_DELAY: Duration = Duration::from_millis(300);

impl Edge {
    pub fn chart(&mut self, h: usize) -> R<&mut ChartEdge> {
        self.charts.get_mut(&h).ok_or_else(|| Fail::handle(format!("chart {h} does not exist (destroyed?)")))
    }

    pub fn doc(&mut self, h: usize) -> R<&mut DocEdge> {
        self.docs.get_mut(&h).ok_or_else(|| Fail::handle(format!("document {h} does not exist (destroyed?)")))
    }

    /// Measures a chart now; it counts as laid out from then on.
    pub fn measure(&mut self, h: usize) -> R<()> {
        self.chart(h)?;
        let r = self.engine.measure(h).map_err(update);
        if let Some(c) = self.charts.get_mut(&h) {
            c.measured = true;
            c.requested = None;
        }
        self.note_pending();
        r
    }

    /// Records the chart's next frame when anything changed; returns whether it did.
    pub fn record(&mut self, h: usize) -> R<bool> {
        let Edge { engine, charts, .. } = self;
        let c = charts.get_mut(&h).ok_or_else(|| Fail::handle(format!("chart {h} does not exist")))?;
        let t = Instant::now();
        let changed = engine
            .frame(h, |f| {
                c.frame.clear();
                c.frame.extend_from_slice(f);
            })
            .map_err(update)?
            .is_some();
        if changed {
            c.version += 1;
            c.frames += 1;
            c.frame_ms = t.elapsed().as_secs_f64() * 1000.0;
        }
        Ok(changed)
    }

    /// The real clock's timers of a chart, before its frame: the zoom's fit when due, then the throttled update.
    pub fn tick(&mut self, h: usize) -> R<()> {
        if self.frozen {
            return Ok(());
        }
        let now = Instant::now();
        let c = self.chart(h)?;
        if c.fit_due.is_some_and(|d| d <= now) {
            c.fit_due = None;
            self.engine.zoom_fit(h).map_err(update)?;
            self.note_pending();
        }
        let due = self.chart(h)?.requested.is_some_and(|t| t + THROTTLE <= now);
        if due && self.engine.pending(h).unwrap_or(false) {
            self.measure(h)?;
        }
        Ok(())
    }

    /// The real clock's forced updates (a globe rotating), measured at once after the call that asked for them.
    pub fn forced(&mut self, charts: &[usize]) -> R<()> {
        if self.frozen {
            return Ok(());
        }
        for &h in charts {
            if self.engine.forced(h).unwrap_or(false) {
                self.measure(h)?;
            }
        }
        Ok(())
    }

    /// Starts the throttle of every chart whose update was just requested (and forgets it for the others).
    pub fn note_pending(&mut self) {
        let now = Instant::now();
        let Edge { engine, charts, .. } = self;
        for (&h, c) in charts.iter_mut() {
            if engine.pending(h).unwrap_or(false) {
                c.requested.get_or_insert(now);
            } else {
                c.requested = None;
            }
        }
    }

    /// After a panic: every document and chart is dropped (engine and edge), the rest stays.
    fn drop_documents(&mut self) {
        self.engine.drop_documents();
        self.docs.clear();
        self.charts.clear();
        lock(&QUEUE).clear();
    }

    /// Moves the events the documents raised to the API's queue (capped, drop oldest with a warning).
    fn drain_events(&mut self) {
        let docs: Vec<usize> = self.docs.keys().copied().collect();
        let mut dropped = 0;
        {
            let mut q = lock(&QUEUE);
            for d in docs {
                for json in self.engine.events(d).unwrap_or_default() {
                    if q.len() == LVC_EVENT_QUEUE_CAPACITY {
                        q.pop_front();
                        dropped += 1;
                    }
                    q.push_back((d, json));
                }
            }
        }
        if dropped > 0 {
            log(
                LVC_LOG_WARN,
                format!(
                    "the event queue is full ({LVC_EVENT_QUEUE_CAPACITY} events): the oldest {dropped} were dropped \
                     (poll them with lvc_poll_event, or set an event callback)"
                ),
            );
        }
    }
}

/// The engine is not `Send` (it holds `Rc`s); the lock is the only way to it and nothing it owns leaves it, so moving
/// it between threads under the lock is sound.
pub struct Global(pub Option<Edge>);
unsafe impl Send for Global {}

pub static STATE: Mutex<Global> = Mutex::new(Global(None));
/// lvc_init succeeded (read without the engine's lock: lvc_register_function runs inside host functions).
pub static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// The event and log callbacks (set by lvc_init and lvc_set_event_callback), called outside the engine's lock.
#[derive(Clone, Copy)]
pub struct Callbacks {
    pub on_event: Option<lvc_event_fn>,
    pub event_user_data: usize,
    pub on_log: Option<lvc_log_fn>,
    pub log_user_data: usize,
    pub log_level: i32,
}

pub static CALLBACKS: Mutex<Callbacks> = Mutex::new(Callbacks {
    on_event: None,
    event_user_data: 0,
    on_log: None,
    log_user_data: 0,
    log_level: LVC_LOG_WARN,
});

/// The events waiting for the host: (document handle, JSON), oldest first.
pub static QUEUE: Mutex<VecDeque<(usize, String)>> = Mutex::new(VecDeque::new());
/// The log messages waiting for the next delivery.
static LOGS: Mutex<Vec<(i32, String)>> = Mutex::new(Vec::new());

/// The host functions: name, function, user data. Separate from the engine's lock (a host function may register).
pub static FUNCTIONS: Mutex<Vec<(String, lvc_function_fn, usize)>> = Mutex::new(Vec::new());

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Queues a log message (delivered at the end of the call, outside the lock).
pub fn log(level: i32, message: String) {
    lock(&LOGS).push((level, message));
}

thread_local! {
    /// This thread is inside an engine call (a callback of it calling again gets LVC_ERR_BUSY).
    static IN_ENGINE: Cell<bool> = const { Cell::new(false) };
    /// This thread is delivering events or logs (a nested call leaves its own for the outer loop).
    static DELIVERING: Cell<bool> = const { Cell::new(false) };
    /// The last error of this thread, NUL-terminated.
    static LAST_ERROR: RefCell<Vec<u8>> = RefCell::new(vec![0]);
    /// The transient outputs of this thread: apply's result, a polled event, an encoded PNG.
    pub static OUT_TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    pub static OUT_EVENT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    pub static OUT_PNG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub fn set_last_error(message: &str) {
    LAST_ERROR.with(|e| {
        let mut e = e.borrow_mut();
        e.clear();
        e.extend_from_slice(message.as_bytes());
        e.push(0);
    });
}

/// The last error: its NUL-terminated bytes (pointer valid until this thread's next call) and length.
pub fn last_error() -> (*const u8, usize) {
    LAST_ERROR.with(|e| {
        let e = e.borrow();
        (e.as_ptr(), e.len() - 1)
    })
}

/// Stores bytes in a per-thread output, NUL-terminated; returns the pointer and the length (without the NUL).
pub fn store(
    out: &'static std::thread::LocalKey<RefCell<Vec<u8>>>,
    bytes: &[u8],
    terminate: bool,
) -> (*const u8, usize) {
    out.with(|o| {
        let mut o = o.borrow_mut();
        o.clear();
        o.extend_from_slice(bytes);
        if terminate {
            o.push(0);
        }
        (o.as_ptr(), bytes.len())
    })
}

/// Runs `f` on the engine: LVC_ERR_NOT_INITIALIZED before lvc_init, LVC_ERR_BUSY from inside an engine call, a panic
/// as LVC_ERR_INTERNAL with every document dropped. The documents' new events go to the queue.
pub fn with_edge<T>(f: impl FnOnce(&mut Edge) -> R<T>) -> R<T> {
    if IN_ENGINE.get() {
        return Err(Fail::new(
            LVC_ERR_BUSY,
            "the engine is busy: a host function or a text-host callback called back into the library while the \
             engine was running (call it after the engine call returns)",
        ));
    }
    let mut g = lock(&STATE);
    let Some(edge) = g.0.as_mut() else {
        return Err(Fail::new(LVC_ERR_NOT_INITIALIZED, "lvc_init has not succeeded yet"));
    };
    IN_ENGINE.set(true);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(edge)));
    IN_ENGINE.set(false);
    match r {
        Ok(r) => {
            edge.drain_events();
            r
        }
        Err(payload) => {
            edge.drop_documents();
            Err(Fail::new(
                LVC_ERR_INTERNAL,
                format!(
                    "the engine panicked: {} (every document was dropped; load again)",
                    livecharts_core::panic_message(payload.as_ref())
                ),
            ))
        }
    }
}

/// An export: clears the last error, runs `body` (a panic in the edge's own code is LVC_ERR_INTERNAL), logs a
/// failure, delivers the queued logs (and the events when `deliver`), then sets the last error and writes the
/// outputs, so that callbacks never overwrite them.
pub fn export<T>(deliver: bool, body: impl FnOnce() -> R<T>, write: impl FnOnce(T)) -> lvc_status {
    set_last_error("");
    let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(r) => r,
        Err(payload) => Err(Fail::new(
            LVC_ERR_INTERNAL,
            format!("the library panicked: {}", livecharts_core::panic_message(payload.as_ref())),
        )),
    };
    let (status, message) = match &r {
        Ok(_) => (LVC_OK, String::new()),
        Err(f) => (f.status, f.message.clone()),
    };
    if status != LVC_OK {
        log(LVC_LOG_ERROR, format!("{}: {message}", status_name(status)));
    }
    deliver_queued(deliver);
    set_last_error(&message);
    if let Ok(v) = r {
        write(v);
    }
    status
}

/// Delivers the queued logs, and the events in callback mode when `events`; returns how many events. A call made
/// from a callback leaves its own to this loop (never recursive).
pub fn deliver_queued(events: bool) -> usize {
    if DELIVERING.get() {
        return 0;
    }
    DELIVERING.set(true);
    let mut delivered = 0;
    loop {
        let cb = *lock(&CALLBACKS);
        let logs = std::mem::take(&mut *lock(&LOGS));
        for (level, message) in logs {
            if let Some(f) = cb.on_log {
                if level >= cb.log_level {
                    let z = format!("{message}\0");
                    unsafe { f(cb.log_user_data as *mut c_void, level, z.as_ptr() as *const _, message.len()) };
                }
            }
        }
        let Some(f) = cb.on_event.filter(|_| events) else { break };
        let Some((doc, json)) = lock(&QUEUE).pop_front() else {
            if lock(&LOGS).is_empty() {
                break;
            }
            continue;
        };
        let z = format!("{json}\0");
        unsafe { f(cb.event_user_data as *mut c_void, doc_ptr(doc), z.as_ptr() as *const _, json.len()) };
        delivered += 1;
    }
    DELIVERING.set(false);
    delivered
}

// ------------------------------------------------------------------------------------------------ input helpers

/// A (pointer, length) UTF-8 string from the host: NULL only with length 0; invalid UTF-8 is an error.
pub unsafe fn utf8<'a>(p: *const std::os::raw::c_char, n: usize, what: &str) -> R<&'a str> {
    if n == 0 {
        return Ok("");
    }
    if p.is_null() {
        return Err(Fail::arg(format!("{what} is NULL with a length of {n}")));
    }
    std::str::from_utf8(std::slice::from_raw_parts(p as *const u8, n))
        .map_err(|e| Fail::arg(format!("{what} is not valid UTF-8 ({e})")))
}

pub fn out<T>(p: *mut T, what: &str) -> R<()> {
    if p.is_null() {
        Err(Fail::arg(format!("{what} is NULL")))
    } else {
        Ok(())
    }
}

/// A chart size and scale (lvc_chart_resize, lvc_load_options): the pixel size, checked.
pub fn check_size(width: f32, height: f32, scale: f32) -> R<(i32, i32)> {
    if !(width.is_finite() && width >= 0.0 && height.is_finite() && height >= 0.0) {
        return Err(Fail::arg(format!("the size {width} x {height} must be finite and >= 0")));
    }
    if !(scale.is_finite() && scale > 0.0) {
        return Err(Fail::arg(format!("the scale {scale} must be finite and > 0")));
    }
    let px = |v: f32| (v * scale).round().max(1.0);
    let (w, h) = (px(width), px(height));
    if w > 16384.0 || h > 16384.0 {
        return Err(Fail::arg(format!("{w} x {h} pixels: at most 16384 per side")));
    }
    Ok((w as i32, h as i32))
}

/// The host functions as the engine binds them at a load ("@name" in a spec): each calls the C function with the
/// label's names as JSON and reads its lvc_value.
pub fn functions() -> livecharts_core::functions::Functions {
    let mut out = livecharts_core::functions::Functions::default();
    for (name, f, user) in lock(&FUNCTIONS).iter() {
        let (name2, f, user) = (name.clone(), *f, *user);
        let _ = out.register(name, move |args| call_function(&name2, f, user, args));
    }
    out
}

fn call_function(
    name: &str,
    f: lvc_function_fn,
    user: usize,
    args: &livecharts_core::functions::Args,
) -> Result<livecharts_core::expr::Val, String> {
    use livecharts_core::expr::Val;
    use livecharts_core::json::Json;
    let mut json = String::from("{");
    if let Ok(v) = args.get("value") {
        json.push_str("\"value\":");
        let j = match v {
            Val::Null => Json::Null,
            Val::Num(n) => Json::Num(n),
            Val::Bool(b) => Json::Bool(b),
            Val::Str(s) => Json::Str(s.to_string()),
            Val::Date(t) => Json::Obj(vec![("$date".into(), Json::Num(t as f64))]),
            Val::Span(t) => Json::Obj(vec![("$span".into(), Json::Num(t as f64))]),
        };
        j.write(&mut json);
    }
    json.push('}');
    let length = json.len();
    json.push('\0');
    let mut value = lvc_value { kind: LVC_VALUE_NULL, number: 0.0, text: std::ptr::null(), text_length: 0 };
    let status = unsafe { f(user as *mut c_void, json.as_ptr() as *const _, length, &mut value) };
    let text = || -> Result<String, String> {
        if value.text_length == 0 {
            return Ok(String::new());
        }
        if value.text.is_null() {
            return Err("its text is NULL with a nonzero length".into());
        }
        let b = unsafe { std::slice::from_raw_parts(value.text as *const u8, value.text_length) };
        std::str::from_utf8(b).map(str::to_string).map_err(|e| format!("its text is not valid UTF-8 ({e})"))
    };
    let r = if status != LVC_OK {
        let m = text().unwrap_or_default();
        Err(if m.is_empty() { status_name(status).to_string() } else { format!("{m} ({})", status_name(status)) })
    } else {
        match value.kind {
            LVC_VALUE_NULL => Ok(Val::Null),
            LVC_VALUE_NUMBER => Ok(Val::Num(value.number)),
            LVC_VALUE_TEXT => text().map(|t| Val::str(&t)),
            k => Err(format!("unknown lvc_value kind {k}")),
        }
    };
    if let Err(m) = &r {
        log(LVC_LOG_WARN, format!("@{name}: {m}"));
    }
    r
}

/// The GeoJSON maps a spec (or an update) names by "source" that are not registered: read from `base_dir` (else
/// the process's current directory) and registered for the call only ([`unregister_maps`] after it), so a
/// registered resource always wins and a file read for one document is not seen by another.
pub fn disk_maps(e: &mut Edge, json: &str, base_dir: Option<&std::path::Path>) -> R<Vec<String>> {
    fn sources(j: &livecharts_core::json::Json, out: &mut Vec<String>) {
        use livecharts_core::json::Json;
        match j {
            Json::Obj(o) => {
                for (k, v) in o {
                    if k == "activeMap" {
                        if let Some(s) = v.get("source").and_then(|s| s.as_str()) {
                            out.push(s.to_string());
                        }
                    }
                    sources(v, out);
                }
            }
            Json::Arr(a) => a.iter().for_each(|v| sources(v, out)),
            _ => {}
        }
    }
    let Ok(root) = livecharts_core::json::parse(json) else { return Ok(Vec::new()) };
    let mut names = Vec::new();
    sources(&root, &mut names);
    let mut added = Vec::new();
    for name in names {
        if e.engine.map(&name).is_some() || added.contains(&name) {
            continue;
        }
        let path = match base_dir {
            Some(d) => d.join(&name),
            None => PathBuf::from(&name),
        };
        let text = std::fs::read_to_string(&path).map_err(|err| {
            Fail::new(
                LVC_ERR_SPEC,
                format!(
                    "the map '{name}' is not registered (lvc_register_resource) and {} cannot be read: {err}",
                    path.display()
                ),
            )
        })?;
        e.engine
            .register_map(&name, &text)
            .map_err(|err| Fail::new(LVC_ERR_SPEC, format!("{}: {}", path.display(), err.message)))?;
        added.push(name);
    }
    Ok(added)
}

pub fn unregister_maps(e: &mut Edge, names: &[String]) {
    e.engine.maps.retain(|(n, _)| !names.contains(n));
}

pub fn is_initialized() -> bool {
    INITIALIZED.load(Ordering::Acquire)
}
