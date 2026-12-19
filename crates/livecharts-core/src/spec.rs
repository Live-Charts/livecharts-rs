//! The JSON spec (spec/SPEC.md), the subset the port runs: a cartesian chart (or a layout of them) with line, step
//! line, column, scatter and stacked (area, step area, column) series, a pie chart with pie series and solid
//! gauges ("gauge", "gaugeBackground"), or a polar chart with "polarLine" series and "polarAxis" angle and radius
//! axes, over numbers, ObservableValue, ObservablePoint, ObservablePolarPoint, WeightedPoint, DateTimePoint,
//! TimeSpanPoint or object models (with a mapping), "axis",
//! "dateTimeAxis", "timeSpanAxis" and "logarithmicAxis" axes, "section" sections, a "label" title, a draw margin
//! frame, "resources" and "defaults"; the update operations append / insert / remove / replace / clear / update /
//! set (on series and axes) / addSeries / removeSeries. Anything else is rejected with a message, so a spec never renders
//! differently in silence.

use crate::axis::{Axis, Labeler};
use crate::chart::{Chart, DrawMarginFrame, Title};
use crate::drawing::{DashEffect, Kind};
use crate::expr::{Expr, Val};
use crate::format::{TICKS_PER_DAY, TICKS_PER_MS, TICKS_PER_SECOND};
use crate::functions::Functions;
use crate::json::{self, Json};
use crate::legend::LegendPosition;
use crate::motion::{Color, Easing, Padding};
use crate::scene::{Arena, PaintId, Scene};
use crate::section::Section;
use crate::series::{
    Entity, EntityId, GeometrySvg, Item, Mapping, Model, ModelKind, PointAnimation, Series, SeriesKind,
};
use crate::template::{self, Template};
use crate::{Document, Engine};
use std::rc::Rc;

type R<T> = Result<T, String>;

/// What a spec id names in its chart.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Chart,
    Series(usize),
    XAxis(usize),
    YAxis(usize),
    /// A map's heat land series.
    MapSeries(usize),
    /// A visual element (VisualElements[i]).
    Visual(usize),
    /// A drawn element inside a visual element ("id" in its element template).
    Element(crate::scene::GeomId),
    /// A cartesian chart's section (Sections[i]).
    Section(usize),
}

fn num(v: &Json, what: &str) -> R<f64> {
    v.as_f64().ok_or_else(|| format!("'{what}' must be a number"))
}

/// A rotation: a number, or the sentinels "tangent" / "cotangent" (LiveCharts.TangentAngle / CotangentAngle).
fn rotation(v: &Json, what: &str) -> R<f64> {
    match v.as_str() {
        Some("tangent") => Ok(crate::polar::TANGENT_ANGLE as f64),
        Some("cotangent") => Ok(crate::polar::COTANGENT_ANGLE as f64),
        _ => num(v, what),
    }
}

fn boolean(v: &Json, what: &str) -> R<bool> {
    v.as_bool().ok_or_else(|| format!("'{what}' must be true or false"))
}

/// SKColor.Parse: #RGB, #ARGB, #RRGGBB, #AARRGGBB.
pub fn parse_color(s: &str) -> R<Color> {
    let h = s.trim().trim_start_matches('#');
    let d =
        |c: u8| -> R<u8> { (c as char).to_digit(16).map(|v| v as u8).ok_or_else(|| format!("'{s}' is not a color")) };
    let b = h.as_bytes();
    let byte = |i: usize| -> R<u8> { Ok(d(b[i])? * 16 + d(b[i + 1])?) };
    let dup = |i: usize| -> R<u8> { Ok(d(b[i])? * 17) };
    match b.len() {
        3 => Ok(Color::rgba(dup(0)?, dup(1)?, dup(2)?, 255)),
        4 => Ok(Color::rgba(dup(1)?, dup(2)?, dup(3)?, dup(0)?)),
        6 => Ok(Color::rgba(byte(0)?, byte(2)?, byte(4)?, 255)),
        8 => Ok(Color::rgba(byte(2)?, byte(4)?, byte(6)?, byte(0)?)),
        _ => Err(format!("'{s}' is not a color")),
    }
}

/// A paint value: null, a color string, or {"type": "solid", "color", "strokeThickness", "strokeCap",
/// "pathEffect", "fontFamily"} (the path effect a {"type": "dash", "array", "phase"}).
/// A paint of a drawn element template (Spec.Convert).
pub fn paint_value(sc: &mut Scene, v: &Json, style: u8) -> R<Option<PaintId>> {
    paint(sc, v, style, "paint")
}

/// A paint of the spec, created in the chart's scene.
fn paint(sc: &mut Scene, v: &Json, style: u8, what: &str) -> R<Option<PaintId>> {
    let mut gradient = None;
    let (color, thickness) = match v {
        Json::Null => return Ok(None),
        Json::Str(s) => (parse_color(s)?, 1.0),
        Json::Obj(_) => {
            let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("solid");
            let allowed: &[&str] = match kind {
                "solid" => &["type", "color", "strokeThickness", "strokeCap", "pathEffect", "fontFamily"],
                "linearGradient" => &["type", "stops", "start", "end", "strokeThickness", "strokeCap"],
                "radialGradient" => &["type", "stops", "center", "radius", "strokeThickness", "strokeCap"],
                _ => return Err(format!("'{what}': '{kind}' paints are not in the Rust port yet")),
            };
            for (k, _) in obj(v)? {
                if !allowed.contains(&k.as_str()) {
                    return Err(format!("'{what}': paint property '{k}' is not in the Rust port yet"));
                }
            }
            if kind == "linearGradient" || kind == "radialGradient" {
                let stops = v.get("stops").and_then(|x| x.as_arr()).ok_or("a gradient needs \"stops\"")?;
                let stops = stops
                    .iter()
                    .map(|c| c.as_str().ok_or_else(|| "a stop must be a color".to_string()).and_then(parse_color))
                    .collect::<R<Vec<Color>>>()?;
                let point = |key: &str, d: (f32, f32)| -> R<(f32, f32)> {
                    match v.get(key) {
                        None => Ok(d),
                        Some(p) => {
                            let a =
                                p.as_arr().filter(|a| a.len() == 2).ok_or_else(|| format!("'{key}' must be [x, y]"))?;
                            Ok((num(&a[0], key)? as f32, num(&a[1], key)? as f32))
                        }
                    }
                };
                gradient = Some(if kind == "linearGradient" {
                    crate::drawing::Gradient {
                        stops,
                        shape: crate::drawing::GradientShape::Linear {
                            start: point("start", (0.0, 0.5))?,
                            end: point("end", (1.0, 0.5))?,
                        },
                        tile: 0, // SKShaderTileMode.Clamp
                    }
                } else {
                    let radius = match v.get("radius") {
                        Some(r) => num(r, "radius")? as f32,
                        None => 0.5,
                    };
                    crate::drawing::Gradient {
                        stops,
                        shape: crate::drawing::GradientShape::Radial { center: point("center", (0.5, 0.5))?, radius },
                        tile: 0,
                    }
                });
            }
            let c = match v.get("color") {
                Some(Json::Str(s)) => parse_color(s)?,
                _ => Color::rgb(0, 0, 0),
            };
            let t = match v.get("strokeThickness") {
                Some(x) => num(x, "strokeThickness")? as f32,
                None => 1.0,
            };
            (c, t)
        }
        _ => return Err(format!("'{what}' must be a paint")),
    };
    let mut p = match gradient {
        None => crate::drawing::Paint::solid(color, thickness),
        Some(g) => {
            let mut p = match g.shape {
                crate::drawing::GradientShape::Linear { start, end } => {
                    crate::drawing::Paint::linear_gradient(g.stops, start, end, g.tile)
                }
                crate::drawing::GradientShape::Radial { center, radius } => {
                    crate::drawing::Paint::radial_gradient(g.stops, center, radius, g.tile)
                }
            };
            p.stroke_thickness.set(thickness, p.now, &p.transitions, &mut p.valid);
            p
        }
    };
    p.style = style;
    if let Some(cap) = v.get("strokeCap") {
        // SKStrokeCap (Enum.Parse, case-insensitive)
        p.stroke_cap = match cap.as_str().map(|c| c.to_ascii_lowercase()).as_deref() {
            Some("butt") => 0,
            Some("round") => 1,
            Some("square") => 2,
            _ => return Err("'strokeCap' must be butt, round or square".into()),
        };
    }
    match v.get("fontFamily") {
        None => {}
        // SkiaPaint.FontFamily: SKTypeface = null, or FromFamilyName(family, SKTypeface.Default.FontStyle)
        Some(Json::Null) => p.typeface = None,
        Some(Json::Str(family)) => {
            let d = sc.text.default_typeface();
            p.typeface = Some(sc.text.from_family_name(family, d.weight, d.width, d.slant));
        }
        Some(_) => return Err(format!("'{what}': 'fontFamily' must be a family name")),
    }
    match v.get("pathEffect") {
        None | Some(Json::Null) => {}
        Some(e) => {
            if e.get("type").and_then(|t| t.as_str()) != Some("dash") {
                return Err(format!("'{what}': only dash path effects are in the Rust port yet"));
            }
            for (k, _) in obj(e)? {
                if !["type", "array", "phase"].contains(&k.as_str()) {
                    return Err(format!("dash property '{k}' is not in the Rust port yet"));
                }
            }
            let arr = e.get("array").and_then(|a| a.as_arr()).ok_or("a dash needs an \"array\"")?;
            let intervals = arr.iter().map(|x| num(x, "array").map(|n| n as f32)).collect::<R<Vec<f32>>>()?;
            let phase = match e.get("phase") {
                Some(x) => num(x, "phase")? as f32,
                None => 0.0,
            };
            p.path_effect = Some(DashEffect { intervals, phase });
        }
    }
    Ok(Some(sc.add_paint(p)))
}

/// Spec.Resolve: a "$name" string is the value of the spec's "resources" entry (anywhere in the tree, as the
/// oracle resolves every value it converts).
fn resolve(v: &Json, res: &[(String, Json)]) -> Json {
    match v {
        Json::Str(s) if s.len() > 1 && s.starts_with('$') => {
            res.iter().find(|(k, _)| k == &s[1..]).map(|(_, r)| r.clone()).unwrap_or_else(|| v.clone())
        }
        Json::Arr(a) => Json::Arr(a.iter().map(|x| resolve(x, res)).collect()),
        Json::Obj(o) => Json::Obj(
            o.iter().map(|(k, x)| (k.clone(), if k == "resources" { x.clone() } else { resolve(x, res) })).collect(),
        ),
        _ => v.clone(),
    }
}

/// TimeSpan from a spec value: a number is milliseconds (TimeSpan.FromMilliseconds), a string is
/// TimeSpan.Parse (invariant): [-]d or [-][d.]hh:mm[:ss[.fffffff]].
fn time_span(v: &Json, what: &str) -> R<i64> {
    let bad = || format!("'{what}' must be a time span");
    match v {
        Json::Num(ms) => Ok((ms * TICKS_PER_MS as f64) as i64),
        Json::Str(s) => {
            let t = s.trim();
            let (neg, t) = match t.strip_prefix('-') {
                Some(r) => (true, r),
                None => (false, t),
            };
            let int = |x: &str| x.parse::<i64>().map_err(|_| bad());
            let ticks = if !t.contains(':') {
                int(t)? * TICKS_PER_DAY
            } else {
                let parts: Vec<&str> = t.split(':').collect();
                if parts.len() > 3 {
                    return Err(bad());
                }
                let (days, hours) = match parts[0].split_once('.') {
                    Some((d, h)) => (int(d)?, int(h)?),
                    None => (0, int(parts[0])?),
                };
                let minutes = int(parts[1])?;
                let (seconds, fraction) = match parts.get(2) {
                    None => (0, 0),
                    Some(sec) => match sec.split_once('.') {
                        Some((sv, f)) => {
                            if f.is_empty() || f.len() > 7 || !f.bytes().all(|c| c.is_ascii_digit()) {
                                return Err(bad());
                            }
                            (int(sv)?, int(f)? * 10i64.pow(7 - f.len() as u32))
                        }
                        None => (int(sec)?, 0),
                    },
                };
                if hours > 23 || minutes > 59 || seconds > 59 {
                    return Err(bad());
                }
                days * TICKS_PER_DAY + ((hours * 60 + minutes) * 60 + seconds) * TICKS_PER_SECOND + fraction
            };
            Ok(if neg { -ticks } else { ticks })
        }
        _ => Err(bad()),
    }
}

