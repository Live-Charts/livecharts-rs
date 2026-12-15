//! A buffer v2 painter (spec/BUFFER.md) on Skia, through the skia-safe crate: the native library's painter
//! (crates/livecharts-native, feature "skia"). A port of the oracle's `BufferPainter` (oracle/Shim/Painter): every op
//! is the Skia call the recorded SkiaSharpView made, with the same arguments, so the pixels are Skia's own rendering of
//! that call. Resources are rebuilt with the same factory calls; typefaces are the font files the text was measured
//! with (as the oracle's `Png` painter: [`Fonts`], every family resolving to one of four faces by weight and slant);
//! the frames' glyph ids are code points (the engine's text backend has no glyph tables), mapped through the
//! typeface before drawing.
//!
//! The oracle paints with SkiaSharp 2.88.9 (Skia m88); skia-safe brings a newer Skia, so anti-aliasing and glyph
//! rasterization can differ in the last bits of edge pixels (the painter smoke test reports the differences).

/// The skia-safe crate this painter is built on (its users encode the pixels with it).
pub use skia_safe;

use skia_safe::canvas::PointMode;
use skia_safe::path_builder::ArcSize;
use skia_safe::{
    color_filters, font, image_filters, BlendMode, Canvas, ClipOp, Color, ColorFilter, Data, Font, FontHinting,
    FontMgr, ImageFilter, Matrix, Paint, PaintStyle, Path, PathBuilder, PathDirection, PathEffect, PathFillType, Point,
    Rect, Shader, TextBlob, TextBlobBuilder, TileMode, Typeface, M44,
};

/// The four faces of one family (regular, bold, italic, bold italic), as the oracle's `FontFiles`.
pub struct Fonts {
    faces: [Typeface; 4],
}

impl Fonts {
    /// The faces from font files' bytes: regular, bold, italic, bold italic.
    pub fn from_data(files: [&[u8]; 4]) -> Result<Fonts, String> {
        let mgr = FontMgr::new();
        let face = |i: usize| {
            mgr.new_from_data(Data::new_copy(files[i]), None).ok_or_else(|| format!("font file {i} is not a font"))
        };
        Ok(Fonts { faces: [face(0)?, face(1)?, face(2)?, face(3)?] })
    }

    /// The face of a style: bold from weight 600, italic for any slant but upright (`FontFiles.Face`).
    pub fn typeface(&self, weight: i32, slant: i32) -> &Typeface {
        &self.faces[(if weight >= 600 { 1 } else { 0 }) + (if slant != 0 { 2 } else { 0 })]
    }
}

/// A frame's resources, by id (spec/BUFFER.md: one counter per frame).
enum Res {
    Shader(Shader),
    ColorFilter(ColorFilter),
    ImageFilter(ImageFilter),
    PathEffect(PathEffect),
    Typeface(Typeface),
    Font(Font),
    Path(Path),
    /// A factory returned no object (Skia rejects its arguments): painted as "none".
    Null,
}

