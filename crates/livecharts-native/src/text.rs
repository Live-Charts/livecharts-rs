//! The engine's text backends at the C API: the host's ([`HostText`], `LVC_TEXT_HOST`: the `lvc_text_host`
//! callbacks) and the library's own ([`Builtin`], `LVC_TEXT_BUILTIN`: the bundled Open Sans, measured as the oracle's
//! `FontFiles` measures it with Skia and HarfBuzz). Both answer the questions of [`livecharts_core::host::Host`].

use crate::ffi::{lvc_status, TextHost, LVC_OK};
use livecharts_core::host::{system_ticks, Host};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::raw::c_char;

/// Milliseconds since the library's first clock reading (the real-time stopwatch of the animations).
fn now_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// The host's text measurement (`LVC_TEXT_HOST`). A callback that fails is logged once per question (a warning) and
/// answered with zeros.
pub struct HostText {
    pub cb: TextHost,
    warned: RefCell<HashSet<String>>,
}

impl HostText {
    pub fn new(cb: TextHost) -> HostText {
        HostText { cb, warned: RefCell::new(HashSet::new()) }
    }

    fn failed(&self, question: String, status: lvc_status) {
        if self.warned.borrow_mut().insert(question.clone()) {
            crate::edge::log(
                crate::ffi::LVC_LOG_WARN,
                format!("the text host could not answer {question} ({}): 0 is used", crate::ffi::status_name(status)),
            );
        }
    }
}

/// UTF-16 from the engine as UTF-8 plus a NUL (lone surrogates become U+FFFD, one code point each).
fn utf8z(units: &[u16]) -> (String, Vec<u8>) {
    let s = String::from_utf16_lossy(units);
    let mut z = s.clone().into_bytes();
    z.push(0);
    (s, z)
}

impl Host for HostText {
    fn default_family(&self) -> String {
        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
        let status = unsafe { (self.cb.default_family.unwrap())(self.cb.user_data, &mut p, &mut n) };
        if status != LVC_OK || (p.is_null() && n > 0) {
            self.failed("default_family".into(), status);
            return String::new();
        }
        let bytes = if n == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(p as *const u8, n) } };
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn font_metrics(&self, family: &[u16], weight: i32, slant: i32) -> [f32; 5] {
        let (f, z) = utf8z(family);
        let mut m = [0f32; 5];
        let status = unsafe {
            (self.cb.font_metrics.unwrap())(
                self.cb.user_data,
                z.as_ptr() as *const c_char,
                f.len(),
                weight,
                slant,
                m.as_mut_ptr(),
            )
        };
        if status != LVC_OK {
            self.failed(format!("font_metrics({f:?}, {weight}, {slant})"), status);
            return [0.0; 5];
        }
        m
    }

    fn shape(&self, family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32> {
        let (f, fz) = utf8z(family);
        let (t, tz) = utf8z(text);
        let count = t.chars().count();
        let mut out = vec![0i32; count];
        let status = unsafe {
            (self.cb.shape.unwrap())(
                self.cb.user_data,
                fz.as_ptr() as *const c_char,
                f.len(),
                weight,
                slant,
                tz.as_ptr() as *const c_char,
                t.len(),
                out.as_mut_ptr(),
                count,
            )
        };
        if status != LVC_OK {
            self.failed(format!("shape({f:?}, {weight}, {slant}, {t:?})"), status);
            return vec![0; count];
        }
        out
    }

    fn now_ms(&self) -> f64 {
        now_ms()
    }

    fn has_family(&self, family: &[u16]) -> bool {
        let (f, z) = utf8z(family);
        let mut exists = 0i32;
        let status = unsafe {
            (self.cb.has_family.unwrap())(self.cb.user_data, z.as_ptr() as *const c_char, f.len(), &mut exists)
        };
        if status != LVC_OK {
            self.failed(format!("has_family({f:?})"), status);
            return false;
        }
        exists != 0
    }

    fn now_ticks(&self) -> i64 {
        system_ticks()
    }
}