/// DateTime.Parse(s, InvariantCulture, RoundtripKind), the ISO forms: yyyy-MM-dd[THH:mm[:ss[.fffffff]]][Z].
fn date_time(v: &Json, what: &str) -> R<i64> {
    let bad = || format!("'{what}': only ISO dates (yyyy-MM-dd[THH:mm[:ss[.f]]][Z]) are in the Rust port yet");
    let s = v.as_str().ok_or_else(bad)?.trim();
    let s = s.strip_suffix('Z').unwrap_or(s);
    let (date, time) = match s.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let d: Vec<&str> = date.split('-').collect();
    if d.len() != 3 || d[0].len() != 4 {
        return Err(bad());
    }
    let n = |x: &str| x.parse::<i64>().map_err(|_| bad());
    let (y, m, day) = (n(d[0])?, n(d[1])?, n(d[2])?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || day < 1 || day > month_days[m as usize - 1] {
        return Err(bad());
    }
    // days from 0001-01-01
    let yy = y - 1;
    let mut days = yy * 365 + yy / 4 - yy / 100 + yy / 400;
    days += month_days[..m as usize - 1].iter().sum::<i64>() + day - 1;
    let mut ticks = days * TICKS_PER_DAY;
    if let Some(t) = time {
        let span = time_span(&Json::Str(t.to_string()), what).map_err(|_| bad())?;
        if !(0..TICKS_PER_DAY).contains(&span) || !t.contains(':') {
            return Err(bad());
        }
        ticks += span;
    }
    Ok(ticks)
}

/// A template value: a string or {"template": "..."}.
fn template_of(v: &Json, kind: template::Kind, what: &str, fx: &Functions) -> R<Rc<Template>> {
    let text = match v {
        Json::Str(s) => s.as_str(),
        Json::Obj(_) => {
            v.get("template").and_then(|t| t.as_str()).ok_or_else(|| format!("'{what}' must be a template"))?
        }
        _ => return Err(format!("'{what}' must be a template")),
    };
    Ok(Rc::new(Template::parse(text, kind, fx)?))
}

fn obj(v: &Json) -> R<&Vec<(String, Json)>> {
    match v {
        Json::Obj(o) => Ok(o),
        _ => Err("an object was expected".into()),
    }
}

fn padding(v: &Json) -> R<Padding> {
    match v {
        Json::Num(n) => Ok(Padding::all(*n as f32)),
        Json::Arr(a) if a.len() == 2 => {
            let (h, vv) = (num(&a[0], "padding")? as f32, num(&a[1], "padding")? as f32);
            Ok(Padding { l: h, t: vv, r: h, b: vv })
        }
        Json::Arr(a) if a.len() == 4 => Ok(Padding {
            l: num(&a[0], "padding")? as f32,
            t: num(&a[1], "padding")? as f32,
            r: num(&a[2], "padding")? as f32,
            b: num(&a[3], "padding")? as f32,
        }),
        _ => Err("'padding' must be a number or an array of 2 or 4".into()),
    }
}

const SKIP: [&str; 3] = ["$comment", "test", "type"];

/// An axis' "labels": the named labeler of the texts (null: none).
fn named_labeler(x: &Json) -> R<Option<Labeler>> {
    if x.is_null() {
        return Ok(None);
    }
    let arr = x.as_arr().ok_or("'labels' must be an array")?;
    Ok(Some(Labeler::Named(Rc::new(arr.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect()))))
}

/// An axis: "axis", or the scaled axes as the XAML classes build them (Ext.Axes.cs): "dateTimeAxis" (interval,
/// dateFormatter), "timeSpanAxis" (interval, timeFormatter), "logarithmicAxis" (logBase).
fn axis_from(sc: &mut Scene, v: &Json, fx: &Functions) -> R<Axis> {
    let mut a = Axis::new();
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("axis");
    match kind {
        "axis" => {}
        "dateTimeAxis" | "timeSpanAxis" => {
            let date = kind == "dateTimeAxis";
            let interval = match v.get("interval") {
                Some(i) => time_span(i, "interval")?,
                None if date => TICKS_PER_DAY,
                None => TICKS_PER_MS,
            };
            let (key, default, tk) = if date {
                ("dateFormatter", "{value:d}", template::Kind::Date)
            } else {
                ("timeFormatter", "{value:fff}ms", template::Kind::Span)
            };
            let formatter = match v.get(key) {
                Some(f) => template_of(f, tk, key, fx)?,
                None => Rc::new(Template::parse(default, tk, fx)?),
            };
            // DateTimeAxis / TimeSpanAxis: UnitWidth = MinStep = the interval's ticks
            a.unit_width = interval as f64;
            a.min_step = interval as f64;
            a.labeler = if date { Labeler::DateTime(formatter) } else { Labeler::TimeSpan(formatter) };
        }
        "logarithmicAxis" => {
            let base = match v.get("logBase") {
                Some(b) => num(b, "logBase")?,
                None => 10.0,
            };
            a.set_log_base(base);
        }
        _ => return Err(format!("axis type '{kind}' is not in the Rust port yet")),
    }
    let scaled_keys: &[&str] = match kind {
        "dateTimeAxis" => &["interval", "dateFormatter"],
        "timeSpanAxis" => &["interval", "timeFormatter"],
        "logarithmicAxis" => &["logBase"],
        _ => &[],
    };
    for (k, x) in obj(v)? {
        if SKIP.contains(&k.as_str()) || scaled_keys.contains(&k.as_str()) {
            continue;
        }
        if k == "id" {
            a.spec_id = x.as_str().map(String::from);
            continue;
        }
        axis_prop(sc, &mut a, k, x, fx)?;
    }
    Ok(a)
}

/// An axis property (Axis.<name>); the paints are replaced through SetPaintProperty (the old one is removed from the
/// canvas after the next measure).
fn axis_prop(sc: &mut Scene, a: &mut Axis, k: &str, x: &Json, fx: &Functions) -> R<()> {
    use crate::drawing::{STYLE_STROKE, STYLE_TEXT};
    let mut set_paint = |a: &mut Axis, which: fn(&mut Axis) -> &mut Option<PaintId>, style: u8| -> R<()> {
        let p = paint(sc, x, style, k)?;
        let mut deleting = std::mem::take(&mut a.deleting);
        Axis::replace_paint(which(a), p, &mut deleting);
        a.deleting = deleting;
        Ok(())
    };
    let key: &'static str = match k {
        "labels" => {
            a.labels = match named_labeler(x)? {
                Some(Labeler::Named(labels)) => Some(labels),
                _ => None,
            };
            "labels"
        }
        "labeler" => {
            a.labeler = if x.is_null() {
                Labeler::Default
            } else {
                Labeler::Template(template_of(x, template::Kind::Num, k, fx)?)
            };
            "labeler"
        }
        "name" => {
            a.name = x.as_str().map(String::from);
            "name"
        }
        "nameTextSize" => {
            a.name_text_size = num(x, k)?;
            "nameTextSize"
        }
        "namePadding" => {
            a.name_padding = padding(x)?;
            "namePadding"
        }
        "animationsSpeed" => {
            // TimeSpan?; GetAnimation takes (long)TotalMilliseconds
            a.animations_speed = if x.is_null() { None } else { Some(time_span(x, k)? / TICKS_PER_MS) };
            "animationsSpeed"
        }
        "position" => {
            a.position_start = match x.as_str().map(|p| p.to_ascii_lowercase()).as_deref() {
                Some("start") => true,
                Some("end") => false,
                _ => return Err("'position' must be start or end".into()),
            };
            "position"
        }
        "labelsRotation" => {
            a.labels_rotation = num(x, k)?;
            "labelsRotation"
        }
        "customSeparators" => {
            a.custom_separators = if x.is_null() {
                None
            } else {
                let arr = x.as_arr().ok_or("'customSeparators' must be an array")?;
                Some(arr.iter().map(|n| num(n, k)).collect::<R<Vec<f64>>>()?)
            };
            "customSeparators"
        }
        "namePaint" => {
            set_paint(a, |a| &mut a.name_paint, STYLE_TEXT)?;
            "namePaint"
        }
        "labelsPaint" => {
            set_paint(a, |a| &mut a.labels_paint, STYLE_TEXT)?;
            "labelsPaint"
        }
        "crosshairPaint" => {
            set_paint(a, |a| &mut a.crosshair_paint, STYLE_STROKE)?;
            "crosshairPaint"
        }
        "crosshairLabelsPaint" => {
            set_paint(a, |a| &mut a.crosshair_labels_paint, STYLE_TEXT)?;
            "crosshairLabelsPaint"
        }
        "crosshairLabelsBackground" => {
            a.crosshair_labels_background = match x {
                Json::Null => None,
                _ => Some(parse_color(x.as_str().ok_or("'crosshairLabelsBackground' must be a color")?)?),
            };
            "crosshairLabelsBackground"
        }
        "crosshairSnapEnabled" => {
            a.crosshair_snap_enabled = x.as_bool().ok_or("'crosshairSnapEnabled' must be a boolean")?;
            "crosshairSnapEnabled"
        }
        "separatorsPaint" => {
            set_paint(a, |a| &mut a.separators_paint, STYLE_STROKE)?;
            "separatorsPaint"
        }
        "subseparatorsPaint" => {
            set_paint(a, |a| &mut a.subseparators_paint, STYLE_STROKE)?;
            "subseparatorsPaint"
        }
        "ticksPaint" => {
            set_paint(a, |a| &mut a.ticks_paint, STYLE_STROKE)?;
            "ticksPaint"
        }
        "subticksPaint" => {
            set_paint(a, |a| &mut a.subticks_paint, STYLE_STROKE)?;
            "subticksPaint"
        }
        "zeroPaint" => {
            set_paint(a, |a| &mut a.zero_paint, STYLE_STROKE)?;
            "zeroPaint"
        }
        "subseparatorsCount" => {
            a.subseparators_count = num(x, k)? as i32;
            "subseparatorsCount"
        }
        "drawTicksPath" => {
            a.draw_ticks_path = boolean(x, k)?;
            "drawTicksPath"
        }
        "separatorsAtCenter" => {
            a.separators_at_center = boolean(x, k)?;
            "separatorsAtCenter"
        }
        "ticksAtCenter" => {
            a.ticks_at_center = boolean(x, k)?;
            "ticksAtCenter"
        }
        "showSeparatorLines" => {
            a.show_separator_lines = boolean(x, k)?;
            "showSeparatorLines"
        }
        "isVisible" => {
            a.is_visible = boolean(x, k)?;
            "isVisible"
        }
        "forceStepToMin" => {
            a.force_step_to_min = boolean(x, k)?;
            "forceStepToMin"
        }
        "minStep" => {
            a.min_step = num(x, k)?;
            "minStep"
        }
        // the setters filter NaN to null and record the user's pin (the engine's SetLimits does not)
        "minLimit" => {
            a.min_limit = if x.is_null() { None } else { Some(num(x, k)?) }.filter(|v| !v.is_nan());
            a.user_min_limit = a.min_limit;
            "minLimit"
        }
        "maxLimit" => {
            a.max_limit = if x.is_null() { None } else { Some(num(x, k)?) }.filter(|v| !v.is_nan());
            a.user_max_limit = a.max_limit;
            "maxLimit"
        }
        "minZoomDelta" => {
            a.min_zoom_delta = if x.is_null() { None } else { Some(num(x, k)?) };
            "minZoomDelta"
        }
        "bouncingDistance" => {
            a.bouncing_distance = num(x, k)?;
            "bouncingDistance"
        }
        "textSize" => {
            a.text_size = num(x, k)?;
            "textSize"
        }
        "unitWidth" => {
            a.unit_width = num(x, k)?;
            "unitWidth"
        }
        "padding" => {
            a.padding = padding(x)?;
            "padding"
        }
        _ => return Err(format!("axis property '{k}' is not in the Rust port yet")),
    };
    if !a.user_set.contains(&key) {
        a.user_set.push(key);
    }
    Ok(())
}

/// A "section" (RectangularSection): xi, xj, yi, yj (null = the draw margin edge), fill, stroke, label,
/// labelSize, labelPaint, zIndex, isVisible.
/// A polar axis ("polarAxis"): CorePolarAxis' properties; the paints through SetPaintProperty.
fn polar_axis_from(sc: &mut Scene, a: &mut crate::polar::PolarAxis, v: &Json, fx: &Functions) -> R<()> {
    use crate::drawing::{STYLE_STROKE, STYLE_TEXT};
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("polarAxis");
    if kind != "polarAxis" {
        return Err(format!("a polar chart's axes are \"polarAxis\", not '{kind}'"));
    }
    for (k, x) in obj(v)? {
        if SKIP.contains(&k.as_str()) {
            continue;
        }
        let mut set_paint = |a: &mut crate::polar::PolarAxis,
                             which: fn(&mut crate::polar::PolarAxis) -> &mut Option<PaintId>,
                             style: u8|
         -> R<()> {
            let p = paint(sc, x, style, k)?;
            let mut deleting = std::mem::take(&mut a.deleting);
            crate::polar::PolarAxis::replace_paint(which(a), p, &mut deleting);
            a.deleting = deleting;
            Ok(())
        };
        let key: &'static str = match k.as_str() {
            "id" => {
                a.spec_id = x.as_str().map(String::from);
                continue;
            }
            "labels" => {
                a.labels = named_labeler(x)?;
                "labels"
            }
            "labeler" => {
                a.labeler = if x.is_null() {
                    Labeler::Default
                } else {
                    Labeler::Template(template_of(x, template::Kind::Num, k, fx)?)
                };
                "labeler"
            }
            "name" => {
                a.name = x.as_str().map(String::from);
                "name"
            }
            "nameTextSize" => {
                a.name_text_size = num(x, k)?;
                "nameTextSize"
            }
            "labelsAngle" => {
                a.labels_angle = num(x, k)?;
                "labelsAngle"
            }
            "labelsRotation" => {
                a.labels_rotation = rotation(x, k)?;
                "labelsRotation"
            }
            "minStep" => {
                a.min_step = num(x, k)?;
                "minStep"
            }
            "forceStepToMin" => {
                a.force_step_to_min = boolean(x, k)?;
                "forceStepToMin"
            }
            "minSeparators" => {
                a.min_separators = num(x, k)? as i32;
                "minSeparators"
            }
            "minLimit" => {
                a.min_limit = if x.is_null() { None } else { Some(num(x, k)?) };
                "minLimit"
            }
            "maxLimit" => {
                a.max_limit = if x.is_null() { None } else { Some(num(x, k)?) };
                "maxLimit"
            }
            "unitWidth" => {
                a.unit_width = num(x, k)?;
                "unitWidth"
            }
            "textSize" => {
                a.text_size = num(x, k)?;
                "textSize"
            }
            "labelsPadding" => {
                a.labels_padding = padding(x)?;
                "labelsPadding"
            }
            "labelsBackground" => {
                a.labels_background = parse_color(x.as_str().ok_or("'labelsBackground' must be a color")?)?;
                "labelsBackground"
            }
            "showSeparatorLines" => {
                a.show_separator_lines = boolean(x, k)?;
                "showSeparatorLines"
            }
            "isInverted" => {
                a.is_inverted = boolean(x, k)?;
                "isInverted"
            }
            "isVisible" => {
                a.is_visible = boolean(x, k)?;
                "isVisible"
            }
            "animationsSpeed" => {
                a.animations_speed = if x.is_null() { None } else { Some(time_span(x, k)? / TICKS_PER_MS) };
                "animationsSpeed"
            }
            "namePaint" => {
                set_paint(a, |a| &mut a.name_paint, STYLE_TEXT)?;
                "namePaint"
            }
            "labelsPaint" => {
                set_paint(a, |a| &mut a.labels_paint, STYLE_TEXT)?;
                "labelsPaint"
            }
            "separatorsPaint" => {
                set_paint(a, |a| &mut a.separators_paint, STYLE_STROKE)?;
                "separatorsPaint"
            }
            _ => return Err(format!("polar axis property '{k}' is not in the Rust port yet")),
        };
        if !a.user_set.contains(&key) {
            a.user_set.push(key);
        }
    }
    Ok(())
}

fn section_from(sc: &mut Scene, v: &Json) -> R<Section> {
    if v.get("type").and_then(|t| t.as_str()) != Some("section") {
        return Err("a section must be a \"section\" in the Rust port".into());
    }
    let mut s = Section::new();
    for (k, x) in obj(v)? {
        let limit =
            |x: &Json| -> R<Option<f64>> { Ok(Section::limit(if x.is_null() { None } else { Some(num(x, k)?) })) };
        match k.as_str() {
            "type" | "$comment" => {}
            "id" => s.spec_id = x.as_str().map(String::from),
            "xi" => s.xi = limit(x)?,
            "xj" => s.xj = limit(x)?,
            "yi" => s.yi = limit(x)?,
            "yj" => s.yj = limit(x)?,
            "fill" => s.fill = paint(sc, x, crate::drawing::STYLE_FILL, k)?,
            "stroke" => s.stroke = paint(sc, x, crate::drawing::STYLE_STROKE, k)?,
            "labelPaint" => s.label_paint = paint(sc, x, crate::drawing::STYLE_TEXT, k)?,
            "label" => s.label = x.as_str().ok_or("'label' must be a string")?.to_string(),
            "labelSize" => s.label_size = num(x, k)? as f32,
            "zIndex" => s.zindex = if x.is_null() { None } else { Some(num(x, k)? as i32) },
            "isVisible" => s.is_visible = boolean(x, k)?,
            _ => return Err(format!("section property '{k}' is not in the Rust port yet")),
        }
    }
    Ok(s)
}

/// Data.ModelType: the model a series' values are (a "modelType", or inferred from the values).
fn model_of(v: &Json) -> R<ModelKind> {
    if let Some(m) = v.get("modelType") {
        return match m.as_str() {
            Some("number") => Ok(ModelKind::Number),
            Some("observableValue") => Ok(ModelKind::ObservableValue),
            Some("point") => Ok(ModelKind::ObservablePoint),
            Some("weightedPoint") => Ok(ModelKind::WeightedPoint),
            Some("dateTimePoint") => Ok(ModelKind::DateTimePoint),
            Some("timeSpanPoint") => Ok(ModelKind::TimeSpanPoint),
            Some("object") => Ok(ModelKind::Object),
            Some("rangeValue") => Ok(ModelKind::RangeValue),
            Some("polarPoint") => Ok(ModelKind::PolarPoint),
            Some("financialPoint") => Ok(ModelKind::FinancialPoint),
            Some("boxValue") => Ok(ModelKind::BoxValue),
            Some("errorValue") => Ok(ModelKind::ErrorValue),
            Some("errorPoint") => Ok(ModelKind::ErrorPoint),
            Some("errorDateTimePoint") => Ok(ModelKind::ErrorDateTimePoint),
            Some("treemapNode") => Ok(ModelKind::TreemapNode),
            Some("sankeyNode") => Ok(ModelKind::SankeyNode),
            Some(m) => Err(format!("modelType '{m}' is not in the Rust port yet")),
            None => Err("'modelType' must be a string".into()),
        };
    }
    let items = match v.get("values").and_then(|x| x.as_arr()) {
        Some(a) if !a.is_empty() => a,
        _ => return Ok(ModelKind::Number),
    };
    if items.iter().all(|i| matches!(i, Json::Num(_) | Json::Null)) {
        return Ok(ModelKind::Number);
    }
    let first = items.iter().find(|i| !i.is_null()).unwrap();
    match first {
        Json::Arr(a) => Ok(if a.len() == 3 { ModelKind::WeightedPoint } else { ModelKind::ObservablePoint }),
        Json::Obj(o) => {
            let keys: Vec<String> = o.iter().map(|(k, _)| k.to_lowercase()).collect();
            let has = |k: &str| keys.iter().any(|x| x == k);
            if has("weight") {
                return Ok(ModelKind::WeightedPoint);
            }
            if has("datetime") {
                return Ok(ModelKind::DateTimePoint);
            }
            if has("timespan") {
                return Ok(ModelKind::TimeSpanPoint);
            }
            if has("high") && has("date") {
                return Ok(ModelKind::FinancialPoint);
            }
            if keys.len() == 2 && has("low") && has("high") {
                return Ok(ModelKind::RangeValue);
            }
            if has("x") || has("y") {
                return Ok(ModelKind::ObservablePoint);
            }
            if keys.iter().all(|k| k == "value") {
                return Ok(ModelKind::ObservableValue);
            }
            Ok(ModelKind::Object)
        }
        _ => Err("cannot infer the model type of the values".into()),
    }
}

fn values_from(entities: &mut Arena<Entity>, v: &Json, model: ModelKind) -> R<Vec<Item>> {
    let arr = v.as_arr().ok_or("'values' must be an array")?;
    let mut out = Vec::with_capacity(arr.len());
    for x in arr {
        out.push(item(entities, x, model)?);
    }
    Ok(out)
}

fn opt_num(v: Option<&Json>, what: &str) -> R<Option<f64>> {
    match v {
        None | Some(Json::Null) => Ok(None),
        Some(x) => Ok(Some(num(x, what)?)),
    }
}

/// A named field of an object item, case-insensitive (Spec.Convert sets properties by name).
fn field<'a>(o: &'a [(String, Json)], name: &str) -> Option<&'a Json> {
    o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v)
}