/// Paints one frame (buffer v2 floats) on `canvas`. An unknown op or a truncated frame is an error (the canvas keeps
/// what was drawn before it).
pub fn paint(canvas: &Canvas, frame: &[f32], fonts: &Fonts) -> Result<(), String> {
    let mut resources: Vec<Option<Res>> = Vec::new();
    let mut paint = Paint::default();
    let mut r = Reader { data: frame, pos: 0 };
    while !r.end() {
        let op = r.int()?;
        match op {
            1 => {
                let version = r.int()?;
                if version != 2 {
                    return Err(format!("buffer version {version}, expected 2"));
                }
                r.skip(2)?;
            }
            2 => {
                canvas.save();
            }
            3 => {
                canvas.restore();
            }
            4 => {
                canvas.restore_to_count(r.int()?.max(0) as usize);
            }
            5 => {
                canvas.translate((r.f()?, r.f()?));
            }
            6 => {
                canvas.scale((r.f()?, r.f()?));
            }
            7 => {
                canvas.concat(&r.matrix()?);
            }
            8 => {
                canvas.set_matrix(&M44::from(r.matrix()?));
            }
            9 => {
                canvas.rotate(r.f()?, None);
            }
            10 => {
                let rect = r.rect()?;
                let op = clip_op(r.int()?);
                canvas.clip_rect(rect, op, r.bool()?);
            }
            11 => {
                let id = r.int()?;
                let op = clip_op(r.int()?);
                let aa = r.bool()?;
                if let Some(Res::Path(p)) = get(&resources, id)? {
                    canvas.clip_path(p, op, aa);
                }
            }
            12 => {
                canvas.clear(r.color()?);
            }
            13 => {
                canvas.skew((r.f()?, r.f()?));
            }
            20 => {
                paint.set_style(match r.int()? {
                    1 => PaintStyle::Stroke,
                    2 => PaintStyle::StrokeAndFill,
                    _ => PaintStyle::Fill,
                });
                paint.set_color(r.color()?);
                paint.set_stroke_width(r.f()?);
                paint.set_stroke_cap(match r.int()? {
                    1 => skia_safe::paint::Cap::Round,
                    2 => skia_safe::paint::Cap::Square,
                    _ => skia_safe::paint::Cap::Butt,
                });
                paint.set_stroke_join(match r.int()? {
                    1 => skia_safe::paint::Join::Round,
                    2 => skia_safe::paint::Join::Bevel,
                    _ => skia_safe::paint::Join::Miter,
                });
                paint.set_stroke_miter(r.f()?);
                paint.set_anti_alias(r.bool()?);
                paint.set_blend_mode(blend_mode(r.int()?));
                let (shader, color_filter, image_filter, path_effect) = (r.int()?, r.int()?, r.int()?, r.int()?);
                paint.set_shader(match get(&resources, shader)? {
                    Some(Res::Shader(s)) => Some(s.clone()),
                    _ => None,
                });
                paint.set_color_filter(match get(&resources, color_filter)? {
                    Some(Res::ColorFilter(f)) => Some(f.clone()),
                    _ => None,
                });
                paint.set_image_filter(match get(&resources, image_filter)? {
                    Some(Res::ImageFilter(f)) => Some(f.clone()),
                    _ => None,
                });
                paint.set_path_effect(match get(&resources, path_effect)? {
                    Some(Res::PathEffect(e)) => Some(e.clone()),
                    _ => None,
                });
                paint.set_dither(r.bool()?);
            }
            30 | 31 => {
                let id = r.int()?;
                let shader = if op == 30 {
                    let (start, end) = (r.point()?, r.point()?);
                    let mode = tile_mode(r.int()?);
                    let (colors, pos) = r.stops()?;
                    gradient(Some((start, end)), None, &colors, pos.as_deref(), mode)
                } else {
                    let (center, radius) = (r.point()?, r.f()?);
                    let mode = tile_mode(r.int()?);
                    let (colors, pos) = r.stops()?;
                    gradient(None, Some((center, radius)), &colors, pos.as_deref(), mode)
                };
                set(&mut resources, id, shader.map(Res::Shader))?;
            }
            32 => {
                let id = r.int()?;
                let color = r.color()?;
                let f = color_filters::blend(color, blend_mode(r.int()?));
                set(&mut resources, id, f.map(Res::ColorFilter))?;
            }
            33 | 41 => {
                let id = r.int()?;
                let (dx, dy, sx, sy) = (r.f()?, r.f()?, r.f()?, r.f()?);
                let color = r.color()?;
                let input = image_filter(&resources, r.int()?)?;
                let f = if op == 33 {
                    image_filters::drop_shadow((dx, dy), (sx, sy), color, None, input, None)
                } else {
                    image_filters::drop_shadow_only((dx, dy), (sx, sy), color, None, input, None)
                };
                set(&mut resources, id, f.map(Res::ImageFilter))?;
            }
            34 => {
                let id = r.int()?;
                let (sx, sy) = (r.f()?, r.f()?);
                let input = image_filter(&resources, r.int()?)?;
                let f = image_filters::blur((sx, sy), None, input, None);
                set(&mut resources, id, f.map(Res::ImageFilter))?;
            }
            35 => {
                let id = r.int()?;
                let n = r.count()?;
                let mut inputs = Vec::with_capacity(n);
                for _ in 0..n {
                    inputs.push(image_filter(&resources, r.int()?)?);
                }
                set(&mut resources, id, image_filters::merge(inputs, None).map(Res::ImageFilter))?;
            }
            36 => {
                let id = r.int()?;
                let n = r.count()?;
                let mut intervals = Vec::with_capacity(n);
                for _ in 0..n {
                    intervals.push(r.f()?);
                }
                let e = PathEffect::dash(&intervals, r.f()?);
                set(&mut resources, id, e.map(Res::PathEffect))?;
            }
            37 => {
                let id = r.int()?;
                set(&mut resources, id, PathEffect::corner_path(r.f()?).map(Res::PathEffect))?;
            }
            38 => {
                // origin, requested weight, width, slant, code point and name; then what it resolved to. Every
                // family is the font files' (the oracle's Png painter resolves the same way).
                let id = r.int()?;
                let _origin = r.int()?;
                let (weight, _width, slant, _codepoint) = (r.int()?, r.int()?, r.int()?, r.int()?);
                r.text()?;
                r.skip(3)?;
                r.text()?;
                set(&mut resources, id, Some(Res::Typeface(fonts.typeface(weight, slant).clone())))?;
            }
            39 => {
                let id = r.int()?;
                let typeface = match get(&resources, r.int()?)? {
                    Some(Res::Typeface(t)) => t.clone(),
                    _ => fonts.typeface(400, 0).clone(),
                };
                let (size, scale_x, skew_x) = (r.f()?, r.f()?, r.f()?);
                let mut f = Font::from_typeface(typeface, size);
                f.set_scale_x(scale_x);
                f.set_skew_x(skew_x);
                f.set_edging(match r.int()? {
                    0 => font::Edging::Alias,
                    2 => font::Edging::SubpixelAntiAlias,
                    _ => font::Edging::AntiAlias,
                });
                f.set_hinting(match r.int()? {
                    0 => FontHinting::None,
                    1 => FontHinting::Slight,
                    3 => FontHinting::Full,
                    _ => FontHinting::Normal,
                });
                let flags = r.int()?;
                f.set_subpixel(flags & 1 != 0);
                f.set_linear_metrics(flags & 2 != 0);
                f.set_embolden(flags & 4 != 0);
                f.set_baseline_snap(flags & 8 != 0);
                f.set_force_auto_hinting(flags & 16 != 0);
                f.set_embedded_bitmaps(flags & 32 != 0);
                set(&mut resources, id, Some(Res::Font(f)))?;
            }
            40 => {
                let id = r.int()?;
                let fill = match r.int()? {
                    1 => PathFillType::EvenOdd,
                    2 => PathFillType::InverseWinding,
                    3 => PathFillType::InverseEvenOdd,
                    _ => PathFillType::Winding,
                };
                let count = r.count()?;
                let verbs = r.slice(count)?;
                let path = read_path(verbs)?.with_fill_type(fill);
                set(&mut resources, id, Some(Res::Path(path)))?;
            }
            50 => {
                canvas.draw_rect(r.rect()?, &paint);
            }
            51 => {
                let rect = r.rect()?;
                canvas.draw_round_rect(rect, r.f()?, r.f()?, &paint);
            }
            52 => {
                canvas.draw_oval(r.rect()?, &paint);
            }
            53 => {
                let c = r.point()?;
                canvas.draw_circle(c, r.f()?, &paint);
            }
            54 => {
                let (a, b) = (r.point()?, r.point()?);
                canvas.draw_line(a, b, &paint);
            }
            55 => {
                if let Some(Res::Path(p)) = get(&resources, r.int()?)? {
                    canvas.draw_path(p, &paint);
                }
            }
            58 => {
                canvas.draw_paint(&paint);
            }
            59 => {
                let mode = match r.int()? {
                    1 => PointMode::Lines,
                    2 => PointMode::Polygon,
                    _ => PointMode::Points,
                };
                let n = r.count()?;
                let mut pts = Vec::with_capacity(n);
                for _ in 0..n {
                    pts.push(r.point()?);
                }
                canvas.draw_points(mode, &pts, &paint);
            }
            56 => {
                let (x, y) = (r.f()?, r.f()?);
                let font_id = r.int()?;
                let n = r.count()?;
                let glyphs = r.slice(n)?;
                let positions = r.slice(2 * n)?;
                r.text()?;
                let Some(Res::Font(f)) = get(&resources, font_id)? else { continue };
                if n == 0 {
                    continue;
                }
                let typeface = f.typeface();
                let mut builder = TextBlobBuilder::new();
                let (ids, pos) = builder.alloc_run_pos(f, n, None);
                for i in 0..n {
                    // the frames' glyphs are code points (GlyphsAreCodePoints)
                    ids[i] = typeface.unichar_to_glyph(glyphs[i] as u16 as i32);
                    pos[i] = Point::new(positions[2 * i], positions[2 * i + 1]);
                }
                if let Some(blob) = builder.make() {
                    canvas.draw_text_blob(&blob, (x, y), &paint);
                }
            }
            57 => {
                let (x, y) = (r.f()?, r.f()?);
                let font_id = r.int()?;
                let text = r.text()?;
                if let Some(Res::Font(f)) = get(&resources, font_id)? {
                    if let Some(blob) = TextBlob::from_str(&text, f) {
                        canvas.draw_text_blob(&blob, (x, y), &paint);
                    }
                }
            }
            _ => return Err(format!("unknown op {op} at {}", r.pos - 1)),
        }
    }
    Ok(())
}

