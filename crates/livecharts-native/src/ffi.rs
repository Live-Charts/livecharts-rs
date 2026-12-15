//! The C types and constants of spec/include/lvc.h, as Rust declares them (the same layout: `#[repr(C)]`).

#![allow(non_camel_case_types)]

use std::os::raw::{c_char, c_void};

pub type lvc_status = i32;

pub const LVC_OK: lvc_status = 0;
pub const LVC_ERR_INVALID_ARGUMENT: lvc_status = 1;
pub const LVC_ERR_INVALID_HANDLE: lvc_status = 2;
pub const LVC_ERR_NOT_INITIALIZED: lvc_status = 3;
pub const LVC_ERR_ALREADY_INITIALIZED: lvc_status = 4;
pub const LVC_ERR_SPEC: lvc_status = 5;
pub const LVC_ERR_UPDATE: lvc_status = 6;
pub const LVC_ERR_NOT_FOUND: lvc_status = 7;
pub const LVC_ERR_NOT_READY: lvc_status = 8;
pub const LVC_ERR_IO: lvc_status = 9;
pub const LVC_ERR_UNSUPPORTED: lvc_status = 10;
pub const LVC_ERR_TIMEOUT: lvc_status = 11;
pub const LVC_ERR_BUSY: lvc_status = 12;
pub const LVC_ERR_INTERNAL: lvc_status = 99;

pub const LVC_API_VERSION_MAJOR: u32 = 0;
pub const LVC_API_VERSION_MINOR: u32 = 2;

pub const LVC_TEXT_BUILTIN: i32 = 0;
pub const LVC_TEXT_HOST: i32 = 1;

pub const LVC_PIXEL_NATIVE: i32 = 0;
pub const LVC_PIXEL_BGRA: i32 = 1;
pub const LVC_PIXEL_RGBA: i32 = 2;

pub const LVC_LOG_DEBUG: i32 = 0;
pub const LVC_LOG_INFO: i32 = 1;
pub const LVC_LOG_WARN: i32 = 2;
pub const LVC_LOG_ERROR: i32 = 3;

pub const LVC_LOAD_NO_ANIMATIONS: u32 = 1;

pub const LVC_POINTER_MOVE: i32 = 0;
pub const LVC_POINTER_DOWN: i32 = 1;
pub const LVC_POINTER_UP: i32 = 2;
pub const LVC_POINTER_LEAVE: i32 = 3;
pub const LVC_POINTER_WHEEL: i32 = 4;
pub const LVC_POINTER_PINCH: i32 = 5;

pub const LVC_PENDING_UPDATE: u32 = 1;
pub const LVC_PENDING_FORCED: u32 = 2;
pub const LVC_PENDING_ZOOM_FIT: u32 = 4;

pub const LVC_VALUE_NULL: i32 = 0;
pub const LVC_VALUE_NUMBER: i32 = 1;
pub const LVC_VALUE_TEXT: i32 = 2;

pub const LVC_EVENT_QUEUE_CAPACITY: usize = 4096;

/// `lvc_document` and `lvc_chart`: opaque. Their pointers are tagged handles, never addresses.
#[repr(C)]
pub struct lvc_document {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct lvc_chart {
    _opaque: [u8; 0],
}

pub type lvc_event_fn = unsafe extern "C" fn(*mut c_void, *mut lvc_document, *const c_char, usize);
pub type lvc_log_fn = unsafe extern "C" fn(*mut c_void, i32, *const c_char, usize);
pub type lvc_function_fn = unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut lvc_value) -> lvc_status;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextHost {
    pub struct_size: u32,
    pub user_data: *mut c_void,
    pub default_family: Option<unsafe extern "C" fn(*mut c_void, *mut *const c_char, *mut usize) -> lvc_status>,
    pub has_family: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut i32) -> lvc_status>,
    pub font_metrics: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize, i32, i32, *mut f32) -> lvc_status>,
    pub shape: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const c_char,
            usize,
            i32,
            i32,
            *const c_char,
            usize,
            *mut i32,
            usize,
        ) -> lvc_status,
    >,
}

