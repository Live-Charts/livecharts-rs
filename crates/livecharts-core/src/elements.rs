//! The spec's drawn element templates (oracle Ext.Visuals.cs, Elements.Build): the layouts and geometries a
//! templated legend (or tooltip) builds for every item, with property values that are plain JSON, "$theme.*"
//! paints, text templates ("{series}") or "=expressions" evaluated with the item's names.

use crate::drawing::{Align, Kind, Orientation};
use crate::expr::{Expr, Val};
use crate::json::Json;
use crate::motion::Padding;
use crate::scene::{GeomId, PaintId, Scene};
use crate::series::Series;
use crate::template::Template;
use std::rc::Rc;

type R<T> = Result<T, String>;

/// A property value of a template.
enum Value {
    /// Plain JSON (Spec.Convert).
    Static(Json),
    /// "$theme.name": a paint of the theme.
    Theme(String),
    /// A text template (a string property, with names); `Rc`: an immutable parsed template.
    Text(Rc<Template>),
    /// "=expression" (a number or a boolean property, with names).
    Expr(Expr),
}

enum ElementKind {
    Stack,
    Label,
    Miniature,
    Geometry(Kind),
}

/// A drawn element template ({"type": "stackLayout", ..., "children": [...]}).
pub struct ElementTemplate {
    kind: ElementKind,
    props: Vec<(String, Value)>,
    children: Vec<ElementTemplate>,
}

/// The theme paints a template can name ("$theme.tooltipTextPaint").
pub struct ThemePaints {
    pub tooltip_text_paint: PaintId,
    pub legend_text_paint: PaintId,
    /// The tooltip's background: (235, 235, 235, 230) with a drop shadow.
    pub tooltip_background_paint: PaintId,
}

/// What a template is built with: the names of the item, its series (for "miniature") and the theme.
pub struct Env<'a> {
    pub names: Option<&'a dyn Fn(&str, Option<&str>) -> R<Val>>,
    pub series: Option<&'a Series>,
    pub point: Option<crate::series::PointId>,
    pub theme: &'a ThemePaints,
    /// `now()`'s DateTime ticks ([`crate::motion::Time::now_ticks`]).
    pub now: i64,
}

const STACK_PROPS: [&str; 8] =
    ["orientation", "padding", "horizontalAlignment", "verticalAlignment", "maxWidth", "maxHeight", "opacity", "x"];
const LABEL_PROPS: [&str; 10] =
    ["text", "textSize", "paint", "padding", "verticalAlign", "horizontalAlign", "maxWidth", "opacity", "x", "y"];
const GEOMETRY_PROPS: [&str; 9] =
    ["x", "y", "width", "height", "fill", "stroke", "strokeThickness", "opacity", "translateTransform"];

