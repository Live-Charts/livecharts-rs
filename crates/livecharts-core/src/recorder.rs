//! Buffer v2 (spec/BUFFER.md): the recording SKCanvas of spec/Shim/SkiaSharp.Recording (CommandBuffer +
//! SKCanvas), reduced to the ops this slice draws. Same rules: Save returns the count before saving,
//! RestoreToCount only writes when it restores something, Translate/Scale skip identities, Concat skips the
//! identity matrix, the paint state is written only when it changed, resources (paths, typefaces, fonts, path
//! effects) take ids from one per-frame counter, a path is written again only when it changed.

use crate::motion::Color;
use crate::netset::FastMap;

pub mod op {
    pub const BEGIN: f32 = 1.0;
    pub const SAVE: f32 = 2.0;
    pub const RESTORE: f32 = 3.0;
    pub const RESTORE_TO_COUNT: f32 = 4.0;
    pub const TRANSLATE: f32 = 5.0;
    pub const SCALE: f32 = 6.0;
    pub const CONCAT: f32 = 7.0;
    pub const CLIP_RECT: f32 = 10.0;
    pub const CLEAR: f32 = 12.0;
    pub const PAINT: f32 = 20.0;
    pub const LINEAR_GRADIENT: f32 = 30.0;
    pub const RADIAL_GRADIENT: f32 = 31.0;
    pub const BLEND_COLOR_FILTER: f32 = 32.0;
    pub const DROP_SHADOW_FILTER: f32 = 33.0;
    pub const DASH_EFFECT: f32 = 36.0;
    pub const TYPEFACE: f32 = 38.0;
    pub const FONT: f32 = 39.0;
    pub const PATH: f32 = 40.0;
    pub const DRAW_RECT: f32 = 50.0;
    pub const DRAW_ROUND_RECT: f32 = 51.0;
    pub const DRAW_OVAL: f32 = 52.0;
    pub const DRAW_CIRCLE: f32 = 53.0;
    pub const DRAW_LINE: f32 = 54.0;
    pub const DRAW_PATH: f32 = 55.0;
    pub const DRAW_TEXT_BLOB: f32 = 56.0;
    pub const DRAW_TEXT: f32 = 57.0;
}

pub mod verb {
    pub const MOVE: f32 = 1.0;
    pub const LINE: f32 = 2.0;
    pub const CUBIC: f32 = 5.0;
    pub const ARC_TO_OVAL: f32 = 7.0;
    /// ArcTo(p1, p2, radius): x1 y1 x2 y2 radius.
    pub const ARC_TO_TANGENT: f32 = 8.0;
    /// ArcTo(r, xAxisRotate, largeArc, sweep, xy): rx ry rotate large direction x y.
    pub const ARC_TO_SVG: f32 = 9.0;
    pub const CLOSE: f32 = 6.0;
    /// AddCircle: cx cy r direction.
    pub const ADD_CIRCLE: f32 = 10.0;
    pub const SVG: f32 = 14.0;
}

pub const BUFFER_VERSION: f32 = 2.0;

/// FontFlags (BUFFER.md).
pub const FONT_LINEAR_METRICS: u8 = 2;
pub const FONT_EMBOLDEN: u8 = 4;
pub const FONT_BASELINE_SNAP: u8 = 8;

/// The SKPaint fields the recorder writes (CommandBuffer.PaintState); the shader and the filters are always none
/// here, the path effect is a resource id of the frame ([`Recorder::dash_effect`]) or -1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PaintState {
    pub style: u8, // SKPaintStyle: 0 fill, 1 stroke
    pub color: Color,
    pub stroke_width: f32,
    pub cap: u8,
    pub join: u8,
    pub miter: f32,
    pub antialias: bool,
    pub shader: i32,
    pub color_filter: i32,
    pub image_filter: i32,
    pub path_effect: i32,
}

/// A font as SKFont.ToData() describes it (the typeface by its backend id).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FontKey {
    pub typeface: u32,
    pub size: f32,
}