/// Data.Item: a value of the series model (an entity joins the series' `entities`).
fn item(entities: &mut Arena<Entity>, x: &Json, model: ModelKind) -> R<Item> {
    if model == ModelKind::TreemapNode && !x.is_null() {
        let n = tree_node(entities, x)?;
        return Ok(Item::Entity(entities.add(Entity::new(Model::Treemap(Box::new(n))))));
    }
    let mut entity = |m: Model| Ok(Item::Entity(entities.add(Entity::new(m))));
    match model {
        ModelKind::Number => match x {
            Json::Null => Ok(Item::Plain(None)),
            Json::Num(n) => Ok(Item::Plain(Some(*n))),
            Json::Obj(o) if o.iter().all(|(k, _)| k == "value") => Ok(Item::Plain(opt_num(x.get("value"), "value")?)),
            _ => Err("a value must be a number or null".into()),
        },
        _ if x.is_null() => Ok(Item::Null),
        ModelKind::ObservableValue => match x {
            Json::Num(n) => entity(Model::Value(Some(*n))),
            Json::Obj(o) => {
                if let Some((k, _)) = o.iter().find(|(k, _)| !k.eq_ignore_ascii_case("value")) {
                    return Err(format!("ObservableValue property '{k}' is not in the Rust port yet"));
                }
                entity(Model::Value(opt_num(field(o, "value"), "value")?))
            }
            _ => Err("an ObservableValue must be a number or {\"value\"}".into()),
        },
        ModelKind::ObservablePoint | ModelKind::WeightedPoint => {
            let weighted = model == ModelKind::WeightedPoint;
            let (px, py, pw) = match x {
                Json::Arr(a) => {
                    let n = if weighted { 3 } else { 2 };
                    if a.len() != n {
                        return Err(format!("a point array needs {n} numbers"));
                    }
                    (
                        opt_num(a.first(), "x")?,
                        opt_num(a.get(1), "y")?,
                        if weighted { opt_num(a.get(2), "weight")? } else { None },
                    )
                }
                Json::Obj(o) => {
                    let allowed: &[&str] = if weighted { &["x", "y", "weight"] } else { &["x", "y"] };
                    if let Some((k, _)) = o.iter().find(|(k, _)| !allowed.iter().any(|a| k.eq_ignore_ascii_case(a))) {
                        return Err(format!("point property '{k}' is not in the Rust port yet"));
                    }
                    (opt_num(field(o, "x"), "x")?, opt_num(field(o, "y"), "y")?, opt_num(field(o, "weight"), "weight")?)
                }
                _ => return Err("a point must be an array or an object".into()),
            };
            if weighted {
                entity(Model::Weighted(px, py, pw))
            } else {
                entity(Model::Point(px, py))
            }
        }
        ModelKind::RangeValue => {
            let o = match x {
                Json::Obj(o) => o,
                _ => return Err("a RangeValue is an object with low and high".into()),
            };
            if let Some((k, _)) =
                o.iter().find(|(k, _)| !k.eq_ignore_ascii_case("low") && !k.eq_ignore_ascii_case("high"))
            {
                return Err(format!("RangeValue property '{k}' is not in the Rust port yet"));
            }
            // Spec.Convert: an ISO date where a number is expected is its ticks
            let value = |name: &str| -> R<Option<f64>> {
                match field(o, name) {
                    Some(v @ Json::Str(_)) => Ok(Some(date_time(v, name)? as f64)),
                    v => opt_num(v, name),
                }
            };
            entity(Model::Range(value("low")?, value("high")?))
        }
        ModelKind::PolarPoint => {
            let o = match x {
                Json::Obj(o) => o,
                _ => return Err("an ObservablePolarPoint is an object with angle and radius".into()),
            };
            if let Some((k, _)) =
                o.iter().find(|(k, _)| !k.eq_ignore_ascii_case("angle") && !k.eq_ignore_ascii_case("radius"))
            {
                return Err(format!("ObservablePolarPoint property '{k}' is not in the Rust port yet"));
            }
            entity(Model::Point(opt_num(field(o, "angle"), "angle")?, opt_num(field(o, "radius"), "radius")?))
        }
        ModelKind::FinancialPoint | ModelKind::BoxValue => {
            let financial = model == ModelKind::FinancialPoint;
            let (what, names): (&str, [&str; 5]) = if financial {
                ("FinancialPoint", ["date", "high", "open", "close", "low"])
            } else {
                // Data.Normalizers: "firstQuartile" is BoxValue's misspelled FirtQuartile
                ("BoxValue", ["max", "thirdQuartile", "firstQuartile", "min", "median"])
            };
            let o = match x {
                Json::Obj(o) => o,
                _ => return Err(format!("{what} items are objects with named fields, not arrays")),
            };
            if let Some((k, _)) = o.iter().find(|(k, _)| !names.iter().any(|n| k.eq_ignore_ascii_case(n))) {
                return Err(format!("{what} property '{k}' is not in the Rust port yet"));
            }
            let mut v = [0.0; 5];
            for (i, n) in names.iter().enumerate() {
                v[i] = match field(o, n) {
                    // the properties are doubles (and a DateTime), unset by default
                    None => 0.0,
                    Some(d @ Json::Str(_)) if financial && i == 0 => date_time(d, n)? as f64,
                    Some(x) => num(x, n)?,
                };
            }
            entity(if financial { Model::Financial(v) } else { Model::Box(v) })
        }
        ModelKind::ErrorValue | ModelKind::ErrorPoint | ModelKind::ErrorDateTimePoint => {
            let o = match x {
                Json::Obj(o) => o,
                _ => return Err("error points are objects with named fields, not arrays".into()),
            };
            let key = match model {
                ModelKind::ErrorValue => None,
                ModelKind::ErrorPoint => Some("x"),
                _ => Some("dateTime"),
            };
            // Data.Normalizers: "yError" is yErrorI and yErrorJ (and "xError" for the points)
            let mut allowed = vec!["y", "yError", "yErrorI", "yErrorJ"];
            if let Some(k) = key {
                allowed.extend([k, "xError", "xErrorI", "xErrorJ"]);
            }
            if let Some((k, _)) = o.iter().find(|(k, _)| !allowed.iter().any(|a| k.eq_ignore_ascii_case(a))) {
                return Err(format!("error point property '{k}' is not in the Rust port yet"));
            }
            // the symmetric error replaces the I and J fields where it is (Normalizers: Expand)
            let err = |axis: &str, side: &str| -> R<f64> {
                let sym = format!("{axis}Error");
                let one = format!("{axis}Error{side}");
                let v = if o.iter().any(|(k, _)| *k == sym) { field(o, &sym) } else { field(o, &one) };
                Ok(opt_num(v, &one)?.unwrap_or(0.0))
            };
            let y = opt_num(field(o, "y"), "y")?;
            let (yi, yj) = (err("y", "I")?, err("y", "J")?);
            match key {
                None => entity(Model::ErrorValue(y, yi, yj)),
                Some(k) => {
                    let x = match field(o, k) {
                        None | Some(Json::Null) if model == ModelKind::ErrorDateTimePoint => Some(0.0),
                        Some(d @ Json::Str(_)) if model == ModelKind::ErrorDateTimePoint => {
                            Some(date_time(d, k)? as f64)
                        }
                        v => opt_num(v, k)?,
                    };
                    let error = [err("x", "I")?, err("x", "J")?, yi, yj];
                    entity(Model::ErrorPoint(Box::new(crate::series::ErrorModel { x, y, error })))
                }
            }
        }
        ModelKind::Object => match x {
            Json::Obj(o) => entity(Model::Object(o.clone())),
            _ => Err("an object model item must be an object".into()),
        },
        ModelKind::DateTimePoint | ModelKind::TimeSpanPoint => {
            // DateTimePoint: Coordinate = (DateTime.Ticks, Value), TimeSpanPoint: (TimeSpan.Ticks, Value); empty
            // when Value is null, as an ObservablePoint without y
            let date = model == ModelKind::DateTimePoint;
            let o = match x {
                Json::Obj(o) => o,
                _ => return Err("a date-time or time-span point is an object with named fields".into()),
            };
            let key = if date { "dateTime" } else { "timeSpan" };
            if let Some((k, _)) =
                o.iter().find(|(k, _)| !k.eq_ignore_ascii_case(key) && !k.eq_ignore_ascii_case("value"))
            {
                return Err(format!("point property '{k}' is not in the Rust port yet"));
            }
            let ticks = match field(o, key) {
                None | Some(Json::Null) => 0,
                Some(v) => {
                    if date {
                        date_time(v, key)?
                    } else {
                        time_span(v, key)?
                    }
                }
            };
            entity(Model::Point(Some(ticks as f64), opt_num(field(o, "value"), "value")?))
        }
        ModelKind::TreemapNode => unreachable!("read above"),
        ModelKind::SankeyNode => {
            let o = match x {
                Json::Obj(o) => o,
                _ => return Err("a SankeyNode is an object with a name".into()),
            };
            let mut name = None;
            for (k, v) in o.iter() {
                match k.as_str() {
                    // Spec.SetProperties' meta keys
                    "id" | "$comment" => {}
                    _ if k.eq_ignore_ascii_case("name") => name = opt_text(v, "name")?,
                    _ => return Err(format!("SankeyNode property '{k}' is not in the Rust port yet")),
                }
            }
            entity(Model::Sankey(name))
        }
    }
}

/// A string or null.
fn opt_text(v: &Json, what: &str) -> R<Option<String>> {
    match v {
        Json::Null => Ok(None),
        Json::Str(s) => Ok(Some(s.clone())),
        _ => Err(format!("'{what}' must be a string")),
    }
}

/// A TreemapNode (Spec.Convert: its Value, Name and Children; the children are nodes of the same series).
fn tree_node(entities: &mut Arena<Entity>, x: &Json) -> R<crate::treemap::TreeNode> {
    let o = match x {
        Json::Obj(o) => o,
        _ => return Err("a TreemapNode is an object with value, name and children".into()),
    };
    let mut n = crate::treemap::TreeNode { value: 0.0, name: None, children: None };
    for (k, v) in o.iter() {
        match k.to_ascii_lowercase().as_str() {
            "id" | "$comment" => {}
            "value" => n.value = num(v, "value")?,
            "name" => n.name = opt_text(v, "name")?,
            "children" => {
                n.children = match v {
                    Json::Null => None,
                    Json::Arr(a) => {
                        let mut c = Vec::with_capacity(a.len());
                        for i in a {
                            c.push(match i {
                                Json::Null => None,
                                _ => {
                                    let child = tree_node(entities, i)?;
                                    Some(entities.add(Entity::new(Model::Treemap(Box::new(child)))))
                                }
                            });
                        }
                        Some(c)
                    }
                    _ => return Err("'children' must be an array of nodes".into()),
                }
            }
            _ => return Err(format!("TreemapNode property '{k}' is not in the Rust port yet")),
        }
    }
    Ok(n)
}

/// Runtime.SetKeyed: a "set" of the values of a keyed series reuses the item with the same key (its fields
/// updated), so the points keep their identity and move to their new place.
fn keyed_values(entities: &mut Arena<Entity>, current: &[Item], key: &str, v: &Json, model: ModelKind) -> R<Vec<Item>> {
    let key_of = |fields: &[(String, Json)]| -> Option<String> {
        let (_, x) = fields.iter().find(|(k, _)| k == key)?;
        Some(crate::expr::json_val(Some(x)).ok()?.text().unwrap_or_default())
    };
    let mut by_key: Vec<(String, EntityId)> = Vec::new();
    for it in current {
        let Item::Entity(e) = *it else { continue };
        let k = match &entities[e].model {
            Model::Object(fields) => key_of(fields),
            _ => None,
        };
        let Some(k) = k else { continue };
        if by_key.iter().any(|(o, _)| *o == k) {
            return Err(format!("an item with the same key ('{k}') has already been added"));
        }
        by_key.push((k, e));
    }
    let mut next = Vec::new();
    for x in v.as_arr().ok_or("'values' must be an array")? {
        let k = match x {
            Json::Obj(o) => key_of(o).unwrap_or_default(),
            _ => String::new(),
        };
        match by_key.iter().find(|(o, _)| *o == k) {
            Some(&(_, e)) => {
                if let (Model::Object(fields), Json::Obj(o)) = (&mut entities[e].model, x) {
                    for (name, value) in o {
                        match fields.iter_mut().find(|(f, _)| f == name) {
                            Some(slot) => slot.1 = value.clone(),
                            None => fields.push((name.clone(), value.clone())),
                        }
                    }
                }
                next.push(Item::Entity(e));
            }
            None => next.push(item(entities, x, model)?),
        }
    }
    Ok(next)
}

/// Mappings.Build: {"x", "y", "weight"} expressions (the financial and the 'primary' forms are not ported).
fn mapping_from(v: &Json) -> R<Mapping> {
    let mut m = Mapping { x: None, y: None, weight: None };
    for (k, x) in obj(v)? {
        let e = Expr::parse(x.as_str().ok_or("a mapping entry must be an expression")?)?;
        match k.as_str() {
            "x" => m.x = Some(e),
            "y" => m.y = Some(e),
            "weight" => m.weight = Some(e),
            _ => return Err(format!("mapping '{k}' is not in the Rust port yet")),
        }
    }
    Ok(m)
}

/// An easing by name (oracle Animations.Easing): the ones the port has.
pub(crate) fn easing_from(v: &Json) -> R<Easing> {
    let text = v.as_str().ok_or("an easing must be a name")?.trim();
    let (name, args) = match text.find('(') {
        Some(i) => (
            text[..i].trim(),
            text[i + 1..text.rfind(')').ok_or("an easing builder needs ')'")?]
                .split(',')
                .map(|a| a.trim().parse::<f32>().map_err(|_| format!("'{a}' is not a number")))
                .collect::<R<Vec<f32>>>()?,
        ),
        None => (text, Vec::new()),
    };
    match (name, args.as_slice()) {
        ("exponentialOut", []) => Ok(Easing::ExponentialOut),
        ("quadraticOut", []) => Ok(Easing::QuadraticOut),
        ("bounceOut", []) => Ok(Easing::BounceOut),
        ("easeOut", []) => Ok(Easing::EaseOut),
        ("customElasticOut", [a, p]) => Ok(Easing::elastic_out(*a, *p)),
        _ => Err(format!("easing '{text}' is not in the Rust port yet")),
    }
}

/// "pointAnimation": {"duration", "easing", "delay"}.
fn point_animation_from(v: &Json, now: i64) -> R<PointAnimation> {
    let mut pa = PointAnimation { duration: 800, easing: Easing::ExponentialOut, delay: None };
    let mut has_easing = false;
    for (k, x) in obj(v)? {
        match k.as_str() {
            "duration" => {
                let d = num(x, k)?;
                pa.duration = d as i64;
            }
            "easing" => {
                pa.easing = easing_from(x)?;
                has_easing = true;
            }
            "delay" => {
                let text = match x {
                    Json::Num(n) => format!("{n}"),
                    Json::Str(s) => s.clone(),
                    _ => return Err("'delay' must be a number or an expression".into()),
                };
                let e = Expr::parse(&text)?;
                // the names a point gives (Templates.Names) that are numbers, and count
                let check = |h: &str, m: Option<&str>| -> R<Val> {
                    match (h, m) {
                        ("index" | "value" | "secondary" | "tertiary" | "count", None) => Ok(Val::Num(1.0)),
                        _ => Err(format!("the name '{h}' in a point animation delay is step 3 (expressions)")),
                    }
                };
                e.eval(&check, now)?;
                pa.delay = Some(e);
            }
            _ => return Err(format!("pointAnimation property '{k}' is not in the Rust port yet")),
        }
    }
    if !has_easing {
        return Err("the default point animation easing (EasingFunctions.EaseOut) is not in the Rust port yet".into());
    }
    Ok(pa)
}

/// The series keys that are not properties (Registry: values, mapping, the series keys).
const SERIES_KEYS: [&str; 5] = ["values", "mapping", "pointAnimation", "modelType", "type"];

/// The "defaults" entries the port applies: every series ("series") and the series types it has.
const DEFAULT_KEYS: [&str; 27] = [
    "series",
    "line",
    "stepLine",
    "column",
    "row",
    "rangeColumn",
    "rangeRow",
    "scatter",
    "stackedArea",
    "stackedStepArea",
    "stackedColumn",
    "stackedRow",
    "axis",
    "polarAxis",
    "polarLine",
    "pie",
    "gauge",
    "gaugeBackground",
    "angularGauge",
    "needle",
    "angularTicks",
    "candlesticks",
    "ohlc",
    "box",
    "heat",
    "treemap",
    "sankey",
];

/// A series from its spec: "defaults" ("series", then its type) first, then its own properties.
fn series_from(sc: &mut Scene, v: &Json, defaults: &[(String, Json)], fx: &Functions) -> R<Series> {
    let type_name = v.get("type").and_then(|t| t.as_str()).ok_or("a series needs a \"type\"")?;
    let mut s = Series::of_type(type_name).ok_or_else(|| {
        format!(
            "series type '{type_name}' is not in the Rust port yet (line, stepLine, column, scatter, stackedArea, \
             stackedStepArea, stackedColumn, pie, gauge, gaugeBackground, angularGauge, polarLine, candlesticks, ohlc, box, heat)"
        )
    })?;
    let gauge = s.pie_props().is_some_and(|p| p.gauge);
    if gauge {
        // Ext.Gauges: the values come from gaugeValue and the chart's rings (PieSeries<ObservableValue>)
        for key in ["values", "geometry", "dataLabel"] {
            if v.get(key).is_some() {
                return Err(format!("'{type_name}' does not take \"{key}\""));
            }
        }
        s.model = ModelKind::ObservableValue;
        if type_name == "gauge" || type_name == "angularGauge" {
            let value = match v.get("gaugeValue") {
                Some(x) => num(x, "gaugeValue")?,
                None => 0.0,
            };
            let ring = s.entities.add(Entity::new(Model::Value(Some(value))));
            s.pie_mut().ring = Some(ring);
            s.values = vec![Item::Entity(ring)];
        } else {
            s.values = vec![Item::Entity(s.entities.add(Entity::new(Model::Value(Some(0.0)))))];
        }
    } else if s.kind == SeriesKind::Sankey {
        // Ext.Hierarchy: SankeySeries<SankeyNode> (its values are SankeyNodes)
        s.model = ModelKind::SankeyNode;
        for key in ["geometry", "dataLabel"] {
            if v.get(key).is_some() {
                return Err(format!("'sankey' does not take \"{key}\""));
            }
        }
    } else {
        s.model = model_of(v)?;
        let treemap = s.kind == SeriesKind::Treemap;
        if treemap != (s.model == ModelKind::TreemapNode) || s.model == ModelKind::SankeyNode {
            return Err(format!(
                "a '{type_name}' series of {:?} values is not in the Rust port yet (a treemap takes \"modelType\": \
                 \"treemapNode\")",
                s.model
            ));
        }
    }
    for key in ["series", type_name] {
        if let Some((_, d)) = defaults.iter().find(|(k, _)| k == key) {
            if let Some((k, _)) = obj(d)?.iter().find(|(k, _)| SERIES_KEYS.contains(&k.as_str())) {
                return Err(format!("'{k}' in \"defaults\" is not in the Rust port yet"));
            }
            series_props(sc, &mut s, d, fx)?;
        }
    }
    series_props(sc, &mut s, v, fx)?;
    // Series.GeometrySvg: "You must use a geometry that implements IVariableSvgPath"
    match (&s.geometry_svg, s.marker) {
        (Some(GeometrySvg::Path(_)), Some(Kind::Svg)) | (Some(GeometrySvg::Program(_)), Some(Kind::Drawn)) => {}
        (Some(_), _) => return Err("'geometrySvg' needs \"geometry\": \"variableSVGPath\"".into()),
        (None, Some(Kind::Svg)) => return Err("svg path is not defined (\"geometrySvg\")".into()),
        _ => {}
    }
    if let Some(m) = v.get("mapping") {
        s.mapping = Some(mapping_from(m)?);
    } else if s.model == ModelKind::Object {
        s.mapping = Some(Mapping::default_object());
    }
    if s.kind == SeriesKind::Sankey {
        sankey_from(&mut s, v)?;
    } else if let Some(vals) = v.get("values").filter(|_| !gauge) {
        s.values = values_from(&mut s.entities, vals, s.model)?;
    }
    check_mapping(&s, sc.time.now_ticks())?;
    if let Some(pa) = v.get("pointAnimation") {
        s.point_animation = Some(point_animation_from(pa, sc.time.now_ticks())?);
    }
    if let Some(vs) = v.get("visualStates") {
        s.spec_states = Some(visual_states_from(sc, vs)?);
    }
    Ok(s)
}

