//! Text, as the .NET engine lays it out in the browser: LvcEngine/JsTextBackend (metrics at 2048 px and
//! advances at 512 px from the page, glyph = code point), the recording SKShaper (positions = advance * size / 512)
//! and SkiaSharpView's DrawingTextExtensions (tokens split after whitespace, one blob per token, the
//! cap-height-centered baseline).

use crate::host::{self, Host};
use crate::motion::Padding;
use crate::netset::FastMap;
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
/// The text backend of a chart (JsTextBackend): the host that answers the text questions, and the answers so
/// far. Each chart's scene owns one, so a chart measures text without any global state; the host is the engine's,
/// shared.
pub struct Text {
    /// The engine's host: an immutable trait object shared by the engine and every chart's scene (it only answers
    /// questions), the one `Rc` here that is not a cached value.
    host: Rc<dyn Host>,
    default: Option<Rc<Typeface>>,
    /// The typefaces by resolved family and style (JsTextBackend._byStyle), the default's included. A typeface is
    /// immutable and shared by the paints and blobs that use it (`Rc`).
    by_style: Vec<Rc<Typeface>>,
    metrics: FastMap<u32, [f32; 5]>,
    /// The advances of each shaped token, shared by the blobs built from it (immutable, `Rc`). Bounded: the cache
    /// starts over past 20,000 tokens (a chart whose labels change forever, the clock's, would grow without end).
    /// By typeface, then by token (so a lookup borrows the token, without a key to build).
    shapes: FastMap<u32, std::collections::HashMap<Vec<u16>, Rc<Vec<i32>>, BuildIdHasher>>,
    shape_count: usize,
    /// The buffer [`blob_size`] builds its tokens in.
    token: Vec<u16>,
}

type BuildIdHasher = std::hash::BuildHasherDefault<crate::netset::IdHasher>;

impl Default for Text {
    /// A backend on the fake host (unit tests).
    fn default() -> Self {
        Text::new(Rc::new(host::FakeHost))
    }
}

impl Text {
    pub fn new(host: Rc<dyn Host>) -> Text {
        Text {
            host,
            default: None,
            by_style: Vec::new(),
            metrics: FastMap::default(),
            shapes: Default::default(),
            shape_count: 0,
            token: Vec::new(),
        }
    }

    /// SKTypeface.Default (JsTextBackend.Default): the page's default family, weight 400, width 5, upright.
    pub fn default_typeface(&mut self) -> Rc<Typeface> {
        if let Some(t) = &self.default {
            return t.clone();
        }
        let family = self.host.default_family();
        let t = Rc::new(Typeface {
            id: self.by_style.len() as u32,
            family16: family.encode_utf16().collect(),
            family,
            weight: 400,
            width: 5,
            slant: 0,
            origin: 0,
            request: None,
        });
        self.by_style.push(t.clone());
        self.default = Some(t.clone());
        t
    }

    /// SKTypeface.FromFamilyName(family, weight, width, slant) (JsTextBackend.FromFamilyName): a family the host
    /// has, otherwise the default family with the requested style; a style already resolved is the same typeface (a
    /// missing family in the default style is SKTypeface.Default itself). SkiaPaint's FontFamily setter asks for
    /// the default typeface's style, after creating it.
    pub fn from_family_name(&mut self, family: &str, weight: i32, width: i32, slant: i32) -> Rc<Typeface> {
        let default = self.default_typeface();
        let family16: Vec<u16> = family.encode_utf16().collect();
        let resolved = if family.is_empty() || !self.host.has_family(&family16) {
            default.family.clone()
        } else {
            family.to_string()
        };
        if let Some(t) = self
            .by_style
            .iter()
            .find(|t| t.family == resolved && t.weight == weight && t.width == width && t.slant == slant)
        {
            return t.clone();
        }
        let t = Rc::new(Typeface {
            id: self.by_style.len() as u32,
            family16: resolved.encode_utf16().collect(),
            family: resolved,
            weight,
            width,
            slant,
            origin: 1,
            request: Some(family.to_string()),
        });
        self.by_style.push(t.clone());
        t
    }

    /// JsTextBackend.GetMetrics: At(v) = (float)((double)v * size / 2048).
    pub fn metrics(&mut self, tf: &Typeface, size: f32) -> Metrics {
        let m = match self.metrics.get(&tf.id) {
            Some(m) => *m,
            None => {
                let m = self.host.font_metrics(&tf.family16, tf.weight, tf.slant);
                self.metrics.insert(tf.id, m);
                m
            }
        };
        let at = |v: f32| (v as f64 * size as f64 / 2048.0) as f32;
        Metrics { ascent: -at(m[0]), descent: at(m[1]), leading: at(m[2]), cap_height: at(m[3]) }
    }