pub struct Recorder {
    pub data: Vec<f32>,
    last_paint: Option<PaintState>,
    next_id: u32,
    typefaces: FastMap<u32, u32>,
    fonts: Vec<(u32, u32, u8, u8)>, // (size bits, typeface, edging, flags) per id, linear: a frame has a handful
    font_ids: Vec<u32>,
    static_paths: FastMap<u64, u32>,
    effects: FastMap<u32, u32>,
    /// shaders, color filters and image filters by their object (a unique id): defined once per frame
    objects: FastMap<u32, u32>,
    save_count: i32,
    /// SKCanvas.TotalMatrix and the device clip (SkCanvas m88 rules, as the shim tracks them), tracked only while
    /// a paint may read them (`track`: a gradient paint is alive when the frame starts).
    track: bool,
    matrix: [f32; 9],
    clip: [i32; 4],
    device: [i32; 4],
    stack: Vec<([f32; 9], [i32; 4])>,
}

const IDENTITY: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// SkMatrix::computeTypeMask: translate 1, scale 2, affine 4, perspective 8.
fn type_mask(m: &[f32; 9]) -> u8 {
    if m[6] != 0.0 || m[7] != 0.0 || m[8] != 1.0 {
        return 15;
    }
    let mut mask = 0;
    if m[2] != 0.0 || m[5] != 0.0 {
        mask |= 1;
    }
    if m[1] != 0.0 || m[3] != 0.0 {
        mask |= 4 | 2;
    } else if m[0] != 1.0 || m[4] != 1.0 {
        mask |= 2;
    }
    mask
}

/// SkMatrix::mapXY.
fn map_xy(m: &[f32; 9], x: f32, y: f32) -> (f32, f32) {
    let mask = type_mask(m);
    if mask & 8 != 0 {
        let px = x * m[0] + y * m[1] + m[2];
        let py = x * m[3] + y * m[4] + m[5];
        let mut z = x * m[6] + y * m[7] + m[8];
        if z != 0.0 {
            z = 1.0 / z;
        }
        return (px * z, py * z);
    }
    if mask & 4 != 0 {
        return (x * m[0] + y * m[1] + m[2], x * m[3] + y * m[4] + m[5]);
    }
    (x * m[0] + m[2], y * m[4] + m[5])
}

/// SkMatrix::mapRect: two corners sorted for scale/translate, otherwise the bounds of the four.
fn map_rect(m: &[f32; 9], r: [f32; 4]) -> [f32; 4] {
    if type_mask(m) & (4 | 8) == 0 {
        let (l, t) = (r[0] * m[0] + m[2], r[1] * m[4] + m[5]);
        let (rr, b) = (r[2] * m[0] + m[2], r[3] * m[4] + m[5]);
        return [l.min(rr), t.min(b), l.max(rr), t.max(b)];
    }
    let p0 = map_xy(m, r[0], r[1]);
    let p1 = map_xy(m, r[2], r[1]);
    let p2 = map_xy(m, r[2], r[3]);
    let p3 = map_xy(m, r[0], r[3]);
    [
        p0.0.min(p1.0).min(p2.0.min(p3.0)),
        p0.1.min(p1.1).min(p2.1.min(p3.1)),
        p0.0.max(p1.0).max(p2.0.max(p3.0)),
        p0.1.max(p1.1).max(p2.1.max(p3.1)),
    ]
}

/// SkMatrix::invert (the affine cases).
fn invert(m: &[f32; 9]) -> Option<[f32; 9]> {
    let mask = type_mask(m);
    if mask == 0 {
        return Some(IDENTITY);
    }
    if mask & !(2 | 1) == 0 {
        if mask & 2 != 0 {
            if m[0] == 0.0 || m[4] == 0.0 {
                return None;
            }
            let ix = 1.0 / m[0];
            let iy = 1.0 / m[4];
            return Some([ix, 0.0, -m[2] * ix, 0.0, iy, -m[5] * iy, 0.0, 0.0, 1.0]);
        }
        return Some([1.0, 0.0, -m[2], 0.0, 1.0, -m[5], 0.0, 0.0, 1.0]);
    }
    if mask & 8 != 0 {
        return None; // perspective is never used here
    }
    let det2 = m[0] as f64 * m[4] as f64 - m[1] as f64 * m[3] as f64;
    let nearly_zero = 1.0f32 / (1 << 12) as f32;
    if (det2 as f32).abs() <= nearly_zero * nearly_zero * nearly_zero {
        return None;
    }
    let inv_det = 1.0 / det2;
    let r = [
        (m[4] as f64 * inv_det) as f32,
        (-m[1] as f64 * inv_det) as f32,
        ((m[1] as f64 * m[5] as f64 - m[4] as f64 * m[2] as f64) * inv_det) as f32,
        (-m[3] as f64 * inv_det) as f32,
        (m[0] as f64 * inv_det) as f32,
        ((m[3] as f64 * m[2] as f64 - m[0] as f64 * m[5] as f64) * inv_det) as f32,
        0.0,
        0.0,
        1.0,
    ];
    if r[..6].iter().all(|v| v.is_finite()) {
        Some(r)
    } else {
        None
    }
}