/// Ext.Hierarchy's sankey factory: the nodes from "values" (a node is named by its "id", else by its name), the
/// links from "links" ({"source", "target", "weight"}, naming their nodes).
fn sankey_from(s: &mut Series, v: &Json) -> R<()> {
    let mut by_key: Vec<(String, EntityId)> = Vec::new();
    s.values.clear();
    if let Some(vals) = v.get("values") {
        for n in vals.as_arr().ok_or("'values' must be an array")? {
            let Item::Entity(e) = item(&mut s.entities, n, ModelKind::SankeyNode)? else {
                return Err("a sankey node cannot be null".into());
            };
            let key = match n.get("id") {
                Some(id) => id.as_str().ok_or("a node's 'id' must be a string")?.to_string(),
                None => match &s.entities[e].model {
                    Model::Sankey(name) => name.clone().unwrap_or_default(),
                    _ => unreachable!(),
                },
            };
            if by_key.iter().any(|(k, _)| *k == key) {
                return Err(format!("sankey: two nodes are named '{key}', give them an \"id\""));
            }
            by_key.push((key, e));
            s.values.push(Item::Entity(e));
        }
    }
    if let Some(links) = v.get("links") {
        let mut out = Vec::new();
        for (i, l) in links.as_arr().ok_or("'links' must be an array")?.iter().enumerate() {
            let node = |end: &str| -> R<EntityId> {
                let name = l.get(end).and_then(|x| x.as_str()).ok_or_else(|| format!("a link needs a '{end}' name"))?;
                by_key
                    .iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, e)| *e)
                    .ok_or_else(|| format!("sankey: no node '{name}' ({end})"))
            };
            let (source, target) = (node("source")?, node("target")?);
            let weight = num(l.get("weight").ok_or("a link needs a 'weight'")?, "weight")?;
            out.push(crate::sankey::Link { id: i as u32, source: Some(source), target: Some(target), weight });
        }
        let nodes: Vec<EntityId> = by_key.iter().map(|(_, e)| *e).collect();
        if crate::sankey::has_cycle(&nodes, &out) {
            return Err("sankey: the links make a cycle (SankeyLayout supports acyclic graphs only)".into());
        }
        s.sankey_mut().links = out;
    }
    Ok(())
}

/// The oracle's "visualStates" (Ext.VisualStates): named setters for the point visuals (or labels), set while
/// their "when" expression is true.
fn visual_states_from(sc: &mut Scene, v: &Json) -> R<Vec<crate::series::SpecState>> {
    use crate::states::{Prop, Value};
    let mut out = Vec::new();
    for (name, st) in obj(v)? {
        for (k, _) in obj(st)? {
            if !matches!(k.as_str(), "when" | "element" | "set") {
                return Err(format!("visual state '{name}': unknown key '{k}'"));
            }
        }
        let when = match st.get("when") {
            Some(w) => {
                let w = w.as_str().ok_or("a visual state's 'when' must be an expression")?;
                let e = crate::expr::Expr::parse(w.strip_prefix('=').unwrap_or(w))?;
                let mut unknown = None;
                e.visit_names(&mut |h, _| {
                    if unknown.is_none() && !crate::series::POINT_NAMES.contains(&h) {
                        unknown = Some(h.to_string());
                    }
                });
                if let Some(h) = unknown {
                    return Err(format!("the name '{h}' is not available in a visual state"));
                }
                Some(e)
            }
            None => None,
        };
        let on_label = st.get("element").and_then(|e| e.as_str()) == Some("label");
        let set = st.get("set").ok_or_else(|| format!("visual state '{name}' needs \"set\""))?;
        let mut setters: Vec<(Prop, Value)> = Vec::new();
        for (k, x) in obj(set)? {
            let prop = Prop::find(k, on_label)
                .ok_or_else(|| format!("the visual state property '{k}' is not in the Rust port yet"))?;
            let value = match prop {
                Prop::Opacity | Prop::TextSize => Value::F32(num(x, k)? as f32),
                Prop::Fill | Prop::Paint => Value::Paint(paint(sc, x, crate::drawing::STYLE_FILL, k)?),
                Prop::Stroke => Value::Paint(paint(sc, x, crate::drawing::STYLE_STROKE, k)?),
                Prop::DropShadow => Value::Shadow(match x {
                    Json::Null => None,
                    _ => Some(shadow_from(x)?),
                }),
                Prop::ScaleTransform | Prop::PushOut => {
                    return Err(format!("the visual state property '{k}' is not in the Rust port yet"))
                }
            };
            // a dictionary by property name
            match setters.iter_mut().find(|(p, _)| *p == prop) {
                Some(s) => s.1 = value,
                None => setters.push((prop, value)),
            }
        }
        out.push(crate::series::SpecState { name: name.clone(), when, on_label, setters });
    }
    Ok(out)
}

/// {"type": "dropShadow", "dx", "dy", "sigmaX", "sigmaY", "color"}: an LvcDropShadow.
fn shadow_from(v: &Json) -> R<crate::drawing::Shadow> {
    let mut s = crate::drawing::Shadow { dx: 0.0, dy: 0.0, sigma_x: 0.0, sigma_y: 0.0, color: Color::rgb(0, 0, 0) };
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" if x.as_str() == Some("dropShadow") => {}
            "dx" => s.dx = num(x, k)? as f32,
            "dy" => s.dy = num(x, k)? as f32,
            "sigmaX" => s.sigma_x = num(x, k)? as f32,
            "sigmaY" => s.sigma_y = num(x, k)? as f32,
            "color" => s.color = parse_color(x.as_str().ok_or("'color' must be a color")?)?,
            _ => return Err(format!("dropShadow: '{k}' is not in the Rust port yet")),
        }
    }
    Ok(s)
}

/// The mapping of an object series reads numbers only in this port (text fields are step 3).
fn check_mapping(s: &Series, now: i64) -> R<()> {
    let Some(m) = &s.mapping else { return Ok(()) };
    if s.model != ModelKind::Object {
        return Err("a mapping on a non-object model is not in the Rust port yet".into());
    }
    for (i, it) in s.values.iter().enumerate() {
        if let Item::Entity(e) = it {
            if let Model::Object(fields) = &s.entities[*e].model {
                m.map(fields, i as i32, now)?;
            }
        }
    }
    Ok(())
}

