//! The livecharts-core engine as a wasm module (wasm32-unknown-unknown). The exports are the spike's browser
//! engine ABI (`lvc_*`, strings as UTF-16 pointer + length), so the same page script, text functions (`lvc_js_*`)
//! and painter drive it; web/lvc-rust-glue.js stands in for the Emscripten glue and runs the 50 ms update throttle.
//! The wasm package (packages/livecharts-web, PLAN.md step 13) is the JS API over these exports: its runtime calls
//! them through the same panic guard, and its conformance test runs the corpus through them.

use livecharts_core::{api, with, Error};
use std::cell::RefCell;

/// The exports' out-buffers: what the last call returned, for the page to read by pointer. FFI-edge state, next to
/// the edge's engine ([`livecharts_core::with`]); the engine itself holds none of it.
#[derive(Default)]
struct Exports {
    text: Vec<u16>,
    pending: Vec<i32>,
    frame: Vec<f32>,
    /// Whether the page's host is installed in the edge's engine.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    host: bool,
}

thread_local! {
    static EXPORTS: RefCell<Exports> = RefCell::new(Exports::default());
}

fn set_text(s: &str) -> i32 {
    EXPORTS.with(|x| {
        let mut x = x.borrow_mut();
        x.text.clear();
        x.text.extend(s.encode_utf16());
        x.text.len() as i32
    })
}

fn fail(e: Error) -> i32 {
    set_text(&e.to_string());
    -1
}

// ------------------------------------------------------------------------------------------------ panics

/// Runs an export's body, so that no panic crosses the exports (spec/CAPI.md). The engine's own panics are caught
/// inside [`livecharts_core::with`], which turns them into errors and drops the documents; this catches what is
/// left, the exports' own code.
///
/// Native builds unwind (the tests, and the `native` profile of a cdylib for a C host): a panic is caught and the
/// export returns `on_panic` with the message, its usual error status. wasm32-unknown-unknown cannot unwind on
/// stable Rust (the release profile aborts): there the body runs as it is, and a panic runs the hook
/// ([`trap::install`]), which records the message where the page can read it without calling into the engine
/// again (`lvc_panic_text`, `lvc_panic_length`), then traps. The glue (web/lvc-rust-glue.js) catches the trap
/// around every export, returns the export's error status with that message, and every later call fails the same
/// way: a wasm instance that trapped mid-call is not used again.
fn guard<R>(on_panic: impl FnOnce(String) -> R, body: impl FnOnce() -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
            Ok(r) => r,
            Err(payload) => on_panic(livecharts_core::panic_message(payload.as_ref())),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        trap::install();
        let _ = on_panic;
        body()
    }
}

/// An export's error status after a panic: -1, and the message as the text.
fn panicked(message: String) -> i32 {
    fail(Error::other(format!("the engine panicked: {message}")))
}

/// What a wasm panic leaves for the page before the trap: its message (UTF-16, truncated to [`trap::CAPACITY`]) in
/// static memory, which `lvc_panic_text` and `lvc_panic_length` read without allocating or borrowing anything (the
/// engine's state is not trusted after a trap). Native builds unwind instead, and leave it empty.
mod trap {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU16, Ordering::Relaxed};

    pub const CAPACITY: usize = 1024;
    pub static TEXT: [AtomicU16; CAPACITY] = [const { AtomicU16::new(0) }; CAPACITY];
    /// The message's length; -1 while no panic happened.
    pub static LENGTH: AtomicI32 = AtomicI32::new(-1);

    /// Installs the panic hook that records the message (once; wasm only, a native host keeps its own hook).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn install() {
        static INSTALLED: AtomicBool = AtomicBool::new(false);
        if !INSTALLED.swap(true, Relaxed) {
            std::panic::set_hook(Box::new(|info| {
                // written in place, without allocating: the panic may have come from the allocator
                use std::fmt::Write;
                let message = info.payload_as_str().unwrap_or("a panic without a message");
                let mut w = Writer(0);
                let _ = match info.location() {
                    Some(at) => write!(w, "the engine panicked: {message} (at {at})"),
                    None => write!(w, "the engine panicked: {message}"),
                };
                LENGTH.store(w.0 as i32, Relaxed);
            }));
        }
    }

    /// Records a message (truncated to [`CAPACITY`] UTF-16 units).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn record(message: &str) {
        let mut w = Writer(0);
        let _ = std::fmt::Write::write_str(&mut w, message);
        LENGTH.store(w.0 as i32, Relaxed);
    }

    /// Writes UTF-16 into [`TEXT`] from the start; drops what does not fit.
    struct Writer(usize);

    impl std::fmt::Write for Writer {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for unit in s.encode_utf16() {
                let Some(slot) = TEXT.get(self.0) else { break };
                slot.store(unit, Relaxed);
                self.0 += 1;
            }
            Ok(())
        }
    }
}