    fn advances(&mut self, tf: &Typeface, text: &[u16]) -> Rc<Vec<i32>> {
        if let Some(a) = self.shapes.get(&tf.id).and_then(|m| m.get(text)) {
            return a.clone();
        }
        let a = Rc::new(self.host.shape(&tf.family16, tf.weight, tf.slant, text));
        if self.shape_count > 20_000 {
            self.shapes.clear();
            self.shape_count = 0;
        }
        self.shapes.entry(tf.id).or_default().insert(text.to_vec(), a.clone());
        self.shape_count += 1;
        a
    }
}

/// SKFontMetrics fields SkiaSharpView reads, for a font size.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub cap_height: f32,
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
fn shape_and_place(text: &mut Text, token: &[u16], tf: &Rc<Typeface>, size: f32) -> Blob {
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
    let adv = text.advances(tf, token);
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
    for_each_token(text, &mut Vec::new(), |t| tokens.push(t.to_vec()));
    tokens
}

/// BlobArray's tokens (a word with its trailing white space, a new line alone, no carriage returns), in order;
/// `sb` is the buffer a token is built in.
fn for_each_token(text: &str, sb: &mut Vec<u16>, mut f: impl FnMut(&[u16])) {
    sb.clear();
    for c in text.chars() {
        if c == '\r' {
            continue;
        }
        if c == '\n' {
            if !sb.is_empty() {
                f(sb);
                sb.clear();
            }
            f(&[10]);
            continue;
        }
        let mut buf = [0u16; 2];
        sb.extend_from_slice(c.encode_utf16(&mut buf));
        if c.is_whitespace() && !sb.is_empty() {
            f(sb);
            sb.clear();
        }
    }
    if !sb.is_empty() {
        f(sb);
    }
}

/// A shaped token's width: shape_and_place's, without its glyphs and positions.
fn token_width(text: &mut Text, token: &[u16], tf: &Typeface, size: f32) -> f32 {
    let adv = text.advances(tf, token);
    let n = adv.len().min(char::decode_utf16(token.iter().copied()).count());
    let text_size_x = size / 512.0 * 1.0;
    let mut x = 0.0f32;
    for a in adv[..n].iter() {
        x += *a as f32 * text_size_x;
    }
    x - 0.0
}

/// The size of [`blob_array`]'s BlobArray (its Measure), without the blobs (a label measured, not drawn).
pub fn blob_size(
    backend: &mut Text,
    text: &str,
    tf: &Typeface,
    size: f32,
    padding: Padding,
    max_width: f32,
) -> (f32, f32) {
    let horizontal = padding.l + padding.r;
    let max_width = max_width - horizontal;
    let m = backend.metrics(tf, size);
    let line_height = m.descent - m.ascent + m.leading;
    let mut x = 0f32;
    let mut y = 0f32;
    let mut known_width = 0f32;
    let mut known_height = 0f32;
    let mut sb = std::mem::take(&mut backend.token);
    for_each_token(text, &mut sb, |t| {
        let (w, is_new_line) = if t == [10u16] { (-1.0, true) } else { (token_width(backend, t, tf, size), false) };
        if x + w > max_width || is_new_line {
            x = 0.0;
            y += line_height;
            known_height = y;
        }
        x += w;
        if x > known_width {
            known_width = x;
        }
    });
    backend.token = sb;
    known_height += line_height;
    (known_width + padding.l + padding.r, known_height + padding.t + padding.b)
}

/// LabelGeometry.AsBlobArray -> BlobArray.Create (tokens, shape, Measure).
pub fn blob_array(
    backend: &mut Text,
    text: &str,
    tf: &Rc<Typeface>,
    size: f32,
    padding: Padding,
    max_width: f32,
) -> BlobArray {
    let horizontal = padding.l + padding.r;
    let max_width = max_width - horizontal;
    let mut blobs: Vec<Blob> = tokenize(text).iter().map(|t| shape_and_place(backend, t, tf, size)).collect();
    // BlobArray.Measure
    let mut line_count = 0usize;
    let mut x = 0f32;
    let mut y = 0f32;
    let mut known_width = 0f32;
    let mut known_height = 0f32;
    let m = backend.metrics(tf, size);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A label's measured size is its blob array's, bit for bit (words, white space, new lines, carriage returns,
    /// a surrogate pair, wrapping).
    #[test]
    fn blob_size_is_the_blob_arrays() {
        let mut t = Text::default();
        let tf = t.default_typeface();
        let texts = ["", "1,234.5", "a b  c", "one\ntwo\r\nthree", "\n\n", "x \u{1F600} y", "tail "];
        for text in texts {
            for (size, padding, max_width) in [
                (12.0, Padding::all(0.0), f32::MAX),
                (13.7, Padding { l: 1.5, t: 2.0, r: 3.25, b: 0.5 }, f32::MAX),
                (11.0, Padding::all(2.0), 20.0),
            ] {
                let b = blob_array(&mut t, text, &tf, size, padding, max_width);
                let (w, h) = blob_size(&mut t, text, &tf, size, padding, max_width);
                assert_eq!((w.to_bits(), h.to_bits()), (b.width.to_bits(), b.height.to_bits()), "{text:?} {size}");
            }
        }
    }
}
