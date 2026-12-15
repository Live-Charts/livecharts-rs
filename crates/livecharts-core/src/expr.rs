//! The numeric part of the spec's expression language (oracle/LiveChartsSpec/Expr.cs): number literals, names
//! with member access (`index`, `model.population`), unary minus, `* / %`, `+ -`, parentheses and the numeric
//! functions (`log`, `pow`, `abs`, `sqrt`, `floor`, `ceil`, `min`, `max`), evaluated in double as Expr.Num does.
//! Mappings, the point animation delay and the templates' parts (template.rs) use it; the rest of the language
//! (text, comparisons, the other functions) is step 3 and is rejected when a spec is loaded.

use crate::json::Json;

type R<T> = Result<T, String>;

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Name(String, Option<String>),
    Neg(Box<Expr>),
    Bin(u8, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

/// The numeric functions of Expr.Call that this port has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Func {
    Abs,
    Floor,
    Ceil,
    Sqrt,
    Pow,
    Log,
    Min,
    Max,
}

/// A value an expression reads: a number, or null (Expr.Num(null) is NaN).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Val {
    Null,
    Num(f64),
}

impl Val {
    pub fn num(self) -> f64 {
        match self {
            Val::Null => f64::NAN,
            Val::Num(v) => v,
        }
    }
}

/// A model field as a value (SpecModel.Read: numbers are doubles, null is null); text is step 3.
pub fn json_val(v: Option<&Json>) -> R<Val> {
    match v {
        None | Some(Json::Null) => Ok(Val::Null),
        Some(Json::Num(n)) => Ok(Val::Num(*n)),
        Some(Json::Bool(b)) => Ok(Val::Num(if *b { 1.0 } else { 0.0 })),
        Some(_) => Err("a non-numeric model field in an expression is step 3 (expressions)".into()),
    }
}

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
    text: &'a str,
}

impl Parser<'_> {
    fn peek(&mut self) -> u8 {
        while self.pos < self.s.len() && (self.s[self.pos] as char).is_whitespace() {
            self.pos += 1;
        }
        if self.pos < self.s.len() {
            self.s[self.pos]
        } else {
            0
        }
    }

    fn unsupported(&self) -> String {
        format!("the expression '{}' needs more than numbers and + - * / % (step 3, expressions)", self.text)
    }

    fn add(&mut self) -> R<Expr> {
        let mut l = self.mul()?;
        loop {
            match self.peek() {
                b'+' => {
                    self.pos += 1;
                    let r = self.mul()?;
                    l = Expr::Bin(b'+', Box::new(l), Box::new(r));
                }
                b'-' => {
                    self.pos += 1;
                    let r = self.mul()?;
                    l = Expr::Bin(b'-', Box::new(l), Box::new(r));
                }
                _ => return Ok(l),
            }
        }
    }

    fn mul(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        loop {
            let c = self.peek();
            if c == b'*' || c == b'/' || c == b'%' {
                self.pos += 1;
                let r = self.unary()?;
                l = Expr::Bin(c, Box::new(l), Box::new(r));
            } else {
                return Ok(l);
            }
        }
    }

    fn unary(&mut self) -> R<Expr> {
        if self.peek() == b'-' {
            self.pos += 1;
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> R<Expr> {
        let c = self.peek();
        if c == b'(' {
            self.pos += 1;
            let e = self.add()?;
            if self.peek() != b')' {
                return Err(self.unsupported());
            }
            self.pos += 1;
            return Ok(e);
        }
        if c.is_ascii_digit() || (c == b'.' && self.s.get(self.pos + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_ascii_digit() || matches!(self.s[self.pos], b'.' | b'e' | b'E'))
            {
                self.pos += 1;
            }
            let t = &self.text[st..self.pos];
            return t.parse::<f64>().map(Expr::Num).map_err(|_| format!("'{t}' is not a number"));
        }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            let st = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_ascii_alphanumeric() || matches!(self.s[self.pos], b'_' | b'$' | b'.'))
            {
                self.pos += 1;
            }
            let name = &self.text[st..self.pos];
            if self.peek() == b'(' {
                return self.call(name);
            }
            if matches!(name, "true" | "false" | "null") {
                return Err(self.unsupported());
            }
            let (head, rest) = match name.split_once('.') {
                Some((h, r)) => (h.to_string(), Some(r.to_string())),
                None => (name.to_string(), None),
            };
            return Ok(Expr::Name(head, rest));
        }
        Err(self.unsupported())
    }

    /// A call: the function's arguments, `(a, b, ...)`.
    fn call(&mut self, name: &str) -> R<Expr> {
        let (f, arity): (Func, &[usize]) = match name {
            "abs" => (Func::Abs, &[1]),
            "floor" => (Func::Floor, &[1]),
            "ceil" => (Func::Ceil, &[1]),
            "sqrt" => (Func::Sqrt, &[1]),
            "pow" => (Func::Pow, &[2]),
            "log" => (Func::Log, &[1, 2]),
            "min" => (Func::Min, &[2]),
            "max" => (Func::Max, &[2]),
            _ => return Err(format!("the function '{name}' in '{}' is step 3 (expressions)", self.text)),
        };
        self.pos += 1; // (
        let mut args = Vec::new();
        if self.peek() == b')' {
            self.pos += 1;
        } else {
            loop {
                args.push(self.add()?);
                match self.peek() {
                    b',' => self.pos += 1,
                    b')' => {
                        self.pos += 1;
                        break;
                    }
                    _ => return Err(self.unsupported()),
                }
            }
        }
        if !arity.contains(&args.len()) {
            return Err(format!("'{name}' takes {arity:?} arguments in '{}'", self.text));
        }
        Ok(Expr::Call(f, args))
    }
}

