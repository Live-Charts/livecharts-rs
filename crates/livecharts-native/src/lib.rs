//! liblvc: the livecharts-core engine as a native library implementing the C API, spec/include/lvc.h (PLAN.md
//! step 13). Every `lvc_*` function of the header is exported here with the header's semantics; spec/CAPI.md
//! describes the design. Built as a C library with the `native` profile (opt-level 3, `panic = "unwind"`, so that a
//! panic becomes LVC_ERR_INTERNAL instead of aborting the host): `cargo build --profile native -p livecharts-native
//! [--features skia]` -> liblvc.so / liblvc.dylib / lvc.dll and liblvc.a / lvc.lib.
//!
//! - [`ffi`]: the header's types and constants.
//! - [`edge`]: the process-wide engine behind its lock, the last error, the event and log queues.
//! - [`text`]: the text backends (the host's callbacks, the bundled Open Sans).
//! - `paint` (feature "skia"): the pixels, painted by crates/livecharts-skia.

// every export takes raw pointers from C and checks them; the header documents each one
#![allow(clippy::missing_safety_doc, clippy::not_unsafe_ptr_arg_deref)]

pub mod edge;
pub mod ffi;
pub mod fonts;
#[cfg(feature = "skia")]
mod paint;
pub mod text;

use edge::*;
use ffi::*;
use std::os::raw::{c_char, c_void};

// ------------------------------------------------------------------------------------------------ versions, errors

#[no_mangle]
pub extern "C" fn lvc_api_version() -> u32 {
    (LVC_API_VERSION_MAJOR << 16) | LVC_API_VERSION_MINOR
}

#[no_mangle]
pub extern "C" fn lvc_engine_version() -> *const c_char {
    static VERSION: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            let painter = if cfg!(feature = "skia") { "painter skia-safe 0.159.0" } else { "no painter" };
            std::ffi::CString::new(format!(
                "liblvc {} (api {LVC_API_VERSION_MAJOR}.{LVC_API_VERSION_MINOR}; livecharts-rs; {painter}; {}-{})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
            .unwrap()
        })
        .as_ptr()
}