/// SKShader.CreateLinearGradient (`linear`) or CreateRadialGradient (`radial`): skia-safe's SkColor overloads, the
/// factories SkiaSharp 2.88 calls (deprecated in skia-safe in favor of Color4f gradients, which they wrap).
#[allow(deprecated)]
fn gradient(
    linear: Option<(Point, Point)>,
    radial: Option<(Point, f32)>,
    colors: &[Color],
    pos: Option<&[f32]>,
    mode: TileMode,
) -> Option<Shader> {
    use skia_safe::gradient_shader;
    match (linear, radial) {
        (Some(points), _) => gradient_shader::linear(points, colors, pos, mode, None, None),
        (_, Some((center, radius))) => gradient_shader::radial(center, radius, colors, pos, mode, None, None),
        _ => None,
    }
}

fn get(resources: &[Option<Res>], id: i32) -> Result<Option<&Res>, String> {
    if id < 0 {
        return Ok(None);
    }
    match resources.get(id as usize) {
        Some(Some(Res::Null)) => Ok(None),
        Some(Some(r)) => Ok(Some(r)),
        _ => Err(format!("resource {id} used before its definition")),
    }
}

fn set(resources: &mut Vec<Option<Res>>, id: i32, r: Option<Res>) -> Result<(), String> {
    if !(0..1 << 24).contains(&id) {
        return Err(format!("resource id {id}"));
    }
    let i = id as usize;
    if resources.len() <= i {
        resources.resize_with(i + 1, || None);
    }
    resources[i] = Some(r.unwrap_or(Res::Null));
    Ok(())
}