fn series_props(sc: &mut Scene, s: &mut Series, v: &Json, fx: &Functions) -> R<()> {
    let kind = s.kind;
    for (k, x) in obj(v)? {
        let only = |ok: bool| -> R<()> {
            if ok {
                Ok(())
            } else {
                Err(format!("'{k}' is not a property of a {} series", s.type_name))
            }
        };
        let lines = matches!(kind, SeriesKind::Line | SeriesKind::StepLine | SeriesKind::PolarLine);
        if matches!(kind, SeriesKind::Treemap | SeriesKind::Sankey)
            && matches!(k.as_str(), "mapping" | "pointAnimation" | "visualStates" | "pointStyle")
        {
            // the oracle hooks them to PointMeasured, which these series never raise
            return Err(format!("'{k}' on a {} series is not in the Rust port yet", s.type_name));
        }
        let polar = kind == SeriesKind::PolarLine;
        let key: &'static str = match k.as_str() {
            "type" | "$comment" | "modelType" | "values" | "mapping" | "pointAnimation" | "visualStates" => continue,
            "key" => {
                s.key = Some(x.as_str().ok_or("'key' must be a field name")?.to_string());
                continue;
            }
            "id" => {
                s.spec_id = x.as_str().map(String::from);
                continue;
            }
            "name" => {
                s.name = x.as_str().map(String::from);
                "name"
            }
            "isVisibleAtLegend" => {
                s.is_visible_at_legend = boolean(x, k)?;
                "isVisibleAtLegend"
            }
            "isHoverable" => {
                s.is_hoverable = boolean(x, k)?;
                "isHoverable"
            }
            "yToolTipLabelFormatter" | "xToolTipLabelFormatter" => {
                only(!polar)?;
                let t = x.as_str().ok_or_else(|| format!("'{k}' must be a template"))?;
                let names = crate::series::POINT_NAMES;
                let t = Some(Template::parse_with(t, &names, Some(crate::template::Kind::Num), fx)?);
                if k.starts_with('y') {
                    s.y_tooltip_formatter = t;
                    "yToolTipLabelFormatter"
                } else {
                    s.x_tooltip_formatter = t;
                    "xToolTipLabelFormatter"
                }
            }
            "fill" => {
                s.fill = paint(sc, x, crate::drawing::STYLE_FILL, k)?;
                "fill"
            }
            "stroke" => {
                s.stroke = paint(sc, x, crate::drawing::STYLE_STROKE, k)?;
                "stroke"
            }
            "isVisible" => {
                s.is_visible = boolean(x, k)?;
                "isVisible"
            }
            "geometryFill" => {
                only(lines)?;
                s.geometry_fill = paint(sc, x, crate::drawing::STYLE_FILL, k)?;
                "geometryFill"
            }
            "geometryStroke" => {
                only(lines)?;
                s.geometry_stroke = paint(sc, x, crate::drawing::STYLE_STROKE, k)?;
                "geometryStroke"
            }
            "geometrySize" => {
                only(lines || kind == SeriesKind::Scatter)?;
                if kind == SeriesKind::Scatter {
                    s.scatter_geometry_size = num(x, k)?;
                } else {
                    s.geometry_size = num(x, k)? as f32;
                }
                "geometrySize"
            }
            "minGeometrySize" => {
                only(kind == SeriesKind::Scatter)?;
                s.min_geometry_size = num(x, k)?;
                "minGeometrySize"
            }
            "lineSmoothness" => {
                only(kind == SeriesKind::Line || polar)?;
                s.line_smoothness = num(x, k)?.clamp(0.0, 1.0) as f32;
                "lineSmoothness"
            }
            "dataPadding" => {
                let a = x.as_arr().filter(|a| a.len() == 2).ok_or("'dataPadding' must be [x, y]")?;
                s.data_padding = (num(&a[0], k)? as f32, num(&a[1], k)? as f32);
                "dataPadding"
            }
            "geometry" => {
                // the point visual's type (Ext.Geometries: a geometry class by name, or {"draw": [...]})
                only(matches!(
                    kind,
                    SeriesKind::Line | SeriesKind::StepLine | SeriesKind::Column | SeriesKind::Scatter
                ))?;
                if let Some(draw) = x.get("draw") {
                    let program = crate::program::Program::parse(draw, fx)?;
                    s.marker = Some(Kind::Drawn);
                    s.geometry_svg = Some(GeometrySvg::Program(std::rc::Rc::new(program)));
                    s.geometry_svg_changed = true;
                } else {
                    let name = x.as_str().ok_or("'geometry' is a geometry name or {\"draw\": [...]}")?;
                    s.marker = Some(match name.to_ascii_lowercase().as_str() {
                        "circle" => Kind::Circle,
                        "star" => Kind::Star,
                        "diamond" => Kind::Diamond,
                        "heart" => Kind::Heart,
                        "variablesvgpath" => Kind::Svg,
                        "roundedrectangle" => Kind::RoundRect,
                        "rectangle" => Kind::Rect,
                        _ => {
                            return Err(format!(
                                "geometry '{name}' is not in the Rust port yet (circle, star, diamond, heart, \
                                 variableSVGPath, rectangle, roundedRectangle, {{\"draw\": [...]}})"
                            ))
                        }
                    });
                }
                "geometry"
            }
            "geometrySvg" => {
                only(matches!(
                    kind,
                    SeriesKind::Line | SeriesKind::StepLine | SeriesKind::Column | SeriesKind::Scatter
                ))?;
                let text = x.as_str().ok_or("'geometrySvg' is SVG path data")?;
                let path = crate::path::SvgPath::parse(text)
                    .ok_or_else(|| format!("'geometrySvg' is not valid SVG path data: \"{text}\""))?;
                s.geometry_svg = Some(GeometrySvg::Path(std::rc::Rc::new(path)));
                s.geometry_svg_changed = true;
                "geometrySvg"
            }
            "upFill" | "upStroke" | "downFill" | "downStroke" => {
                only(kind == SeriesKind::Financial)?;
                let style = if k.ends_with("Fill") { crate::drawing::STYLE_FILL } else { crate::drawing::STYLE_STROKE };
                let p = paint(sc, x, style, k)?;
                let f = s.financial_mut();
                match k.as_str() {
                    "upFill" => {
                        f.up_fill = p;
                        "upFill"
                    }
                    "upStroke" => {
                        f.up_stroke = p;
                        "upStroke"
                    }
                    "downFill" => {
                        f.down_fill = p;
                        "downFill"
                    }
                    _ => {
                        f.down_stroke = p;
                        "downStroke"
                    }
                }
            }
            "heatMap" => {
                only(kind == SeriesKind::Heat)?;
                let a = x.as_arr().ok_or("'heatMap' must be an array of colors")?;
                let mut colors = Vec::with_capacity(a.len());
                for c in a {
                    colors.push(parse_color(c.as_str().ok_or("'heatMap' must be an array of colors")?)?);
                }
                s.heat_mut().heat_map = colors;
                "heatMap"
            }
            "colorStops" => {
                only(kind == SeriesKind::Heat)?;
                s.heat_mut().color_stops = match x {
                    Json::Null => None,
                    _ => {
                        let a = x.as_arr().ok_or("'colorStops' must be an array of numbers")?;
                        Some(a.iter().map(|v| num(v, k)).collect::<R<Vec<f64>>>()?)
                    }
                };
                "colorStops"
            }
            "pointPadding" => {
                only(kind == SeriesKind::Heat)?;
                s.heat_mut().point_padding = padding(x)?;
                "pointPadding"
            }
            "minValue" | "maxValue" => {
                only(kind == SeriesKind::Heat)?;
                let v = opt_num(Some(x), k)?;
                if k == "minValue" {
                    s.heat_mut().min_value = v;
                    "minValue"
                } else {
                    s.heat_mut().max_value = v;
                    "maxValue"
                }
            }
            "showError" => {
                only(matches!(kind, SeriesKind::Line | SeriesKind::Column | SeriesKind::Scatter) && !s.range)?;
                if s.horizontal {
                    return Err("the error bars of a row series are not in the Rust port yet".into());
                }
                let b = boolean(x, k)?;
                // the setter pauses the error paint when false (Paint.IsPaused is not in the port)
                if !b && s.error_paint().is_some() {
                    return Err("'showError': false with an error paint is not in the Rust port yet".into());
                }
                s.error_props_mut().show = b;
                "showError"
            }
            "errorPaint" => {
                only(matches!(kind, SeriesKind::Line | SeriesKind::Column | SeriesKind::Scatter) && !s.range)?;
                if s.horizontal {
                    return Err("the error bars of a row series are not in the Rust port yet".into());
                }
                let p = paint(sc, x, crate::drawing::STYLE_STROKE, k)?;
                let e = s.error_props_mut();
                e.paint = p;
                e.show = p.is_some();
                "errorPaint"
            }
            "rx" => {
                only(kind == SeriesKind::Column)?;
                s.rx = num(x, k)?;
                "rx"
            }
            "ry" => {
                only(kind == SeriesKind::Column)?;
                s.ry = num(x, k)?;
                "ry"
            }
            "padding" if kind == SeriesKind::Treemap => {
                s.treemap_mut().padding = num(x, k)?;
                "padding"
            }
            "cornerRadius" if kind == SeriesKind::Treemap => {
                s.treemap_mut().corner_radius = num(x, k)?;
                "cornerRadius"
            }
            "padding" => {
                only(matches!(kind, SeriesKind::Column | SeriesKind::BoxPlot))?;
                s.padding = num(x, k)?;
                "padding"
            }
            "links" if kind == SeriesKind::Sankey => continue, // read by series_from
            "nodeWidth" | "nodePadding" | "nodeCornerRadius" | "arcSpanDegrees" => {
                only(kind == SeriesKind::Sankey)?;
                let n = num(x, k)?;
                let p = s.sankey_mut();
                match k.as_str() {
                    "nodeWidth" => {
                        p.node_width = n;
                        "nodeWidth"
                    }
                    "nodePadding" => {
                        p.node_padding = n;
                        "nodePadding"
                    }
                    "nodeCornerRadius" => {
                        p.node_corner_radius = n;
                        "nodeCornerRadius"
                    }
                    _ => {
                        p.arc_span_degrees = n;
                        "arcSpanDegrees"
                    }
                }
            }
            "layoutIterations" => {
                only(kind == SeriesKind::Sankey)?;
                s.sankey_mut().layout_iterations = num(x, k)? as i32;
                "layoutIterations"
            }
            "nodeLabelPosition" => {
                only(kind == SeriesKind::Sankey)?;
                s.sankey_mut().label_position = x
                    .as_str()
                    .and_then(crate::sankey::LabelPosition::parse)
                    .ok_or("'nodeLabelPosition' must be auto, inside or outside")?;
                "nodeLabelPosition"
            }
            "layout" => {
                only(kind == SeriesKind::Sankey)?;
                match x.as_str().map(|l| l.to_ascii_lowercase()) {
                    Some(l) if l == "vertical" => {}
                    Some(l) if l == "bipartitearc" => {
                        return Err("the sankey's BipartiteArc layout is not in the Rust port yet".into())
                    }
                    _ => return Err("'layout' must be vertical or bipartiteArc".into()),
                }
                "layout"
            }
            "linkFill" => {
                only(kind == SeriesKind::Sankey)?;
                let p = paint(sc, x, crate::drawing::STYLE_FILL, k)?;
                if p.is_none() {
                    // the ribbons then take a clone of the fill (Paint.CloneTask)
                    return Err("'linkFill': null is not in the Rust port yet".into());
                }
                s.sankey_mut().link_fill = p;
                "linkFill"
            }
            "maxBarWidth" => {
                only(matches!(kind, SeriesKind::Column | SeriesKind::BoxPlot | SeriesKind::Financial))?;
                s.max_bar_width = num(x, k)?;
                "maxBarWidth"
            }
            "ignoresBarPosition" => {
                only(kind == SeriesKind::Column)?;
                s.ignores_bar_position = boolean(x, k)?;
                "ignoresBarPosition"
            }
            "stackGroup" => {
                match kind {
                    SeriesKind::Column if s.stacked => s.stack_group = num(x, k)? as i32,
                    SeriesKind::Scatter => {
                        s.scatter_stack_group = if x.is_null() { None } else { Some(num(x, k)? as i32) }
                    }
                    _ => only(false)?,
                }
                "stackGroup"
            }
            "zIndex" => {
                s.zindex = num(x, k)?;
                "zIndex"
            }
            "scalesXAt" => {
                only(!polar)?;
                s.scales_x_at = num(x, k)? as usize;
                "scalesXAt"
            }
            "scalesYAt" => {
                only(!polar)?;
                s.scales_y_at = num(x, k)? as usize;
                "scalesYAt"
            }
            "showDataLabels" => {
                only(matches!(
                    kind,
                    SeriesKind::Column
                        | SeriesKind::Pie
                        | SeriesKind::PolarLine
                        | SeriesKind::Treemap
                        | SeriesKind::Sankey
                ))?;
                s.show_data_labels = boolean(x, k)?;
                "showDataLabels"
            }
            "dataLabelsPaint" => {
                only(matches!(
                    kind,
                    SeriesKind::Column
                        | SeriesKind::Pie
                        | SeriesKind::PolarLine
                        | SeriesKind::Treemap
                        | SeriesKind::Sankey
                ))?;
                // the setter: a paint shows the labels
                s.data_labels_paint = paint(sc, x, crate::drawing::STYLE_TEXT, k)?;
                s.show_data_labels = s.data_labels_paint.is_some();
                "dataLabelsPaint"
            }
            "dataLabelsSize" => {
                s.data_labels_size = num(x, k)?;
                "dataLabelsSize"
            }
            "dataLabelsRotation" => {
                s.data_labels_rotation = rotation(x, k)?;
                "dataLabelsRotation"
            }
            "dataLabelsMaxWidth" => {
                s.data_labels_max_width = num(x, k)?;
                "dataLabelsMaxWidth"
            }
            "dataLabelsPadding" => {
                s.data_labels_padding = padding(x)?;
                "dataLabelsPadding"
            }
            "dataLabelsPosition" if kind == SeriesKind::Pie => {
                s.pie_mut().labels_position = x
                    .as_str()
                    .and_then(crate::pie::PolarPosition::parse)
                    .ok_or("'dataLabelsPosition' must be middle, chartCenter, end, start or outer")?;
                "dataLabelsPosition"
            }
            "dataLabelsPosition" if polar => {
                s.polar_mut().labels_position = x
                    .as_str()
                    .and_then(crate::pie::PolarPosition::parse)
                    .ok_or("'dataLabelsPosition' must be middle, chartCenter, end, start or outer")?;
                "dataLabelsPosition"
            }
            "isClosed" => {
                only(polar)?;
                s.polar_mut().is_closed = boolean(x, k)?;
                "isClosed"
            }
            "scalesAngleAt" | "scalesRadiusAt" => {
                only(polar)?;
                let n = num(x, k)? as usize;
                if k == "scalesAngleAt" {
                    s.polar_mut().scales_angle_at = n;
                    "scalesAngleAt"
                } else {
                    s.polar_mut().scales_radius_at = n;
                    "scalesRadiusAt"
                }
            }
            "angleToolTipLabelFormatter" | "radiusToolTipLabelFormatter" => {
                only(polar)?;
                let t = x.as_str().ok_or_else(|| format!("'{k}' must be a template"))?;
                let names = crate::series::POINT_NAMES;
                let t = Some(Template::parse_with(t, &names, Some(crate::template::Kind::Num), fx)?);
                if k.starts_with('a') {
                    s.polar_mut().angle_tooltip_formatter = t;
                    "angleToolTipLabelFormatter"
                } else {
                    s.polar_mut().radius_tooltip_formatter = t;
                    "radiusToolTipLabelFormatter"
                }
            }
            "dataLabelsPosition" => {
                s.data_labels_position = x
                    .as_str()
                    .and_then(crate::series::LabelsPosition::parse)
                    .ok_or("'dataLabelsPosition' must be end, start, middle, top, bottom, left or right")?;
                "dataLabelsPosition"
            }
            "dataLabelsTranslate" => {
                let a = x.as_arr().filter(|a| a.len() == 2).ok_or("'dataLabelsTranslate' must be [x, y]")?;
                s.data_labels_translate = Some((num(&a[0], k)? as f32, num(&a[1], k)? as f32));
                "dataLabelsTranslate"
            }
            "dataLabelsFormatter" => {
                let t = x.as_str().ok_or("'dataLabelsFormatter' must be a template")?;
                let names = crate::series::POINT_NAMES;
                s.data_labels_formatter = Some(Template::parse_with(t, &names, Some(crate::template::Kind::Num), fx)?);
                "dataLabelsFormatter"
            }
            "dataLabel" => {
                let mut d = crate::series::DataLabel::default();
                for (name, y) in obj(x)? {
                    match name.as_str() {
                        "draw" => d.program = Some(std::rc::Rc::new(crate::program::Program::parse(y, fx)?)),
                        "translateTransform" => {
                            let a = y.as_arr().filter(|a| a.len() == 2).ok_or("'translateTransform' is [x, y]")?;
                            d.translate =
                                Some(crate::motion::Pt::new(num(&a[0], name)? as f32, num(&a[1], name)? as f32));
                        }
                        _ => {
                            return Err(format!(
                                "dataLabel '{name}' is not in the Rust port yet (draw, translateTransform)"
                            ))
                        }
                    }
                }
                s.data_label = Some(Box::new(d));
                continue;
            }
            "pointStyle" => {
                s.point_style.clear();
                for (name, t) in obj(x)? {
                    if !matches!(name.as_str(), "fill" | "stroke" | "rotateTransform" | "opacity" | "strokeThickness") {
                        return Err(format!("pointStyle '{name}' is not in the Rust port yet"));
                    }
                    let t = t.as_str().ok_or("a pointStyle entry must be a template")?;
                    let names = crate::series::POINT_NAMES;
                    s.point_style.push((name.clone(), Template::parse_with(t, &names, None, fx)?));
                }
                continue;
            }
            "gaugeValue" => {
                // read by the "gauge" constructor (a background ignores it)
                only(s.pie_props().is_some_and(|p| p.gauge))?;
                continue;
            }
            "pushout"
            | "innerRadius"
            | "outerRadiusOffset"
            | "hoverPushout"
            | "relativeInnerRadius"
            | "relativeOuterRadius"
            | "maxRadialColumnWidth"
            | "cornerRadius" => {
                only(kind == SeriesKind::Pie)?;
                let n = num(x, k)?;
                let p = s.pie_mut();
                match k.as_str() {
                    "pushout" => p.pushout = n,
                    "innerRadius" => p.inner_radius = n,
                    "outerRadiusOffset" => p.outer_radius_offset = n,
                    "hoverPushout" => p.hover_pushout = n,
                    "relativeInnerRadius" => p.relative_inner_radius = n,
                    "relativeOuterRadius" => p.relative_outer_radius = n,
                    "maxRadialColumnWidth" => p.max_radial_column_width = n,
                    _ => p.corner_radius = n,
                }
                match k.as_str() {
                    "pushout" => "pushout",
                    "innerRadius" => "innerRadius",
                    "outerRadiusOffset" => "outerRadiusOffset",
                    "hoverPushout" => "hoverPushout",
                    "relativeInnerRadius" => "relativeInnerRadius",
                    "relativeOuterRadius" => "relativeOuterRadius",
                    "maxRadialColumnWidth" => "maxRadialColumnWidth",
                    _ => "cornerRadius",
                }
            }
            "invertedCornerRadius" | "isFillSeries" | "isRelativeToMinValue" => {
                only(kind == SeriesKind::Pie)?;
                let b = boolean(x, k)?;
                match k.as_str() {
                    "invertedCornerRadius" => {
                        s.pie_mut().inverted_corner_radius = b;
                        "invertedCornerRadius"
                    }
                    "isFillSeries" => {
                        s.pie_mut().is_fill_series = b;
                        "isFillSeries"
                    }
                    _ => {
                        s.pie_mut().is_relative_to_min_value = b;
                        "isRelativeToMinValue"
                    }
                }
            }
            "radialAlign" => {
                only(kind == SeriesKind::Pie)?;
                s.pie_mut().radial_align = x
                    .as_str()
                    .and_then(crate::pie::RadialAlign::parse)
                    .ok_or("'radialAlign' must be outer, center or inner")?;
                "radialAlign"
            }
            "toolTipLabelFormatter" => {
                only(kind == SeriesKind::Pie)?;
                let t = x.as_str().ok_or_else(|| format!("'{k}' must be a template"))?;
                let names = crate::series::POINT_NAMES;
                s.pie_mut().tooltip_formatter =
                    Some(Template::parse_with(t, &names, Some(crate::template::Kind::Num), fx)?);
                "toolTipLabelFormatter"
            }
            _ => return Err(format!("series property '{k}' is not in the Rust port yet")),
        };
        if !s.user_set.contains(&key) {
            s.user_set.push(key);
        }
    }
    Ok(())
}

/// "drawMarginFrame": {"type": "drawMarginFrame", "fill", "stroke"}.
fn frame_from(sc: &mut Scene, v: &Json) -> R<DrawMarginFrame> {
    let mut f = DrawMarginFrame::default();
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" => {}
            "fill" => f.fill = paint(sc, x, crate::drawing::STYLE_FILL, k)?,
            "stroke" => f.stroke = paint(sc, x, crate::drawing::STYLE_STROKE, k)?,
            _ => return Err(format!("drawMarginFrame property '{k}' is not in the Rust port yet")),
        }
    }
    Ok(f)
}

fn title_from(sc: &mut Scene, v: &Json) -> R<Title> {
    if v.get("type").and_then(|t| t.as_str()) != Some("label") {
        return Err("the title must be a \"label\" in the Rust slice".into());
    }
    let mut t = Title::new(sc);
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" => {}
            "text" => {
                let s = x.as_str().ok_or("'text' must be a string")?.to_string();
                sc.geoms[t.label].label_mut().text = s;
            }
            "textSize" => sc.geoms[t.label].set_text_size(num(x, k)? as f32),
            "padding" => sc.geoms[t.label].set_padding(padding(x)?),
            "paint" => {
                let p = paint(sc, x, crate::drawing::STYLE_TEXT, k)?;
                t.paint_user_set = true;
                t.set_paint(sc, p);
            }
            _ => return Err(format!("label property '{k}' is not in the Rust slice")),
        }
    }
    Ok(t)
}

fn chart_from(v: &Json, index: usize, animations: bool, e: &Engine) -> R<Chart> {
    let (host, fx) = (&e.host, &e.functions);
    let chart_type = v.get("chart").and_then(|t| t.as_str());
    let (is_pie, is_polar) = match chart_type {
        None | Some("cartesian") | Some("treemap") | Some("sankey") | Some("map") => (false, false),
        Some("pie") => (true, false),
        Some("polar") => (false, true),
        Some(t) => {
            return Err(format!(
                "chart type '{t}' is not in the Rust slice (cartesian, pie, polar, treemap, sankey, map)"
            ))
        }
    };
    let is_cartesian = !is_pie && !is_polar && matches!(chart_type, None | Some("cartesian"));
    let id = v.get("id").and_then(|x| x.as_str()).map(String::from).unwrap_or_else(|| format!("chart{index}"));
    let mut c = Chart::new(id, animations, host.clone());
    if is_pie {
        c.kind = crate::chart::ChartKind::Pie(crate::pie::PieView::default());
    }
    if is_polar {
        c.kind = crate::chart::ChartKind::Polar(crate::polar::PolarView::default());
    }
    match chart_type {
        Some("treemap") => c.kind = crate::chart::ChartKind::Treemap,
        Some("sankey") => c.kind = crate::chart::ChartKind::Sankey,
        _ => {}
    }
    c.st.scene.set_time(e.time);
    if chart_type == Some("map") {
        let map = active_map(v, e)?;
        c.kind = crate::chart::ChartKind::Map(Box::new(crate::map::MapView::new(map, &mut c.st.scene)));
        // GeoMap's TooltipTextSize
        c.tooltip_text_size = 14.0;
        map_chart_from(&mut c, v, fx)?;
    }
    if let Some(d) = v.get("defaults") {
        c.defaults = obj(d)?.clone();
        if let Some((k, _)) = c.defaults.iter().find(|(k, _)| !DEFAULT_KEYS.contains(&k.as_str())) {
            return Err(format!("\"defaults\" for '{k}' are not in the Rust port yet"));
        }
    }
    for (k, x) in obj(v)? {
        match k.as_str() {
            "chart" | "$comment" | "test" | "id" | "row" | "column" | "rowSpan" | "columnSpan" | "defaults"
            | "resources" | "sharedAxes" => {}
            // host layout (HostEngine: accepted and ignored)
            "margin" => {}
            // the behaviors (the document reads them, Behaviors::from_spec): a chart's "on"; the root's "state" and
            // "watch" (a single chart is the root)
            "on" | "state" | "watch" => {}
            // zooming and panning: the pointer handlers read it (panning and zooming are step 12)
            "zoomMode" => {
                let m = x.as_str().ok_or("'zoomMode' must be a string")?;
                c.zoom_mode = crate::chart::zoom_mode(m).ok_or_else(|| format!("'{m}' is not a zoomMode"))?;
            }
            "legendPosition"
            | "legendTextPaint"
            | "legendTextSize"
            | "legendBackgroundPaint"
            | "tooltipPosition"
            | "tooltipBackgroundPaint"
            | "tooltipTextPaint"
            | "tooltipTextSize"
            | "findingStrategy"
            | "initialRotation"
            | "maxAngle"
            | "minValue"
            | "maxValue"
            | "isClockwise"
            | "totalAngle"
            | "innerRadius"
            | "fitToBounds"
            | "drawMargin"
            | "matchAxesScreenDataRatio"
            | "zoomingSpeed" => chart_prop(&mut c, k, x)?,
            "legend" if x.get("type").and_then(|t| t.as_str()) == Some("heatLegend") => {
                let mut h = crate::heat::HeatLegend::default();
                for (lk, lv) in obj(x)? {
                    match lk.as_str() {
                        "type" | "$comment" => {}
                        "badgePadding" => h.badge_padding = padding(lv)?,
                        "badgeWidth" => h.badge_width = opt_num(Some(lv), lk)?,
                        _ => return Err(format!("heat legend property '{lk}' is not in the Rust port yet")),
                    }
                }
                c.legend.heat = Some(Box::new(h));
            }
            "legend" => {
                if x.get("type").and_then(|t| t.as_str()) != Some("legend") {
                    return Err("'legend' must be a \"legend\"".into());
                }
                let mut t = crate::legend::LegendTemplate { layout: None, item: None };
                for (lk, lv) in obj(x)? {
                    match lk.as_str() {
                        "type" | "$comment" => {}
                        "layout" => t.layout = Some(crate::elements::ElementTemplate::parse(lv, &[], fx)?),
                        "item" => {
                            t.item =
                                Some(crate::elements::ElementTemplate::parse(lv, &["series", "visible", "index"], fx)?)
                        }
                        _ => return Err(format!("legend property '{lk}' is not in the Rust port yet")),
                    }
                }
                c.legend.template = Some(Box::new(t));
            }
            k if chart_type == Some("map") && MAP_KEYS.contains(&k) => {}
            "series" if chart_type == Some("map") => {}
            "sections" | "drawMarginFrame" | "xAxes" | "yAxes" if !is_cartesian => {
                return Err(format!("'{k}' is not a {} chart property", chart_type.unwrap_or("cartesian")))
            }
            "angleAxes" | "radiusAxes" => {
                let crate::chart::ChartKind::Polar(view) = &mut c.kind else {
                    return Err(format!("'{k}' is a polar chart property"));
                };
                for a in x.as_arr().ok_or_else(|| format!("'{k}' must be an array"))? {
                    let mut axis = view.new_axis();
                    polar_axis_from(&mut c.st.scene, &mut axis, &with_defaults(a, &c.defaults)?, fx)?;
                    if k == "angleAxes" {
                        view.angle_axes.push(axis);
                    } else {
                        view.radius_axes.push(axis);
                    }
                }
            }
            "sections" => {
                for sec in x.as_arr().ok_or("'sections' must be an array")? {
                    let sec = section_from(&mut c.st.scene, sec)?;
                    c.cartesian_mut().sections.push(sec);
                }
            }
            "title" => c.title = Some(title_from(&mut c.st.scene, x)?),
            "drawMarginFrame" => {
                if !x.is_null() {
                    if x.get("type").and_then(|t| t.as_str()) != Some("drawMarginFrame") {
                        return Err("the draw margin frame must be a \"drawMarginFrame\"".into());
                    }
                    let f = frame_from(&mut c.st.scene, x)?;
                    c.cartesian_mut().draw_margin_frame = Some(f);
                }
            }
            "series" => {
                for s in x.as_arr().ok_or("'series' must be an array")? {
                    let s = series_from(&mut c.st.scene, s, &c.defaults, fx)?;
                    check_series_kind(&c, &s)?;
                    c.series.push(s);
                }
            }
            "xAxes" => {
                for a in x.as_arr().ok_or("'xAxes' must be an array")? {
                    let a = axis_from(&mut c.st.scene, &with_defaults(a, &c.defaults)?, fx)?;
                    c.cartesian_mut().x_axes.push(a);
                }
            }
            "yAxes" => {
                for a in x.as_arr().ok_or("'yAxes' must be an array")? {
                    let a = axis_from(&mut c.st.scene, &with_defaults(a, &c.defaults)?, fx)?;
                    c.cartesian_mut().y_axes.push(a);
                }
            }
            "background" => c.background = Some(parse_color(x.as_str().ok_or("'background' must be a color")?)?),
            "tooltip" => tooltip_from(&mut c, x, fx)?,
            "visualElements" => {
                for g in x.as_arr().ok_or("'visualElements' must be an array")? {
                    let vis = visual_from(&mut c, g, fx)?;
                    c.visuals.push(vis);
                }
            }
            _ => return Err(format!("chart property '{k}' is not in the Rust slice")),
        }
    }
    if let crate::chart::ChartKind::Polar(view) = &mut c.kind {
        // GetDefaultPolarAxis on the first measure for the missing ones, kept after
        view.default_angle = view.angle_axes.is_empty();
        view.default_radius = view.radius_axes.is_empty();
    }
    Ok(c)
}

