//! The JSON spec (spec/SPEC.md), the subset the port runs: a cartesian chart (or a layout of them) with line, step
//! line, column, scatter and stacked (area, step area, column) series over numbers, ObservableValue,
//! ObservablePoint, WeightedPoint or object models (with a mapping), "axis" axes, a "label" title, a draw margin
//! frame and "defaults"; the update operations append / insert / remove / replace / clear / set / addSeries /
//! removeSeries. Anything else is rejected with a message, so a spec never renders differently in silence.

use crate::axis::Axis;
use crate::chart::{Chart, DrawMarginFrame, Title};
use crate::drawing::DashEffect;
use crate::expr::{Expr, Val};
use crate::json::{self, Json};
use crate::motion::{Color, Easing, Padding};
use crate::series::{Entity, Item, Mapping, Model, ModelKind, PointAnimation, Series, SeriesKind};
use crate::{Document, Engine};
use std::cell::RefCell;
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

/// A paint value: null, a color string, or {"type": "solid", "color", "strokeThickness", "strokeCap",
/// "pathEffect"} (the path effect a {"type": "dash", "array", "phase"}).
fn paint(v: &Json, style: u8, what: &str) -> R<Option<Rc<crate::drawing::Paint>>> {
    let (color, thickness) = match v {
        Json::Null => return Ok(None),
        Json::Str(s) => (parse_color(s)?, 1.0),
        Json::Obj(_) => {
            if v.get("type").and_then(|t| t.as_str()).unwrap_or("solid") != "solid" {
                return Err(format!("'{what}': only solid paints are in the Rust port yet"));
            }
            for (k, _) in obj(v)? {
                if !["type", "color", "strokeThickness", "strokeCap", "pathEffect"].contains(&k.as_str()) {
                    return Err(format!("'{what}': paint property '{k}' is not in the Rust port yet"));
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
    if let Some(cap) = v.get("strokeCap") {
        // SKStrokeCap (Enum.Parse, case-insensitive)
        p.stroke_cap.set(match cap.as_str().map(|c| c.to_ascii_lowercase()).as_deref() {
            Some("butt") => 0,
            Some("round") => 1,
            Some("square") => 2,
            _ => return Err("'strokeCap' must be butt, round or square".into()),
        });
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
            *p.path_effect.borrow_mut() = Some(Rc::new(DashEffect { intervals, phase }));
        }
    }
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

/// Data.ModelType: the model a series' values are (a "modelType", or inferred from the values).
fn model_of(v: &Json) -> R<ModelKind> {
    if let Some(m) = v.get("modelType") {
        return match m.as_str() {
            Some("number") => Ok(ModelKind::Number),
            Some("observableValue") => Ok(ModelKind::ObservableValue),
            Some("point") => Ok(ModelKind::ObservablePoint),
            Some("weightedPoint") => Ok(ModelKind::WeightedPoint),
            Some("object") => Ok(ModelKind::Object),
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
            if has("datetime") || has("timespan") || (has("high") && has("date")) {
                return Err("date and time models are step 2 (axes: date-time)".into());
            }
            if keys.len() == 2 && has("low") && has("high") {
                return Err("RangeValue (range series) is not in the Rust port yet".into());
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

fn values_from(v: &Json, model: ModelKind) -> R<Vec<Item>> {
    let arr = v.as_arr().ok_or("'values' must be an array")?;
    let mut out = Vec::with_capacity(arr.len());
    for x in arr {
        out.push(item(x, model)?);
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

/// Data.Item: a value of the series model.
fn item(x: &Json, model: ModelKind) -> R<Item> {
    let entity = |m: Model| Ok(Item::Entity(Rc::new(Entity { model: RefCell::new(m), point: RefCell::new(None) })));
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
        ModelKind::Object => match x {
            Json::Obj(o) => entity(Model::Object(o.clone())),
            _ => Err("an object model item must be an object".into()),
        },
    }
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
fn easing_from(v: &Json) -> R<Easing> {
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
        ("customElasticOut", [a, p]) => Ok(Easing::elastic_out(*a, *p)),
        _ => Err(format!("easing '{text}' is not in the Rust port yet")),
    }
}

/// "pointAnimation": {"duration", "easing", "delay"}.
fn point_animation_from(v: &Json) -> R<PointAnimation> {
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
                e.eval(&check)?;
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
const DEFAULT_KEYS: [&str; 8] =
    ["series", "line", "stepLine", "column", "scatter", "stackedArea", "stackedStepArea", "stackedColumn"];

/// A series from its spec: "defaults" ("series", then its type) first, then its own properties.
fn series_from(v: &Json, defaults: &[(String, Json)]) -> R<Series> {
    let type_name = v.get("type").and_then(|t| t.as_str()).ok_or("a series needs a \"type\"")?;
    let mut s = Series::of_type(type_name).ok_or_else(|| {
        format!(
            "series type '{type_name}' is not in the Rust port yet (line, stepLine, column, scatter, stackedArea, \
             stackedStepArea, stackedColumn)"
        )
    })?;
    s.model = model_of(v)?;
    for key in ["series", type_name] {
        if let Some((_, d)) = defaults.iter().find(|(k, _)| k == key) {
            if let Some((k, _)) = obj(d)?.iter().find(|(k, _)| SERIES_KEYS.contains(&k.as_str())) {
                return Err(format!("'{k}' in \"defaults\" is not in the Rust port yet"));
            }
            series_props(&mut s, d)?;
        }
    }
    series_props(&mut s, v)?;
    if let Some(m) = v.get("mapping") {
        s.mapping = Some(mapping_from(m)?);
    } else if s.model == ModelKind::Object {
        s.mapping = Some(Mapping::default_object());
    }
    if let Some(vals) = v.get("values") {
        s.values = values_from(vals, s.model)?;
    }
    check_mapping(&s)?;
    if let Some(pa) = v.get("pointAnimation") {
        s.point_animation = Some(point_animation_from(pa)?);
    }
    Ok(s)
}

/// The mapping of an object series reads numbers only in this port (text fields are step 3).
fn check_mapping(s: &Series) -> R<()> {
    let Some(m) = &s.mapping else { return Ok(()) };
    if s.model != ModelKind::Object {
        return Err("a mapping on a non-object model is not in the Rust port yet".into());
    }
    for (i, it) in s.values.iter().enumerate() {
        if let Item::Entity(e) = it {
            if let Model::Object(fields) = &*e.model.borrow() {
                m.map(fields, i as i32)?;
            }
        }
    }
    Ok(())
}

fn series_props(s: &mut Series, v: &Json) -> R<()> {
    let kind = s.kind;
    for (k, x) in obj(v)? {
        let only = |ok: bool| -> R<()> {
            if ok {
                Ok(())
            } else {
                Err(format!("'{k}' is not a property of a {} series", s.type_name))
            }
        };
        let lines = matches!(kind, SeriesKind::Line | SeriesKind::StepLine);
        let key: &'static str = match k.as_str() {
            "type" | "$comment" | "modelType" | "values" | "mapping" | "pointAnimation" => continue,
            "id" => {
                s.spec_id = x.as_str().map(String::from);
                continue;
            }
            "name" => {
                s.name = x.as_str().map(String::from);
                continue;
            }
            // hover only (step 4): no effect on what is drawn
            "isHoverable" | "yToolTipLabelFormatter" | "xToolTipLabelFormatter" => continue,
            "fill" => {
                s.fill = paint(x, crate::drawing::STYLE_FILL, k)?;
                "fill"
            }
            "stroke" => {
                s.stroke = paint(x, crate::drawing::STYLE_STROKE, k)?;
                "stroke"
            }
            "isVisible" => {
                s.is_visible = boolean(x, k)?;
                "isVisible"
            }
            "geometryFill" => {
                only(lines)?;
                s.geometry_fill = paint(x, crate::drawing::STYLE_FILL, k)?;
                "geometryFill"
            }
            "geometryStroke" => {
                only(lines)?;
                s.geometry_stroke = paint(x, crate::drawing::STYLE_STROKE, k)?;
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
                only(kind == SeriesKind::Line)?;
                s.line_smoothness = num(x, k)?.clamp(0.0, 1.0) as f32;
                "lineSmoothness"
            }
            "dataPadding" => {
                let a = x.as_arr().filter(|a| a.len() == 2).ok_or("'dataPadding' must be [x, y]")?;
                s.data_padding = (num(&a[0], k)? as f32, num(&a[1], k)? as f32);
                "dataPadding"
            }
            "geometry" => {
                only(kind == SeriesKind::Line)?;
                match x.as_str() {
                    Some("star") => s.star = true,
                    Some("circle") => s.star = false,
                    _ => return Err("'geometry': circle or star in the Rust port".into()),
                }
                "geometry"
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
            "padding" => {
                only(kind == SeriesKind::Column)?;
                s.padding = num(x, k)?;
                "padding"
            }
            "maxBarWidth" => {
                only(kind == SeriesKind::Column)?;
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
            _ => return Err(format!("series property '{k}' is not in the Rust port yet")),
        };
        if !s.user_set.contains(&key) {
            s.user_set.push(key);
        }
    }
    Ok(())
}

/// "drawMarginFrame": {"type": "drawMarginFrame", "fill", "stroke"}.
fn frame_from(v: &Json) -> R<DrawMarginFrame> {
    let mut f = DrawMarginFrame::default();
    for (k, x) in obj(v)? {
        match k.as_str() {
            "type" | "$comment" => {}
            "fill" => f.fill = paint(x, crate::drawing::STYLE_FILL, k)?,
            "stroke" => f.stroke = paint(x, crate::drawing::STYLE_STROKE, k)?,
            _ => return Err(format!("drawMarginFrame property '{k}' is not in the Rust port yet")),
        }
    }
    Ok(f)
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
    if let Some(d) = v.get("defaults") {
        c.defaults = obj(d)?.clone();
        if let Some((k, _)) = c.defaults.iter().find(|(k, _)| !DEFAULT_KEYS.contains(&k.as_str())) {
            return Err(format!("\"defaults\" for '{k}' are not in the Rust port yet"));
        }
    }
    for (k, x) in obj(v)? {
        match k.as_str() {
            "chart" | "$comment" | "test" | "id" | "row" | "column" | "rowSpan" | "columnSpan" | "defaults" => {}
            "title" => c.title = Some(title_from(x)?),
            "drawMarginFrame" => {
                if !x.is_null() {
                    if x.get("type").and_then(|t| t.as_str()) != Some("drawMarginFrame") {
                        return Err("the draw margin frame must be a \"drawMarginFrame\"".into());
                    }
                    c.draw_margin_frame = Some(frame_from(x)?);
                }
            }
            "series" => {
                for s in x.as_arr().ok_or("'series' must be an array")? {
                    c.series.push(series_from(s, &c.defaults)?);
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
            let model = s.model;
            match name {
                "append" => {
                    for v in op.get("values").and_then(|x| x.as_arr()).ok_or("'values' must be an array")? {
                        s.values.push(item(v, model)?);
                    }
                }
                "insert" => {
                    let mut i = index(s.values.len())?;
                    for v in op.get("values").and_then(|x| x.as_arr()).ok_or("'values' must be an array")? {
                        if i > s.values.len() {
                            return Err("index out of range".into());
                        }
                        s.values.insert(i, item(v, model)?);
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
                    s.values[i] = item(op.get("value").ok_or("'value' is required")?, model)?;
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
            let mut tmp = Series::of_type(&s.type_name).unwrap();
            if path != "values" {
                series_props(&mut tmp, &Json::Obj(vec![(path.into(), v.clone())]))?;
            }
            let replace = |slot: &mut Option<Rc<crate::drawing::Paint>>,
                           new: Option<Rc<crate::drawing::Paint>>,
                           deleting: &mut Vec<Rc<crate::drawing::Paint>>| {
                if let Some(old) = slot.take() {
                    deleting.push(old);
                }
                *slot = new;
            };
            match path {
                "values" => {
                    s.values = values_from(v, s.model)?;
                    check_mapping(s)?;
                }
                "lineSmoothness" => s.line_smoothness = tmp.line_smoothness,
                "geometrySize" => {
                    s.geometry_size = tmp.geometry_size;
                    s.scatter_geometry_size = tmp.scatter_geometry_size;
                }
                "isVisible" => s.is_visible = tmp.is_visible,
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
            if let Some(k) = tmp.user_set.last() {
                if !s.user_set.contains(k) {
                    s.user_set.push(k);
                }
            }
            chart.pending = true;
            Ok(())
        }
        ("addSeries", None) => {
            let s = series_from(op.get("value").ok_or("'value' is required")?, &chart.defaults)?;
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