impl Default for TextHost {
    fn default() -> Self {
        TextHost {
            struct_size: 0,
            user_data: std::ptr::null_mut(),
            default_family: None,
            has_family: None,
            font_metrics: None,
            shape: None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InitOptions {
    pub struct_size: u32,
    pub text_backend: i32,
    pub pixel_format: i32,
    pub resource_dir: *const c_char,
    pub resource_dir_length: usize,
    pub on_event: Option<lvc_event_fn>,
    pub event_user_data: *mut c_void,
    pub on_log: Option<lvc_log_fn>,
    pub log_user_data: *mut c_void,
    pub log_level: i32,
    pub text_host: *const TextHost,
}

impl Default for InitOptions {
    fn default() -> Self {
        InitOptions {
            struct_size: std::mem::size_of::<InitOptions>() as u32,
            text_backend: LVC_TEXT_BUILTIN,
            pixel_format: LVC_PIXEL_NATIVE,
            resource_dir: std::ptr::null(),
            resource_dir_length: 0,
            on_event: None,
            event_user_data: std::ptr::null_mut(),
            on_log: None,
            log_user_data: std::ptr::null_mut(),
            log_level: LVC_LOG_WARN,
            text_host: std::ptr::null(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoadOptions {
    pub struct_size: u32,
    pub flags: u32,
    pub base_dir: *const c_char,
    pub base_dir_length: usize,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            struct_size: std::mem::size_of::<LoadOptions>() as u32,
            flags: 0,
            base_dir: std::ptr::null(),
            base_dir_length: 0,
            width: 900.0,
            height: 600.0,
            scale: 1.0,
        }
    }
}

#[repr(C)]
pub struct lvc_pixels {
    pub data: *const u8,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub format: i32,
}

#[repr(C)]
pub struct lvc_event {
    pub document: *mut lvc_document,
    pub json: *const c_char,
    pub length: usize,
}

#[repr(C)]
pub struct lvc_value {
    pub kind: i32,
    pub number: f64,
    pub text: *const c_char,
    pub text_length: usize,
}

#[repr(C)]
pub struct lvc_debug_stats {
    pub measure_count: i32,
    pub measures_started: i32,
    pub measure_ms: f64,
    pub frames: i32,
    pub paints: i32,
    pub frame_ms: f64,
    pub paint_ms: f64,
}

/// Copies the fields a caller's struct has (its `struct_size`), over the defaults: fields beyond it keep their
/// defaults, bytes beyond the fields this library knows are ignored. A size below 8 (an uninitialized struct) is an
/// error.
pub unsafe fn read_sized<T: Copy + Default>(p: *const T, what: &str) -> Result<T, String> {
    let mut out = T::default();
    if p.is_null() {
        return Ok(out);
    }
    let size = std::ptr::read_unaligned(p as *const u32) as usize;
    if size < 8 {
        return Err(format!("{what}.struct_size is {size}: fill the struct with its _default function"));
    }
    let n = size.min(std::mem::size_of::<T>());
    std::ptr::copy_nonoverlapping(p as *const u8, &mut out as *mut T as *mut u8, n);
    Ok(out)
}

/// A short constant name for a status.
pub fn status_name(status: lvc_status) -> &'static str {
    status_cstr(status).to_str().unwrap_or("LVC_ERR_?")
}

pub fn status_cstr(status: lvc_status) -> &'static std::ffi::CStr {
    match status {
        LVC_OK => c"LVC_OK",
        LVC_ERR_INVALID_ARGUMENT => c"LVC_ERR_INVALID_ARGUMENT",
        LVC_ERR_INVALID_HANDLE => c"LVC_ERR_INVALID_HANDLE",
        LVC_ERR_NOT_INITIALIZED => c"LVC_ERR_NOT_INITIALIZED",
        LVC_ERR_ALREADY_INITIALIZED => c"LVC_ERR_ALREADY_INITIALIZED",
        LVC_ERR_SPEC => c"LVC_ERR_SPEC",
        LVC_ERR_UPDATE => c"LVC_ERR_UPDATE",
        LVC_ERR_NOT_FOUND => c"LVC_ERR_NOT_FOUND",
        LVC_ERR_NOT_READY => c"LVC_ERR_NOT_READY",
        LVC_ERR_IO => c"LVC_ERR_IO",
        LVC_ERR_UNSUPPORTED => c"LVC_ERR_UNSUPPORTED",
        LVC_ERR_TIMEOUT => c"LVC_ERR_TIMEOUT",
        LVC_ERR_BUSY => c"LVC_ERR_BUSY",
        LVC_ERR_INTERNAL => c"LVC_ERR_INTERNAL",
        _ => c"LVC_ERR_?",
    }
}