/// A pie chart takes pie series only (PieChart.Series is IEnumerable<IPieSeries>), a cartesian chart no pie series.
fn check_series_kind(c: &Chart, s: &Series) -> R<()> {
    // TreemapChartEngine casts every series to ITreemapSeries; a sankey series' Invalidate casts the chart
    let chart = match c.kind {
        crate::chart::ChartKind::Pie(_) => SeriesKind::Pie,
        crate::chart::ChartKind::Polar(_) => SeriesKind::PolarLine,
        crate::chart::ChartKind::Treemap => SeriesKind::Treemap,
        crate::chart::ChartKind::Sankey => SeriesKind::Sankey,
        crate::chart::ChartKind::Cartesian(_) => SeriesKind::Line,
        crate::chart::ChartKind::Map(_) => return Err("a map's series must be \"heatLand\" series".into()),
    };
    let series = match s.kind {
        SeriesKind::Pie | SeriesKind::PolarLine | SeriesKind::Treemap | SeriesKind::Sankey => s.kind,
        _ => SeriesKind::Line,
    };
    if chart == series {
        return Ok(());
    }
    let name = match chart {
        SeriesKind::Pie => "pie",
        SeriesKind::PolarLine => "polar",
        SeriesKind::Treemap => "treemap",
        SeriesKind::Sankey => "sankey",
        _ => "cartesian",
    };
    Err(format!("a {name} chart cannot take a '{}' series", s.type_name))
}

/// Ext.Gauges.AssignSlots (XamlGeneration.SetupGaugeSeries / SetupBackgroundGaugeSeries): each gauge ring's value
/// goes to its slot among the chart's rings (the non-fill pie series), null in the others; a background gets a
/// new 0 per ring.
fn assign_gauge_slots(c: &mut Chart) {
    if !c.is_pie() {
        return;
    }
    let rings: Vec<usize> = c
        .series
        .iter()
        .enumerate()
        .filter(|(_, s)| s.pie_props().is_some_and(|p| !p.is_fill_series))
        .map(|(i, _)| i)
        .collect();
    let n = rings.len();
    for (slot, &si) in rings.iter().enumerate() {
        let s = &mut c.series[si];
        // an angular section keeps its one value (GaugeTypes.AssignSlots slots s_rings only)
        let Some(ring) = s.pie().ring.filter(|_| !s.pie().angular) else { continue };
        s.values = (0..n).map(|j| if j == slot { Item::Entity(ring) } else { Item::Null }).collect();
    }
    for s in c.series.iter_mut() {
        if s.type_name != "gaugeBackground" {
            continue;
        }
        let entities = &mut s.entities;
        s.values = (0..n).map(|_| Item::Entity(entities.add(Entity::new(Model::Value(Some(0.0)))))).collect();
    }
}

/// An axis with the "defaults" of its type ("axis") applied first: the axis' own properties win.
fn with_defaults(v: &Json, defaults: &[(String, Json)]) -> R<Json> {
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("axis");
    let Some((_, d)) = defaults.iter().find(|(k, _)| k == kind) else { return Ok(v.clone()) };
    let own = obj(v)?;
    let mut merged: Vec<(String, Json)> =
        obj(d)?.iter().filter(|(k, _)| !own.iter().any(|(o, _)| o == k)).cloned().collect();
    merged.extend(own.iter().cloned());
    Ok(Json::Obj(merged))
}

/// The chart properties a "set" operation can change too.
fn chart_prop(c: &mut Chart, k: &str, x: &Json) -> R<()> {
    let sc = &mut c.st.scene;
    match k {
        "legendPosition" => {
            c.legend_position = x
                .as_str()
                .and_then(LegendPosition::parse)
                .ok_or("'legendPosition' must be hidden, top, left, right or bottom")?
        }
        "legendTextPaint" => c.legend_text_paint = paint(sc, x, crate::drawing::STYLE_TEXT, k)?,
        "legendTextSize" => c.legend_text_size = num(x, k)?,
        "legendBackgroundPaint" => c.legend_background_paint = paint(sc, x, crate::drawing::STYLE_FILL, k)?,
        "tooltipPosition" => {
            c.tooltip_position = x
                .as_str()
                .and_then(crate::hover::TooltipPosition::parse)
                .ok_or("'tooltipPosition' must be hidden, auto, top, bottom, left, right or center")?
        }
        "tooltipTextPaint" => c.tooltip_text_paint = paint(sc, x, crate::drawing::STYLE_TEXT, k)?,
        "tooltipTextSize" => c.tooltip_text_size = num(x, k)?,
        "tooltipBackgroundPaint" => c.tooltip_background_paint = paint(sc, x, crate::drawing::STYLE_FILL, k)?,
        "drawMargin" | "matchAxesScreenDataRatio" | "zoomingSpeed"
            if matches!(c.kind, crate::chart::ChartKind::Cartesian(_)) =>
        {
            match k {
                // Margin: a number, [horizontal, vertical] or [left, top, right, bottom]; null = Auto
                "drawMargin" => {
                    c.draw_margin = match x {
                        Json::Null => [f32::NAN; 4],
                        Json::Num(n) => [*n as f32; 4],
                        Json::Arr(a) => {
                            let mut q = Vec::with_capacity(4);
                            for e in a {
                                q.push(if e.is_null() { f32::NAN } else { num(e, k)? as f32 });
                            }
                            match q.len() {
                                2 => [q[0], q[1], q[0], q[1]],
                                4 => [q[0], q[1], q[2], q[3]],
                                _ => return Err("'drawMargin' must be a number or 2 or 4 numbers".into()),
                            }
                        }
                        _ => return Err("'drawMargin' must be a number or 2 or 4 numbers".into()),
                    }
                }
                "matchAxesScreenDataRatio" => c.match_axes_screen_data_ratio = boolean(x, k)?,
                _ => c.zooming_speed = num(x, k)?,
            }
        }
        "findingStrategy" => {
            c.st.finding_strategy = x
                .as_str()
                .and_then(crate::hover::FindingStrategy::parse)
                .ok_or("'findingStrategy' is not a strategy")?
        }
        "initialRotation" | "totalAngle" | "innerRadius" | "fitToBounds" if c.is_polar() => {
            let crate::chart::ChartKind::Polar(view) = &mut c.kind else { unreachable!() };
            match k {
                "initialRotation" => view.initial_rotation = num(x, k)?,
                "totalAngle" => view.total_angle = num(x, k)?,
                "innerRadius" => view.inner_radius = num(x, k)?,
                _ => view.fit_to_bounds = boolean(x, k)?,
            }
        }
        "initialRotation" | "maxAngle" | "minValue" | "maxValue" | "isClockwise" => {
            let crate::chart::ChartKind::Pie(view) = &mut c.kind else {
                return Err(format!("'{k}' is a pie chart property"));
            };
            match k {
                "initialRotation" => view.initial_rotation = num(x, k)?,
                "maxAngle" => view.max_angle = num(x, k)?,
                "minValue" => view.min_value = num(x, k)?,
                "maxValue" => view.max_value = if x.is_null() { f64::NAN } else { num(x, k)? },
                _ => view.is_clockwise = boolean(x, k)?,
            }
        }
        _ => return Err(format!("'set {k}' on a chart is not in the Rust port yet")),
    }
    Ok(())
}

pub fn load(e: &mut Engine, text: &str, animations: bool) -> R<usize> {
    let root = json::parse(text)?;
    let entries: Vec<&Json> = match root.get("charts") {
        Some(Json::Arr(a)) => a.iter().collect(),
        _ => vec![&root],
    };
    let mut doc = Document {
        charts: Vec::new(),
        ids: Vec::new(),
        outbox: Default::default(),
        behaviors: crate::behaviors::Behaviors::from_spec(&root)?,
        groups: Vec::new(),
    };
    let mut charts = Vec::new();
    let mut resources: Vec<(String, Json)> = match root.get("resources") {
        Some(r) => obj(r)?.clone(),
        None => Vec::new(),
    };
    for (i, entry) in entries.iter().enumerate() {
        if !std::ptr::eq(*entry, &root) {
            if let Some(r) = entry.get("resources") {
                resources.extend(obj(r)?.iter().cloned());
            }
        }
        let entry = resolve(entry, &resources);
        charts.push(chart_from(&entry, i, animations, e)?);
    }
    for c in charts.iter() {
        if let crate::chart::ChartKind::Cartesian(v) = &c.kind {
            if c.match_axes_screen_data_ratio && (v.x_axes.len() > 1 || v.y_axes.len() > 1) {
                return Err("MatchAxesScreenDataRatio only supports one axis for both X and Y.".into());
            }
        }
    }
    // SharedAxes.Set per group: each axis shares its bounds and limits with the others of its group
    if let Some(shared) = root.get("sharedAxes") {
        let bad = "'sharedAxes' must be an array of arrays of axis ids";
        for group in shared.as_arr().ok_or(bad)? {
            let id = e.next_group;
            e.next_group += 1;
            for (member, a) in group.as_arr().ok_or(bad)?.iter().enumerate() {
                let a = a.as_str().ok_or(bad)?;
                let axis = charts
                    .iter_mut()
                    .filter_map(|c| match &mut c.kind {
                        crate::chart::ChartKind::Cartesian(v) => Some(v),
                        _ => None,
                    })
                    .flat_map(|v| v.x_axes.iter_mut().chain(v.y_axes.iter_mut()))
                    .find(|x| x.spec_id.as_deref() == Some(a))
                    .ok_or_else(|| format!("'sharedAxes': no cartesian axis with id '{a}'"))?;
                if axis.shared.is_some() {
                    return Err(format!("'{a}' is in two 'sharedAxes' groups (not in the Rust port)"));
                }
                axis.shared = Some((id, member as u16));
            }
            doc.groups.push(crate::zoom::SharedGroup { id, charts: Vec::new() });
        }
    }
    for mut c in charts {
        assign_gauge_slots(&mut c); // Spec.AfterApply
        let h = e.charts.next_handle();
        doc.ids.push((c.spec_id.clone(), h, Target::Chart));
        for (si, s) in c.series.iter().enumerate() {
            if let Some(id) = &s.spec_id {
                doc.ids.push((id.clone(), h, Target::Series(si)));
            }
        }
        if let crate::chart::ChartKind::Map(v) = &c.kind {
            for (si, s) in v.series.iter().enumerate() {
                if let Some(id) = &s.spec_id {
                    doc.ids.push((id.clone(), h, Target::MapSeries(si)));
                }
            }
        }
        let axes = match &c.kind {
            crate::chart::ChartKind::Cartesian(v) => (&v.x_axes[..], &v.y_axes[..]),
            _ => (&[][..], &[][..]),
        };
        register_visuals(&mut doc, h, &c.visuals);
        for (ai, a) in axes.0.iter().enumerate() {
            if let Some(id) = &a.spec_id {
                doc.ids.push((id.clone(), h, Target::XAxis(ai)));
            }
        }
        for (ai, a) in axes.1.iter().enumerate() {
            if let Some(id) = &a.spec_id {
                doc.ids.push((id.clone(), h, Target::YAxis(ai)));
            }
        }
        if let crate::chart::ChartKind::Cartesian(v) = &c.kind {
            for (i, sec) in v.sections.iter().enumerate() {
                if let Some(id) = &sec.spec_id {
                    doc.ids.push((id.clone(), h, Target::Section(i)));
                }
            }
        }
        c.loaded = true;
        c.request_update(); // OnDrawnViewLoaded -> Load -> Update
        let inserted = e.charts.insert(c);
        debug_assert_eq!(inserted, h);
        doc.charts.push(h);
    }
    Ok(e.documents.insert(doc))
}

/// The ids of a chart's visual elements and of the drawn elements in them.
fn register_visuals(doc: &mut Document, h: usize, visuals: &[crate::visual::Visual]) {
    for (vi, vis) in visuals.iter().enumerate() {
        if let Some(id) = &vis.id {
            doc.ids.push((id.clone(), h, Target::Visual(vi)));
        }
        for (id, g) in vis.element_ids.iter() {
            doc.ids.push((id.clone(), h, Target::Element(*g)));
        }
    }
}

fn reindex(e: &mut Engine, d: usize, h: usize) {
    let c = e.charts.get(h).unwrap();
    let doc = e.documents.get_mut(d).unwrap();
    doc.ids.retain(|(_, ch, t)| {
        !(*ch == h && matches!(t, Target::Series(_) | Target::MapSeries(_) | Target::Visual(_) | Target::Element(_)))
    });
    register_visuals(doc, h, &c.visuals);
    for (si, s) in c.series.iter().enumerate() {
        if let Some(id) = &s.spec_id {
            doc.ids.push((id.clone(), h, Target::Series(si)));
        }
    }
    if let crate::chart::ChartKind::Map(v) = &c.kind {
        for (si, s) in v.series.iter().enumerate() {
            if let Some(id) = &s.spec_id {
                doc.ids.push((id.clone(), h, Target::MapSeries(si)));
            }
        }
    }
}

