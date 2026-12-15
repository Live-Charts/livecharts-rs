//! Text, as the .NET engine lays it out in the browser: LvcEngine/JsTextBackend (metrics at 2048 px and
//! advances at 512 px from the page, glyph = code point), the recording SKShaper (positions = advance * size / 512)
//! and SkiaSharpView's DrawingTextExtensions (tokens split after whitespace, one blob per token, the
//! cap-height-centered baseline).

use crate::host;
use crate::motion::Padding;
use crate::netset::FastMap;
use std::cell::RefCell;
use std::rc::Rc;

/// TypefaceData (the JS backend's resolved typeface).
pub struct Typeface {
    pub id: u32,
    pub family: String,
    family16: Vec<u16>,
    pub weight: i32,
    pub width: i32,
    pub slant: i32,
    /// How it was obtained (BUFFER.md, the Typeface op): 0 SKTypeface.Default, 1 FromFamilyName.
    pub origin: u8,
    /// The family FromFamilyName was asked for (None for the default).
    pub request: Option<String>,
}

/// The text caches. Typefaces and shaped advances are `Rc`: interned, immutable once built, shared by every paint
/// and label that uses them (no cycle, no scene ids).
#[derive(Default)]
struct Backend {
    default: Option<Rc<Typeface>>,
    /// The typefaces by resolved family and style (JsTextBackend._byStyle), the default's included.
    by_style: Vec<Rc<Typeface>>,
    metrics: FastMap<u32, [f32; 5]>,
    shapes: std::collections::HashMap<
        (u32, Vec<u16>),
        Rc<Vec<i32>>,
        std::hash::BuildHasherDefault<crate::netset::IdHasher>,
    >,
}

thread_local! {
    static BACKEND: RefCell<Backend> = RefCell::new(Backend::default());
}

/// Forgets every cached answer (the host changed, or a fresh engine).
pub fn reset() {
    BACKEND.with(|b| *b.borrow_mut() = Backend::default());
}

/// SKTypeface.Default (JsTextBackend.Default): the page's default family, weight 400, width 5, upright.
pub fn default_typeface() -> Rc<Typeface> {
    BACKEND.with(|b| {
        let mut b = b.borrow_mut();
        if let Some(t) = &b.default {
            return t.clone();
        }
        let family = host::default_family();
        let t = Rc::new(Typeface {
            id: b.by_style.len() as u32,
            family16: family.encode_utf16().collect(),
            family,
            weight: 400,
            width: 5,
            slant: 0,
            origin: 0,
            request: None,
        });
        b.by_style.push(t.clone());
        b.default = Some(t.clone());
        t
    })
}

/// SKTypeface.FromFamilyName(family, weight, width, slant) (JsTextBackend.FromFamilyName): a family the host has,
/// otherwise the default family with the requested style; a style already resolved is the same typeface (a missing
/// family in the default style is SKTypeface.Default itself). SkiaPaint's FontFamily setter asks for the default
/// typeface's style, after creating it.
pub fn from_family_name(family: &str, weight: i32, width: i32, slant: i32) -> Rc<Typeface> {
    let default = default_typeface();
    let family16: Vec<u16> = family.encode_utf16().collect();
    let resolved =
        if family.is_empty() || !host::has_family(&family16) { default.family.clone() } else { family.to_string() };
    BACKEND.with(|b| {
        let mut b = b.borrow_mut();
        if let Some(t) = b
            .by_style
            .iter()
            .find(|t| t.family == resolved && t.weight == weight && t.width == width && t.slant == slant)
        {
            return t.clone();
        }
        let t = Rc::new(Typeface {
            id: b.by_style.len() as u32,
            family16: resolved.encode_utf16().collect(),
            family: resolved,
            weight,
            width,
            slant,
            origin: 1,
            request: Some(family.to_string()),
        });
        b.by_style.push(t.clone());
        t
    })
}

/// SKFontMetrics fields SkiaSharpView reads, for a font size.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub cap_height: f32,
}

/// JsTextBackend.GetMetrics: At(v) = (float)((double)v * size / 2048).
pub fn metrics(tf: &Typeface, size: f32) -> Metrics {
    let m = BACKEND.with(|b| {
        if let Some(m) = b.borrow().metrics.get(&tf.id) {
            return *m;
        }
        let m = host::font_metrics(&tf.family16, tf.weight, tf.slant);
        b.borrow_mut().metrics.insert(tf.id, m);
        m
    });
    let at = |v: f32| (v as f64 * size as f64 / 2048.0) as f32;
    Metrics { ascent: -at(m[0]), descent: at(m[1]), leading: at(m[2]), cap_height: at(m[3]) }
}

fn advances(tf: &Typeface, text: &[u16]) -> Rc<Vec<i32>> {
    BACKEND.with(|b| {
        let key = (tf.id, text.to_vec());
        if let Some(a) = b.borrow().shapes.get(&key) {
            return a.clone();
        }
        let a = Rc::new(host::shape(&tf.family16, tf.weight, tf.slant, text));
        let mut bm = b.borrow_mut();
        if bm.shapes.len() > 20_000 {
            bm.shapes.clear();
        }
        bm.shapes.insert(key, a.clone());
        a
    })
}