/// SkM44::preConcat restricted to 2D.
fn pre_concat(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    [
        a[0] * b[0] + (a[1] * b[3] + a[2] * b[6]),
        a[0] * b[1] + (a[1] * b[4] + a[2] * b[7]),
        a[0] * b[2] + (a[1] * b[5] + a[2] * b[8]),
        a[3] * b[0] + (a[4] * b[3] + a[5] * b[6]),
        a[3] * b[1] + (a[4] * b[4] + a[5] * b[7]),
        a[3] * b[2] + (a[4] * b[5] + a[5] * b[8]),
        a[6] * b[0] + (a[7] * b[3] + a[8] * b[6]),
        a[6] * b[1] + (a[7] * b[4] + a[8] * b[7]),
        a[6] * b[2] + (a[7] * b[5] + a[8] * b[8]),
    ]
}

fn round_to_int(x: f32) -> i32 {
    (x + 0.5).floor() as i32
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            data: Vec::with_capacity(4096),
            last_paint: None,
            next_id: 0,
            typefaces: FastMap::default(),
            fonts: Vec::new(),
            font_ids: Vec::new(),
            static_paths: FastMap::default(),
            effects: FastMap::default(),
            objects: FastMap::default(),
            save_count: 1,
            track: false,
            matrix: IDENTITY,
            clip: [0, 0, 0, 0],
            device: [0, 0, 0, 0],
            stack: Vec::new(),
        }
    }
}

impl Recorder {
    /// CommandBuffer.Reset + new SKCanvas(buffer, w, h).
    pub fn reset(&mut self, width: i32, height: i32, track: bool) {
        self.data.clear();
        self.last_paint = None;
        self.next_id = 0;
        self.typefaces.clear();
        self.fonts.clear();
        self.font_ids.clear();
        self.static_paths.clear();
        self.effects.clear();
        self.objects.clear();
        self.save_count = 1;
        self.track = track;
        self.matrix = IDENTITY;
        self.device = [0, 0, width, height];
        self.clip = self.device;
        self.stack.clear();
        self.data.extend_from_slice(&[op::BEGIN, BUFFER_VERSION, width as f32, height as f32]);
    }

    #[inline]
    fn add(&mut self, v: &[f32]) {
        self.data.extend_from_slice(v);
    }

    fn add_text(&mut self, s: &[u16]) {
        self.data.push(s.len() as f32);
        self.data.extend(s.iter().map(|&c| c as f32));
    }

    // ---------------------------------------------------------------- canvas state

    pub fn save(&mut self) -> i32 {
        let count = self.save_count;
        self.save_count += 1;
        if self.track {
            self.stack.push((self.matrix, self.clip));
        }
        self.data.push(op::SAVE);
        count
    }

    pub fn restore(&mut self) {
        if self.save_count <= 1 {
            return;
        }
        self.save_count -= 1;
        if let Some((m, c)) = self.stack.pop() {
            self.matrix = m;
            self.clip = c;
        }
        self.data.push(op::RESTORE);
    }

    pub fn restore_to_count(&mut self, count: i32) {
        let count = count.max(1);
        if self.save_count <= count {
            return;
        }
        while self.save_count > count {
            if let Some((m, c)) = self.stack.pop() {
                self.matrix = m;
                self.clip = c;
            }
            self.save_count -= 1;
        }
        self.add(&[op::RESTORE_TO_COUNT, count as f32]);
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        if self.track {
            let m = &mut self.matrix;
            m[2] = m[0] * dx + (m[1] * dy + m[2]);
            m[5] = m[3] * dx + (m[4] * dy + m[5]);
        }
        self.add(&[op::TRANSLATE, dx, dy]);
    }

    pub fn scale(&mut self, sx: f32, sy: f32) {
        if sx == 1.0 && sy == 1.0 {
            return;
        }
        if self.track {
            let m = &mut self.matrix;
            m[0] *= sx;
            m[3] *= sx;
            m[6] *= sx;
            m[1] *= sy;
            m[4] *= sy;
            m[7] *= sy;
        }
        self.add(&[op::SCALE, sx, sy]);
    }