impl ElementTemplate {
    /// Parses a template; `names` are the names its texts and expressions may use (none for a layout).
    pub fn parse(v: &Json, names: &[&str], functions: &crate::functions::Functions) -> R<ElementTemplate> {
        let ty = v.get("type").and_then(|t| t.as_str()).ok_or("a drawn element needs a \"type\"")?;
        let (kind, allowed): (ElementKind, &[&str]) = match ty {
            "stackLayout" => (ElementKind::Stack, &STACK_PROPS),
            "labelGeometry" => (ElementKind::Label, &LABEL_PROPS),
            "miniature" => (ElementKind::Miniature, &GEOMETRY_PROPS),
            "circleGeometry" => (ElementKind::Geometry(Kind::Circle), &GEOMETRY_PROPS),
            "rectangleGeometry" => (ElementKind::Geometry(Kind::Rect), &GEOMETRY_PROPS),
            "roundedRectangleGeometry" => (ElementKind::Geometry(Kind::RoundRect), &GEOMETRY_PROPS),
            _ => return Err(format!("the drawn element '{ty}' is not in the Rust port yet")),
        };
        let mut t = ElementTemplate { kind, props: Vec::new(), children: Vec::new() };
        for (k, x) in v.as_obj().ok_or("a drawn element must be an object")? {
            match k.as_str() {
                "type" | "$comment" => continue,
                "children" if matches!(t.kind, ElementKind::Stack) => {
                    for c in x.as_arr().ok_or("'children' must be an array")? {
                        t.children.push(ElementTemplate::parse(c, names, functions)?);
                    }
                    continue;
                }
                _ => {}
            }
            if !allowed.contains(&k.as_str()) {
                return Err(format!("the drawn element property '{k}' ({ty}) is not in the Rust port yet"));
            }
            let value = match x {
                Json::Str(s) if s.starts_with("$theme.") => Value::Theme(s[7..].to_string()),
                // a string property takes the text of a template, with names
                Json::Str(s) if k == "text" && !names.is_empty() => {
                    Value::Text(Rc::new(Template::parse_with(s, names, None, functions)?))
                }
                Json::Str(s) if s.starts_with('=') && !names.is_empty() => {
                    let e = Expr::parse(&s[1..])?;
                    let mut unknown = None;
                    e.visit_names(&mut |h, _| {
                        if unknown.is_none() && !names.contains(&h) {
                            unknown = Some(h.to_string());
                        }
                    });
                    if let Some(h) = unknown {
                        return Err(format!("the name '{h}' is not available here ({})", names.join(", ")));
                    }
                    Value::Expr(e)
                }
                _ => Value::Static(x.clone()),
            };
            t.props.push((k.clone(), value));
        }
        Ok(t)
    }

    /// Elements.Build: a new element (a series miniature for "miniature"), its children, then its properties.
    pub fn build(&self, sc: &mut Scene, env: &Env) -> R<GeomId> {
        let g = match &self.kind {
            ElementKind::Stack => {
                let s = sc.stack(Orientation::Horizontal);
                // new StackLayout(): Orientation Horizontal, alignments Middle
                for c in self.children.iter() {
                    let child = c.build(sc, env)?;
                    sc.geoms[s].stack_mut().children.push(child);
                }
                s
            }
            ElementKind::Label => sc.geom(Kind::Label),
            ElementKind::Miniature => env
                .series
                .ok_or("\"miniature\" is only valid in tooltip and legend templates")?
                .miniature(sc, env.point),
            ElementKind::Geometry(k) => sc.geom(*k),
        };
        for (k, v) in self.props.iter() {
            set_property(sc, g, k, v, env)?;
        }
        Ok(g)
    }
}

fn align(v: &Json) -> R<Align> {
    match v.as_str().map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("start") => Ok(Align::Start),
        Some("middle") => Ok(Align::Middle),
        Some("end") => Ok(Align::End),
        _ => Err("an alignment must be start, middle or end".into()),
    }
}

fn number(v: &Json) -> R<f64> {
    v.as_f64().ok_or_else(|| "a number is expected".to_string())
}

/// Spec.Convert of a padding: a number, [horizontal, vertical] or [left, top, right, bottom].
fn padding(v: &Json) -> R<Padding> {
    match v {
        Json::Num(n) => Ok(Padding::all(*n as f32)),
        Json::Arr(a) if a.len() == 2 => {
            let (h, vv) = (number(&a[0])? as f32, number(&a[1])? as f32);
            Ok(Padding { l: h, t: vv, r: h, b: vv })
        }
        Json::Arr(a) if a.len() == 4 => Ok(Padding {
            l: number(&a[0])? as f32,
            t: number(&a[1])? as f32,
            r: number(&a[2])? as f32,
            b: number(&a[3])? as f32,
        }),
        _ => Err("'padding' must be a number or an array of 2 or 4".into()),
    }
}