fn image_filter(resources: &[Option<Res>], id: i32) -> Result<Option<ImageFilter>, String> {
    Ok(match get(resources, id)? {
        Some(Res::ImageFilter(f)) => Some(f.clone()),
        _ => None,
    })
}

/// SKClipOperation: 0 difference, 1 intersect.
fn clip_op(v: i32) -> ClipOp {
    if v == 0 {
        ClipOp::Difference
    } else {
        ClipOp::Intersect
    }
}

/// SKShaderTileMode: clamp, repeat, mirror, decal.
fn tile_mode(v: i32) -> TileMode {
    match v {
        1 => TileMode::Repeat,
        2 => TileMode::Mirror,
        3 => TileMode::Decal,
        _ => TileMode::Clamp,
    }
}

/// SKBlendMode's values (SkBlendMode's order).
fn blend_mode(v: i32) -> BlendMode {
    use BlendMode::*;
    const MODES: [BlendMode; 29] = [
        Clear, Src, Dst, SrcOver, DstOver, SrcIn, DstIn, SrcOut, DstOut, SrcATop, DstATop, Xor, Plus, Modulate, Screen,
        Overlay, Darken, Lighten, ColorDodge, ColorBurn, HardLight, SoftLight, Difference, Exclusion, Multiply, Hue,
        Saturation, Color, Luminosity,
    ];
    MODES.get(v as usize).copied().unwrap_or(SrcOver)
}

fn direction(v: i32) -> PathDirection {
    if v == 1 {
        PathDirection::CCW
    } else {
        PathDirection::CW
    }
}

