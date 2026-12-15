//! The livecharts-core engine as a wasm module (wasm32-unknown-unknown). The exports are the spike's browser
//! engine ABI (`lvc_*`, strings as UTF-16 pointer + length), so the same page script, text functions (`lvc_js_*`)
//! and painter drive it; web/lvc-rust-glue.js stands in for the Emscripten glue and runs the 50 ms update throttle.
//! PLAN.md step 13 turns this into the wasm package with its JS API.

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
    let size = bytes.max(1) as usize + 8;
    unsafe {
        let p = std::alloc::alloc(std::alloc::Layout::from_size_align_unchecked(size, 8));
        *(p as *mut usize) = size;
        p.add(8)
    }
}

/// # Safety
/// `p` comes from lvc_alloc.
#[no_mangle]
pub unsafe extern "C" fn lvc_free(p: *mut u8) {
    if p.is_null() {
        return;
    }
    let base = p.sub(8);
    let size = *(base as *const usize);
    std::alloc::dealloc(base, std::alloc::Layout::from_size_align_unchecked(size, 8));
}

#[no_mangle]
pub extern "C" fn lvc_text() -> *const u16 {
    EXPORTS.with(|x| x.borrow().text.as_ptr())
}

#[no_mangle]
pub extern "C" fn lvc_text_length() -> i32 {
    EXPORTS.with(|x| x.borrow().text.len() as i32)
}

// ------------------------------------------------------------------------------------------------ documents

/// # Safety
/// The strings are lvc_alloc'ed UTF-16.
#[no_mangle]
pub unsafe extern "C" fn lvc_file(_p: *const u16, _pn: i32, _c: *const u16, _cn: i32) -> i32 {
    0 // GeoJSON files: maps are PLAN.md step 10
}

/// # Safety
/// `p` points to `n` UTF-16 code units.
#[no_mangle]
pub unsafe extern "C" fn lvc_load(p: *const u16, n: i32, flags: i32) -> i32 {
    ensure_host();
    let json = read_utf16(p, n);
    match api::load(&json, flags & 1 == 0) {
        Ok(id) => id as i32,
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_chart_count(d: i32) -> i32 {
    match api::charts(d as usize) {
        Ok(c) => c.len() as i32,
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_chart(d: i32, index: i32) -> i32 {
    match api::charts(d as usize) {
        Ok(c) => match c.get(index as usize) {
            Some(h) => *h as i32,
            None => fail(Error::other(format!("no chart {index}"))),
        },
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_chart_id(h: i32) -> i32 {
    match api::chart_id(h as usize) {
        Ok(id) => set_text(&id),
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_resize(h: i32, w: f32, hh: f32) -> i32 {
    match api::resize(h as usize, w, hh) {
        Ok(()) => 0,
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_frame(h: i32) -> i32 {
    match api::frame(h as usize, |f| {
        EXPORTS.with(|x| {
            let mut x = x.borrow_mut();
            x.frame.clear();
            x.frame.extend_from_slice(f);
            f.len() as i32
        })
    }) {
        Ok(Some(n)) => n,
        Ok(None) => 0,
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_buffer() -> *const f32 {
    EXPORTS.with(|x| x.borrow().frame.as_ptr())
}

#[no_mangle]
pub extern "C" fn lvc_pointer(h: i32, kind: i32, x: f32, y: f32, v: f32) -> i32 {
    match api::pointer(h as usize, kind, x, y, v) {
        Ok(()) => 0,
        Err(_) => 0, // not ported yet: ignored, as the spike's slice did
    }
}

/// # Safety
/// `p` points to `n` UTF-16 code units.
#[no_mangle]
pub unsafe extern "C" fn lvc_apply(d: i32, p: *const u16, n: i32) -> i32 {
    let json = read_utf16(p, n);
    let out = match api::apply(d as usize, &json) {
        Ok(()) => "{\"ok\":true,\"result\":null}".to_string(),
        Err(e) => {
            let mut s = String::from("{\"ok\":false,\"error\":");
            livecharts_core::json::Json::Str(e.to_string()).write(&mut s);
            s.push('}');
            s
        }
    };
    set_text(&out)
}

#[no_mangle]
pub extern "C" fn lvc_remove(d: i32) -> i32 {
    match api::remove(d as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    }
}

#[no_mangle]
pub extern "C" fn lvc_clock(ms: f64) -> i32 {
    match api::set_clock(ms) {
        Ok(()) => 0,
        Err(e) => fail(e),
    }
}

/// MeasureNow.
#[no_mangle]
pub extern "C" fn lvc_measure(h: i32) -> i32 {
    match api::measure(h as usize) {
        Ok(()) => 0,
        Err(e) => fail(e),
    }
}

/// The update throttler's action (the glue calls it 50 ms after the first update request): measures when an
/// update is pending, counted as a UI-thread call.
#[no_mangle]
pub extern "C" fn lvc_run_update(h: i32) -> i32 {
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
}

/// Charts with an update pending, for the glue's throttle timers: their handles at lvc_pending_list() (i32: handles
/// are never reused, so they outgrow 16 bits in a long-lived page); returns the count.
#[no_mangle]
pub extern "C" fn lvc_pending() -> i32 {
    let list: Vec<i32> = with(|e| e.pending_charts().into_iter().map(|h| h as i32).collect()).unwrap_or_default();
    EXPORTS.with(|x| {
        let mut x = x.borrow_mut();
        x.pending = list;
        x.pending.len() as i32
    })
}

#[no_mangle]
pub extern "C" fn lvc_pending_list() -> *const i32 {
    EXPORTS.with(|x| x.borrow().pending.as_ptr())
}

#[no_mangle]
pub extern "C" fn lvc_measure_ms(h: i32) -> f64 {
    api::measure_stats(h as usize).map(|s| s.0).unwrap_or(-1.0)
}

#[no_mangle]
pub extern "C" fn lvc_measure_count(h: i32) -> i32 {
    api::measure_stats(h as usize).map(|s| s.1).unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn lvc_measures(h: i32) -> i32 {
    api::measure_stats(h as usize).map(|s| s.2).unwrap_or(-1)
}