/// One operation of the update API (Runtime.ApplyOne; the engine handles "if" and "state" first): its result
/// (a command's), or null.
pub fn apply_one(e: &mut Engine, d: usize, op: &Json) -> R<Json> {
    let now = e.time.now_ticks();
    let name = op.get("op").and_then(|x| x.as_str()).ok_or("an operation needs \"op\"")?;
    let target = op.get("target").and_then(|x| x.as_str()).ok_or("the Rust slice needs a \"target\"")?;
    let (h, t) = e
        .documents
        .get(d)
        .unwrap()
        .ids
        .iter()
        .find(|(id, _, _)| id == target)
        .map(|(_, h, t)| (*h, *t))
        .ok_or_else(|| format!("no object with id '{target}'"))?;
    if e.charts.get(h).is_some_and(|c| c.is_map()) {
        let r = apply_map(e, h, t, name, op)?;
        if name == "set" && op.get("path").and_then(|x| x.as_str()) == Some("series") {
            reindex(e, d, h);
        }
        return match r {
            Some(r) => Ok(r),
            None => Err(format!("operation '{name}' on '{target}' (a map) is not in the Rust port yet")),
        };
    }
    if let (Target::Visual(vi), "set") = (t, name) {
        // a visual's property (ChartElement.SetProperty: PropertyChanged -> the chart updates)
        let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
        let v = op.get("value").ok_or("'value' is required")?;
        let chart = e.charts.get_mut(h).ok_or("the chart was removed")?;
        let sc = &mut chart.st.scene;
        match &mut chart.visuals[vi].kind {
            crate::visual::VisualKind::Needle(n) => needle_prop(sc, n, path, v)?,
            crate::visual::VisualKind::Ticks(t) => ticks_prop(sc, t, path, v)?,
            crate::visual::VisualKind::Spec(_) => {
                return Err(format!("'set {path}' on a visual is not in the Rust port yet"))
            }
        }
        chart.request_update();
        return Ok(Json::Null);
    }
    if let (Target::Element(g), "set") = (t, name) {
        // Runtime.Set on a drawn element: a DrawnGeometry's variable (ISpecVariables), then the canvas redraws
        let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
        let v = op.get("value").ok_or("'value' is required")?;
        let chart = e.charts.get_mut(h).ok_or("the chart was removed")?;
        let gm = &mut chart.st.scene.geoms[g];
        if gm.kind != crate::drawing::Kind::Drawn || !gm.has_var(path) {
            return Err(format!("'set {path}' on a drawn element is not in the Rust port yet"));
        }
        gm.set_var(path, num(v, "value")? as f32);
        chart.st.canvas.invalidate();
        return Ok(Json::Null);
    }
    if let (Target::Section(i), "set") = (t, name) {
        // a section's limits (CoreSection: NaN is null; PropertyChanged, then an update, when the value changes)
        let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
        let v = op.get("value").ok_or("'value' is required")?;
        let value = Section::limit(if v.is_null() { None } else { Some(num(v, path)?) });
        let chart = e.charts.get_mut(h).ok_or("the chart was removed")?;
        let sec = &mut chart.cartesian_mut().sections[i];
        let slot = match path {
            "xi" => &mut sec.xi,
            "xj" => &mut sec.xj,
            "yi" => &mut sec.yi,
            "yj" => &mut sec.yj,
            _ => return Err(format!("'set {path}' on a section is not in the Rust port yet")),
        };
        if *slot != value {
            *slot = value;
            chart.request_update();
        }
        return Ok(Json::Null);
    }
    let si = match t {
        Target::Series(i) => Some(i),
        _ => None,
    };
    let fx = &e.functions;
    let chart = e.charts.get_mut(h).ok_or("the chart was removed")?;
    let index = |len: usize| -> R<usize> {
        let i = match op.get("index") {
            Some(x) => num(x, "index")? as i64,
            None => 0,
        };
        let i = if i < 0 { len as i64 + i } else { i };
        if i < 0 {
            return Err("index out of range".into());
        }
        Ok(i as usize)
    };
    if let (Target::XAxis(ai) | Target::YAxis(ai), "set") = (t, name) {
        let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
        let v = op.get("value").ok_or("'value' is required")?;
        let crate::chart::ChartKind::Cartesian(view) = &mut chart.kind else {
            unreachable!("a cartesian chart's axis")
        };
        let a = if matches!(t, Target::XAxis(_)) { &mut view.x_axes[ai] } else { &mut view.y_axes[ai] };
        axis_prop(&mut chart.st.scene, a, path, v, fx)?;
        chart.request_update(); // a property changed -> Update
        return Ok(Json::Null);
    }
    match (name, si) {
        ("append" | "insert" | "remove" | "replace" | "clear", Some(si)) => {
            let s = &mut chart.series[si];
            let model = s.model;
            match name {
                "append" => {
                    for v in op.get("values").and_then(|x| x.as_arr()).ok_or("'values' must be an array")? {
                        s.values.push(item(&mut s.entities, v, model)?);
                    }
                }
                "insert" => {
                    let mut i = index(s.values.len())?;
                    for v in op.get("values").and_then(|x| x.as_arr()).ok_or("'values' must be an array")? {
                        if i > s.values.len() {
                            return Err("index out of range".into());
                        }
                        let it = item(&mut s.entities, v, model)?;
                        s.values.insert(i, it);
                        i += 1;
                    }
                }
                "remove" => {
                    let i = index(s.values.len())?;
                    let n = op.get("count").and_then(|x| x.as_f64()).unwrap_or(1.0) as usize;
                    for _ in 0..n {
                        if i >= s.values.len() {
                            return Err("index out of range".into());
                        }
                        s.values.remove(i);
                    }
                }
                "replace" => {
                    let i = index(s.values.len())?;
                    if i >= s.values.len() {
                        return Err("index out of range".into());
                    }
                    s.values[i] = item(&mut s.entities, op.get("value").ok_or("'value' is required")?, model)?;
                }
                _ => s.values.clear(),
            }
            // the collection changed -> Update; a sankey's values are a List<SankeyNode> (Ext.Hierarchy), which
            // tells nobody
            if s.kind != SeriesKind::Sankey {
                chart.request_update();
            }
            Ok(Json::Null)
        }
        ("set", Some(si))
            if chart.series[si].pie_props().is_some_and(|p| p.ring.is_some())
                && op.get("path").and_then(|x| x.as_str()).is_some_and(|p| p.eq_ignore_ascii_case("gaugeValue")) =>
        {
            // GaugeTypes.TrySetGaugeValue: the ring's ObservableValue changes in place (it animates)
            let v = num(op.get("value").ok_or("'value' is required")?, "value")?;
            let s = &mut chart.series[si];
            let ring = s.pie().ring.unwrap();
            s.entities[ring].model = Model::Value(Some(v));
            chart.request_update();
            Ok(Json::Null)
        }
        ("update", Some(si)) => {
            // Runtime.Update: the fields of the item at the index change in place
            let s = &mut chart.series[si];
            let e = match op.get("key") {
                Some(k) => {
                    // the first SpecModel whose key field reads as the same text (ToString)
                    let key = s.key.clone().ok_or("update by key needs a series with \"key\"")?;
                    let want = crate::expr::json_val(Some(k))?.text();
                    s.values
                        .iter()
                        .find_map(|it| match it {
                            Item::Entity(e) => match &s.entities[*e].model {
                                Model::Object(fs) => {
                                    let v = fs.iter().find(|(f, _)| *f == key).map(|(_, v)| v);
                                    let text = crate::expr::json_val(v).ok().and_then(|v| v.text());
                                    (text == want).then_some(*e)
                                }
                                _ => None,
                            },
                            _ => None,
                        })
                        .ok_or_else(|| format!("no item with {key} = {}", want.unwrap_or_default()))?
                }
                None => {
                    let i = index(s.values.len())?;
                    let Some(Item::Entity(e)) = s.values.get(i) else {
                        return Err("'update' needs an entity item (a model, not a number)".into());
                    };
                    *e
                }
            };
            let fields = op.get("fields").ok_or("'fields' is required")?;
            if matches!(s.entities[e].model, Model::Treemap(_) | Model::Sankey(_)) {
                // a TreemapNode or a SankeyNode: plain objects, the chart is not told (it reads them when it
                // measures again)
                for (f, x) in obj(fields)? {
                    let children = match (&s.entities[e].model, f.to_ascii_lowercase().as_str()) {
                        (Model::Treemap(_), "children") => match x {
                            Json::Null => Some(None),
                            Json::Arr(a) => {
                                let mut c = Vec::with_capacity(a.len());
                                for i in a {
                                    c.push(match i {
                                        Json::Null => None,
                                        _ => {
                                            let n = tree_node(&mut s.entities, i)?;
                                            Some(s.entities.add(Entity::new(Model::Treemap(Box::new(n)))))
                                        }
                                    });
                                }
                                Some(Some(c))
                            }
                            _ => return Err("'children' must be an array of nodes".into()),
                        },
                        _ => None,
                    };
                    match (&mut s.entities[e].model, f.to_ascii_lowercase().as_str()) {
                        (Model::Treemap(n), "children") => n.children = children.unwrap(),
                        (Model::Treemap(n), "value") => n.value = num(x, "value")?,
                        (Model::Treemap(n), "name") => n.name = opt_text(x, "name")?,
                        (Model::Sankey(n), "name") => *n = opt_text(x, "name")?,
                        _ => return Err(format!("'update' of '{f}' is not in the Rust port yet")),
                    }
                }
                return Ok(Json::Null);
            }
            for (f, x) in obj(fields)? {
                match &mut s.entities[e].model {
                    Model::Value(v) if f.eq_ignore_ascii_case("value") => *v = opt_num(Some(x), "value")?,
                    Model::Object(fs) => match fs.iter_mut().find(|(k, _)| k == f) {
                        Some((_, old)) => *old = x.clone(),
                        None => fs.push((f.clone(), x.clone())),
                    },
                    _ => return Err(format!("'update' of '{f}' is not in the Rust port yet")),
                }
            }
            chart.request_update(); // the entity changed -> Update
            Ok(Json::Null)
        }
        ("set", Some(si)) => {
            let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
            let v = op.get("value").ok_or("'value' is required")?;
            let s = &mut chart.series[si];
            let mut tmp = Series::of_type(&s.type_name).unwrap();
            if path != "values" {
                series_props(&mut chart.st.scene, &mut tmp, &Json::Obj(vec![(path.into(), v.clone())]), fx)?;
            }
            let replace = |slot: &mut Option<PaintId>, new: Option<PaintId>, deleting: &mut Vec<PaintId>| {
                if let Some(old) = slot.take() {
                    deleting.push(old);
                }
                *slot = new;
            };
            match path {
                "values" => {
                    s.values = match &s.key {
                        Some(key) => keyed_values(&mut s.entities, &s.values, key, v, s.model)?,
                        None => values_from(&mut s.entities, v, s.model)?,
                    };
                    check_mapping(s, now)?;
                }
                "lineSmoothness" => s.line_smoothness = tmp.line_smoothness,
                "geometrySize" => {
                    s.geometry_size = tmp.geometry_size;
                    s.scatter_geometry_size = tmp.scatter_geometry_size;
                }
                "isVisible" => s.is_visible = tmp.is_visible,
                "padding" if s.kind == SeriesKind::Treemap => s.treemap_mut().padding = tmp.treemap().padding,
                "cornerRadius" if s.kind == SeriesKind::Treemap => {
                    s.treemap_mut().corner_radius = tmp.treemap().corner_radius
                }
                "nodeWidth" if s.kind == SeriesKind::Sankey => s.sankey_mut().node_width = tmp.sankey().node_width,
                "nodePadding" if s.kind == SeriesKind::Sankey => {
                    s.sankey_mut().node_padding = tmp.sankey().node_padding
                }
                "nodeCornerRadius" if s.kind == SeriesKind::Sankey => {
                    s.sankey_mut().node_corner_radius = tmp.sankey().node_corner_radius
                }
                "layoutIterations" if s.kind == SeriesKind::Sankey => {
                    s.sankey_mut().layout_iterations = tmp.sankey().layout_iterations
                }
                "nodeLabelPosition" if s.kind == SeriesKind::Sankey => {
                    s.sankey_mut().label_position = tmp.sankey().label_position
                }
                "rx" => s.rx = tmp.rx,
                "ry" => s.ry = tmp.ry,
                "padding" => s.padding = tmp.padding,
                "maxBarWidth" => s.max_bar_width = tmp.max_bar_width,
                "zIndex" => s.zindex = tmp.zindex,
                "name" => s.name = tmp.name,
                "isVisibleAtLegend" => s.is_visible_at_legend = tmp.is_visible_at_legend,
                "stroke" => replace(&mut s.stroke, tmp.stroke, &mut s.deleting),
                "fill" => replace(&mut s.fill, tmp.fill, &mut s.deleting),
                "geometryFill" => replace(&mut s.geometry_fill, tmp.geometry_fill, &mut s.deleting),
                "geometryStroke" => replace(&mut s.geometry_stroke, tmp.geometry_stroke, &mut s.deleting),
                _ => return Err(format!("'set {path}' is not in the Rust slice")),
            }
            if let Some(k) = tmp.user_set.last() {
                if !s.user_set.contains(k) {
                    s.user_set.push(k);
                }
            }
            chart.request_update();
            Ok(Json::Null)
        }
        ("set", None) if t == Target::Chart && op.get("path").and_then(|x| x.as_str()) == Some("series") => {
            // a new series collection: the old instances leave (the visuals collector removes them on the next
            // measure), the new ones are added
            let mut new = Vec::new();
            for v in op.get("value").and_then(|x| x.as_arr()).ok_or("'series' must be an array")? {
                let s = series_from(&mut chart.st.scene, v, &chart.defaults, fx)?;
                check_series_kind(chart, &s)?;
                new.push(s);
            }
            let old = std::mem::replace(&mut chart.series, new);
            chart.removed_series.extend(old);
            // the view's Series property changed: CoreChart.ResetNextSeriesId (themed colors restart)
            chart.reset_next_series_id();
            assign_gauge_slots(chart);
            chart.request_update();
            reindex(e, d, h);
            Ok(Json::Null)
        }
        ("set", None) if t == Target::Chart && op.get("path").and_then(|x| x.as_str()) == Some("visualElements") => {
            // a new visual elements collection: the old ones leave the canvas in the next CollectVisuals
            let mut new = Vec::new();
            for g in op.get("value").and_then(|x| x.as_arr()).ok_or("'visualElements' must be an array")? {
                new.push(visual_from(chart, g, fx)?);
            }
            let old = std::mem::replace(&mut chart.visuals, new);
            chart.removed_visuals.extend(old);
            chart.request_update();
            reindex(e, d, h);
            Ok(Json::Null)
        }
        ("set", None) if t == Target::Chart => {
            let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
            let v = op.get("value").ok_or("'value' is required")?;
            chart_prop(chart, path, v)?;
            chart.request_update(); // a property changed -> Update
            Ok(Json::Null)
        }
        ("style", Some(si)) => {
            // Runtime.Style: properties of one point's drawn visual (null restores the series' paint)
            let i = num(op.get("index").ok_or("'index' is required")?, "index")? as i32;
            let set = op.get("set").ok_or("'set' is required")?;
            let s = &mut chart.series[si];
            let sc = &mut chart.st.scene;
            let point = s
                .fetch(&mut sc.points, now)
                .into_iter()
                .find(|&p| sc.points[p].entity_index == i)
                .ok_or_else(|| format!("the series has no point {i}"))?;
            let visual = sc.points[point].visual.ok_or_else(|| format!("point {i} has no visual yet"))?;
            for (k, x) in obj(set)? {
                if k.eq_ignore_ascii_case("fill") {
                    let p = paint_value(sc, x, crate::drawing::STYLE_FILL)?;
                    sc.set_fill(visual, p);
                } else if k.eq_ignore_ascii_case("stroke") {
                    let p = paint_value(sc, x, crate::drawing::STYLE_STROKE)?;
                    sc.set_stroke(visual, p);
                } else {
                    return Err(format!("'style' of '{k}' is not in the Rust port yet (fill, stroke)"));
                }
            }
            chart.st.canvas.invalidate();
            Ok(Json::Null)
        }
        ("command", None) if t == Target::Chart => {
            // Runtime.Command: a fixed list
            let cmd = op.get("name").and_then(|x| x.as_str()).ok_or("'name' is required")?;
            let args = op.get("args");
            let arg = |k: &str, d: f64| -> R<f64> { args.and_then(|a| a.get(k)).map(|x| num(x, k)).unwrap_or(Ok(d)) };
            match cmd {
                "pixelsToData" | "dataToPixels" => {
                    if !matches!(chart.kind, crate::chart::ChartKind::Cartesian(_)) {
                        return Err(format!("{cmd}: the target is not a cartesian chart"));
                    }
                    let p = args.and_then(|a| a.get("point")).and_then(|p| p.as_arr()).ok_or("'point' is required")?;
                    let (x, y) =
                        (num(p.first().ok_or("'point' needs x")?, "x")?, num(p.get(1).ok_or("'point' needs y")?, "y")?);
                    let (xi, yi) = (arg("xAxis", 0.0)? as usize, arg("yAxis", 0.0)? as usize);
                    let r = if cmd == "pixelsToData" {
                        chart.pixels_to_data(x, y, xi, yi)
                    } else {
                        chart.data_to_pixels(x, y, xi, yi)
                    };
                    let (a, b) = r.ok_or("the chart has no axes yet (measure it first)")?;
                    Ok(Json::Arr(vec![Json::Num(a), Json::Num(b)]))
                }
                "rotateTo" => Err("rotateTo: the target is not a map (maps are step 10)".into()),
                _ => Err(format!("unknown command '{cmd}' (rotateTo, pixelsToData, dataToPixels)")),
            }
        }
        ("addSeries", None) if t == Target::Chart => {
            let s =
                series_from(&mut chart.st.scene, op.get("value").ok_or("'value' is required")?, &chart.defaults, fx)?;
            check_series_kind(chart, &s)?;
            match op.get("index") {
                Some(x) => {
                    let i = num(x, "index")? as usize;
                    if i > chart.series.len() {
                        return Err("index out of range".into());
                    }
                    chart.series.insert(i, s);
                }
                None => chart.series.push(s),
            }
            assign_gauge_slots(chart);
            chart.request_update();
            reindex(e, d, h);
            Ok(Json::Null)
        }
        ("removeSeries", None) if t == Target::Chart => {
            let which = op.get("series").ok_or("'series' is required")?;
            let i = match which {
                Json::Num(n) => {
                    let n = *n as i64;
                    let i = if n < 0 { chart.series.len() as i64 + n } else { n };
                    if i < 0 || i as usize >= chart.series.len() {
                        return Err("series index out of range".into());
                    }
                    i as usize
                }
                Json::Str(id) => chart
                    .series
                    .iter()
                    .position(|s| s.spec_id.as_deref() == Some(id.as_str()))
                    .ok_or_else(|| format!("no series '{id}'"))?,
                _ => return Err("'series' must be an index or an id".into()),
            };
            let s = chart.series.remove(i);
            chart.removed_series.push(s);
            assign_gauge_slots(chart);
            chart.request_update();
            reindex(e, d, h);
            Ok(Json::Null)
        }
        _ => Err(format!("operation '{name}' on '{target}' is not in the Rust slice")),
    }
}

// ---- maps (GeoMap, oracle Ext.Maps.cs) ----