    /// Concat(ref SKMatrix): [scaleX skewX transX skewY scaleY transY persp0 persp1 persp2].
    pub fn concat(&mut self, m: &[f32; 9]) {
        if *m == IDENTITY {
            return;
        }
        if self.track {
            self.matrix = pre_concat(&self.matrix, m);
        }
        self.data.push(op::CONCAT);
        self.data.extend_from_slice(m);
    }

    pub fn clip_rect(&mut self, l: f32, t: f32, r: f32, b: f32) {
        // SKClipOperation.Intersect (1), antialias false: the device clip is the mapped rect, rounded
        self.add(&[op::CLIP_RECT, l, t, r, b, 1.0, 0.0]);
        if !self.track {
            return;
        }
        let d = map_rect(&self.matrix, [l, t, r, b]);
        let ri = [round_to_int(d[0]), round_to_int(d[1]), round_to_int(d[2]), round_to_int(d[3])];
        let c = self.clip;
        let (nl, nt, nr, nb) = (c[0].max(ri[0]), c[1].max(ri[1]), c[2].min(ri[2]), c[3].min(ri[3]));
        self.clip = if nl < nr && nt < nb { [nl, nt, nr, nb] } else { [0, 0, 0, 0] };
    }

    /// SKCanvas.LocalClipBounds: the device clip outset by 1, mapped back to local space (empty when the clip is
    /// empty or the matrix has no inverse).
    pub fn local_clip_bounds(&self) -> [f32; 4] {
        debug_assert!(self.track, "the canvas matrix is tracked only while a gradient paint is alive");
        let c = self.clip;
        if c[0] >= c[2] || c[1] >= c[3] {
            return [0.0; 4];
        }
        match invert(&self.matrix) {
            None => [0.0; 4],
            Some(inv) => map_rect(&inv, [(c[0] - 1) as f32, (c[1] - 1) as f32, (c[2] + 1) as f32, (c[3] + 1) as f32]),
        }
    }

    pub fn clear(&mut self, c: Color) {
        self.add(&[op::CLEAR, c.r as f32, c.g as f32, c.b as f32, c.a as f32]);
    }

    /// SkiaSharpDrawingContext.OnBeginDraw: an opaque background clears the canvas; any other is drawn over the
    /// device clip with a fill paint of its color and the ClearBlendMode (SrcIn), not antialiased.
    pub fn background(&mut self, c: Color) {
        if c.a == 255 {
            self.clear(c);
            return;
        }
        self.add(&[
            op::PAINT,
            0.0, // fill
            c.r as f32,
            c.g as f32,
            c.b as f32,
            c.a as f32,
            0.0, // stroke width
            0.0, // cap
            0.0, // join
            4.0, // miter
            0.0, // antialias
            5.0, // SKBlendMode.SrcIn
            -1.0,
            -1.0,
            -1.0,
            -1.0,
            0.0, // dither
        ]);
        // a paint state the recorder never writes again (its blend mode): the next paint is always written
        self.last_paint = None;
        let d = self.device;
        self.add(&[op::DRAW_RECT, d[0] as f32, d[1] as f32, d[2] as f32, d[3] as f32]);
    }

    // ---------------------------------------------------------------- paint and resources

    pub fn use_paint(&mut self, p: &PaintState) {
        if self.last_paint.as_ref() == Some(p) {
            return;
        }
        self.last_paint = Some(*p);
        let c = p.color;
        self.add(&[
            op::PAINT,
            p.style as f32,
            c.r as f32,
            c.g as f32,
            c.b as f32,
            c.a as f32,
            p.stroke_width,
            p.cap as f32,
            p.join as f32,
            p.miter,
            if p.antialias { 1.0 } else { 0.0 },
            3.0, // SKBlendMode.SrcOver
            p.shader as f32,
            p.color_filter as f32,
            p.image_filter as f32,
            p.path_effect as f32,
            0.0, // dither
        ]);
    }