/// The library's own text (`LVC_TEXT_BUILTIN`): the four Open Sans faces of the oracle (oracle/fonts), every family
/// resolving to them by weight and slant, answered as the oracle's `FontFiles` answers with SkiaSharp 2.88.9 and
/// HarfBuzz: the metrics from the font's tables at 2048 px (Open Sans has 2048 units per em: the values are the
/// tables' own), the advances from HarfBuzz's shaping at scale 512 (rustybuzz, HarfBuzz's port, with HarfBuzz's
/// integer scaling of each advance and each adjustment), one per code point plus the kerning of the pair it starts.
pub struct Builtin {
    faces: [rustybuzz::Face<'static>; 4],
    widths: RefCell<HashMap<(usize, String), i32>>,
}

impl Builtin {
    pub fn new() -> Result<Builtin, String> {
        let face = |i: usize| {
            rustybuzz::Face::from_slice(crate::fonts::FILES[i], 0).ok_or_else(|| format!("bundled font {i} is invalid"))
        };
        Ok(Builtin { faces: [face(0)?, face(1)?, face(2)?, face(3)?], widths: RefCell::new(HashMap::new()) })
    }

    /// FontFiles.Face: bold from weight 600, italic for any slant but upright.
    fn face(weight: i32, slant: i32) -> usize {
        (if weight >= 600 { 1 } else { 0 }) + (if slant != 0 { 2 } else { 0 })
    }

    /// The width of a string at HarfBuzz scale 512: the sum of the glyphs' x advances, each the font's advance
    /// scaled (`em_scale_x`) plus its positioning adjustment (kerning) scaled the same way, as HarfBuzz 7 scales
    /// them separately.
    fn width(&self, face: usize, s: &str) -> i32 {
        if let Some(&w) = self.widths.borrow().get(&(face, s.to_string())) {
            return w;
        }
        let f = &self.faces[face];
        let upem = f.units_per_em() as i64;
        let mult = (512i64 << 16) / upem;
        let em = |v: i64| ((v * mult + 32768) >> 16) as i32;
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(s);
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(f, &[], buffer);
        let mut w = 0i32;
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let advance = f.glyph_hor_advance(rustybuzz::ttf_parser::GlyphId(info.glyph_id as u16)).unwrap_or(0) as i64;
            w += em(advance) + em(pos.x_advance as i64 - advance);
        }
        self.widths.borrow_mut().insert((face, s.to_string()), w);
        w
    }
}

impl Host for Builtin {
    fn default_family(&self) -> String {
        crate::fonts::FAMILY.to_string()
    }

    fn font_metrics(&self, _family: &[u16], weight: i32, slant: i32) -> [f32; 5] {
        let f = &self.faces[Builtin::face(weight, slant)];
        let scale = 2048.0 / f.units_per_em() as f32;
        let hhea = f.tables().hhea;
        let v = |x: i16| x as f32 * scale;
        [
            v(hhea.ascender),
            -v(hhea.descender),
            v(hhea.line_gap),
            f.capital_height().map(v).unwrap_or(0.0),
            f.x_height().map(v).unwrap_or(0.0),
        ]
    }

    fn shape(&self, _family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32> {
        let face = Builtin::face(weight, slant);
        let cps: Vec<String> = char::decode_utf16(text.iter().copied())
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER).to_string())
            .collect();
        let mut out = Vec::with_capacity(cps.len());
        for i in 0..cps.len() {
            let mut a = self.width(face, &cps[i]);
            if i + 1 < cps.len() {
                a += self.width(face, &format!("{}{}", cps[i], cps[i + 1])) - a - self.width(face, &cps[i + 1]);
            }
            out.push(a);
        }
        out
    }

    fn now_ms(&self) -> f64 {
        now_ms()
    }

    fn has_family(&self, family: &[u16]) -> bool {
        String::from_utf16_lossy(family).eq_ignore_ascii_case(crate::fonts::FAMILY)
    }

    fn now_ticks(&self) -> i64 {
        system_ticks()
    }
}