/// A paint value: "$theme.*", or a paint the spec gives.
fn paint_of(sc: &mut Scene, v: &Value, env: &Env, style: u8) -> R<Option<PaintId>> {
    match v {
        Value::Theme(name) => match name.as_str() {
            "tooltipTextPaint" => Ok(Some(env.theme.tooltip_text_paint)),
            "legendTextPaint" => Ok(Some(env.theme.legend_text_paint)),
            _ => Err(format!("the theme paint '{name}' is not in the Rust port yet")),
        },
        Value::Static(j) => crate::spec::paint_value(sc, j, style),
        _ => Err("a paint is expected".into()),
    }
}

/// A number value: plain, or an expression of the item's names.
fn number_of(v: &Value, env: &Env) -> R<f64> {
    match v {
        Value::Static(j) => number(j),
        Value::Expr(e) => {
            let names = env.names.ok_or("no names here")?;
            e.eval(names, env.now)?.num()
        }
        _ => Err("a number is expected".into()),
    }
}

fn static_of(v: &Value) -> R<&Json> {
    match v {
        Value::Static(j) => Ok(j),
        _ => Err("a plain value is expected".into()),
    }
}

fn set_property(sc: &mut Scene, id: GeomId, k: &str, v: &Value, env: &Env) -> R<()> {
    let g = &mut sc.geoms[id];
    match k {
        "opacity" => g.set_opacity(number_of(v, env)? as f32),
        "x" => g.set_x(number_of(v, env)? as f32),
        "y" => g.set_y(number_of(v, env)? as f32),
        "width" => g.set_width(number_of(v, env)? as f32),
        "height" => g.set_height(number_of(v, env)? as f32),
        "strokeThickness" => g.set_stroke_thickness(number_of(v, env)? as f32),
        "textSize" => g.set_text_size(number_of(v, env)? as f32),
        "padding" => g.set_padding(padding(static_of(v)?)?),
        "translateTransform" => {
            // an LvcPoint: [x, y]
            let p = static_of(v)?.as_arr().filter(|a| a.len() == 2).ok_or("'translateTransform' must be [x, y]")?;
            g.set_translate(crate::motion::Pt::new(number(&p[0])? as f32, number(&p[1])? as f32));
        }
        "fill" => {
            let p = paint_of(sc, v, env, crate::drawing::STYLE_FILL)?;
            sc.set_fill(id, p);
        }
        "stroke" => {
            let p = paint_of(sc, v, env, crate::drawing::STYLE_STROKE)?;
            sc.set_stroke(id, p);
        }
        "paint" => {
            let p = paint_of(sc, v, env, crate::drawing::STYLE_TEXT)?;
            sc.geoms[id].label_mut().paint = p;
        }
        "text" => {
            let text = match v {
                Value::Text(t) => t.eval(env.names.ok_or("no names here")?, env.now)?,
                Value::Static(Json::Str(s)) => s.clone(),
                _ => return Err("'text' must be a string".into()),
            };
            g.label_mut().text = text;
        }
        "verticalAlign" => g.label_mut().v_align = align(static_of(v)?)?,
        "horizontalAlign" => g.label_mut().h_align = align(static_of(v)?)?,
        "maxWidth" if g.kind == Kind::Label => g.label_mut().max_width = number_of(v, env)? as f32,
        "maxWidth" => g.stack_mut().max_width = number_of(v, env)?,
        "maxHeight" => g.stack_mut().max_height = number_of(v, env)?,
        "orientation" => {
            g.stack_mut().orientation = match static_of(v)?.as_str().map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("horizontal") => Orientation::Horizontal,
                Some("vertical") => Orientation::Vertical,
                _ => return Err("'orientation' must be horizontal or vertical".into()),
            };
        }
        "horizontalAlignment" => g.stack_mut().h_align = align(static_of(v)?)?,
        "verticalAlignment" => g.stack_mut().v_align = align(static_of(v)?)?,
        _ => return Err(format!("the drawn element property '{k}' is not in the Rust port yet")),
    }
    Ok(())
}
