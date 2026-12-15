//! The spec's drawing commands (oracle Ext.Geometries.cs, DrawProgram): what a C# class deriving
//! BoundedDrawnGeometry (or LabelGeometry) draws on the SkiaSharp canvas, as data. A series' {"draw": [...]}
//! geometry, a drawn visual element ("drawnGeometry") and a "dataLabel" run one.
//!
//! Commands: {"rect": [x, y, w, h]}, {"line": [x1, y1, x2, y2]}, {"circle": [cx, cy, r]}, {"oval": [x, y, w, h]},
//! {"path": "M...", "bounds": [x, y, w, h], "fit": false}, {"for": "i", "from": e, "to": e, "step": e,
//! "draw": [...]}, {"text": "...", "at": [x, y], "size": 16, "bold": true}; any of them with its own "paint".
//! Arguments are numbers or expressions over the names (x, y, width, height, the loop variables, the element's
//! "vars", a label's text and textSize).

use crate::expr::{Expr, Val};
use crate::json::Json;
use crate::path::SvgPath;
use crate::template::Template;

type R<T> = Result<T, String>;

/// An argument: a number (JsonElement.GetSingle) or an expression, cast to float.
pub enum Arg {
    Num(f32),
    Expr(Expr),
}

/// A command's own paint: new SKPaint { Color, Style, IsAntialias = true } (StrokeWidth when given).
#[derive(Clone, Copy)]
pub struct OwnPaint {
    pub color: crate::motion::Color,
    /// SKPaintStyle: 0 fill, 1 stroke, 2 stroke and fill.
    pub style: u8,
    pub stroke_width: Option<f32>,
}

pub enum Step {
    Rect([Arg; 4]),
    Line([Arg; 4]),
    Circle([Arg; 3]),
    Oval([Arg; 4]),
    /// An SVG path in a box (the element's bounds by default), Svg.Draw. `index`: the path's place in the program
    /// (the recorder's path key: the compiled program, cached by its text, owns one SKPath per path command).
    Path {
        path: SvgPath,
        bounds: Option<Box<[Arg; 4]>>,
        fit: bool,
        index: u32,
    },
    For {
        name: String,
        from: Arg,
        to: Arg,
        step: Option<Arg>,
        body: Vec<Step>,
    },
    /// canvas.DrawText(text, x, y, paint) with the paint's TextSize and FakeBoldText changed while it draws.
    Text {
        text: TextValue,
        at: [Arg; 2],
        size: Option<f32>,
        bold: bool,
    },
    /// A command drawn with its own paint.
    Painted(OwnPaint, Box<Step>),
}

/// A text command's text: plain, or a template whose {..} parts see the names.
pub enum TextValue {
    Plain(String),
    Template(Template),
}

/// A compiled program.
pub struct Program {
    pub steps: Vec<Step>,
    /// DrawProgram's cache key (its JSON text), hashed: the recorder's key of the program's SKPaths.
    pub key: u64,
}

/// FNV-1a, 64 bits.
fn hash(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl Program {
    /// DrawProgram.Get: compiles the commands (load-time errors as the oracle's SpecException).
    pub fn parse(commands: &Json, functions: &crate::functions::Functions) -> R<Program> {
        let list = commands.as_arr().ok_or("'draw' must be an array of drawing commands")?;
        let mut text = String::new();
        commands.write(&mut text);
        let mut c = Compiler { functions, paths: 0 };
        let steps = list.iter().map(|s| c.compile(s)).collect::<R<Vec<_>>>()?;
        Ok(Program { steps, key: hash(&text) })
    }
}

struct Compiler<'a> {
    functions: &'a crate::functions::Functions,
    paths: u32,
}

fn arg(v: &Json) -> R<Arg> {
    match v {
        Json::Num(n) => Ok(Arg::Num(*n as f32)),
        Json::Str(t) => Ok(Arg::Expr(Expr::parse(t.strip_prefix('=').unwrap_or(t))?)),
        _ => Err("a drawing argument must be a number or an expression".into()),
    }
}

fn args<const N: usize>(v: &Json, cmd: &str) -> R<[Arg; N]> {
    let a = v.as_arr().filter(|a| a.len() == N).ok_or_else(|| format!("'{cmd}' takes {N} arguments"))?;
    let list = a.iter().map(arg).collect::<R<Vec<_>>>()?;
    list.try_into().map_err(|_| format!("'{cmd}' takes {N} arguments"))
}

/// The paint of a command (OwnPaint): "#rrggbb" (fill) or {"color", "style", "strokeThickness"}.
fn own_paint(v: &Json) -> R<OwnPaint> {
    if let Some(s) = v.as_str() {
        return Ok(OwnPaint { color: crate::spec::parse_color(s)?, style: 0, stroke_width: None });
    }
    let o = v.as_obj().ok_or("a drawing paint is a color or an object")?;
    let mut p = OwnPaint { color: crate::motion::Color::rgba(0, 0, 0, 255), style: 0, stroke_width: None };
    for (k, x) in o {
        match k.as_str() {
            "type" => {}
            "color" => p.color = crate::spec::parse_color(x.as_str().ok_or("a paint color is a string")?)?,
            "style" => {
                p.style = match x.as_str().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("fill") => 0,
                    Some("stroke") => 1,
                    Some("strokeandfill") => 2,
                    _ => return Err("a drawing paint's style is fill, stroke or strokeAndFill".into()),
                }
            }
            "strokeThickness" => p.stroke_width = Some(x.as_f64().ok_or("'strokeThickness' is a number")? as f32),
            _ => return Err(format!("drawing paint: unknown key '{k}' (color, style, strokeThickness)")),
        }
    }
    Ok(p)
}