/// Test-only (feature `panic-test`): panics inside an engine call, to test what a panic does at the exports (in
/// wasm, the trap and the glue's handling of it).
#[cfg(feature = "panic-test")]
#[no_mangle]
pub extern "C" fn lvc_test_panic() -> i32 {
    guard(panicked, || match with(|_| -> i32 { panic!("a test panic") }) {
        Ok(r) => r,
        Err(e) => fail(e),
    })
}

/// The message of the panic that trapped the instance (UTF-16, [`lvc_panic_length`] units); for the glue, after a
/// trap. Reads static memory only.
#[no_mangle]
pub extern "C" fn lvc_panic_text() -> *const u16 {
    trap::TEXT.as_ptr() as *const u16
}

/// The length of [`lvc_panic_text`]'s message, -1 when no panic was recorded (always in native builds, which
/// unwind and report a panic as the export's error instead).
#[no_mangle]
pub extern "C" fn lvc_panic_length() -> i32 {
    trap::LENGTH.load(std::sync::atomic::Ordering::Relaxed)
}

/// The capacity of [`lvc_panic_text`] in UTF-16 units (the glue writes its own error texts there after a trap).
#[no_mangle]
pub extern "C" fn lvc_panic_capacity() -> i32 {
    trap::CAPACITY as i32
}

unsafe fn read_utf16(p: *const u16, n: i32) -> String {
    if n <= 0 || p.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize))
}

// ------------------------------------------------------------------------------------------------ host (the page)

#[cfg(target_arch = "wasm32")]
mod page {
    #[link(wasm_import_module = "lvcjs")]
    extern "C" {
        pub fn lvc_js_default_family(buffer: *mut u16, capacity: i32) -> i32;
        pub fn lvc_js_font_metrics(family: *const u16, length: i32, weight: i32, slant: i32, out: *mut f32);
        pub fn lvc_js_shape(
            family: *const u16,
            length: i32,
            weight: i32,
            slant: i32,
            text: *const u16,
            text_length: i32,
            advances: *mut i32,
            capacity: i32,
        ) -> i32;
        pub fn lvc_js_now() -> f64;
        pub fn lvc_js_has_family(family: *const u16, length: i32) -> i32;
        pub fn lvc_js_local_now() -> f64;
    }

    /// The page's text functions (the glue implements them with Module.lvcText: canvas measureText).
    pub struct PageHost;

