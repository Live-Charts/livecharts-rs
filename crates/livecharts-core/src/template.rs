//! Text templates (oracle/LiveChartsSpec/Templates.cs): formatters given as text instead of lambdas, such as an
//! axis labeler "{value * 100}" or a date formatter "{value:MMMM dd}" (SPEC.md 4a, the three tiers):
//! - a template is literal text with `{expression}` or `{expression:format}` parts (`{{` and `}}` are literal
//!   braces); the formats are the spec's subset (format.rs);
//! - a template that starts with '=' is one expression (expr.rs) whose result is the text;
//! - `"@name"` is a host function (functions.rs), bound when the spec loads.
//!
//! The checks C# would make only when a label is formatted are made when the spec loads: every name must be one the
//! context gives (a labeler has `value`), and every format must be in the spec's subset.

use crate::expr::{self, Expr, Val};
use crate::format;
use crate::functions::{Args, Functions, HostFunction};

type R<T> = Result<T, String>;

#[derive(Debug)]
enum Part {
    Text(String),
    Expr(Expr, Option<String>),
}

enum Body {
    Parts(Vec<Part>),
    /// "=expression": the expression's value as text.
    Single(Expr),
    /// "@name": a host function.
    Host(String, HostFunction),
}

/// A compiled template.
pub struct Template {
    source: String,
    body: Body,
}

impl std::fmt::Debug for Template {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Template({:?})", self.source)
    }
}

/// The kind of `value` a labeler template is given (a number, a DateTime or a TimeSpan), so its formats are checked
/// for that kind when the spec loads.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Num,
    Date,
    Span,
}

impl Template {
    /// A labeler's template: the only name is `value`, of `kind`.
    pub fn parse(t: &str, kind: Kind, functions: &Functions) -> R<Template> {
        Template::parse_with(t, &["value"], Some(kind), functions)
    }

    /// Templates.Build, with the names the context gives and the kind of `value` when it is known.
    /// A `"@name"` binds the function `functions` has under that name now.
    pub fn parse_with(t: &str, names: &[&str], value: Option<Kind>, functions: &Functions) -> R<Template> {
        let body = if let Some(name) = t.strip_prefix('@') {
            Body::Host(name.to_string(), functions.lookup(name)?)
        } else if let Some(body) = t.strip_prefix('=') {
            Body::Single(Expr::parse(body)?)
        } else {
            Body::Parts(parts(t)?)
        };
        let template = Template { source: t.into(), body };
        template.check(names, value)?;
        Ok(template)
    }

    /// A template whose names are only known where it runs (a drawing command's text: the names are the program's).
    pub fn parse_unchecked(t: &str, functions: &Functions) -> R<Template> {
        let body = if let Some(name) = t.strip_prefix('@') {
            Body::Host(name.to_string(), functions.lookup(name)?)
        } else if let Some(body) = t.strip_prefix('=') {
            Body::Single(Expr::parse(body)?)
        } else {
            Body::Parts(parts(t)?)
        };
        Ok(Template { source: t.into(), body })
    }

    /// The template's value: an "=expression"'s value itself (Templates.Evaluate returns the object), else its
    /// text.
    pub fn eval_val(&self, names: &dyn Fn(&str, Option<&str>) -> R<Val>, now: i64) -> R<Val> {
        match &self.body {
            Body::Single(e) => e.eval(names, now),
            _ => Ok(Val::str(&self.eval(names, now)?)),
        }
    }