/// A shaped token (PositionedBlob): its glyphs, positions (x, y pairs) and width, at the blob's font size.
pub struct Blob {
    pub text: Vec<u16>,
    pub glyphs: Vec<u16>,
    pub positions: Vec<f32>,
    pub width: f32,
    pub font_size: f32,
    pub typeface: Rc<Typeface>,
    pub is_new_line: bool,
    // set by Measure
    pub line: usize,
    pub px: f32,
    pub py: f32,
}

/// BlobArray.
#[derive(Default)]
pub struct BlobArray {
    pub blobs: Vec<Blob>,
    pub line_widths: Vec<f32>,
    pub width: f32,
    pub height: f32,
}

fn glyph(cp: u32) -> u16 {
    if cp == 0 {
        0
    } else {
        ((cp & 0xFFFF) as u16).max(1)
    }
}

/// SKShaper.Shape + the blob builder: positions x = running sum of advance * (size / 512), y = 0.
fn shape_and_place(token: &[u16], tf: &Rc<Typeface>, size: f32) -> Blob {
    if token == [10u16] {
        return Blob {
            text: vec![],
            glyphs: vec![],
            positions: vec![],
            width: -1.0,
            font_size: size,
            typeface: tf.clone(),
            is_new_line: true,
            line: 0,
            px: 0.0,
            py: 0.0,
        };
    }
    let adv = advances(tf, token);
    let cps: Vec<u32> =
        char::decode_utf16(token.iter().copied()).map(|r| r.map(|c| c as u32).unwrap_or(0xFFFD)).collect();
    let n = adv.len().min(cps.len());
    let text_size_y = size / 512.0;
    let text_size_x = text_size_y * 1.0;
    let mut x = 0.0f32;
    let y = 0.0f32;
    let mut glyphs = Vec::with_capacity(n);
    let mut positions = Vec::with_capacity(n * 2);
    for i in 0..n {
        glyphs.push(glyph(cps[i]));
        positions.push(x + 0.0 * text_size_x);
        positions.push(y - 0.0 * text_size_y);
        x += adv[i] as f32 * text_size_x;
    }
    Blob {
        text: token.to_vec(),
        glyphs,
        positions,
        width: x - 0.0,
        font_size: size,
        typeface: tf.clone(),
        is_new_line: false,
        line: 0,
        px: 0.0,
        py: 0.0,
    }
}

/// DrawingTextExtensions.Tokenize (LTR text; the slice has no RTL or missing-glyph fallback).
fn tokenize(text: &str) -> Vec<Vec<u16>> {
    let mut tokens = Vec::new();
    let mut sb: Vec<u16> = Vec::new();
    for c in text.chars() {
        if c == '\r' {
            continue;
        }
        if c == '\n' {
            if !sb.is_empty() {
                tokens.push(std::mem::take(&mut sb));
            }
            tokens.push(vec![10]);
            continue;
        }
        let mut buf = [0u16; 2];
        sb.extend_from_slice(c.encode_utf16(&mut buf));
        if c.is_whitespace() && !sb.is_empty() {
            tokens.push(std::mem::take(&mut sb));
        }
    }
    if !sb.is_empty() {
        tokens.push(sb);
    }
    tokens
}

/// LabelGeometry.AsBlobArray -> BlobArray.Create (tokens, shape, Measure).
pub fn blob_array(text: &str, tf: &Rc<Typeface>, size: f32, padding: Padding, max_width: f32) -> BlobArray {
    let horizontal = padding.l + padding.r;
    let max_width = max_width - horizontal;
    let mut blobs: Vec<Blob> = tokenize(text).iter().map(|t| shape_and_place(t, tf, size)).collect();
    // BlobArray.Measure
    let mut line_count = 0usize;
    let mut x = 0f32;
    let mut y = 0f32;
    let mut known_width = 0f32;
    let mut known_height = 0f32;
    let m = metrics(tf, size);
    let line_height = m.descent - m.ascent + m.leading;
    let baseline = if m.cap_height > 0.0 { (line_height + m.cap_height) * 0.5 } else { -m.ascent };
    let mut widths = Vec::new();
    for pb in blobs.iter_mut() {
        pb.line = line_count;
        let w = pb.width;
        if x + w > max_width || pb.is_new_line {
            line_count += 1;
            widths.push(x);
            x = 0.0;
            y += line_height;
            known_height = y;
        }
        pb.px = x + padding.l;
        pb.py = y + padding.t + baseline;
        x += w;
        if x > known_width {
            known_width = x;
        }
    }
    widths.push(x);
    known_height += line_height;
    BlobArray {
        blobs,
        line_widths: widths,
        width: known_width + padding.l + padding.r,
        height: known_height + padding.t + padding.b,
    }
}
