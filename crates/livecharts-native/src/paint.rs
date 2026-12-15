//! Native painting (feature "skia"): each chart's pixels, painted from its latest frame by the Skia painter
//! (crates/livecharts-skia) with the library's Open Sans, and their PNG encoding.

use crate::edge::{ChartEdge, Fail, R};
use crate::ffi::*;
use livecharts_skia::skia_safe;
use skia_safe::{AlphaType, Canvas, Color, ColorType, ImageInfo};

/// A chart's pixels: premultiplied, 4 bytes per pixel, in the init's pixel format. Reallocated only when the pixel
/// size changes (lvc_chart_pixels' pointer stays valid until then).
#[derive(Default)]
pub struct Pixels {
    pub data: Vec<u8>,
    pub width: i32,
    pub height: i32,
    /// The frame version and scale they show (None before the first paint).
    pub shows: Option<(u64, f32)>,
}

/// The Skia color type of a pixel format (LVC_PIXEL_NATIVE: Skia's kN32), and the format it is.
pub fn color_type(format: i32) -> (ColorType, i32) {
    match format {
        LVC_PIXEL_BGRA => (ColorType::BGRA8888, LVC_PIXEL_BGRA),
        LVC_PIXEL_RGBA => (ColorType::RGBA8888, LVC_PIXEL_RGBA),
        _ => match ColorType::N32 {
            ColorType::RGBA8888 => (ColorType::RGBA8888, LVC_PIXEL_RGBA),
            _ => (ColorType::BGRA8888, LVC_PIXEL_BGRA),
        },
    }
}

/// Paints the chart's latest frame when its pixels do not show it yet (a new frame, pixel size or scale); returns
/// whether they changed. No frame yet: nothing (no pixels).
pub fn paint(c: &mut ChartEdge, fonts: &livecharts_skia::Fonts, format: i32) -> R<bool> {
    if c.version == 0 {
        return Ok(false);
    }
    let (w, h) = crate::edge::check_size(c.width, c.height, c.scale)?;
    let p = &mut c.pixels;
    if p.shows == Some((c.version, c.scale)) && p.width == w && p.height == h {
        return Ok(false);
    }
    let t = std::time::Instant::now();
    if p.width != w || p.height != h || p.data.is_empty() {
        p.data = vec![0u8; w as usize * h as usize * 4];
        p.width = w;
        p.height = h;
    }
    let info = ImageInfo::new((w, h), color_type(format).0, AlphaType::Premul, None);
    let stride = w as usize * 4;
    let canvas = Canvas::from_raster_direct(&info, &mut p.data, stride, None)
        .ok_or_else(|| Fail::new(LVC_ERR_INTERNAL, "Skia could not make a canvas on the chart's pixels"))?;
    canvas.clear(Color::TRANSPARENT);
    canvas.scale((c.scale, c.scale));
    let r = livecharts_skia::paint(&canvas, &c.frame, fonts);
    drop(canvas);
    r.map_err(|e| Fail::new(LVC_ERR_INTERNAL, format!("the painter failed: {e}")))?;
    p.shows = Some((c.version, c.scale));
    c.paints += 1;
    c.paint_ms = t.elapsed().as_secs_f64() * 1000.0;
    Ok(true)
}

/// The pixels as a PNG (unpremultiplied RGBA, Skia's encoder). LVC_ERR_NOT_READY before the first paint.
pub fn png(c: &mut ChartEdge, format: i32) -> R<Vec<u8>> {
    let p = &mut c.pixels;
    if p.shows.is_none() {
        return Err(Fail::new(LVC_ERR_NOT_READY, "the chart has not been painted yet (lvc_chart_paint)"));
    }
    let info = ImageInfo::new((p.width, p.height), color_type(format).0, AlphaType::Premul, None);
    let pixmap = skia_safe::Pixmap::new(&info, &mut p.data, p.width as usize * 4)
        .ok_or_else(|| Fail::new(LVC_ERR_INTERNAL, "Skia could not read the chart's pixels"))?;
    let data = skia_safe::png_encoder::encode_pixmap(&pixmap, &Default::default())
        .ok_or_else(|| Fail::new(LVC_ERR_INTERNAL, "Skia could not encode the PNG"))?;
    Ok(data.as_bytes().to_vec())
}