impl Compiler<'_> {
    fn compile(&mut self, c: &Json) -> R<Step> {
        let step = self.command(c)?;
        match c.get("paint") {
            Some(p) => Ok(Step::Painted(own_paint(p)?, Box::new(step))),
            None => Ok(step),
        }
    }

    fn command(&mut self, c: &Json) -> R<Step> {
        if let Some(t) = c.get("text") {
            let t = t.as_str().ok_or("'text' is a string")?;
            let text = if t.contains('{') {
                // the names are checked when the program runs (they depend on where it runs)
                TextValue::Template(Template::parse_unchecked(t, self.functions)?)
            } else {
                TextValue::Plain(t.to_string())
            };
            let at = args::<2>(c.get("at").ok_or("'text' needs \"at\"")?, "text")?;
            let size = match c.get("size") {
                Some(z) => Some(z.as_f64().ok_or("'size' is a number")? as f32),
                None => None,
            };
            let bold = c.get("bold").and_then(|b| b.as_bool()).unwrap_or(false);
            return Ok(Step::Text { text, at, size, bold });
        }
        if let Some(r) = c.get("rect") {
            return Ok(Step::Rect(args(r, "rect")?));
        }
        if let Some(l) = c.get("line") {
            return Ok(Step::Line(args(l, "line")?));
        }
        if let Some(ci) = c.get("circle") {
            return Ok(Step::Circle(args(ci, "circle")?));
        }
        if let Some(o) = c.get("oval") {
            return Ok(Step::Oval(args(o, "oval")?));
        }
        if let Some(p) = c.get("path") {
            let text = p.as_str().ok_or("'path' is SVG path data")?;
            let path = SvgPath::parse(text).ok_or_else(|| format!("invalid svg path \"{text}\""))?;
            let bounds = match c.get("bounds") {
                Some(b) => Some(Box::new(args::<4>(b, "bounds")?)),
                None => None,
            };
            let fit = c.get("fit").and_then(|f| f.as_bool()).unwrap_or(false);
            let index = self.paths;
            self.paths += 1;
            return Ok(Step::Path { path, bounds, fit, index });
        }
        if let Some(v) = c.get("for") {
            let name = v.as_str().ok_or("'for' names a variable")?.to_string();
            let from = arg(c.get("from").ok_or("'for' needs \"from\"")?)?;
            let to = arg(c.get("to").ok_or("'for' needs \"to\"")?)?;
            let step = match c.get("step") {
                Some(s) => Some(arg(s)?),
                None => None,
            };
            let body = c.get("draw").and_then(|d| d.as_arr()).ok_or("'for' needs \"draw\": [...]")?;
            let body = body.iter().map(|s| self.compile(s)).collect::<R<Vec<_>>>()?;
            return Ok(Step::For { name, from, to, step, body });
        }
        let mut t = String::new();
        c.write(&mut t);
        Err(format!("unknown draw command {t}"))
    }
}

/// The names a program sees while it runs: x, y, width, height, the extra names, then the loop variables.
pub struct Scope<'a> {
    pub base: [f64; 4],
    pub extra: &'a [(&'a str, Val)],
    pub vars: &'a [(String, f32)],
    pub locals: Vec<(String, f64)>,
}

impl Scope<'_> {
    /// Scope.Lookup: a Dictionary filled with x y width height, then the extra names and the vars (both may
    /// replace them), then the loop variables while their loops run.
    pub fn lookup(&self, n: &str) -> R<Val> {
        if let Some((_, v)) = self.locals.iter().rev().find(|(k, _)| k == n) {
            return Ok(Val::Num(*v));
        }
        if let Some((_, v)) = self.vars.iter().find(|(k, _)| k == n) {
            return Ok(Val::Num(*v as f64));
        }
        if let Some((_, v)) = self.extra.iter().find(|(k, _)| *k == n) {
            return Ok(v.clone());
        }
        match n {
            "x" => Ok(Val::Num(self.base[0])),
            "y" => Ok(Val::Num(self.base[1])),
            "width" => Ok(Val::Num(self.base[2])),
            "height" => Ok(Val::Num(self.base[3])),
            _ => Err(format!("unknown name '{n}' in draw commands")),
        }
    }

    /// An argument's value: (float)Expr.Num(e.Evaluate(Lookup)).
    pub fn arg(&self, a: &Arg, now: i64) -> R<f32> {
        match a {
            Arg::Num(n) => Ok(*n),
            Arg::Expr(e) => Ok(e.eval(&|h, m| self.member(h, m), now)?.num()? as f32),
        }
    }

    fn member(&self, h: &str, m: Option<&str>) -> R<Val> {
        match m {
            None => self.lookup(h),
            Some(m) => Err(format!("'{h}.{m}' is not a drawing name")),
        }
    }

    pub fn text(&self, t: &TextValue, now: i64) -> R<String> {
        match t {
            TextValue::Plain(s) => Ok(s.clone()),
            TextValue::Template(tpl) => tpl.eval(&|h, m| self.member(h, m), now),
        }
    }
}
