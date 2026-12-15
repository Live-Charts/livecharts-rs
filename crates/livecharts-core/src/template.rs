//! Text templates (oracle/LiveChartsSpec/Templates.cs): formatters given as text instead of lambdas, such as an
//! axis labeler "{value * 100}" or a date formatter "{value:MMMM dd}". A template is literal text with
//! `{expression}` or `{expression:format}` parts (`{{` and `}}` are literal braces); a template that starts with
//! '=' is one expression whose result is the text.
//!
//! This is the subset the ported axes use: the expression is numeric (expr.rs), or the bare `value` when the value
//! is a date or a time span; the formats are those of format.rs (none, "N<n>", "C<n>" for numbers, the date and
//! time span custom formats). Any other format is rejected when the spec is loaded (step 3).

use crate::expr::{Expr, Val};
use crate::format;

type R<T> = Result<T, String>;

/// The value a template formats (Templates.Names(arg): "value" is the delegate's argument).
#[derive(Clone, Copy, Debug)]
pub enum Value {
    Num(f64),
    /// A DateTime, by its ticks (Kind Unspecified).
    Date(i64),
    /// A TimeSpan, by its ticks.
    Span(i64),
}

impl Value {
    /// Expr.Num: a date or a time span is its ticks.
    fn num(self) -> f64 {
        match self {
            Value::Num(v) => v,
            Value::Date(t) | Value::Span(t) => t as f64,
        }
    }
}

#[derive(Debug)]
enum Part {
    Text(String),
    Expr(Expr, Option<String>),
}

/// A compiled template.
#[derive(Debug)]
pub struct Template {
    source: String,
    parts: Vec<Part>,
    /// "=expression": the expression's value as text.
    single: Option<Expr>,
}

/// The kind of value a template is given (to check its formats when it is loaded).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Num,
    Date,
    Span,
}

fn sample(kind: Kind) -> Value {
    match kind {
        Kind::Num => Value::Num(1.5),
        Kind::Date => Value::Date(737790 * format::TICKS_PER_DAY),
        Kind::Span => Value::Span(15 * format::TICKS_PER_SECOND),
    }
}

impl Template {
    /// Templates.Build, then a trial evaluation with a value of `kind`, so a format this port does not have fails
    /// when the spec is loaded.
    pub fn parse(t: &str, kind: Kind) -> R<Template> {
        let template = if let Some(body) = t.strip_prefix('=') {
            Template { source: t.into(), parts: Vec::new(), single: Some(Expr::parse(body)?) }
        } else {
            let mut parts = Vec::new();
            let mut text = String::new();
            let b = t.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'{' && b.get(i + 1) == Some(&b'{') {
                    text.push('{');
                    i += 2;
                    continue;
                }
                if b[i] == b'}' && b.get(i + 1) == Some(&b'}') {
                    text.push('}');
                    i += 2;
                    continue;
                }
                if b[i] != b'{' {
                    let c = t[i..].chars().next().unwrap();
                    text.push(c);
                    i += c.len_utf8();
                    continue;
                }
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                let (e, mut end) = Expr::parse_at(t, i + 1)?;
                while end < b.len() && (b[end] as char).is_whitespace() {
                    end += 1;
                }
                let mut fmt = None;
                if end < b.len() && b[end] == b':' {
                    let close = t[end..].find('}').map(|k| k + end).ok_or_else(|| format!("expected '}}' in '{t}'"))?;
                    fmt = Some(t[end + 1..close].to_string());
                    end = close;
                }
                if end >= b.len() || b[end] != b'}' {
                    return Err(format!(
                        "the template '{t}' needs more than numeric expressions (step 3, expressions)"
                    ));
                }
                parts.push(Part::Expr(e, fmt));
                i = end + 1;
            }
            if !text.is_empty() {
                parts.push(Part::Text(text));
            }
            Template { source: t.into(), parts, single: None }
        };
        template.eval(sample(kind))?;
        Ok(template)
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The template's text for a value (an error is what the C# delegate would throw).
    pub fn eval(&self, value: Value) -> R<String> {
        let names = |h: &str, m: Option<&str>| -> R<Val> {
            match (h, m) {
                ("value", None) => Ok(Val::Num(value.num())),
                _ => Err(format!("the name '{h}' in a labeler template is step 3 (expressions)")),
            }
        };
        if let Some(e) = &self.single {
            // Convert.ToString(object, CurrentCulture): a bare value keeps its type
            return if e.is_value() {
                format_value(value, None)
            } else {
                format_value(Value::Num(e.eval(&names)?.num()), None)
            };
        }
        let mut out = String::new();
        for p in &self.parts {
            match p {
                Part::Text(t) => out.push_str(t),
                Part::Expr(e, fmt) => {
                    let v = if e.is_value() { value } else { Value::Num(e.eval(&names)?.num()) };
                    out.push_str(&format_value(v, fmt.as_deref())?);
                }
            }
        }
        Ok(out)
    }
}

/// IFormattable.ToString(format, CurrentCulture) for the value kinds this port has.
fn format_value(v: Value, fmt: Option<&str>) -> R<String> {
    match v {
        Value::Num(x) => match fmt {
            // "G" without a precision is the shortest round-trip too (.NET Core 3.0+)
            None | Some("") | Some("R") | Some("r") | Some("G") | Some("g") => Ok(format::double_default(x)),
            Some(f) => {
                let (code, digits) = f.split_at(1);
                let precision = if digits.is_empty() {
                    None
                } else {
                    Some(
                        digits
                            .parse::<usize>()
                            .map_err(|_| format!("the number format '{f}' is step 3 (formatting)"))?,
                    )
                };
                match code {
                    "N" | "n" => Ok(format::number(x, precision.unwrap_or(2))),
                    "C" | "c" => Ok(format::currency(x, precision.unwrap_or(2))),
                    _ => Err(format!("the number format '{f}' is step 3 (formatting)")),
                }
            }
        },
        Value::Date(t) => format::date_time(t, fmt.unwrap_or("")),
        Value::Span(t) => format::time_span(t, fmt.unwrap_or("")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates() {
        let t = Template::parse("This is \nA label {value * 100}", Kind::Num).unwrap();
        assert_eq!(t.eval(Value::Num(2.0)).unwrap(), "This is \nA label 200");
        let t = Template::parse("{value:C}", Kind::Num).unwrap();
        assert_eq!(t.eval(Value::Num(150.0)).unwrap(), "¤150.00");
        let t = Template::parse("{value:MMMM dd}", Kind::Date).unwrap();
        assert_eq!(t.eval(Value::Date(737790 * format::TICKS_PER_DAY)).unwrap(), "January 01");
        let t = Template::parse("{value:fff}ms", Kind::Span).unwrap();
        assert_eq!(t.eval(Value::Span(20_000)).unwrap(), "002ms");
        assert_eq!(Template::parse("{{a}} {value}", Kind::Num).unwrap().eval(Value::Num(0.5)).unwrap(), "{a} 0.5");
        assert!(Template::parse("{value:X2}", Kind::Num).is_err());
        assert!(Template::parse("{value > 1 ? 'a' : 'b'}", Kind::Num).is_err());
    }
}
