//! The JSON spec (spec/SPEC.md), the subset this slice runs: a cartesian chart (or a layout of them) with "line"
//! and "column" series, "axis" axes and a "label" title; the update operations append / insert / remove /
//! replace / clear / addSeries / removeSeries. Anything else is rejected with a message, so a spec never renders
//! differently in silence.

use crate::axis::Axis;
use crate::chart::{Chart, Title};
use crate::json::{self, Json};
use crate::motion::{Color, Padding};
use crate::series::{Entity, Item, Series, SeriesKind};
use crate::{Document, Engine};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type R<T> = Result<T, String>;

fn num(v: &Json, what: &str) -> R<f64> {
    v.as_f64().ok_or_else(|| format!("'{what}' must be a number"))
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

/// A paint value: null, a color string, or {"type": "solid", "color", "strokeThickness"}.
fn paint(v: &Json, style: u8, what: &str) -> R<Option<Rc<crate::drawing::Paint>>> {
    let (color, thickness) = match v {
        Json::Null => return Ok(None),
        Json::Str(s) => (parse_color(s)?, 1.0),
        Json::Obj(_) => {
            if v.get("type").and_then(|t| t.as_str()).unwrap_or("solid") != "solid" {
                return Err(format!("'{what}': only solid paints are in the Rust slice"));
            }
            for (k, _) in obj(v)? {
                if !["type", "color", "strokeThickness"].contains(&k.as_str()) {
                    return Err(format!("'{what}': paint property '{k}' is not in the Rust slice"));
                }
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
    let p = crate::drawing::Paint::solid(color, thickness);
    p.style.set(style);
    Ok(Some(p))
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

fn axis_from(v: &Json) -> R<Axis> {
    let mut a = Axis::new();
    for (k, x) in obj(v)? {
        if SKIP.contains(&k.as_str()) || k == "id" {
            if k == "id" {
                a.spec_id = x.as_str().map(String::from);
            }
            continue;
        }
        let key: &'static str = match k.as_str() {
            "labels" => {
                let arr = x.as_arr().ok_or("'labels' must be an array")?;
                a.labels = Some(arr.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect());
                "labels"
            }
            "separatorsPaint" => {
                a.separators_paint = paint(x, crate::drawing::STYLE_STROKE, k)?;
                "separatorsPaint"
            }
            "ticksPaint" => {
                a.ticks_paint = paint(x, crate::drawing::STYLE_STROKE, k)?;
                "ticksPaint"
            }
            "labelsPaint" => {
                a.labels_paint = paint(x, crate::drawing::STYLE_TEXT, k)?;
                "labelsPaint"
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
            "forceStepToMin" => {
                a.force_step_to_min = boolean(x, k)?;
                "forceStepToMin"
            }
            "minStep" => {
                a.min_step = num(x, k)?;
                "minStep"
            }
            "minLimit" => {
                a.min_limit = if x.is_null() { None } else { Some(num(x, k)?) };
                "minLimit"
            }
            "maxLimit" => {
                a.max_limit = if x.is_null() { None } else { Some(num(x, k)?) };
                "maxLimit"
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
            _ => return Err(format!("axis property '{k}' is not in the Rust slice")),
        };
        a.user_set.push(key);
    }
    Ok(a)
}

fn values_from(v: &Json, entities: bool) -> R<(Vec<Item>, bool)> {
    let arr = v.as_arr().ok_or("'values' must be an array")?;
    // objects with only "value" are ObservableValues (Data.ModelOf)
    let entities = entities || arr.iter().any(|x| matches!(x, Json::Obj(_)));
    let mut out = Vec::with_capacity(arr.len());
    for x in arr {
        out.push(item(x, entities)?);
    }
    Ok((out, entities))
}

fn item(x: &Json, entities: bool) -> R<Item> {
    let value = match x {
        Json::Null => None,
        Json::Num(n) => Some(*n),
        Json::Obj(o) => {
            if o.iter().any(|(k, _)| k != "value") {
                return Err("only {\"value\"} objects are in the Rust slice".into());
            }
            match x.get("value") {
                Some(Json::Num(n)) => Some(*n),
                _ => None,
            }
        }
        _ => return Err("a value must be a number, null or {\"value\"}".into()),
    };
    if entities {
        if matches!(x, Json::Null) {
            return Err("null ObservableValue items are not in the Rust slice".into());
        }
        Ok(Item::Entity(Rc::new(Entity { value: Cell::new(value), point: RefCell::new(None) })))
    } else {
        Ok(Item::Plain(value))
    }
}

fn series_from(v: &Json) -> R<Series> {
    let kind = match v.get("type").and_then(|t| t.as_str()) {
        Some("line") => SeriesKind::Line,
        Some("column") => SeriesKind::Column,
        Some(t) => return Err(format!("series type '{t}' is not in the Rust slice (line, column)")),
        None => return Err("a series needs a \"type\"".into()),
    };
    let mut s = Series::new(kind);
    let entities = match v.get("modelType").and_then(|t| t.as_str()) {
        None => false,
        Some("observableValue") => true,
        Some(m) => return Err(format!("modelType '{m}' is not in the Rust slice")),
    };
    for (k, x) in obj(v)? {
        let line_only = |s: &Series| -> R<()> {
            if s.kind != SeriesKind::Line {
                Err(format!("'{k}' is a line series property"))
            } else {
                Ok(())
            }
        };
        let col_only = |s: &Series| -> R<()> {
            if s.kind != SeriesKind::Column {
                Err(format!("'{k}' is a column series property"))
            } else {
                Ok(())
            }
        };
        let key: &'static str = match k.as_str() {
            "type" | "$comment" | "modelType" => continue,
            "id" => {
                s.spec_id = x.as_str().map(String::from);
                continue;
            }
            "name" => {
                s.name = x.as_str().map(String::from);
                continue;
            }
            "values" => {
                let (vals, e) = values_from(x, entities)?;
                s.values = vals;
                s.entity_model = e;
                continue;
            }
            "fill" => {
                s.fill = paint(x, crate::drawing::STYLE_FILL, k)?;
                "fill"
            }
            "stroke" => {
                s.stroke = paint(x, crate::drawing::STYLE_STROKE, k)?;
                "stroke"
            }
            "geometryFill" => {
                line_only(&s)?;
                s.geometry_fill = paint(x, crate::drawing::STYLE_FILL, k)?;
                "geometryFill"
            }
            "geometryStroke" => {
                line_only(&s)?;
                s.geometry_stroke = paint(x, crate::drawing::STYLE_STROKE, k)?;
                "geometryStroke"
            }
            "geometrySize" => {
                line_only(&s)?;
                s.geometry_size = num(x, k)? as f32;
                "geometrySize"
            }
            "lineSmoothness" => {
                line_only(&s)?;
                s.line_smoothness = num(x, k)?.clamp(0.0, 1.0) as f32;
                "lineSmoothness"
            }
            "geometry" => {
                line_only(&s)?;
                match x.as_str() {
                    Some("star") => s.star = true,
                    Some("circle") => s.star = false,
                    _ => return Err("'geometry': circle or star in the Rust slice".into()),
                }
                "geometry"
            }
            "rx" => {
                col_only(&s)?;
                s.rx = num(x, k)?;
                "rx"
            }
            "ry" => {
                col_only(&s)?;
                s.ry = num(x, k)?;
                "ry"
            }
            "padding" => {
                col_only(&s)?;
                s.padding = num(x, k)?;
                "padding"
            }
            "maxBarWidth" => {
                col_only(&s)?;
                s.max_bar_width = num(x, k)?;
                "maxBarWidth"
            }
            "zIndex" => {
                s.zindex = num(x, k)?;
                "zIndex"
            }
            _ => return Err(format!("series property '{k}' is not in the Rust slice")),
        };
        s.user_set.push(key);
    }
    if entities {
        s.entity_model = true;
    }
    Ok(s)
}

fn title_from(v: &Json) -> R<Title> {
    if v.get("type").and_then(|t| t.as_str()) != Some("label") {
        return Err("the title must be a \"label\" in the Rust slice".into());
    }
    let mut t = Title::new();
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" => {}
            "text" => {
                let s = x.as_str().ok_or("'text' must be a string")?.to_string();
                t.label.with_label(|l| l.text = s);
            }
            "textSize" => t.label.set_text_size(num(x, k)? as f32),
            "padding" => t.label.set_padding(padding(x)?),
            "paint" => {
                let p = paint(x, crate::drawing::STYLE_TEXT, k)?;
                t.paint_user_set = true;
                t.set_paint(p);
            }
            _ => return Err(format!("label property '{k}' is not in the Rust slice")),
        }
    }
    Ok(t)
}

fn chart_from(v: &Json, index: usize, animations: bool) -> R<Chart> {
    if let Some(t) = v.get("chart").and_then(|t| t.as_str()) {
        if t != "cartesian" {
            return Err(format!("chart type '{t}' is not in the Rust slice (cartesian)"));
        }
    }
    let id = v.get("id").and_then(|x| x.as_str()).map(String::from).unwrap_or_else(|| format!("chart{index}"));
    let mut c = Chart::new(id, animations);
    for (k, x) in obj(v)? {
        match k.as_str() {
            "chart" | "$comment" | "test" | "id" | "row" | "column" | "rowSpan" | "columnSpan" => {}
            "title" => c.title = Some(title_from(x)?),
            "series" => {
                for s in x.as_arr().ok_or("'series' must be an array")? {
                    c.series.push(series_from(s)?);
                }
            }
            "xAxes" => {
                for a in x.as_arr().ok_or("'xAxes' must be an array")? {
                    c.x_axes.push(axis_from(a)?);
                }
            }
            "yAxes" => {
                for a in x.as_arr().ok_or("'yAxes' must be an array")? {
                    c.y_axes.push(axis_from(a)?);
                }
            }
            "background" => c.background = Some(parse_color(x.as_str().ok_or("'background' must be a color")?)?),
            _ => return Err(format!("chart property '{k}' is not in the Rust slice")),
        }
    }
    if c.x_axes.len() > 1 || c.y_axes.len() > 1 {
        return Err("one x axis and one y axis in the Rust slice".into());
    }
    Ok(c)
}

pub fn load(e: &mut Engine, text: &str, animations: bool) -> R<usize> {
    let root = json::parse(text)?;
    let entries: Vec<&Json> = match root.get("charts") {
        Some(Json::Arr(a)) => a.iter().collect(),
        _ => vec![&root],
    };
    let mut doc = Document { charts: Vec::new(), ids: Vec::new() };
    let mut charts = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        charts.push(chart_from(entry, i, animations)?);
    }
    for mut c in charts {
        let h = e.charts.len();
        doc.ids.push((c.spec_id.clone(), h, None));
        for (si, s) in c.series.iter().enumerate() {
            if let Some(id) = &s.spec_id {
                doc.ids.push((id.clone(), h, Some(si)));
            }
        }
        c.loaded = true;
        c.pending = true; // OnDrawnViewLoaded -> Load -> Update
        e.charts.push(Some(c));
        doc.charts.push(h);
    }
    e.documents.push(Some(doc));
    Ok(e.documents.len() - 1)
}

fn reindex(e: &mut Engine, d: usize, h: usize) {
    let c = e.charts[h].as_ref().unwrap();
    let doc = e.documents[d].as_mut().unwrap();
    doc.ids.retain(|(_, ch, s)| !(*ch == h && s.is_some()));
    for (si, s) in c.series.iter().enumerate() {
        if let Some(id) = &s.spec_id {
            doc.ids.push((id.clone(), h, Some(si)));
        }
    }
}

pub fn apply(e: &mut Engine, d: i32, text: &str) -> R<()> {
    if e.documents.get(d as usize).and_then(|x| x.as_ref()).is_none() {
        return Err(format!("no document {d}"));
    }
    let op = json::parse(text)?;
    match &op {
        Json::Arr(a) => {
            for o in a {
                apply_one(e, d as usize, o)?;
            }
            Ok(())
        }
        _ => apply_one(e, d as usize, &op),
    }
}

fn apply_one(e: &mut Engine, d: usize, op: &Json) -> R<()> {
    if let Some(c) = op.get("if") {
        if matches!(c, Json::Bool(false) | Json::Null) {
            return Ok(());
        }
    }
    let name = op.get("op").and_then(|x| x.as_str()).ok_or("an operation needs \"op\"")?;
    let target = op.get("target").and_then(|x| x.as_str()).ok_or("the Rust slice needs a \"target\"")?;
    let (h, si) = e.documents[d]
        .as_ref()
        .unwrap()
        .ids
        .iter()
        .find(|(id, _, _)| id == target)
        .map(|(_, h, s)| (*h, *s))
        .ok_or_else(|| format!("no object with id '{target}'"))?;
    let chart = e.charts[h].as_mut().ok_or("the chart was removed")?;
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
    match (name, si) {
        ("append" | "insert" | "remove" | "replace" | "clear", Some(si)) => {
            let s = &mut chart.series[si];
            let entities = s.entity_model;
            match name {
                "append" => {
                    for v in op.get("values").and_then(|x| x.as_arr()).ok_or("'values' must be an array")? {
                        s.values.push(item(v, entities)?);
                    }
                }
                "insert" => {
                    let mut i = index(s.values.len())?;
                    for v in op.get("values").and_then(|x| x.as_arr()).ok_or("'values' must be an array")? {
                        if i > s.values.len() {
                            return Err("index out of range".into());
                        }
                        s.values.insert(i, item(v, entities)?);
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
                    s.values[i] = item(op.get("value").ok_or("'value' is required")?, entities)?;
                }
                _ => s.values.clear(),
            }
            chart.pending = true; // the collection changed -> Update
            Ok(())
        }
        ("set", Some(si)) => {
            let path = op.get("path").and_then(|x| x.as_str()).ok_or("'path' is required")?;
            let v = op.get("value").ok_or("'value' is required")?;
            let s = &mut chart.series[si];
            let kind = if s.kind == SeriesKind::Line { "line" } else { "column" };
            let tmp = series_from(&Json::Obj(vec![("type".into(), Json::Str(kind.into())), (path.into(), v.clone())]))?;
            let replace = |slot: &mut Option<Rc<crate::drawing::Paint>>,
                           new: Option<Rc<crate::drawing::Paint>>,
                           deleting: &mut Vec<Rc<crate::drawing::Paint>>| {
                if let Some(old) = slot.take() {
                    deleting.push(old);
                }
                *slot = new;
            };
            match path {
                "values" => s.values = values_from(v, s.entity_model)?.0,
                "lineSmoothness" => s.line_smoothness = tmp.line_smoothness,
                "geometrySize" => s.geometry_size = tmp.geometry_size,
                "rx" => s.rx = tmp.rx,
                "ry" => s.ry = tmp.ry,
                "padding" => s.padding = tmp.padding,
                "maxBarWidth" => s.max_bar_width = tmp.max_bar_width,
                "zIndex" => s.zindex = tmp.zindex,
                "name" => s.name = tmp.name,
                "stroke" => replace(&mut s.stroke, tmp.stroke, &mut s.deleting),
                "fill" => replace(&mut s.fill, tmp.fill, &mut s.deleting),
                "geometryFill" => replace(&mut s.geometry_fill, tmp.geometry_fill, &mut s.deleting),
                "geometryStroke" => replace(&mut s.geometry_stroke, tmp.geometry_stroke, &mut s.deleting),
                _ => return Err(format!("'set {path}' is not in the Rust slice")),
            }
            if !s.user_set.contains(&path) {
                if let Some(k) = tmp.user_set.first() {
                    s.user_set.push(k);
                }
            }
            chart.pending = true;
            Ok(())
        }
        ("addSeries", None) => {
            let s = series_from(op.get("value").ok_or("'value' is required")?)?;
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
            chart.pending = true;
            reindex(e, d, h);
            Ok(())
        }
        ("removeSeries", None) => {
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
            chart.pending = true;
            reindex(e, d, h);
            Ok(())
        }
        _ => Err(format!("operation '{name}' on '{target}' is not in the Rust slice")),
    }
}
