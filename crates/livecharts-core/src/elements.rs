//! The spec's drawn element templates (oracle Ext.Visuals.cs, Elements.Build): the layouts and geometries a
//! templated legend (or tooltip) builds for every item, with property values that are plain JSON, "$theme.*"
//! paints, text templates ("{series}") or "=expressions" evaluated with the item's names.

use crate::drawing::{Align, Kind, Orientation};
use crate::expr::{Expr, Val};
use crate::json::Json;
use crate::motion::Anim;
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
    /// A static "svgPath", parsed once (None: invalid path data).
    Svg(Option<Rc<crate::path::SvgPath>>),
}

enum ElementKind {
    Stack,
    Absolute,
    Table,
    Container,
    Label,
    Miniature,
    Geometry(Kind),
    /// The spec's DrawnGeometry: its program and its vars (Ext.Geometries.cs).
    Drawn(Rc<crate::program::Program>, Vec<(String, f32)>),
}

/// A table cell ({"row", "column", "content", "horizontalAlign"?, "verticalAlign"?}).
struct CellTemplate {
    row: i32,
    column: i32,
    content: ElementTemplate,
    h_align: Option<Align>,
    v_align: Option<Align>,
}

/// A drawn element template ({"type": "stackLayout", ..., "children": [...]}).
pub struct ElementTemplate {
    kind: ElementKind,
    props: Vec<(String, Value)>,
    children: Vec<ElementTemplate>,
    cells: Vec<CellTemplate>,
    /// A container's content and its shape's properties ("geometry").
    content: Option<Box<ElementTemplate>>,
    shape: Vec<(String, Value)>,
    /// "animation": Animate(element, new Animation(easing, duration)) (and the vars' animation).
    animation: Option<Anim>,
    /// "id": the element is a target of the update API.
    id: Option<String>,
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

const STACK_PROPS: [&str; 9] = [
    "orientation",
    "padding",
    "horizontalAlignment",
    "verticalAlignment",
    "maxWidth",
    "maxHeight",
    "opacity",
    "x",
    "y",
];
const ABSOLUTE_PROPS: [&str; 5] = ["x", "y", "width", "height", "opacity"];
const TABLE_PROPS: [&str; 6] = ["x", "y", "padding", "horizontalAlignment", "verticalAlignment", "opacity"];
const CONTAINER_PROPS: [&str; 3] = ["x", "y", "opacity"];
const LABEL_PROPS: [&str; 12] = [
    "text",
    "textSize",
    "paint",
    "padding",
    "verticalAlign",
    "horizontalAlign",
    "maxWidth",
    "opacity",
    "x",
    "y",
    "rotateTransform",
    "translateTransform",
];
const GEOMETRY_PROPS: [&str; 10] = [
    "x",
    "y",
    "width",
    "height",
    "fill",
    "stroke",
    "strokeThickness",
    "opacity",
    "translateTransform",
    "rotateTransform",
];
const SVG_PROPS: [&str; 11] = [
    "x",
    "y",
    "width",
    "height",
    "fill",
    "stroke",
    "strokeThickness",
    "opacity",
    "translateTransform",
    "rotateTransform",
    "svgPath",
];

/// A geometry class by its spec name (Elements: every *Geometry class, camelCase).
fn geometry_kind(ty: &str) -> Option<Kind> {
    Some(match ty {
        "circleGeometry" => Kind::Circle,
        "rectangleGeometry" => Kind::Rect,
        "roundedRectangleGeometry" => Kind::RoundRect,
        "starGeometry" => Kind::Star,
        "diamondGeometry" => Kind::Diamond,
        "heartGeometry" => Kind::Heart,
        "variableSVGPathGeometry" => Kind::Svg,
        "lineGeometry" => Kind::Line,
        _ => return None,
    })
}

impl ElementTemplate {
    /// Parses a template; `names` are the names its texts and expressions may use (none for a layout).
    pub fn parse(v: &Json, names: &[&str], functions: &crate::functions::Functions) -> R<ElementTemplate> {
        let ty = v.get("type").and_then(|t| t.as_str()).ok_or("a drawn element needs a \"type\"")?;
        let (kind, allowed): (ElementKind, &[&str]) = match ty {
            "stackLayout" => (ElementKind::Stack, &STACK_PROPS),
            "absoluteLayout" => (ElementKind::Absolute, &ABSOLUTE_PROPS),
            "tableLayout" => (ElementKind::Table, &TABLE_PROPS),
            "container" => (ElementKind::Container, &CONTAINER_PROPS),
            "labelGeometry" => (ElementKind::Label, &LABEL_PROPS),
            "miniature" => (ElementKind::Miniature, &GEOMETRY_PROPS),
            "drawnGeometry" => {
                let draw = v.get("draw").ok_or("a drawnGeometry needs \"draw\"")?;
                let program = crate::program::Program::parse(draw, functions)?;
                let mut vars = Vec::new();
                if let Some(vs) = v.get("vars") {
                    for (k, x) in vs.as_obj().ok_or("'vars' must be an object")? {
                        vars.push((k.clone(), number(x)? as f32));
                    }
                }
                (ElementKind::Drawn(Rc::new(program), vars), &GEOMETRY_PROPS)
            }
            "variableSVGPathGeometry" => (ElementKind::Geometry(Kind::Svg), &SVG_PROPS),
            _ => match geometry_kind(ty) {
                Some(k) => (ElementKind::Geometry(k), &GEOMETRY_PROPS),
                None => return Err(format!("the drawn element '{ty}' is not in the Rust port yet")),
            },
        };
        let mut t = ElementTemplate {
            kind,
            props: Vec::new(),
            children: Vec::new(),
            cells: Vec::new(),
            content: None,
            shape: Vec::new(),
            animation: None,
            id: None,
        };
        for (k, x) in v.as_obj().ok_or("a drawn element must be an object")? {
            match k.as_str() {
                "type" | "$comment" | "draw" | "vars" => continue,
                "id" => {
                    t.id = Some(x.as_str().ok_or("'id' must be a string")?.to_string());
                    continue;
                }
                "children" if matches!(t.kind, ElementKind::Stack | ElementKind::Absolute) => {
                    for c in x.as_arr().ok_or("'children' must be an array")? {
                        t.children.push(ElementTemplate::parse(c, names, functions)?);
                    }
                    continue;
                }
                "cells" if matches!(t.kind, ElementKind::Table) => {
                    for c in x.as_arr().ok_or("'cells' must be an array")? {
                        let int = |key: &str| -> R<i32> {
                            Ok(c.get(key).and_then(|v| v.as_f64()).ok_or_else(|| format!("a cell needs \"{key}\""))?
                                as i32)
                        };
                        let opt_align = |key: &str| -> R<Option<Align>> { c.get(key).map(align).transpose() };
                        t.cells.push(CellTemplate {
                            row: int("row")?,
                            column: int("column")?,
                            content: ElementTemplate::parse(
                                c.get("content").ok_or("a cell needs \"content\"")?,
                                names,
                                functions,
                            )?,
                            h_align: opt_align("horizontalAlign")?,
                            v_align: opt_align("verticalAlign")?,
                        });
                    }
                    continue;
                }
                "content" if matches!(t.kind, ElementKind::Container) => {
                    t.content = Some(Box::new(ElementTemplate::parse(x, names, functions)?));
                    continue;
                }
                "geometry" if matches!(t.kind, ElementKind::Container) => {
                    for (sk, sx) in x.as_obj().ok_or("a container's 'geometry' must be an object")? {
                        if !matches!(sk.as_str(), "fill" | "stroke" | "strokeThickness" | "opacity") {
                            return Err(format!("container geometry property '{sk}' is not in the Rust port yet"));
                        }
                        t.shape.push((sk.clone(), value_of(sk, sx, names, functions)?));
                    }
                    continue;
                }
                "animation" => {
                    let duration = x.get("duration").and_then(|d| d.as_f64()).ok_or("'animation' needs a duration")?;
                    let easing = match x.get("easing") {
                        Some(e) => crate::spec::easing_from(e)?,
                        None => crate::motion::Easing::EaseOut,
                    };
                    t.animation = Some(Anim::new(duration as i64, easing));
                    continue;
                }
                _ => {}
            }
            if !allowed.contains(&k.as_str()) {
                return Err(format!("the drawn element property '{k}' ({ty}) is not in the Rust port yet"));
            }
            t.props.push((k.clone(), value_of(k, x, names, functions)?));
        }
        Ok(t)
    }