/// Rebuilds a path from its recorded SkiaSharp calls (BufferPainter.ReadPath).
fn read_path(data: &[f32]) -> Result<Path, String> {
    let mut b = PathBuilder::new();
    let mut r = Reader { data, pos: 0 };
    let mut first = true;
    while !r.end() {
        match r.int()? {
            1 => {
                b.move_to(r.point()?);
            }
            2 => {
                b.line_to(r.point()?);
            }
            3 => {
                let (p1, p2) = (r.point()?, r.point()?);
                b.quad_to(p1, p2);
            }
            4 => {
                let (p1, p2) = (r.point()?, r.point()?);
                b.conic_to(p1, p2, r.f()?);
            }
            5 => {
                let (p1, p2, p3) = (r.point()?, r.point()?, r.point()?);
                b.cubic_to(p1, p2, p3);
            }
            6 => {
                b.close();
            }
            7 => {
                let oval = r.rect()?;
                let (start, sweep) = (r.f()?, r.f()?);
                b.arc_to(oval, start, sweep, r.bool()?);
            }
            8 => {
                let (p1, p2) = (r.point()?, r.point()?);
                b.arc_to_tangent(p1, p2, r.f()?);
            }
            9 => {
                let (rx, ry, rotation) = (r.f()?, r.f()?, r.f()?);
                let size = if r.int()? == 1 { ArcSize::Large } else { ArcSize::Small };
                let dir = direction(r.int()?);
                let xy = r.point()?;
                b.arc_to_radius((rx, ry), rotation, size, dir, xy);
            }
            10 => {
                let c = r.point()?;
                let radius = r.f()?;
                b.add_circle(c, radius, direction(r.int()?));
            }
            11 => {
                let rect = r.rect()?;
                b.add_rect(rect, direction(r.int()?), None);
            }
            12 => {
                let rect = r.rect()?;
                b.add_oval(rect, direction(r.int()?), None);
            }
            13 => {
                let rect = r.rect()?;
                let (rx, ry) = (r.f()?, r.f()?);
                let rr = skia_safe::RRect::new_rect_xy(rect, rx, ry);
                b.add_rrect(rr, direction(r.int()?), None);
            }
            14 => {
                let text = r.text()?;
                let parsed = Path::from_svg(&text).unwrap_or_default();
                if first && r.end() {
                    return Ok(parsed);
                }
                b.add_path(&parsed, None);
            }
            15 => {
                let rect = r.rect()?;
                let (start, sweep) = (r.f()?, r.f()?);
                b.add_arc(rect, start, sweep);
            }
            16 => {
                b.r_move_to(r.point()?);
            }
            17 => {
                b.r_line_to(r.point()?);
            }
            18 => {
                let (p1, p2, p3) = (r.point()?, r.point()?, r.point()?);
                b.r_cubic_to(p1, p2, p3);
            }
            19 => {
                let (p1, p2) = (r.point()?, r.point()?);
                b.r_quad_to(p1, p2);
            }
            20 => {
                b.reset();
            }
            v => return Err(format!("unknown path verb {v}")),
        }
        first = false;
    }
    Ok(b.detach())
}

/// Reads a frame's floats in order.
struct Reader<'a> {
    data: &'a [f32],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn end(&self) -> bool {
        self.pos >= self.data.len()
    }
    fn f(&mut self) -> Result<f32, String> {
        let v = *self.data.get(self.pos).ok_or("truncated frame")?;
        self.pos += 1;
        Ok(v)
    }
    fn int(&mut self) -> Result<i32, String> {
        Ok(self.f()? as i32)
    }
    fn count(&mut self) -> Result<usize, String> {
        let n = self.int()?;
        if n < 0 {
            return Err(format!("negative count {n}"));
        }
        Ok(n as usize)
    }
    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.f()? != 0.0)
    }
    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.slice(n).map(|_| ())
    }
    fn slice(&mut self, n: usize) -> Result<&'a [f32], String> {
        let s = self.data.get(self.pos..self.pos + n).ok_or("truncated frame")?;
        self.pos += n;
        Ok(s)
    }
    fn point(&mut self) -> Result<Point, String> {
        Ok(Point::new(self.f()?, self.f()?))
    }
    fn rect(&mut self) -> Result<Rect, String> {
        Ok(Rect::new(self.f()?, self.f()?, self.f()?, self.f()?))
    }
    /// r g b a, 0..255 each, as `new SKColor((byte)r, (byte)g, (byte)b, (byte)a)`.
    fn color(&mut self) -> Result<Color, String> {
        let (r, g, b, a) = (self.f()? as u8, self.f()? as u8, self.f()? as u8, self.f()? as u8);
        Ok(Color::from_argb(a, r, g, b))
    }
    fn matrix(&mut self) -> Result<Matrix, String> {
        let m = self.slice(9)?;
        Ok(Matrix::new_all(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8]))
    }
    /// A string: its length, then UTF-16 code units.
    fn text(&mut self) -> Result<String, String> {
        let n = self.count()?;
        let units: Vec<u16> = self.slice(n)?.iter().map(|&u| u as u16).collect();
        Ok(String::from_utf16_lossy(&units))
    }
    /// A gradient's stops: n, the colors, whether positions follow, the positions.
    fn stops(&mut self) -> Result<(Vec<Color>, Option<Vec<f32>>), String> {
        let n = self.count()?;
        let mut colors = Vec::with_capacity(n);
        for _ in 0..n {
            colors.push(self.color()?);
        }
        let pos = if self.bool()? { Some(self.slice(n)?.to_vec()) } else { None };
        Ok((colors, pos))
    }
}
