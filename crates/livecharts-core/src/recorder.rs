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
    pub const DASH_EFFECT: f32 = 36.0;
    pub const TYPEFACE: f32 = 38.0;
    pub const FONT: f32 = 39.0;
    pub const PATH: f32 = 40.0;
    pub const DRAW_RECT: f32 = 50.0;
    pub const DRAW_ROUND_RECT: f32 = 51.0;
    pub const DRAW_CIRCLE: f32 = 53.0;
    pub const DRAW_LINE: f32 = 54.0;
    pub const DRAW_PATH: f32 = 55.0;
    pub const DRAW_TEXT_BLOB: f32 = 56.0;
}

pub mod verb {
    pub const MOVE: f32 = 1.0;
    pub const LINE: f32 = 2.0;
    pub const CUBIC: f32 = 5.0;
    pub const ARC_TO_OVAL: f32 = 7.0;
    pub const CLOSE: f32 = 6.0;
    pub const SVG: f32 = 14.0;
}

pub const BUFFER_VERSION: f32 = 2.0;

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
    fonts: Vec<(u32, u32)>, // (size bits, typeface) per id, linear: a frame has a handful
    font_ids: Vec<u32>,
    static_paths: FastMap<u32, u32>,
    effects: FastMap<u32, u32>,
    save_count: i32,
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
            save_count: 1,
        }
    }
}

impl Recorder {
    /// CommandBuffer.Reset + new SKCanvas(buffer, w, h).
    pub fn reset(&mut self, width: i32, height: i32) {
        self.data.clear();
        self.last_paint = None;
        self.next_id = 0;
        self.typefaces.clear();
        self.fonts.clear();
        self.font_ids.clear();
        self.static_paths.clear();
        self.effects.clear();
        self.save_count = 1;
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
        self.data.push(op::SAVE);
        count
    }

    pub fn restore(&mut self) {
        if self.save_count <= 1 {
            return;
        }
        self.save_count -= 1;
        self.data.push(op::RESTORE);
    }

    pub fn restore_to_count(&mut self, count: i32) {
        let count = count.max(1);
        if self.save_count <= count {
            return;
        }
        self.save_count = count;
        self.add(&[op::RESTORE_TO_COUNT, count as f32]);
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.add(&[op::TRANSLATE, dx, dy]);
    }

    pub fn scale(&mut self, sx: f32, sy: f32) {
        if sx == 1.0 && sy == 1.0 {
            return;
        }
        self.add(&[op::SCALE, sx, sy]);
    }

    /// Concat(ref SKMatrix): [scaleX skewX transX skewY scaleY transY persp0 persp1 persp2].
    pub fn concat(&mut self, m: &[f32; 9]) {
        if *m == [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
            return;
        }
        self.data.push(op::CONCAT);
        self.data.extend_from_slice(m);
    }

    pub fn clip_rect(&mut self, l: f32, t: f32, r: f32, b: f32) {
        // SKClipOperation.Intersect (1), antialias false
        self.add(&[op::CLIP_RECT, l, t, r, b, 1.0, 0.0]);
    }

    pub fn clear(&mut self, c: Color) {
        self.add(&[op::CLEAR, c.r as f32, c.g as f32, c.b as f32, c.a as f32]);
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
            -1.0,
            -1.0,
            -1.0,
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
        let tfid = self.typeface(tf);
        let key = (size.to_bits(), tfid);
        if let Some(i) = self.fonts.iter().position(|k| *k == key) {
            return self.font_ids[i];
        }
        let id = self.next_id;
        self.next_id += 1;
        self.fonts.push(key);
        self.font_ids.push(id);
        self.add(&[op::FONT, id as f32, tfid as f32, size, 1.0, 0.0, 2.0, 2.0, 8.0]);
        id
    }

    /// A path that changed since it was last written (a VectorGeometry's path is reset every draw): a new id.
    pub fn path(&mut self, commands: &[f32]) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.add(&[op::PATH, id as f32, 0.0, commands.len() as f32]);
        self.data.extend_from_slice(commands);
        id
    }

    /// A path that never changes (StarGeometry's static SKPath): written once per frame.
    pub fn static_path(&mut self, key: u32, commands: &[f32]) -> u32 {
        if let Some(&id) = self.static_paths.get(&key) {
            return id;
        }
        let id = self.path(commands);
        self.static_paths.insert(key, id);
        id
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