    fn typeface(&mut self, tf: &crate::text::Typeface) -> u32 {
        if let Some(&id) = self.typefaces.get(&tf.id) {
            return id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.typefaces.insert(tf.id, id);
        // the origin (Default 0, FromFamilyName 1), the request (the default's is weight 400, width 5, upright, no
        // codepoint, no name; FromFamilyName asks for the style it resolves to, no codepoint), then the resolved style
        match &tf.request {
            None => {
                self.add(&[op::TYPEFACE, id as f32, 0.0, 400.0, 5.0, 0.0, 0.0]);
                self.add_text(&[]);
            }
            Some(name) => {
                self.add(&[
                    op::TYPEFACE,
                    id as f32,
                    tf.origin as f32,
                    tf.weight as f32,
                    tf.width as f32,
                    tf.slant as f32,
                    0.0,
                ]);
                let n: Vec<u16> = name.encode_utf16().collect();
                self.add_text(&n);
            }
        }
        self.add(&[tf.weight as f32, tf.width as f32, tf.slant as f32]);
        let fam: Vec<u16> = tf.family.encode_utf16().collect();
        self.add_text(&fam);
        id
    }

    /// The font of a text blob: the FontBuilder's SKFont (size, scale 1, skew 0, SubpixelAntialias, Normal
    /// hinting, BaselineSnap).
    pub fn font(&mut self, tf: &crate::text::Typeface, size: f32) -> u32 {
        self.font_with(tf, size, 2, FONT_BASELINE_SNAP)
    }

    /// A font with its edging (SKFontEdging: 0 alias, 1 antialias, 2 subpixel) and flags (BUFFER.md, FontFlags);
    /// scale 1, skew 0, Normal hinting.
    pub fn font_with(&mut self, tf: &crate::text::Typeface, size: f32, edging: u8, flags: u8) -> u32 {
        let tfid = self.typeface(tf);
        let key = (size.to_bits(), tfid, edging, flags);
        if let Some(i) = self.fonts.iter().position(|k| *k == key) {
            return self.font_ids[i];
        }
        let id = self.next_id;
        self.next_id += 1;
        self.fonts.push(key);
        self.font_ids.push(id);
        self.add(&[op::FONT, id as f32, tfid as f32, size, 1.0, 0.0, edging as f32, 2.0, flags as f32]);
        id
    }

    /// The legacy canvas.DrawText(string, x, y, paint): the paint's font (written first), the text at the baseline.
    pub fn draw_text(&mut self, p: &PaintState, x: f32, y: f32, font: u32, text: &[u16]) {
        self.use_paint(p);
        self.add(&[op::DRAW_TEXT, x, y, font as f32]);
        self.add_text(text);
    }

    /// A path that changed since it was last written (a VectorGeometry's path is reset every draw): a new id.
    pub fn path(&mut self, commands: &[f32]) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.add(&[op::PATH, id as f32, 0.0, commands.len() as f32]);
        self.data.extend_from_slice(commands);
        id
    }

    /// A path written in place (no command buffer): `begin_path`, its commands with `path_commands`, then
    /// `end_path` with what `begin_path` returned. The floats are those `path` writes.
    pub fn begin_path(&mut self) -> usize {
        self.add(&[op::PATH, self.next_id as f32, 0.0, 0.0]);
        self.next_id += 1;
        self.data.len()
    }

    #[inline]
    pub fn path_commands(&mut self, commands: &[f32]) {
        self.data.extend_from_slice(commands);
    }

    /// Ends a path `begin_path` started; returns its id.
    pub fn end_path(&mut self, start: usize) -> u32 {
        self.data[start - 1] = (self.data.len() - start) as f32;
        self.data[start - 3] as u32
    }

    /// A path that never changes (StarGeometry's static SKPath): written once per frame.
    pub fn static_path(&mut self, key: u64, commands: &[f32]) -> u32 {
        if let Some(&id) = self.static_paths.get(&key) {
            return id;
        }
        let id = self.path(commands);
        self.static_paths.insert(key, id);
        id
    }