    /// The load-time checks: the names, and the formats (for `value`'s kind when the part formats `value` itself).
    fn check(&self, names: &[&str], value: Option<Kind>) -> R<()> {
        let mut unknown = None;
        let mut visit = |h: &str, _m: Option<&str>| {
            if unknown.is_none() && !names.contains(&h) {
                unknown = Some(h.to_string());
            }
        };
        match &self.body {
            Body::Host(..) => {}
            Body::Single(e) => e.visit_names(&mut visit),
            Body::Parts(parts) => {
                for p in parts {
                    let Part::Expr(e, fmt) = p else { continue };
                    e.visit_names(&mut visit);
                    let Some(f) = fmt else { continue };
                    match (e.is_value(), value) {
                        (true, Some(Kind::Num)) => format::check_number_format(f)?,
                        (true, Some(Kind::Date)) => format::check_date_format(f)?,
                        (true, Some(Kind::Span)) => format::check_span_format(f)?,
                        _ => expr::check_any_format(f)?,
                    }
                }
            }
        }
        match unknown {
            Some(h) => Err(format!("the name '{h}' in '{}' is not available here ({})", self.source, names.join(", "))),
            None => Ok(()),
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The template's text with `names(head, member)` resolving the names (an error is what the C# delegate would
    /// throw).
    /// `now`: `now()`'s DateTime ticks ([`crate::motion::Time::now_ticks`]).
    pub fn eval(&self, names: &dyn Fn(&str, Option<&str>) -> R<Val>, now: i64) -> R<String> {
        match &self.body {
            // Convert.ToString(object, CurrentCulture): null is ""
            Body::Single(e) => Ok(e.eval(names, now)?.text().unwrap_or_default()),
            Body::Host(name, f) => {
                Ok(f(&Args::new(names)).map_err(|e| format!("@{name}: {e}"))?.text().unwrap_or_default())
            }
            Body::Parts(parts) => {
                let mut out = String::new();
                for p in parts {
                    match p {
                        Part::Text(t) => out.push_str(t),
                        Part::Expr(e, fmt) => out.push_str(&e.eval(names, now)?.format(fmt.as_deref())?),
                    }
                }
                Ok(out)
            }
        }
    }

    /// A labeler's text: `value` is the delegate's argument.
    pub fn eval_value(&self, value: Val, now: i64) -> R<String> {
        self.eval(
            &|h: &str, m: Option<&str>| match (h, m) {
                ("value", None) => Ok(value.clone()),
                _ => Err(format!("unknown name '{h}'")),
            },
            now,
        )
    }
}

/// The parts of a template: literal text and `{expression[:format]}`.
fn parts(t: &str) -> R<Vec<Part>> {
    let c: Vec<char> = t.chars().collect();
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '{' && c.get(i + 1) == Some(&'{') {
            text.push('{');
            i += 2;
            continue;
        }
        if c[i] == '}' && c.get(i + 1) == Some(&'}') {
            text.push('}');
            i += 2;
            continue;
        }
        if c[i] != '{' {
            text.push(c[i]);
            i += 1;
            continue;
        }
        if !text.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut text)));
        }
        let (e, mut end) = Expr::parse_at(&c, i + 1)?;
        while end < c.len() && c[end].is_whitespace() {
            end += 1;
        }
        let mut fmt = None;
        if end < c.len() && c[end] == ':' {
            let close =
                (end..c.len()).find(|&k| c[k] == '}').ok_or_else(|| format!("expected '}}' in template '{t}'"))?;
            fmt = Some(c[end + 1..close].iter().collect());
            end = close;
        }
        if end >= c.len() || c[end] != '}' {
            return Err(format!("expected '}}' in template '{t}'"));
        }
        parts.push(Part::Expr(e, fmt));
        i = end + 1;
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        let t = Template::parse("This is \nA label {value * 100}", Kind::Num, &Functions::default()).unwrap();
        assert_eq!(t.eval_value(Val::Num(2.0), 0).unwrap(), "This is \nA label 200");
        let t = Template::parse("{value:C}", Kind::Num, &Functions::default()).unwrap();
        assert_eq!(t.eval_value(Val::Num(150.0), 0).unwrap(), "¤150.00");
        let t = Template::parse("{value:MMMM dd}", Kind::Date, &Functions::default()).unwrap();
        assert_eq!(t.eval_value(Val::Date(737790 * format::TICKS_PER_DAY), 0).unwrap(), "January 01");
        let t = Template::parse("{value:fff}ms", Kind::Span, &Functions::default()).unwrap();
        assert_eq!(t.eval_value(Val::Span(20_000), 0).unwrap(), "002ms");
        assert_eq!(
            Template::parse("{{a}} {value}", Kind::Num, &Functions::default())
                .unwrap()
                .eval_value(Val::Num(0.5), 0)
                .unwrap(),
            "{a} 0.5"
        );
        let t = Template::parse("{value > 1 ? 'a' : 'b'}", Kind::Num, &Functions::default()).unwrap();
        assert_eq!(t.eval_value(Val::Num(2.0), 0).unwrap(), "a");
        let t = Template::parse("=value > 1", Kind::Num, &Functions::default()).unwrap();
        assert_eq!(t.eval_value(Val::Num(2.0), 0).unwrap(), "True");
        assert!(Template::parse("{value:X2}", Kind::Num, &Functions::default()).is_err());
        assert!(Template::parse("{value:0;(0)}", Kind::Num, &Functions::default()).is_err());
        assert!(Template::parse("{value:MMMM K}", Kind::Date, &Functions::default()).is_err());
        assert!(Template::parse("{index}", Kind::Num, &Functions::default()).is_err());
        assert!(Template::parse("{value:0.0", Kind::Num, &Functions::default()).is_err());
    }

    #[test]
    fn host_functions() {
        let mut fx = Functions::default();
        // unregistered: the load fails and names the function
        let e = Template::parse("@unregisteredLabel", Kind::Num, &fx).unwrap_err();
        assert!(e.contains("'@unregisteredLabel'"), "{e}");

        fx.register("kilo", |a: &Args| {
            let v = a.get("value")?.num()?;
            Ok(Val::str(&format!("{} k", v / 1000.0)))
        })
        .unwrap();
        fx.register("twice", |a: &Args| Ok(Val::Num(a.get("value")?.num()? * 2.0))).unwrap();
        let k = Template::parse("@kilo", Kind::Num, &fx).unwrap();
        assert_eq!(k.eval_value(Val::Num(1500.0), 0).unwrap(), "1.5 k");
        // a number is formatted as an expression's result would be
        let t = Template::parse("@twice", Kind::Num, &fx).unwrap();
        assert_eq!(t.eval_value(Val::Num(0.25), 0).unwrap(), "0.5");
        // a name the context does not have is the function's error
        fx.register("bad", |a: &Args| a.get("index")).unwrap();
        // names: letters, digits and '_', not starting with a digit
        assert!(fx.register("2x", |_: &Args| Ok(Val::Null)).is_err());
        assert!(Template::parse("@kilo k", Kind::Num, &fx).unwrap_err().contains("not a host function name"));
        assert!(Template::parse("@bad", Kind::Num, &fx).unwrap().eval_value(Val::Num(1.0), 0).is_err());
        // a loaded template keeps the function it bound
        assert!(fx.unregister("kilo"));
        assert_eq!(k.eval_value(Val::Num(1.0), 0).unwrap(), "0.001 k");
        assert!(Template::parse("@kilo", Kind::Num, &fx).is_err());
    }
}