#[no_mangle]
pub extern "C" fn lvc_status_name(status: lvc_status) -> *const c_char {
    status_cstr(status).as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn lvc_last_error(out_length: *mut usize) -> *const c_char {
    let (p, n) = last_error();
    if !out_length.is_null() {
        *out_length = n;
    }
    p as *const c_char
}

// ------------------------------------------------------------------------------------------------ init

#[no_mangle]
pub unsafe extern "C" fn lvc_init_options_default(options: *mut InitOptions) {
    if !options.is_null() {
        *options = InitOptions::default();
    }
}

#[no_mangle]
pub unsafe extern "C" fn lvc_load_options_default(options: *mut LoadOptions) {
    if !options.is_null() {
        *options = LoadOptions::default();
    }
}

#[no_mangle]
pub unsafe extern "C" fn lvc_init(options: *const InitOptions) -> lvc_status {
    set_last_error("");
    let r = std::panic::catch_unwind(|| init(options))
        .unwrap_or_else(|_| Err(Fail::new(LVC_ERR_INTERNAL, "the library panicked while initializing")));
    match r {
        Ok(summary) => {
            log(LVC_LOG_INFO, summary);
            deliver_queued(false);
            set_last_error("");
            LVC_OK
        }
        // errors in the options are returned, not logged: no callback is installed yet
        Err(f) => {
            set_last_error(&f.message);
            f.status
        }
    }
}

unsafe fn init(options: *const InitOptions) -> R<String> {
    let o = read_sized(options, "lvc_init_options").map_err(Fail::arg)?;
    let mut g = lock(&STATE);
    if g.0.is_some() {
        return Err(Fail::new(LVC_ERR_ALREADY_INITIALIZED, "lvc_init was already called"));
    }
    if !(LVC_PIXEL_NATIVE..=LVC_PIXEL_RGBA).contains(&o.pixel_format) {
        return Err(Fail::arg(format!("unknown pixel format {}", o.pixel_format)));
    }
    if !(LVC_LOG_DEBUG..=LVC_LOG_ERROR).contains(&o.log_level) {
        return Err(Fail::arg(format!("unknown log level {}", o.log_level)));
    }
    let resource_dir = utf8(o.resource_dir, o.resource_dir_length, "resource_dir")?;
    let mut engine = livecharts_core::Engine::new();
    let text = match o.text_backend {
        LVC_TEXT_BUILTIN => {
            engine.set_host(Box::new(text::Builtin::new().map_err(|e| Fail::new(LVC_ERR_INTERNAL, e))?));
            "built-in (Open Sans)"
        }
        LVC_TEXT_HOST => {
            if o.text_host.is_null() {
                return Err(Fail::arg("text_backend is LVC_TEXT_HOST and text_host is NULL"));
            }
            let t = read_sized(o.text_host, "lvc_text_host").map_err(Fail::arg)?;
            if t.default_family.is_none() || t.has_family.is_none() || t.font_metrics.is_none() || t.shape.is_none() {
                return Err(Fail::arg("every callback of lvc_text_host is required"));
            }
            engine.set_host(Box::new(text::HostText::new(t)));
            "the host's (lvc_text_host)"
        }
        other => return Err(Fail::new(LVC_ERR_UNSUPPORTED, format!("unknown text backend {other}"))),
    };
    #[cfg(feature = "skia")]
    let fonts = Some(
        livecharts_skia::Fonts::from_data(fonts::FILES)
            .map_err(|e| Fail::new(LVC_ERR_INTERNAL, format!("the bundled fonts: {e}")))?,
    );
    g.0 = Some(Edge {
        engine,
        docs: Default::default(),
        charts: Default::default(),
        frozen: false,
        resource_dir: (!resource_dir.is_empty()).then(|| resource_dir.into()),
        pixel_format: o.pixel_format,
        #[cfg(feature = "skia")]
        fonts,
    });
    *lock(&CALLBACKS) = Callbacks {
        on_event: o.on_event,
        event_user_data: o.event_user_data as usize,
        on_log: o.on_log,
        log_user_data: o.log_user_data as usize,
        log_level: o.log_level,
    };
    INITIALIZED.store(true, std::sync::atomic::Ordering::Release);
    Ok(format!(
        "{} initialized: text {text}, events by {}",
        std::ffi::CStr::from_ptr(lvc_engine_version()).to_string_lossy(),
        if o.on_event.is_some() { "callback" } else { "polling" }
    ))
}

#[no_mangle]
pub unsafe extern "C" fn lvc_register_resource(
    path: *const c_char,
    path_length: usize,
    content: *const c_char,
    content_length: usize,
) -> lvc_status {
    export(
        false,
        || {
            let path = utf8(path, path_length, "path")?;
            let content = utf8(content, content_length, "content")?;
            with_edge(|e| {
                e.engine
                    .register_map(path, content)
                    .map_err(|err| Fail::arg(format!("'{path}' is not a GeoJSON map: {}", err.message)))
            })
        },
        |_| {},
    )
}

// ------------------------------------------------------------------------------------------------ documents

#[no_mangle]
pub unsafe extern "C" fn lvc_document_load(
    json: *const c_char,
    length: usize,
    options: *const LoadOptions,
    out_document: *mut *mut lvc_document,
) -> lvc_status {
    export(
        true,
        || {
            out(out_document, "out_document")?;
            let json = utf8(json, length, "json")?;
            let o = read_sized(options, "lvc_load_options").map_err(Fail::arg)?;
            let base_dir = utf8(o.base_dir, o.base_dir_length, "base_dir")?;
            check_size(o.width, o.height, o.scale)?;
            let animations = o.flags & LVC_LOAD_NO_ANIMATIONS == 0;
            with_edge(|e| {
                let base = if base_dir.is_empty() { e.resource_dir.clone() } else { Some(base_dir.into()) };
                e.engine.functions = functions();
                let added = disk_maps(e, json, base.as_deref())?;
                let loaded = e.engine.load(json, animations);
                unregister_maps(e, &added);
                let doc = loaded.map_err(|err| Fail::new(LVC_ERR_SPEC, err.to_string()))?;
                let charts = e.engine.charts(doc).map_err(update)?;
                for &h in &charts {
                    e.engine.resize(h, o.width, o.height).map_err(update)?;
                    let id = e.engine.chart_id(h).map_err(update)?;
                    e.charts.insert(
                        h,
                        ChartEdge {
                            doc,
                            spec_id: std::ffi::CString::new(id.replace('\0', "")).unwrap(),
                            width: o.width,
                            height: o.height,
                            scale: o.scale,
                            measured: false,
                            frame: Vec::new(),
                            version: 0,
                            requested: None,
                            fit_due: None,
                            frames: 0,
                            paints: 0,
                            frame_ms: 0.0,
                            paint_ms: 0.0,
                            #[cfg(feature = "skia")]
                            pixels: Default::default(),
                        },
                    );
                }
                e.docs.insert(doc, DocEdge { charts, base_dir: base });
                e.note_pending();
                Ok(doc)
            })
        },
        |doc| *out_document = doc_ptr(doc),
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_document_destroy(document: *mut lvc_document) -> lvc_status {
    if document.is_null() {
        set_last_error("");
        return LVC_OK;
    }
    export(
        false,
        || {
            let d = doc_handle(document)?;
            with_edge(|e| {
                e.doc(d)?;
                e.engine.remove(d).map_err(|err| Fail::handle(err.message))?;
                let doc = e.docs.remove(&d).unwrap();
                for h in doc.charts {
                    e.charts.remove(&h);
                }
                lock(&QUEUE).retain(|(x, _)| *x != d);
                Ok(())
            })
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_document_chart_count(document: *mut lvc_document, out_count: *mut usize) -> lvc_status {
    export(
        false,
        || {
            out(out_count, "out_count")?;
            let d = doc_handle(document)?;
            with_edge(|e| Ok(e.doc(d)?.charts.len()))
        },
        |n| *out_count = n,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_document_chart(
    document: *mut lvc_document,
    index: usize,
    out_chart: *mut *mut lvc_chart,
) -> lvc_status {
    export(
        false,
        || {
            out(out_chart, "out_chart")?;
            let d = doc_handle(document)?;
            with_edge(|e| {
                let charts = &e.doc(d)?.charts;
                charts.get(index).copied().ok_or_else(|| {
                    Fail::arg(format!("chart index {index} is out of range (the document has {})", charts.len()))
                })
            })
        },
        |h| *out_chart = chart_ptr(h),
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_document_find_chart(
    document: *mut lvc_document,
    id: *const c_char,
    id_length: usize,
    out_chart: *mut *mut lvc_chart,
) -> lvc_status {
    export(
        false,
        || {
            out(out_chart, "out_chart")?;
            let d = doc_handle(document)?;
            let id = utf8(id, id_length, "id")?;
            with_edge(|e| {
                let charts = e.doc(d)?.charts.clone();
                charts
                    .into_iter()
                    .find(|h| e.charts.get(h).is_some_and(|c| c.spec_id.as_bytes() == id.as_bytes()))
                    .ok_or_else(|| Fail::new(LVC_ERR_NOT_FOUND, format!("the document has no chart '{id}'")))
            })
        },
        |h| *out_chart = chart_ptr(h),
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_spec_id(
    chart: *mut lvc_chart,
    out_id: *mut *const c_char,
    out_length: *mut usize,
) -> lvc_status {
    export(
        false,
        || {
            out(out_id, "out_id")?;
            let h = chart_handle(chart)?;
            with_edge(|e| {
                let c = e.chart(h)?;
                Ok((c.spec_id.as_ptr(), c.spec_id.as_bytes().len()))
            })
        },
        |(p, n)| {
            *out_id = p;
            if !out_length.is_null() {
                *out_length = n;
            }
        },
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_document_apply(
    document: *mut lvc_document,
    ops: *const c_char,
    length: usize,
    out_result: *mut *const c_char,
    out_length: *mut usize,
) -> lvc_status {
    export(
        true,
        || {
            let d = doc_handle(document)?;
            let ops = utf8(ops, length, "ops")?;
            with_edge(|e| {
                let base = e.doc(d)?.base_dir.clone();
                let parsed = livecharts_core::json::parse(ops)
                    .map_err(|err| Fail::new(LVC_ERR_UPDATE, format!("the operations are not valid JSON: {err}")))?;
                let (list, array) = match &parsed {
                    livecharts_core::json::Json::Arr(a) => (a.iter().collect::<Vec<_>>(), true),
                    o => (vec![o], false),
                };
                let added = disk_maps(e, ops, base.as_deref())?;
                let mut result = livecharts_core::json::Json::Null;
                let mut failed = None;
                for (i, op) in list.into_iter().enumerate() {
                    let mut text = String::new();
                    op.write(&mut text);
                    match e.engine.apply_result(d, &text) {
                        Ok(r) => result = r,
                        Err(err) => {
                            failed = Some(if array { format!("op {i}: {err}") } else { err.to_string() });
                            break;
                        }
                    }
                }
                unregister_maps(e, &added);
                e.note_pending();
                if let Some(m) = failed {
                    return Err(Fail::new(LVC_ERR_UPDATE, m));
                }
                let charts = e.doc(d)?.charts.clone();
                e.forced(&charts)?;
                let mut text = String::new();
                result.write(&mut text);
                Ok(text)
            })
        },
        |text| {
            let (p, n) = store(&OUT_TEXT, text.as_bytes(), true);
            if !out_result.is_null() {
                *out_result = p as *const c_char;
            }
            if !out_length.is_null() {
                *out_length = n;
            }
        },
    )
}

// ------------------------------------------------------------------------------------------------ size, clock, frames

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_resize(chart: *mut lvc_chart, width: f32, height: f32, scale: f32) -> lvc_status {
    export(
        false,
        || {
            let h = chart_handle(chart)?;
            check_size(width, height, scale)?;
            with_edge(|e| {
                e.chart(h)?;
                e.engine.resize(h, width, height).map_err(update)?;
                let c = e.chart(h)?;
                (c.width, c.height, c.scale) = (width, height, scale);
                e.note_pending();
                Ok(())
            })
        },
        |_| {},
    )
}

#[no_mangle]
pub extern "C" fn lvc_set_clock(ms: f64) -> lvc_status {
    export(
        false,
        || {
            if !ms.is_finite() {
                return Err(Fail::arg(format!("the clock {ms} must be finite")));
            }
            with_edge(|e| {
                e.engine.set_clock(ms);
                e.frozen = ms >= 0.0;
                Ok(())
            })
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_measure(chart: *mut lvc_chart) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            with_edge(|e| e.measure(h))
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_is_measured(chart: *mut lvc_chart, out_measured: *mut i32) -> lvc_status {
    export(
        false,
        || {
            out(out_measured, "out_measured")?;
            let h = chart_handle(chart)?;
            with_edge(|e| Ok(e.chart(h)?.measured as i32))
        },
        |m| *out_measured = m,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_pending(chart: *mut lvc_chart, out_flags: *mut u32) -> lvc_status {
    export(
        false,
        || {
            out(out_flags, "out_flags")?;
            let h = chart_handle(chart)?;
            with_edge(|e| {
                e.chart(h)?;
                let mut flags = 0;
                if e.engine.pending(h).map_err(update)? {
                    flags |= LVC_PENDING_UPDATE;
                }
                if e.engine.forced(h).map_err(update)? {
                    flags |= LVC_PENDING_FORCED;
                }
                if e.engine.zoom_fit_pending(h).map_err(update)? {
                    flags |= LVC_PENDING_ZOOM_FIT;
                }
                Ok(flags)
            })
        },
        |f| *out_flags = f,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_zoom_fit(chart: *mut lvc_chart) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            with_edge(|e| {
                e.chart(h)?.fit_due = None;
                let r = e.engine.zoom_fit(h).map_err(update);
                e.note_pending();
                r
            })
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_attach(chart: *mut lvc_chart, attached: i32) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            with_edge(|e| {
                e.chart(h)?;
                let r = if attached != 0 { e.engine.attach(h) } else { e.engine.detach(h) };
                e.note_pending();
                r.map_err(update)
            })
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_frame(chart: *mut lvc_chart, out_changed: *mut i32) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            with_edge(|e| frame(e, h))
        },
        |changed| {
            if !out_changed.is_null() {
                *out_changed = changed as i32;
            }
        },
    )
}

/// lvc_chart_frame: the real clock's timers, the frame, then a forced update it asked for.
fn frame(e: &mut Edge, h: usize) -> R<bool> {
    e.tick(h)?;
    let changed = e.record(h)?;
    e.forced(&[h])?;
    e.note_pending();
    Ok(changed)
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_buffer(
    chart: *mut lvc_chart,
    out_data: *mut *const f32,
    out_count: *mut usize,
) -> lvc_status {
    export(
        false,
        || {
            out(out_data, "out_data")?;
            out(out_count, "out_count")?;
            let h = chart_handle(chart)?;
            with_edge(|e| {
                let c = e.chart(h)?;
                Ok(if c.frame.is_empty() { (std::ptr::null(), 0) } else { (c.frame.as_ptr(), c.frame.len()) })
            })
        },
        |(p, n)| {
            *out_data = p;
            *out_count = n;
        },
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_settle(chart: *mut lvc_chart, quiet_ms: u32, timeout_ms: u32) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            let quiet = std::time::Duration::from_millis(if quiet_ms == 0 { 150 } else { quiet_ms as u64 });
            let timeout = std::time::Duration::from_millis(if timeout_ms == 0 { 5000 } else { timeout_ms as u64 });
            with_edge(|e| {
                let start = std::time::Instant::now();
                let mut last_change = start;
                loop {
                    if frame(e, h)? {
                        last_change = std::time::Instant::now();
                    }
                    let now = std::time::Instant::now();
                    let idle = e.chart(h)?.measured && !e.engine.pending(h).unwrap_or(true);
                    if idle && now - last_change >= quiet {
                        return Ok(());
                    }
                    if now - start >= timeout {
                        let hint = if e.frozen {
                            " (the clock is frozen: use lvc_chart_measure + lvc_chart_frame)"
                        } else {
                            ""
                        };
                        return Err(Fail::new(
                            LVC_ERR_TIMEOUT,
                            format!("the chart was still changing after {} ms{hint}", timeout.as_millis()),
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
        },
        |_| {},
    )
}

// ------------------------------------------------------------------------------------------------ native painting

#[cfg(not(feature = "skia"))]
fn no_painter<T>() -> R<T> {
    Err(Fail::new(
        LVC_ERR_UNSUPPORTED,
        "this build has no painter (crates/livecharts-native without its \"skia\" feature): paint lvc_chart_buffer",
    ))
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_paint(chart: *mut lvc_chart, out_changed: *mut i32) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            #[cfg(feature = "skia")]
            {
                with_edge(|e| {
                    frame(e, h)?;
                    let format = e.pixel_format;
                    let Edge { charts, fonts, .. } = e;
                    let c = charts.get_mut(&h).ok_or_else(|| Fail::handle("the chart is gone"))?;
                    paint::paint(c, fonts.as_ref().unwrap(), format)
                })
            }
            #[cfg(not(feature = "skia"))]
            {
                let _ = h;
                no_painter::<bool>()
            }
        },
        |changed| {
            if !out_changed.is_null() {
                *out_changed = changed as i32;
            }
        },
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_pixels(chart: *mut lvc_chart, out_pixels: *mut lvc_pixels) -> lvc_status {
    export(
        false,
        || {
            out(out_pixels, "out_pixels")?;
            let h = chart_handle(chart)?;
            #[cfg(feature = "skia")]
            {
                with_edge(|e| {
                    let format = paint::color_type(e.pixel_format).1;
                    let c = e.chart(h)?;
                    let p = &c.pixels;
                    let data = if p.shows.is_some() { p.data.as_ptr() } else { std::ptr::null() };
                    Ok(lvc_pixels { data, width: p.width, height: p.height, stride: p.width * 4, format })
                })
            }
            #[cfg(not(feature = "skia"))]
            {
                let _ = h;
                no_painter()
            }
        },
        |px| *out_pixels = px,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_save_png(
    chart: *mut lvc_chart,
    path: *const c_char,
    path_length: usize,
) -> lvc_status {
    export(
        false,
        || {
            let h = chart_handle(chart)?;
            let path = utf8(path, path_length, "path")?;
            #[cfg(feature = "skia")]
            {
                let png = with_edge(|e| {
                    let format = e.pixel_format;
                    paint::png(e.chart(h)?, format)
                })?;
                std::fs::write(path, png).map_err(|err| Fail::new(LVC_ERR_IO, format!("{path}: {err}")))
            }
            #[cfg(not(feature = "skia"))]
            {
                let _ = (h, path);
                no_painter::<()>()
            }
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_encode_png(
    chart: *mut lvc_chart,
    out_data: *mut *const u8,
    out_length: *mut usize,
) -> lvc_status {
    export(
        false,
        || {
            out(out_data, "out_data")?;
            out(out_length, "out_length")?;
            let h = chart_handle(chart)?;
            #[cfg(feature = "skia")]
            {
                with_edge(|e| {
                    let format = e.pixel_format;
                    paint::png(e.chart(h)?, format)
                })
            }
            #[cfg(not(feature = "skia"))]
            {
                let _ = h;
                no_painter::<Vec<u8>>()
            }
        },
        |png| {
            let (p, n) = store(&OUT_PNG, &png, false);
            *out_data = p;
            *out_length = n;
        },
    )
}

// ------------------------------------------------------------------------------------------------ input

#[no_mangle]
pub unsafe extern "C" fn lvc_chart_pointer(
    chart: *mut lvc_chart,
    kind: i32,
    x: f32,
    y: f32,
    button: i32,
    wheel_delta: f32,
) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            if !(LVC_POINTER_MOVE..=LVC_POINTER_PINCH).contains(&kind) {
                return Err(Fail::arg(format!("unknown pointer kind {kind}")));
            }
            if kind != LVC_POINTER_LEAVE && !(x.is_finite() && y.is_finite()) {
                return Err(Fail::arg(format!("the position ({x}, {y}) must be finite")));
            }
            let value = match kind {
                LVC_POINTER_DOWN | LVC_POINTER_UP => {
                    if !(0..=2).contains(&button) {
                        return Err(Fail::arg(format!("unknown button {button}")));
                    }
                    button as f32
                }
                LVC_POINTER_WHEEL | LVC_POINTER_PINCH => {
                    if !wheel_delta.is_finite() {
                        return Err(Fail::arg(format!("wheel_delta {wheel_delta} must be finite")));
                    }
                    wheel_delta
                }
                _ => 0.0,
            };
            with_edge(|e| {
                let c = e.chart(h)?;
                if kind <= LVC_POINTER_UP && !c.measured {
                    return Ok(()); // before the first layout: ignored
                }
                let (x, y) = if kind == LVC_POINTER_LEAVE { (0.0, 0.0) } else { (x, y) };
                let r = e.engine.pointer(h, kind, x, y, value).map_err(update);
                let zoom = kind == LVC_POINTER_WHEEL || kind == LVC_POINTER_PINCH;
                if zoom && e.engine.zoom_fit_pending(h).unwrap_or(false) {
                    e.chart(h)?.fit_due = Some(std::time::Instant::now() + FIT_DELAY);
                }
                e.note_pending();
                r
            })
        },
        |_| {},
    )
}

// ------------------------------------------------------------------------------------------------ events

#[no_mangle]
pub extern "C" fn lvc_set_event_callback(on_event: Option<lvc_event_fn>, user_data: *mut c_void) -> lvc_status {
    export(
        false,
        || {
            if !is_initialized() {
                return Err(Fail::new(LVC_ERR_NOT_INITIALIZED, "lvc_init has not succeeded yet"));
            }
            let mut cb = lock(&CALLBACKS);
            cb.on_event = on_event;
            cb.event_user_data = user_data as usize;
            Ok(())
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_dispatch_events(out_delivered: *mut usize) -> lvc_status {
    set_last_error("");
    if !is_initialized() {
        set_last_error("lvc_init has not succeeded yet");
        return LVC_ERR_NOT_INITIALIZED;
    }
    let n = deliver_queued(true);
    set_last_error("");
    if !out_delivered.is_null() {
        *out_delivered = n;
    }
    LVC_OK
}

#[no_mangle]
pub unsafe extern "C" fn lvc_poll_event(out_event: *mut lvc_event, out_has_event: *mut i32) -> lvc_status {
    export(
        false,
        || {
            out(out_event, "out_event")?;
            out(out_has_event, "out_has_event")?;
            if !is_initialized() {
                return Err(Fail::new(LVC_ERR_NOT_INITIALIZED, "lvc_init has not succeeded yet"));
            }
            if lock(&CALLBACKS).on_event.is_some() {
                return Ok(None);
            }
            Ok(lock(&QUEUE).pop_front())
        },
        |e| match e {
            Some((doc, json)) => {
                let (p, n) = store(&OUT_EVENT, json.as_bytes(), true);
                *out_event = lvc_event { document: doc_ptr(doc), json: p as *const c_char, length: n };
                *out_has_event = 1;
            }
            None => *out_has_event = 0,
        },
    )
}

// ------------------------------------------------------------------------------------------------ host functions

#[no_mangle]
pub unsafe extern "C" fn lvc_register_function(
    name: *const c_char,
    name_length: usize,
    f: Option<lvc_function_fn>,
    user_data: *mut c_void,
) -> lvc_status {
    export(
        false,
        || {
            if !is_initialized() {
                return Err(Fail::new(LVC_ERR_NOT_INITIALIZED, "lvc_init has not succeeded yet"));
            }
            let name = utf8(name, name_length, "name")?;
            let mut chars = name.chars();
            let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return Err(Fail::arg(format!(
                    "'{name}' is not a host function name (letters, digits and '_', not starting with a digit; \
                     without the '@')"
                )));
            }
            let mut fns = lock(&FUNCTIONS);
            fns.retain(|(n, _, _)| n != name);
            if let Some(f) = f {
                fns.push((name.to_string(), f, user_data as usize));
            }
            Ok(())
        },
        |_| {},
    )
}

// ------------------------------------------------------------------------------------------------ debug

#[no_mangle]
pub unsafe extern "C" fn lvc_debug_chart_stats(chart: *mut lvc_chart, out_stats: *mut lvc_debug_stats) -> lvc_status {
    export(
        false,
        || {
            out(out_stats, "out_stats")?;
            let h = chart_handle(chart)?;
            with_edge(|e| {
                e.chart(h)?;
                let (measure_ms, measure_count, measures) = e.engine.measure_stats(h).map_err(update)?;
                let c = e.chart(h)?;
                Ok(lvc_debug_stats {
                    measure_count,
                    measures_started: measures,
                    measure_ms,
                    frames: c.frames,
                    paints: c.paints,
                    frame_ms: c.frame_ms,
                    paint_ms: c.paint_ms,
                })
            })
        },
        |s| *out_stats = s,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_debug_hover(chart: *mut lvc_chart, x: f32, y: f32) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            if !(x.is_finite() && y.is_finite()) {
                return Err(Fail::arg(format!("the position ({x}, {y}) must be finite")));
            }
            with_edge(|e| {
                e.chart(h)?;
                let r = e.engine.hover(h, x, y).map_err(update);
                e.note_pending();
                r
            })
        },
        |_| {},
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_debug_update_requests(chart: *mut lvc_chart, out_count: *mut u64) -> lvc_status {
    export(
        false,
        || {
            out(out_count, "out_count")?;
            let h = chart_handle(chart)?;
            with_edge(|e| {
                e.chart(h)?;
                e.engine.update_requests(h).map_err(update)
            })
        },
        |n| *out_count = n,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lvc_debug_pointer_event(
    chart: *mut lvc_chart,
    kind: i32,
    x: f32,
    y: f32,
    pressed: i32,
) -> lvc_status {
    export(
        true,
        || {
            let h = chart_handle(chart)?;
            let name = match kind {
                LVC_POINTER_MOVE => "move",
                LVC_POINTER_DOWN => "down",
                LVC_POINTER_UP => "up",
                _ => return Err(Fail::arg(format!("pointer events are MOVE, DOWN and UP, not {kind}"))),
            };
            if !(x.is_finite() && y.is_finite()) {
                return Err(Fail::arg(format!("the position ({x}, {y}) must be finite")));
            }
            with_edge(|e| {
                e.chart(h)?;
                let r = e.engine.pointer_event(h, name, x, y, pressed != 0).map_err(update);
                e.note_pending();
                r
            })
        },
        |_| {},
    )
}

/// Test-only (feature `panic-test`): panics inside an engine call, with the documents loaded, to test the panic
/// boundary through the C API (tests/c/panic_busy.c). Not in lvc.h.
#[cfg(feature = "panic-test")]
#[no_mangle]
pub extern "C" fn lvc_debug_panic() -> lvc_status {
    export(true, || with_edge(|_| -> R<()> { panic!("a test panic") }), |_| {})
}