    /// SKShader.CreateLinearGradient: defined once per frame by the shader object (`key`, unique per shader).
    pub fn linear_gradient(&mut self, key: u32, start: (f32, f32), end: (f32, f32), colors: &[Color], tile: u8) -> i32 {
        if let Some(&id) = self.objects.get(&key) {
            return id as i32;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.objects.insert(key, id);
        self.add(&[op::LINEAR_GRADIENT, id as f32, start.0, start.1, end.0, end.1, tile as f32, colors.len() as f32]);
        for c in colors {
            self.add(&[c.r as f32, c.g as f32, c.b as f32, c.a as f32]);
        }
        self.data.push(0.0); // no positions
        id as i32
    }

    /// SKShader.CreateRadialGradient (no positions): defined once per frame by the shader object (`key`).
    pub fn radial_gradient(&mut self, key: u32, center: (f32, f32), radius: f32, colors: &[Color], tile: u8) -> i32 {
        if let Some(&id) = self.objects.get(&key) {
            return id as i32;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.objects.insert(key, id);
        self.add(&[op::RADIAL_GRADIENT, id as f32, center.0, center.1, radius, tile as f32, colors.len() as f32]);
        for c in colors {
            self.add(&[c.r as f32, c.g as f32, c.b as f32, c.a as f32]);
        }
        self.data.push(0.0); // no positions
        id as i32
    }

    /// SKColorFilter.CreateBlendMode, by the filter object (`key`).
    pub fn blend_color_filter(&mut self, key: u32, c: Color, mode: u8) -> i32 {
        if let Some(&id) = self.objects.get(&key) {
            return id as i32;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.objects.insert(key, id);
        self.add(&[op::BLEND_COLOR_FILTER, id as f32, c.r as f32, c.g as f32, c.b as f32, c.a as f32, mode as f32]);
        id as i32
    }

    /// SKImageFilter.CreateDropShadow (no input), by the filter object (`key`).
    pub fn drop_shadow(&mut self, key: u32, dx: f32, dy: f32, sx: f32, sy: f32, c: Color) -> i32 {
        if let Some(&id) = self.objects.get(&key) {
            return id as i32;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.objects.insert(key, id);
        self.add(&[
            op::DROP_SHADOW_FILTER,
            id as f32,
            dx,
            dy,
            sx,
            sy,
            c.r as f32,
            c.g as f32,
            c.b as f32,
            c.a as f32,
            -1.0,
        ]);
        id as i32
    }

    /// The native dash effect of a paint (SKPathEffect.CreateDash): defined once per frame, at its first use, and
    /// identified by its owner (`key`: a SkiaPaint keeps one native effect for its PathEffect).
    pub fn dash_effect(&mut self, key: u32, intervals: &[f32], phase: f32) -> i32 {
        if let Some(&id) = self.effects.get(&key) {
            return id as i32;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.effects.insert(key, id);
        self.add(&[op::DASH_EFFECT, id as f32, intervals.len() as f32]);
        self.data.extend_from_slice(intervals);
        self.data.push(phase);
        id as i32
    }

    // ---------------------------------------------------------------- draws

    pub fn draw_line(&mut self, p: &PaintState, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.use_paint(p);
        self.add(&[op::DRAW_LINE, x0, y0, x1, y1]);
    }

    pub fn draw_circle(&mut self, p: &PaintState, cx: f32, cy: f32, r: f32) {
        self.use_paint(p);
        self.add(&[op::DRAW_CIRCLE, cx, cy, r]);
    }

    pub fn draw_rect(&mut self, p: &PaintState, l: f32, t: f32, r: f32, b: f32) {
        self.use_paint(p);
        self.add(&[op::DRAW_RECT, l, t, r, b]);
    }

    pub fn draw_round_rect(&mut self, p: &PaintState, l: f32, t: f32, r: f32, b: f32, rx: f32, ry: f32) {
        self.use_paint(p);
        self.add(&[op::DRAW_ROUND_RECT, l, t, r, b, rx, ry]);
    }

    pub fn draw_oval(&mut self, p: &PaintState, l: f32, t: f32, r: f32, b: f32) {
        self.use_paint(p);
        self.add(&[op::DRAW_OVAL, l, t, r, b]);
    }

    pub fn draw_path(&mut self, p: &PaintState, id: u32) {
        self.use_paint(p);
        self.add(&[op::DRAW_PATH, id as f32]);
    }

    pub fn draw_text_blob(
        &mut self,
        p: &PaintState,
        x: f32,
        y: f32,
        font: u32,
        glyphs: &[u16],
        positions: &[f32],
        text: &[u16],
    ) {
        self.use_paint(p);
        self.add(&[op::DRAW_TEXT_BLOB, x, y, font as f32, glyphs.len() as f32]);
        self.data.extend(glyphs.iter().map(|&g| g as f32));
        self.data.extend_from_slice(positions);
        self.add_text(text);
    }
}