    /// Elements.Build: a new element (a series miniature for "miniature"), its children, then its properties.
    pub fn build(&self, sc: &mut Scene, env: &Env) -> R<GeomId> {
        self.build_with_ids(sc, env, &mut Vec::new())
    }

    /// Elements.Build, collecting the elements that have an "id".
    pub fn build_with_ids(&self, sc: &mut Scene, env: &Env, ids: &mut Vec<(String, GeomId)>) -> R<GeomId> {
        let g = match &self.kind {
            ElementKind::Stack => {
                let s = sc.stack(Orientation::Horizontal);
                // new StackLayout(): Orientation Horizontal, alignments Middle
                for c in self.children.iter() {
                    let child = c.build_with_ids(sc, env, ids)?;
                    sc.geoms[s].stack_mut().children.push(child);
                }
                s
            }
            ElementKind::Absolute => {
                let a = sc.absolute();
                for c in self.children.iter() {
                    let child = c.build_with_ids(sc, env, ids)?;
                    sc.absolute_mut(a).push(child);
                }
                a
            }
            ElementKind::Table => {
                let t = sc.table();
                for c in self.cells.iter() {
                    let child = c.content.build_with_ids(sc, env, ids)?;
                    sc.geoms[t].table_mut().add_child(child, c.row, c.column, c.h_align, c.v_align);
                }
                t
            }
            ElementKind::Container => {
                let k = sc.container(Kind::Rect);
                if let Some(c) = &self.content {
                    let child = c.build_with_ids(sc, env, ids)?;
                    sc.geoms[k].set_content(Some(child));
                }
                let shape = sc.geoms[k].shape();
                for (name, v) in self.shape.iter() {
                    set_property(sc, shape, name, v, env)?;
                }
                k
            }
            ElementKind::Label => sc.geom(Kind::Label),
            ElementKind::Miniature => env
                .series
                .ok_or("\"miniature\" is only valid in tooltip and legend templates")?
                .miniature(sc, env.point),
            ElementKind::Geometry(k) => sc.geom(*k),
            ElementKind::Drawn(program, vars) => {
                let d = sc.geom(Kind::Drawn);
                let gm = &mut sc.geoms[d];
                gm.set_svg(&crate::series::GeometrySvg::Program(program.clone()));
                for (name, v) in vars.iter() {
                    gm.define_var(name, *v);
                }
                d
            }
        };
        for (k, v) in self.props.iter() {
            set_property(sc, g, k, v, env)?;
        }
        if let Some(a) = self.animation {
            sc.animate_all(g, a);
            if sc.geoms[g].kind == Kind::Drawn {
                sc.geoms[g].animate_vars(a);
            }
        }
        if let Some(id) = &self.id {
            ids.push((id.clone(), g));
        }
        Ok(g)
    }
}

/// A property's value: "$theme.*", a text template (a string property, with names), an "=expression" (with
/// names), or plain JSON.
fn value_of(k: &str, x: &Json, names: &[&str], functions: &crate::functions::Functions) -> R<Value> {
    Ok(match x {
        Json::Str(s) if s.starts_with("$theme.") => Value::Theme(s[7..].to_string()),
        // a string property takes the text of a template, with names
        Json::Str(s) if (k == "text" || k == "svgPath") && !names.is_empty() => {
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
        Json::Str(s) if k == "svgPath" => match crate::path::SvgPath::parse(s) {
            Some(p) => Value::Svg(Some(Rc::new(p))),
            // SKPath.ParseSvgPathData gives null: nothing is drawn
            None => Value::Svg(None),
        },
        _ => Value::Static(x.clone()),
    })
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
            "tooltipBackgroundPaint" => Ok(Some(env.theme.tooltip_background_paint)),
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

/// Elements.SetProperties of one parsed property ("fill", "stroke", ...) on an element (the oracle's SpecTooltip
/// sets its popup's fill and stroke this way).
pub fn set_parsed_property(sc: &mut Scene, id: GeomId, k: &str, v: &ParsedValue, env: &Env) -> R<()> {
    set_property(sc, id, k, &v.0, env)
}

/// A property value parsed once ([`parse_value`]).
pub struct ParsedValue(Value);

/// A property value with no names ("$theme.*", a paint, a number).
pub fn parse_value(k: &str, x: &Json, functions: &crate::functions::Functions) -> R<ParsedValue> {
    let v = value_of(k, x, &[], functions)?;
    if let Value::Theme(name) = &v {
        if !THEME_PAINTS.contains(&name.as_str()) {
            return Err(format!("the theme paint '{name}' is not in the Rust port yet"));
        }
    }
    Ok(ParsedValue(v))
}

/// The theme paints a "$theme.*" value can name.
const THEME_PAINTS: [&str; 3] = ["tooltipTextPaint", "legendTextPaint", "tooltipBackgroundPaint"];

fn set_property(sc: &mut Scene, id: GeomId, k: &str, v: &Value, env: &Env) -> R<()> {
    let g = &mut sc.geoms[id];
    match k {
        "opacity" => g.set_opacity(number_of(v, env)? as f32),
        "x" => g.set_x(number_of(v, env)? as f32),
        "y" => g.set_y(number_of(v, env)? as f32),
        "width" if g.kind == Kind::Absolute => {
            let w = number_of(v, env)?;
            sc.absolute_state(id).width = w;
        }
        "height" if g.kind == Kind::Absolute => {
            let h = number_of(v, env)?;
            sc.absolute_state(id).height = h;
        }
        "width" => g.set_width(number_of(v, env)? as f32),
        "height" => g.set_height(number_of(v, env)? as f32),
        "rotateTransform" => g.set_rotate(number_of(v, env)? as f32),
        "svgPath" => {
            // VariableSVGPathGeometry.SVGPath (a template's text is parsed for each item)
            let path = match v {
                Value::Svg(p) => p.clone(),
                Value::Text(t) => {
                    let text = t.eval(env.names.ok_or("no names here")?, env.now)?;
                    crate::path::SvgPath::parse(&text).map(Rc::new)
                }
                _ => return Err("'svgPath' must be SVG path data".into()),
            };
            match path {
                Some(p) => g.set_svg(&crate::series::GeometrySvg::Path(p)),
                None => g.clear_svg(),
            }
        }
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
        "horizontalAlignment" if g.kind == Kind::Table => g.table_mut().h_align = align(static_of(v)?)?,
        "verticalAlignment" if g.kind == Kind::Table => g.table_mut().v_align = align(static_of(v)?)?,
        "horizontalAlignment" => g.stack_mut().h_align = align(static_of(v)?)?,
        "verticalAlignment" => g.stack_mut().v_align = align(static_of(v)?)?,
        _ => return Err(format!("the drawn element property '{k}' is not in the Rust port yet")),
    }
    Ok(())
}