    impl livecharts_core::host::Host for PageHost {
        fn default_family(&self) -> String {
            let mut buf = [0u16; 256];
            let n = unsafe { lvc_js_default_family(buf.as_mut_ptr(), 256) };
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
        fn font_metrics(&self, family: &[u16], weight: i32, slant: i32) -> [f32; 5] {
            let mut m = [0f32; 5];
            unsafe { lvc_js_font_metrics(family.as_ptr(), family.len() as i32, weight, slant, m.as_mut_ptr()) };
            m
        }
        fn shape(&self, family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32> {
            let mut adv = vec![0i32; text.len()];
            let n = unsafe {
                lvc_js_shape(
                    family.as_ptr(),
                    family.len() as i32,
                    weight,
                    slant,
                    text.as_ptr(),
                    text.len() as i32,
                    adv.as_mut_ptr(),
                    adv.len() as i32,
                )
            };
            adv.truncate(n.max(0) as usize);
            adv
        }
        fn now_ms(&self) -> f64 {
            unsafe { lvc_js_now() }
        }
        fn has_family(&self, family: &[u16]) -> bool {
            unsafe { lvc_js_has_family(family.as_ptr(), family.len() as i32) != 0 }
        }
        fn now_ticks(&self) -> i64 {
            // the page's local time in ms since 1970-01-01, as DateTime ticks (0001-01-01 is 62135596800000 ms before)
            let ms = unsafe { lvc_js_local_now() };
            (ms as i64 + 62_135_596_800_000) * 10_000
        }
    }
}

fn ensure_host() {
    #[cfg(target_arch = "wasm32")]
    {
        if !EXPORTS.with(|x| std::mem::replace(&mut x.borrow_mut().host, true)) {
            let _ = api::set_host(Box::new(page::PageHost));
        }
    }
    // native builds (tests) keep the core's fake host
}

/// The page's real time in ms (performance.now), for the update throttler's statistics; 0 in native builds.
fn now_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { page::lvc_js_now() }
    }
    #[cfg(not(target_arch = "wasm32"))]
    0.0
}

// ------------------------------------------------------------------------------------------------ memory

#[no_mangle]
pub extern "C" fn lvc_alloc(bytes: i32) -> *mut u8 {
    guard(
        |_| std::ptr::null_mut(),
        || {
            let size = bytes.max(1) as usize + 8;
            unsafe {
                let p = std::alloc::alloc(std::alloc::Layout::from_size_align_unchecked(size, 8));
                if p.is_null() {
                    return p;
                }
                *(p as *mut usize) = size;
                p.add(8)
            }
        },
    )
}

/// # Safety
/// `p` comes from lvc_alloc.
#[no_mangle]
pub unsafe extern "C" fn lvc_free(p: *mut u8) {
    guard(
        |_| (),
        || {
            if p.is_null() {
                return;
            }
            let base = p.sub(8);
            let size = *(base as *const usize);
            std::alloc::dealloc(base, std::alloc::Layout::from_size_align_unchecked(size, 8));
        },
    )
}

#[no_mangle]
pub extern "C" fn lvc_text() -> *const u16 {
    guard(|_| std::ptr::null(), || EXPORTS.with(|x| x.borrow().text.as_ptr()))
}

#[no_mangle]
pub extern "C" fn lvc_text_length() -> i32 {
    guard(|_| -1, || EXPORTS.with(|x| x.borrow().text.len() as i32))
}

// ------------------------------------------------------------------------------------------------ documents

/// Makes a GeoJSON map available to the specs loaded from now on, under the path a spec's activeMap "source" names
/// it by; "world" is the map a map chart shows when it names none (the glue fetches it, web/lvc-rust-glue.js).
/// Registering a path again replaces the map (charts already loaded keep theirs). 0, or -1 when the file is not a
/// GeoJSON feature collection (lvc_text has the error).
///
/// # Safety
/// The strings are lvc_alloc'ed UTF-16.
#[no_mangle]
pub unsafe extern "C" fn lvc_file(p: *const u16, pn: i32, c: *const u16, cn: i32) -> i32 {
    guard(panicked, || {
        let (path, content) = (read_utf16(p, pn), read_utf16(c, cn));
        match api::register_map(&path, &content) {
            Ok(()) => 0,
            Err(e) => fail(e),
        }
    })
}

/// A forced update (Update with Throttling = false: a globe's rotateTo, then every frame that leaves the canvas
/// valid while the globe still rotates) measures at once instead of after the throttle.
fn run_forced(h: usize) {
    if api::forced(h).unwrap_or(false) {
        let _ = api::measure(h);
    }
}