/// Math.Log(a, newBase) (.NET): NaN checks, then Log(a) / Log(newBase).
pub fn log_base(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if b == 1.0 {
        return f64::NAN;
    }
    if a != 1.0 && (b == 0.0 || b == f64::INFINITY) {
        return f64::NAN;
    }
    a.ln() / b.ln()
}

/// Math.Min(double, double) (.NET): NaN wins, -0 is less than +0.
pub fn net_min(a: f64, b: f64) -> f64 {
    if a != b && !a.is_nan() {
        return if a < b { a } else { b };
    }
    if a.is_sign_negative() {
        a
    } else {
        b
    }
}

/// Math.Max(double, double) (.NET): NaN wins, +0 is greater than -0.
pub fn net_max(a: f64, b: f64) -> f64 {
    if a != b {
        if !a.is_nan() {
            return if b < a { a } else { b };
        }
        return a;
    }
    if b.is_sign_negative() {
        a
    } else {
        b
    }
}

impl Expr {
    /// Parses "=..." or "..." (Templates.Evaluate prefixes the '=').
    pub fn parse(text: &str) -> R<Expr> {
        let body = text.strip_prefix('=').unwrap_or(text);
        let mut p = Parser { s: body.as_bytes(), pos: 0, text: body };
        let e = p.add()?;
        if p.peek() != 0 {
            return Err(p.unsupported());
        }
        Ok(e)
    }

    /// Evaluates with `names(head, member)` resolving a name (and its member path, if any).
    pub fn eval(&self, names: &dyn Fn(&str, Option<&str>) -> R<Val>) -> R<Val> {
        Ok(match self {
            Expr::Num(v) => Val::Num(*v),
            Expr::Name(h, m) => names(h, m.as_deref())?,
            Expr::Neg(e) => Val::Num(-e.eval(names)?.num()),
            Expr::Bin(op, a, b) => {
                let (x, y) = (a.eval(names)?.num(), b.eval(names)?.num());
                Val::Num(match op {
                    b'+' => x + y,
                    b'-' => x - y,
                    b'*' => x * y,
                    b'/' => x / y,
                    _ => x % y, // C# % on doubles is the truncated remainder, as Rust's
                })
            }
            Expr::Call(f, args) => {
                let a = args[0].eval(names)?.num();
                let b = match args.get(1) {
                    Some(e) => Some(e.eval(names)?.num()),
                    None => None,
                };
                Val::Num(match (f, b) {
                    (Func::Abs, _) => a.abs(),
                    (Func::Floor, _) => a.floor(),
                    (Func::Ceil, _) => a.ceil(),
                    (Func::Sqrt, _) => a.sqrt(),
                    (Func::Pow, Some(b)) => a.powf(b),
                    (Func::Log, Some(b)) => log_base(a, b),
                    (Func::Log, None) => a.ln(),
                    (Func::Min, Some(b)) => net_min(a, b),
                    (Func::Max, Some(b)) => net_max(a, b),
                    _ => f64::NAN,
                })
            }
        })
    }

    /// Expr.Parse(text, start, out end): an expression from `start`, stopping where the expression ends (a
    /// template's ':' or '}'); returns the expression and the position after it.
    pub fn parse_at(text: &str, start: usize) -> R<(Expr, usize)> {
        let mut p = Parser { s: text.as_bytes(), pos: start, text };
        let e = p.add()?;
        Ok((e, p.pos))
    }

    /// Whether the expression is the bare name `value` (a template part that formats the value itself, which may
    /// be a date or a time span).
    pub fn is_value(&self) -> bool {
        matches!(self, Expr::Name(h, None) if h == "value")
    }
}