/// The map a "map" chart shows: its "activeMap" ({"type": "geoJson", "source": name} names a map the host
/// registered, "data" holds the GeoJSON itself), else the world map the host registered.
fn active_map(v: &Json, e: &Engine) -> R<std::rc::Rc<crate::geo::GeoMap>> {
    let Some(m) = v.get("activeMap") else {
        return e.map(crate::map::WORLD_MAP).ok_or_else(|| {
            "the world map is not registered (the host registers it as \"world\": lvc_register_map)".to_string()
        });
    };
    if m.get("type").and_then(|t| t.as_str()) != Some("geoJson") {
        return Err("'activeMap' must be a \"geoJson\"".into());
    }
    for (k, _) in obj(m)? {
        if !matches!(k.as_str(), "type" | "id" | "$comment" | "source" | "data") {
            return Err(format!("geoJson: unknown key '{k}'"));
        }
    }
    if let Some(data) = m.get("data") {
        return crate::geo::GeoMap::from_json(data).map(std::rc::Rc::new);
    }
    let source = m.get("source").and_then(|s| s.as_str()).ok_or("a geoJson needs \"source\" or \"data\"")?;
    e.map(source).ok_or_else(|| format!("the map '{source}' is not registered (lvc_register_map)"))
}

/// A "map" chart's own keys (GeoMap's properties); the others are the chart properties every kind has.
fn map_chart_from(c: &mut Chart, v: &Json, fx: &crate::functions::Functions) -> R<()> {
    let crate::chart::ChartKind::Map(view) = &mut c.kind else { unreachable!() };
    let sc = &mut c.st.scene;
    let now = sc.time.elapsed;
    for (k, x) in obj(v)? {
        match k.as_str() {
            "mapProjection" => {
                view.projection = x
                    .as_str()
                    .and_then(crate::geo::Projection::parse)
                    .ok_or("'mapProjection' must be default, mercator or orthographic")?
            }
            "minLatitude" => view.bounds[0] = num(x, k)?,
            "maxLatitude" => view.bounds[1] = num(x, k)?,
            "minLongitude" => view.bounds[2] = num(x, k)?,
            "maxLongitude" => view.bounds[3] = num(x, k)?,
            "stroke" => view.stroke = paint(sc, x, crate::drawing::STYLE_STROKE, k)?,
            "fill" => view.fill = paint(sc, x, crate::drawing::STYLE_FILL, k)?,
            "center" => {
                let a = x.as_arr().filter(|a| a.len() == 2).ok_or("'center' must be [longitude, latitude]")?;
                view.set_center(num(&a[0], "longitude")?, num(&a[1], "latitude")?, now);
            }
            "series" => {
                for s in x.as_arr().ok_or("'series' must be an array")? {
                    view.series.push(heat_land_from(s)?);
                }
            }
            "visualElements" => {
                for g in x.as_arr().ok_or("'visualElements' must be an array")? {
                    let gv = geo_visual_from(sc, g, &c.theme, fx)?;
                    view.visuals.push(gv);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The keys [`map_chart_from`] reads.
const MAP_KEYS: [&str; 10] = [
    "mapProjection",
    "minLatitude",
    "maxLatitude",
    "minLongitude",
    "maxLongitude",
    "stroke",
    "fill",
    "center",
    "visualElements",
    "activeMap",
];

/// {"type": "heatLand", "lands": [{"name", "value"}], ...}: a HeatLandSeries.
fn heat_land_from(v: &Json) -> R<crate::map::HeatLandSeries> {
    if v.get("type").and_then(|t| t.as_str()) != Some("heatLand") {
        return Err("a map's series must be \"heatLand\" series".into());
    }
    let mut s = crate::map::HeatLandSeries::new();
    for (k, x) in obj(v)? {
        heat_land_prop(&mut s, k, x)?;
    }
    Ok(s)
}

fn heat_land_prop(s: &mut crate::map::HeatLandSeries, k: &str, x: &Json) -> R<()> {
    match k {
        "type" | "$comment" => {}
        "id" => s.spec_id = Some(x.as_str().ok_or("'id' must be a string")?.to_string()),
        "name" => s.name = opt_text(x, k)?.unwrap_or_default(),
        "lands" => s.lands = heat_lands(x)?,
        "heatMap" => {
            let a = x.as_arr().ok_or("'heatMap' must be an array of colors")?;
            s.heat_map = a
                .iter()
                .map(|c| parse_color(c.as_str().ok_or("a heat map color must be a string")?))
                .collect::<R<_>>()?;
        }
        "colorStops" => {
            s.color_stops = match x {
                Json::Null => None,
                _ => Some(
                    x.as_arr().ok_or("'colorStops' must be an array")?.iter().map(|n| num(n, k)).collect::<R<_>>()?,
                ),
            }
        }
        "minValue" => s.min_value = opt_num(Some(x), k)?,
        "maxValue" => s.max_value = opt_num(Some(x), k)?,
        "isVisible" => s.is_visible = boolean(x, k)?,
        "isVisibleAtLegend" => s.is_visible_at_legend = boolean(x, k)?,
        _ => return Err(format!("heatLand property '{k}' is not in the Rust port yet")),
    }
    // CoreHeatLandSeries.Measure throws on stops that do not match the heat map: the spec fails here instead
    crate::heat::build_color_stops(&s.heat_map, s.color_stops.as_deref())?;
    Ok(())
}

/// The lands of a heat land series: [{"name": shortName, "value": weight}].
fn heat_lands(v: &Json) -> R<Vec<crate::map::HeatLand>> {
    let a = v.as_arr().ok_or("'lands' must be an array")?;
    let mut lands = Vec::with_capacity(a.len());
    for l in a {
        let mut land = crate::map::HeatLand { name: String::new(), value: 0.0 };
        for (k, x) in obj(l)? {
            match k.as_str() {
                "name" => land.name = x.as_str().ok_or("a land's 'name' must be a string")?.to_string(),
                "value" => land.value = num(x, "value")?,
                _ => return Err(format!("land property '{k}' is not in the Rust port yet")),
            }
        }
        lands.push(land);
    }
    Ok(lands)
}

/// {"type": "geoVisual", "longitude", "latitude", "visual": {"type": "visual", "element", "zIndex"}}.
fn geo_visual_from(
    sc: &mut Scene,
    v: &Json,
    theme: &crate::elements::ThemePaints,
    fx: &crate::functions::Functions,
) -> R<crate::map::GeoVisual> {
    if v.get("type").and_then(|t| t.as_str()) != Some("geoVisual") {
        return Err("a map's visual elements must be \"geoVisual\" elements".into());
    }
    let visual = v.get("visual").ok_or("a geoVisual needs a \"visual\"")?;
    if visual.get("type").and_then(|t| t.as_str()) != Some("visual") {
        return Err("a geoVisual's visual must be a \"visual\"".into());
    }
    let template = crate::elements::ElementTemplate::parse(
        visual.get("element").ok_or("a visual needs an \"element\"")?,
        &[],
        fx,
    )?;
    let env = crate::elements::Env { names: None, series: None, point: None, theme, now: sc.time.now_ticks() };
    let element = template.build(sc, &env)?;
    let mut g = crate::map::GeoVisual::new(0.0, 0.0, element);
    for (k, x) in obj(visual)? {
        match k.as_str() {
            "type" | "$comment" | "element" => {}
            "zIndex" => g.zindex = num(x, k)? as i32,
            _ => return Err(format!("visual property '{k}' is not in the Rust port yet")),
        }
    }
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" | "visual" => {}
            "longitude" => g.longitude = num(x, k)?,
            "latitude" => g.latitude = num(x, k)?,
            _ => return Err(format!("geoVisual property '{k}' is not in the Rust port yet")),
        }
    }
    Ok(g)
}

/// The chart's "tooltip" (the oracle's SpecTooltip, an SKDefaultTooltip): wedge, easing and animationsSpeed, a
/// "layout" and an "item" template, and the popup's fill, stroke and wedgeThickness.
fn tooltip_from(c: &mut Chart, v: &Json, fx: &crate::functions::Functions) -> R<()> {
    if v.get("type").and_then(|t| t.as_str()) != Some("tooltip") {
        return Err("'tooltip' must be a \"tooltip\"".into());
    }
    let mut t = crate::tooltip::TooltipTemplate { layout: None, item: None, shape: Vec::new(), wedge_thickness: None };
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" => {}
            "wedge" => c.tooltip.wedge = num(x, k)? as i32,
            "easing" => c.tooltip.easing = easing_from(x)?,
            "animationsSpeed" => c.tooltip.animations_speed = time_span(x, k)? / TICKS_PER_MS,
            "wedgeThickness" => t.wedge_thickness = Some(num(x, k)? as i32),
            "fill" | "stroke" => t.shape.push((k.clone(), crate::elements::parse_value(k, x, fx)?)),
            "layout" => t.layout = Some(crate::elements::ElementTemplate::parse(x, &[], fx)?),
            "item" => t.item = Some(crate::elements::ElementTemplate::parse(x, &crate::series::POINT_NAMES, fx)?),
            _ => return Err(format!("tooltip property '{k}' is not in the Rust port yet")),
        }
    }
    c.tooltip.template = Some(Box::new(t));
    Ok(())
}

/// A visual element of a cartesian or pie chart: {"type": "visual", "element", "x", "y", "locationUnit",
/// "scalesXAt", "scalesYAt", "zIndex", "id"} (SpecVisual).
fn visual_from(c: &mut Chart, v: &Json, fx: &crate::functions::Functions) -> R<crate::visual::Visual> {
    use crate::visual::{Placement, Visual, VisualKind};
    let ty = v.get("type").and_then(|t| t.as_str()).ok_or("a visual element needs a \"type\"")?;
    if ty == "needle" || ty == "angularTicks" {
        return gauge_visual_from(c, ty, v);
    }
    if ty != "visual" {
        return Err(format!("the visual element '{ty}' is not in the Rust port yet"));
    }
    let template =
        crate::elements::ElementTemplate::parse(v.get("element").ok_or("a visual needs an \"element\"")?, &[], fx)?;
    let sc = &mut c.st.scene;
    let env =
        crate::elements::Env { names: None, series: None, point: None, theme: &c.theme, now: sc.time.now_ticks() };
    let mut ids = Vec::new();
    let element = template.build_with_ids(sc, &env, &mut ids)?;
    let mut p = Placement::default();
    let mut zindex = 0;
    let mut id = None;
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" | "element" => {}
            "x" => p.x = Some(num(x, k)?),
            "y" => p.y = Some(num(x, k)?),
            "locationUnit" => {
                p.chart_values = match x.as_str() {
                    Some("chartValues") => true,
                    Some("pixels") => false,
                    _ => return Err("'locationUnit' must be \"pixels\" or \"chartValues\"".into()),
                }
            }
            "scalesXAt" => p.scales_x_at = num(x, k)? as usize,
            "scalesYAt" => p.scales_y_at = num(x, k)? as usize,
            "zIndex" => zindex = num(x, k)? as i32,
            "id" => id = Some(x.as_str().ok_or("'id' must be a string")?.to_string()),
            _ => return Err(format!("visual property '{k}' is not in the Rust port yet")),
        }
    }
    if p.chart_values && !matches!(c.kind, crate::chart::ChartKind::Cartesian(_)) {
        return Err("a visual in chart values needs a cartesian chart".into());
    }
    let mut vis = Visual::new(VisualKind::Spec(p), element, zindex);
    vis.element_ids = ids;
    vis.id = id;
    Ok(vis)
}

/// Ext.Gauges' "needle" (NeedleVisual) and "angularTicks" (AngularTicksVisual): their "defaults", then their own
/// properties.
fn gauge_visual_from(c: &mut Chart, ty: &str, v: &Json) -> R<crate::visual::Visual> {
    use crate::visual::{Needle, Ticks, VisualKind};
    if !c.is_pie() {
        return Err(format!("the {ty} visual can only be added to a pie chart"));
    }
    let sc = &mut c.st.scene;
    let mut vis = if ty == "needle" { Needle::visual(sc) } else { Ticks::visual(sc) };
    let defaults = c.defaults.iter().find(|(k, _)| k == ty).map(|(_, d)| d.clone());
    for src in defaults.iter().chain(std::iter::once(v)) {
        for (k, x) in obj(src)? {
            let key = k.as_str();
            match (&mut vis.kind, key) {
                (_, "type" | "$comment") => continue,
                (_, "id") => vis.id = Some(x.as_str().ok_or("'id' must be a string")?.to_string()),
                (_, "zIndex") => vis.zindex = num(x, k)? as i32,
                (VisualKind::Needle(n), _) => needle_prop(sc, n, key, x)?,
                (VisualKind::Ticks(t), _) => ticks_prop(sc, t, key, x)?,
                _ => unreachable!(),
            }
        }
    }
    Ok(vis)
}

/// A NeedleVisual property (a user set: the theme leaves it).
fn needle_prop(sc: &mut Scene, n: &mut crate::visual::Needle, k: &str, x: &Json) -> R<()> {
    let key = match k {
        "value" => {
            n.value = num(x, k)?;
            "value"
        }
        "width" => {
            n.width = num(x, k)?;
            "width"
        }
        "translate" => {
            let a = x.as_arr().filter(|a| a.len() == 2).ok_or("'translate' must be [x, y]")?;
            n.translate = crate::motion::Pt::new(num(&a[0], k)? as f32, num(&a[1], k)? as f32);
            "translate"
        }
        "fill" => {
            n.fill = paint(sc, x, crate::drawing::STYLE_FILL, k)?;
            "fill"
        }
        _ => return Err(format!("needle property '{k}' is not in the Rust port yet")),
    };
    if !n.user_set.contains(&key) {
        n.user_set.push(key);
    }
    Ok(())
}

/// An AngularTicksVisual property (a user set: the theme leaves it).
fn ticks_prop(sc: &mut Scene, t: &mut crate::visual::Ticks, k: &str, x: &Json) -> R<()> {
    let key = match k {
        "labelsSize" => {
            t.labels_size = num(x, k)?;
            "labelsSize"
        }
        "labelsOuterOffset" => {
            t.labels_outer_offset = num(x, k)?;
            "labelsOuterOffset"
        }
        "outerOffset" => {
            t.outer_offset = num(x, k)?;
            "outerOffset"
        }
        "ticksLength" => {
            t.ticks_length = num(x, k)?;
            "ticksLength"
        }
        "stroke" => {
            t.stroke = paint(sc, x, crate::drawing::STYLE_STROKE, k)?;
            "stroke"
        }
        "labelsPaint" => {
            t.labels_paint = paint(sc, x, crate::drawing::STYLE_TEXT, k)?;
            "labelsPaint"
        }
        _ => return Err(format!("angularTicks property '{k}' is not in the Rust port yet")),
    };
    if !t.user_set.contains(&key) {
        t.user_set.push(key);
    }
    Ok(())
}

/// An operation on a map chart or one of its series (Runtime.ApplyOne on a GeoMap): "set" of a series' property
/// (the lands), of the chart's series or visual elements or properties, and the rotateTo command.
fn apply_map(e: &mut Engine, h: usize, t: Target, name: &str, op: &Json) -> R<Option<Json>> {
    let now = e.time.elapsed;
    let fx = &e.functions;
    let chart = e.charts.get_mut(h).ok_or("the chart was removed")?;
    let path = op.get("path").and_then(|x| x.as_str());
    let crate::chart::ChartKind::Map(view) = &mut chart.kind else { return Ok(None) };
    match (name, t) {
        ("set", Target::MapSeries(si)) => {
            let path = path.ok_or("'path' is required")?;
            let v = op.get("value").ok_or("'value' is required")?;
            // HeatLandSeries' setters (Lands -> the chart updates)
            let key = match path {
                "lands" | "Lands" => "lands",
                p => p,
            };
            heat_land_prop(&mut view.series[si], key, v)?;
            chart.request_update();
            Ok(Some(Json::Null))
        }
        ("set", Target::Chart) if path == Some("series") => {
            let mut new = Vec::new();
            for v in op.get("value").and_then(|x| x.as_arr()).ok_or("'series' must be an array")? {
                new.push(heat_land_from(v)?);
            }
            let old = std::mem::replace(&mut view.series, new);
            view.removed_series.extend(old);
            chart.request_update();
            Ok(Some(Json::Null))
        }
        ("set", Target::Chart) if path == Some("visualElements") => {
            let mut new = Vec::new();
            for g in op.get("value").and_then(|x| x.as_arr()).ok_or("'visualElements' must be an array")? {
                new.push(geo_visual_from(&mut chart.st.scene, g, &chart.theme, fx)?);
            }
            let crate::chart::ChartKind::Map(view) = &mut chart.kind else { unreachable!() };
            let old = std::mem::replace(&mut view.visuals, new);
            view.removed_visuals.extend(old);
            chart.request_update();
            Ok(Some(Json::Null))
        }
        ("set", Target::Chart) => {
            let path = path.ok_or("'path' is required")?;
            let v = op.get("value").ok_or("'value' is required")?;
            match path {
                "series" | "visualElements" => unreachable!(),
                "activeMap" => return Err("'set activeMap' is not in the Rust port yet".into()),
                p if MAP_KEYS.contains(&p) => map_chart_from(chart, &Json::Obj(vec![(p.to_string(), v.clone())]), fx)?,
                p => chart_prop(chart, p, v)?,
            }
            chart.request_update();
            Ok(Some(Json::Null))
        }
        ("command", Target::Chart) => {
            let cmd = op.get("name").and_then(|x| x.as_str()).ok_or("'name' is required")?;
            if cmd != "rotateTo" {
                return Ok(None);
            }
            let args = op.get("args");
            let arg = |k: &str| -> R<Option<f64>> { args.and_then(|a| a.get(k)).map(|x| num(x, k)).transpose() };
            let lon = arg("longitude")?.ok_or("rotateTo needs 'longitude'")?;
            let lat = arg("latitude")?.ok_or("rotateTo needs 'latitude'")?;
            let duration = arg("durationMs")?.unwrap_or(800.0) as i32;
            view.rotate_to(lon, lat, duration, now);
            // Update(Throttling = false): a forced update
            chart.request_update();
            chart.forced = true;
            Ok(Some(Json::Null))
        }
        _ => Ok(None),
    }
}