/// # Safety
/// `p` points to `n` UTF-16 code units.
#[no_mangle]
pub unsafe extern "C" fn lvc_load(p: *const u16, n: i32, flags: i32) -> i32 {
    guard(panicked, || {
        ensure_host();
        let json = read_utf16(p, n);
        match api::load(&json, flags & 1 == 0) {
            Ok(id) => id as i32,
            Err(e) => fail(e),
        }
    })
}

#[no_mangle]
pub extern "C" fn lvc_chart_count(d: i32) -> i32 {
    guard(panicked, || match api::charts(d as usize) {
        Ok(c) => c.len() as i32,
        Err(e) => fail(e),
    })
}

#[no_mangle]
pub extern "C" fn lvc_chart(d: i32, index: i32) -> i32 {
    guard(panicked, || match api::charts(d as usize) {
        Ok(c) => match c.get(index as usize) {
            Some(h) => *h as i32,
            None => fail(Error::other(format!("no chart {index}"))),
        },
        Err(e) => fail(e),
    })
}

#[no_mangle]
pub extern "C" fn lvc_chart_id(h: i32) -> i32 {
    guard(panicked, || match api::chart_id(h as usize) {
        Ok(id) => set_text(&id),
        Err(e) => fail(e),
    })
}

#[no_mangle]
pub extern "C" fn lvc_resize(h: i32, w: f32, hh: f32) -> i32 {
    guard(panicked, || match api::resize(h as usize, w, hh) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

#[no_mangle]
pub extern "C" fn lvc_frame(h: i32) -> i32 {
    guard(panicked, || {
        match api::frame(h as usize, |f| {
            EXPORTS.with(|x| {
                let mut x = x.borrow_mut();
                x.frame.clear();
                x.frame.extend_from_slice(f);
                f.len() as i32
            })
        }) {
            Ok(Some(n)) => {
                run_forced(h as usize);
                n
            }
            Ok(None) => 0,
            Err(e) => fail(e),
        }
    })
}

#[no_mangle]
pub extern "C" fn lvc_buffer() -> *const f32 {
    guard(|_| std::ptr::null(), || EXPORTS.with(|x| x.borrow().frame.as_ptr()))
}

/// Pointer input ([`api::pointer`]): `kind` 0 move, 1 down, 2 up, 3 leave, 4 wheel, 5 pinch; `v` the button of a
/// down or an up (2 = secondary), a wheel's deltaY, a pinch's scale.
#[no_mangle]
pub extern "C" fn lvc_pointer(h: i32, kind: i32, x: f32, y: f32, v: f32) -> i32 {
    guard(panicked, || {
        match api::pointer(h as usize, kind, x, y, v) {
            Ok(()) => 0,
            Err(e) if e.not_ported => 0, // not ported yet: ignored, as the spike's slice did
            Err(e) => fail(e),           // no such chart, the engine is busy or panicked
        }
    })
}

/// lvc_apply's result for a failed update: `{"ok": false, "error": message}`.
fn apply_error(message: &str) -> String {
    let mut s = String::from("{\"ok\":false,\"error\":");
    livecharts_core::json::Json::Str(message.to_string()).write(&mut s);
    s.push('}');
    s
}

/// # Safety
/// `p` points to `n` UTF-16 code units.
#[no_mangle]
pub unsafe extern "C" fn lvc_apply(d: i32, p: *const u16, n: i32) -> i32 {
    guard(
        |m| set_text(&apply_error(&format!("the engine panicked: {m}"))),
        || {
            let json = read_utf16(p, n);
            let result = api::apply_result(d as usize, &json);
            for h in api::charts(d as usize).unwrap_or_default() {
                run_forced(h);
            }
            let out = match result {
                Ok(r) => {
                    let mut s = String::from("{\"ok\":true,\"result\":");
                    r.write(&mut s);
                    s.push('}');
                    s
                }
                Err(e) => apply_error(&e.to_string()),
            };
            set_text(&out)
        },
    )
}

/// The document's events since the last call, oldest first, as a JSON array in the text buffer (lvc_text,
/// lvc_text_length): [{"event": "dataPointerDown", "chart": "chart0", ...}, ...]. The behaviors ("on") already ran;
/// a host reads them after the call that raised them returns. Returns the array's length in UTF-16 code units, or
/// -1 (no such document: lvc_text has the error).
#[no_mangle]
pub extern "C" fn lvc_events(d: i32) -> i32 {
    guard(panicked, || match api::events(d as usize) {
        Ok(events) => {
            let mut s = String::from("[");
            for (i, e) in events.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(e);
            }
            s.push(']');
            set_text(&s)
        }
        Err(e) => fail(e),
    })
}

#[no_mangle]
pub extern "C" fn lvc_remove(d: i32) -> i32 {
    guard(panicked, || match api::remove(d as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

#[no_mangle]
pub extern "C" fn lvc_clock(ms: f64) -> i32 {
    guard(panicked, || match api::set_clock(ms) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

/// MeasureNow.
#[no_mangle]
pub extern "C" fn lvc_measure(h: i32) -> i32 {
    guard(panicked, || match api::measure(h as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

/// The zoom's debounced fit (the glue calls it 300 ms after the last wheel or pinch on the chart): the zoomed
/// axes go back into the data; the charts it changed have an update pending (the glue schedules them).
#[no_mangle]
pub extern "C" fn lvc_zoom_fit(h: i32) -> i32 {
    guard(panicked, || match api::zoom_fit(h as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

/// Whether the chart's zoom left its debounced fit waiting (a wheel or a pinch zoomed it): 1 or 0, or -1 (no such
/// chart: lvc_text has the error). A host starts or restarts the chart's 300 ms timer only then, and calls
/// lvc_zoom_fit when it fires.
#[no_mangle]
pub extern "C" fn lvc_zoom_fit_pending(h: i32) -> i32 {
    guard(panicked, || match api::zoom_fit_pending(h as usize) {
        Ok(p) => p as i32,
        Err(e) => fail(e),
    })
}

/// The chart's view left the page (Chart.Unload: a canvas removed from the document): the canvas forgets what it
/// drew, the hovered points, the zooming section and the zoom's fit are dropped, and nothing is measured until
/// lvc_attach. 0, or -1 (lvc_text has the error).
#[no_mangle]
pub extern "C" fn lvc_detach(h: i32) -> i32 {
    guard(panicked, || match api::detach(h as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

/// The chart's view is in the page again (Chart.Load): an update is requested. 0, or -1 (lvc_text has the error).
#[no_mangle]
pub extern "C" fn lvc_attach(h: i32) -> i32 {
    guard(panicked, || match api::attach(h as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    })
}

/// The update throttler's action (the glue calls it 50 ms after the first update request): measures when an
/// update is pending, counted as a UI-thread call.
#[no_mangle]
pub extern "C" fn lvc_run_update(h: i32) -> i32 {
    guard(panicked, || {
        let start = now_ms();
        if api::pending(h as usize).unwrap_or(false) {
            let _ = api::measure(h as usize);
        }
        let spent = now_ms() - start;
        let _ = with(|e| {
            if let Some(c) = e.charts.get_mut(h as usize) {
                c.measure_ms += spent;
                c.measure_count += 1;
            }
        });
        0
    })
}

/// Charts with an update pending, for the glue's throttle timers: their handles at lvc_pending_list() (i32: handles
/// are never reused, so they outgrow 16 bits in a long-lived page); returns the count.
#[no_mangle]
pub extern "C" fn lvc_pending() -> i32 {
    guard(panicked, || {
        let list: Vec<i32> = with(|e| e.pending_charts().into_iter().map(|h| h as i32).collect()).unwrap_or_default();
        EXPORTS.with(|x| {
            let mut x = x.borrow_mut();
            x.pending = list;
            x.pending.len() as i32
        })
    })
}

#[no_mangle]
pub extern "C" fn lvc_pending_list() -> *const i32 {
    guard(|_| std::ptr::null(), || EXPORTS.with(|x| x.borrow().pending.as_ptr()))
}

#[no_mangle]
pub extern "C" fn lvc_measure_ms(h: i32) -> f64 {
    guard(|_| -1.0, || api::measure_stats(h as usize).map(|s| s.0).unwrap_or(-1.0))
}

#[no_mangle]
pub extern "C" fn lvc_measure_count(h: i32) -> i32 {
    guard(|_| -1, || api::measure_stats(h as usize).map(|s| s.1).unwrap_or(-1))
}

#[no_mangle]
pub extern "C" fn lvc_measures(h: i32) -> i32 {
    guard(|_| -1, || api::measure_stats(h as usize).map(|s| s.2).unwrap_or(-1))
}

// ------------------------------------------------------------------------------------------------ conformance

/// Test-only exports (feature `conformance`): what the conformance driver calls besides the host's exports, so that
/// the corpus runs through the wasm build and the JS package (packages/livecharts-web/test/conformance.mjs) as the
/// native runner runs it (crates/conformance/src/drive.rs). Not in the shipped build.
#[cfg(feature = "conformance")]
mod conformance {
    use super::*;

    /// Drops every document and chart, keeps the host and the registered maps (the runner's `api::reset`, between
    /// suites); the clock goes back to real time.
    #[no_mangle]
    pub extern "C" fn lvc_test_reset() -> i32 {
        guard(panicked, || match api::reset() {
            Ok(()) => 0,
            Err(e) => fail(e),
        })
    }

    /// How many updates were requested for the chart so far, modulo 2^31 (the driver compares two counts): the
    /// updates a zoom's fit requested, told from an update already pending, as the oracle counts them.
    #[no_mangle]
    pub extern "C" fn lvc_test_update_requests(h: i32) -> i32 {
        guard(panicked, || match api::update_requests(h as usize) {
            Ok(n) => (n & 0x7fff_ffff) as i32,
            Err(e) => fail(e),
        })
    }

    /// The hover pipeline at a position without the chart's pointer handler (the oracle's Internals.MovePointer).
    #[no_mangle]
    pub extern "C" fn lvc_test_hover(h: i32, x: f32, y: f32) -> i32 {
        guard(panicked, || match api::hover(h as usize, x, y) {
            Ok(()) => 0,
            Err(e) => fail(e),
        })
    }

    /// The spec's pointer event alone (the oracle's Runtime.Pointer): `kind` 0 move, 1 down, 2 up.
    #[no_mangle]
    pub extern "C" fn lvc_test_pointer_event(h: i32, kind: i32, x: f32, y: f32, pressed: i32) -> i32 {
        guard(panicked, || {
            let name = match kind {
                0 => "move",
                1 => "down",
                _ => "up",
            };
            match api::pointer_event(h as usize, name, x, y, pressed != 0) {
                Ok(()) => 0,
                Err(e) => fail(e),
            }
        })
    }

    /// One row of the tight-bounds table (conformance/tightbounds.tsv): parses the SVG path data and measures it.
    /// Returns -2 when the path is invalid, else whether GetTightBounds succeeded (1 or 0), with the four bounds at
    /// lvc_buffer.
    ///
    /// # Safety
    /// `p` points to `n` UTF-16 code units.
    #[no_mangle]
    pub unsafe extern "C" fn lvc_test_tight_bounds(p: *const u16, n: i32) -> i32 {
        guard(panicked, || {
            let svg = read_utf16(p, n);
            match livecharts_core::path::parse_svg(&svg) {
                None => -2,
                Some(g) => {
                    let (b, ok) = livecharts_core::pathops::tight_bounds(&g);
                    EXPORTS.with(|x| {
                        let mut x = x.borrow_mut();
                        x.frame.clear();
                        x.frame.extend_from_slice(&b);
                    });
                    ok as i32
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> String {
        EXPORTS.with(|x| String::from_utf16_lossy(&x.borrow().text))
    }

    fn load(json: &str) -> i32 {
        let units: Vec<u16> = json.encode_utf16().collect();
        unsafe { lvc_load(units.as_ptr(), units.len() as i32, 1) }
    }

    /// A panic inside an engine call (a host function's, while the chart measures) is the export's error status
    /// with the message, not a crash; the engine dropped its documents, and later calls work.
    #[test]
    fn an_engine_panic_is_the_exports_error() {
        api::reset().unwrap();
        api::register_function("exportBoom", |_| panic!("a host function failed")).unwrap();
        let doc = load(r#"{"series": [{"type": "line", "values": [1, 2, 3]}], "yAxes": [{"labeler": "@exportBoom"}]}"#);
        assert!(doc >= 0, "{}", text());
        let h = lvc_chart(doc, 0);
        assert_eq!(lvc_resize(h, 600.0, 400.0), 0);
        assert_eq!(lvc_measure(h), -1);
        assert!(text().starts_with("the engine panicked: a host function failed"), "{}", text());
        // the document is gone: its calls fail as for any unknown handle, and pointer reports it too
        assert_eq!(lvc_chart_count(doc), -1);
        assert_eq!(lvc_pointer(h, 0, 10.0, 10.0, 0.0), -1);
        let units: Vec<u16> = r#"{"op": "clear", "target": "x"}"#.encode_utf16().collect();
        assert!(unsafe { lvc_apply(doc, units.as_ptr(), units.len() as i32) } > 0);
        assert!(text().starts_with("{\"ok\":false,"), "{}", text());
        // and the engine loads and draws again
        let again = load(r#"{"series": [{"type": "line", "values": [1, 2, 3]}]}"#);
        assert!(again > doc);
        let h2 = lvc_chart(again, 0);
        assert_eq!(lvc_resize(h2, 600.0, 400.0), 0);
        assert_eq!(lvc_measure(h2), 0);
        assert!(lvc_frame(h2) > 0);
        assert!(api::unregister_function("exportBoom").unwrap());
        api::reset().unwrap();
    }

    /// The exports' own code is guarded too (here a body that panics, standing in for a bug in an export): the
    /// export returns its error status, -1 with the message, or for lvc_apply its `{"ok": false}` text.
    #[test]
    fn a_panic_in_an_export_is_its_error_status() {
        assert_eq!(guard(panicked, || -> i32 { panic!("an export failed") }), -1);
        assert_eq!(text(), "the engine panicked: an export failed");
        let n = guard(
            |m| set_text(&apply_error(&format!("the engine panicked: {m}"))),
            || -> i32 { panic!("{} failed", "apply") },
        );
        assert_eq!(n as usize, text().encode_utf16().count());
        assert_eq!(text(), r#"{"ok":false,"error":"the engine panicked: apply failed"}"#);
        assert!(guard(|_| std::ptr::null::<u16>(), || panic!()).is_null());
    }

    /// What the wasm panic hook leaves for the page: the message, truncated to the static buffer.
    #[test]
    fn the_trap_record_is_bounded() {
        let long = "x".repeat(trap::CAPACITY + 10);
        trap::record(&long);
        assert_eq!(lvc_panic_length(), trap::CAPACITY as i32);
        trap::record("short");
        assert_eq!(lvc_panic_length(), 5);
        let text = unsafe { std::slice::from_raw_parts(lvc_panic_text(), 5) };
        assert_eq!(String::from_utf16_lossy(text), "short");
        trap::LENGTH.store(-1, std::sync::atomic::Ordering::Relaxed);
    }
}
