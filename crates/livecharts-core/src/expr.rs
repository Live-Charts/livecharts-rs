//! The spec's expression language (SPEC.md 4a, tier 2; oracle/LiveChartsSpec/Expr.cs), frozen: literals ('text',
//! 1.5, true, null), names with member access (value, model.name), the fixed function list, unary `-` and `!`,
//! `* / %`, `+ -` (`+` joins text when either side is text), one comparison (`== != < <= > >=`), `&&`, `||` and
//! `c ? a : b`. Never loops, variables or user-defined functions: what does not fit in a one-line formula is a
//! host function (`@name`, functions.rs).
//!
//! The values are those of the C# loader: doubles, text, booleans, null, and the dates and time spans the chart
//! passes through (a DateTime or a TimeSpan is its ticks wherever a number is expected). Every rule follows Expr.cs:
//! the operators' precedence and associativity, `Num` (null is NaN, text is parsed), `Truthy`, the text of a value
//! (`object.ToString()` in the invariant culture), and .NET's Math for the functions.

use crate::format;
use crate::json::Json;
use std::rc::Rc;

type R<T> = Result<T, String>;

/// A value of the expression language.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Null,
    Num(f64),
    Bool(bool),
    /// A text: `Rc<str>`, an immutable value copied by every name that reads it.
    Str(Rc<str>),
    /// A DateTime, by its ticks.
    Date(i64),
    /// A TimeSpan, by its ticks.
    Span(i64),
}

/// DateTime.MaxValue.Ticks.
pub const MAX_DATE_TICKS: i64 = 3_155_378_975_999_999_999;

impl Val {
    pub fn str(s: &str) -> Val {
        Val::Str(Rc::from(s))
    }

    /// Expr.Num: null is NaN, a boolean 1 or 0, text is double.Parse (invariant), a date or a time span its ticks.
    pub fn num(&self) -> R<f64> {
        Ok(match self {
            Val::Null => f64::NAN,
            Val::Num(v) => *v,
            Val::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Val::Str(s) => parse_double(s).ok_or_else(|| format!("'{s}' is not a number"))?,
            Val::Date(t) | Val::Span(t) => *t as f64,
        })
    }

    /// Expr.Truthy: null is false, text is true when not empty, anything else when its number is not 0.
    pub fn truthy(&self) -> R<bool> {
        Ok(match self {
            Val::Null => false,
            Val::Bool(b) => *b,
            Val::Str(s) => !s.is_empty(),
            v => v.num()? != 0.0,
        })
    }

    /// object.ToString() in the invariant culture (null has none): the shortest round-trip digits of a double,
    /// "True"/"False", a date's general format ("G"), a time span's constant format ("c").
    pub fn text(&self) -> Option<String> {
        match self {
            Val::Null => None,
            Val::Num(v) => Some(format::double_default(*v)),
            Val::Bool(b) => Some(if *b { "True" } else { "False" }.into()),
            Val::Str(s) => Some(s.to_string()),
            Val::Date(t) => Some(format::date_time(*t, "").unwrap_or_default()),
            Val::Span(t) => Some(format::time_span(*t, "").unwrap_or_default()),
        }
    }

    /// Whether the value is IFormattable in .NET (a double, a DateTime, a TimeSpan): a format applies to it.
    pub fn formattable(&self) -> bool {
        matches!(self, Val::Num(_) | Val::Date(_) | Val::Span(_))
    }

    /// A template part's text (Templates.Build): IFormattable.ToString(format, culture) for a number, a date or a
    /// time span, with the spec's format subset; ToString() for anything else (the format is ignored), "" for null.
    pub fn format(&self, fmt: Option<&str>) -> R<String> {
        let f = fmt.unwrap_or("");
        match self {
            Val::Num(v) => format::format_number(*v, f),
            Val::Date(t) => format::date_time(*t, f),
            Val::Span(t) => format::time_span(*t, f),
            v => Ok(v.text().unwrap_or_default()),
        }
    }
}

/// double.Parse(text, CultureInfo.InvariantCulture) (NumberStyles.Float | AllowThousands): white space around,
/// a leading sign, digits with ',' group separators before the decimal point, a fraction, an exponent; or the
/// invariant culture's symbols (NaN, Infinity, -Infinity, any case).
pub fn parse_double(text: &str) -> Option<f64> {
    let t = text.trim_matches(|c: char| c == ' ' || ('\u{9}'..='\u{d}').contains(&c));
    match t.to_ascii_lowercase().as_str() {
        "nan" | "-nan" | "+nan" => return Some(f64::NAN),
        "infinity" | "+infinity" | "∞" | "+∞" => return Some(f64::INFINITY),
        "-infinity" | "-∞" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    let b = t.as_bytes();
    let mut i = 0;
    let mut clean = String::new();
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        clean.push(b[i] as char);
        i += 1;
    }
    let mut int_digits = 0;
    while i < b.len() && (b[i].is_ascii_digit() || (b[i] == b',' && int_digits > 0)) {
        if b[i] != b',' {
            clean.push(b[i] as char);
            int_digits += 1;
        }
        i += 1;
    }
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        clean.push('.');
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            clean.push(b[i] as char);
            frac_digits += 1;
            i += 1;
        }
    }
    if int_digits + frac_digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        clean.push('e');
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            clean.push(b[i] as char);
            i += 1;
        }
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            clean.push(b[i] as char);
            i += 1;
        }
        if i == st {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    clean.parse::<f64>().ok()
}

/// A model field as a value (SpecModel.Read: numbers are doubles, text, booleans, null).
pub fn json_val(v: Option<&Json>) -> R<Val> {
    match v {
        None | Some(Json::Null) => Ok(Val::Null),
        Some(Json::Num(n)) => Ok(Val::Num(*n)),
        Some(Json::Bool(b)) => Ok(Val::Bool(*b)),
        Some(Json::Str(s)) => Ok(Val::str(s)),
        Some(_) => Err("an object or an array is not a value of the expression language".into()),
    }
}

/// Templates.Member on a model's fields: `path` is "name" or "a.b.0". Objects give null for a missing key, arrays
/// take an index (negative from the end).
pub fn json_member(fields: &[(String, Json)], path: &str) -> R<Val> {
    let mut parts = path.split('.');
    let first = parts.next().unwrap_or("");
    let mut cur = match fields.iter().find(|(k, _)| k == first) {
        Some((_, v)) => v,
        None => return Ok(Val::Null),
    };
    for part in parts {
        cur = match cur {
            Json::Null => return Ok(Val::Null),
            Json::Obj(o) => match o.iter().find(|(k, _)| k == part) {
                Some((_, v)) => v,
                None => return Ok(Val::Null),
            },
            Json::Arr(a) => match part.parse::<i64>() {
                Ok(i) => {
                    let k = if i < 0 { a.len() as i64 + i } else { i };
                    usize::try_from(k).ok().and_then(|k| a.get(k)).ok_or("an array index out of range")?
                }
                Err(_) => return Err(format!("an array has no member '{part}'")),
            },
            _ => return Err(format!("a value has no member '{part}'")),
        };
    }
    json_val(Some(cur))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

/// The fixed function list of Expr.Call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Func {
    Abs,
    Round,
    Floor,
    Ceil,
    Sqrt,
    Pow,
    Log,
    Sin,
    Cos,
    Min,
    Max,
    Sign,
    If,
    Format,
    Upper,
    Lower,
    String,
    IsNull,
    Now,
    Date,
}

/// The functions: name, function, the argument counts it takes.
pub const FUNCTIONS: [(&str, Func, &[usize]); 20] = [
    ("abs", Func::Abs, &[1]),
    ("round", Func::Round, &[1, 2]),
    ("floor", Func::Floor, &[1]),
    ("ceil", Func::Ceil, &[1]),
    ("sqrt", Func::Sqrt, &[1]),
    ("pow", Func::Pow, &[2]),
    ("log", Func::Log, &[1, 2]),
    ("sin", Func::Sin, &[1]),
    ("cos", Func::Cos, &[1]),
    ("min", Func::Min, &[2]),
    ("max", Func::Max, &[2]),
    ("sign", Func::Sign, &[1]),
    ("if", Func::If, &[3]),
    ("format", Func::Format, &[2]),
    ("upper", Func::Upper, &[1]),
    ("lower", Func::Lower, &[1]),
    ("string", Func::String, &[1]),
    ("isNull", Func::IsNull, &[1]),
    ("now", Func::Now, &[0]),
    ("date", Func::Date, &[1]),
];

#[derive(Debug, Clone)]
pub enum Expr {
    Lit(Val),
    Name(String, Option<String>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

/// Expr.Parser over the text's characters (a template's positions are char indices, as C#'s are).
struct Parser<'a> {
    s: &'a [char],
    pos: usize,
    text: String,
}

impl Parser<'_> {
    /// Peek(k): skips white space, then the char k places ahead ('\0' past the end).
    fn peek_at(&mut self, k: usize) -> char {
        while self.pos < self.s.len() && self.s[self.pos].is_whitespace() {
            self.pos += 1;
        }
        self.s.get(self.pos + k).copied().unwrap_or('\0')
    }

    fn peek(&mut self) -> char {
        self.peek_at(0)
    }

    fn eat(&mut self, tok: &str) -> bool {
        if self.peek() != tok.chars().next().unwrap() {
            return false;
        }
        let n = tok.chars().count();
        if self.pos + n > self.s.len() || !self.s[self.pos..self.pos + n].iter().copied().eq(tok.chars()) {
            return false;
        }
        self.pos += n;
        true
    }

    fn ternary(&mut self) -> R<Expr> {
        let c = self.or()?;
        if !self.eat("?") {
            return Ok(c);
        }
        let a = self.ternary()?;
        if !self.eat(":") {
            return Err(format!("expected ':' in '{}'", self.text));
        }
        let b = self.ternary()?;
        Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)))
    }

    fn or(&mut self) -> R<Expr> {
        let mut l = self.and()?;
        while self.eat("||") {
            let r = self.and()?;
            l = Expr::Bin(Op::Or, Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn and(&mut self) -> R<Expr> {
        let mut l = self.cmp()?;
        while self.eat("&&") {
            let r = self.cmp()?;
            l = Expr::Bin(Op::And, Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    /// One comparison at most (Expr.cs returns after the first operator: `a < b < c` leaves `< c` unparsed).
    fn cmp(&mut self) -> R<Expr> {
        let l = self.add()?;
        for (tok, op) in [("==", Op::Eq), ("!=", Op::Ne), ("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)]
        {
            if self.eat(tok) {
                let r = self.add()?;
                return Ok(Expr::Bin(op, Box::new(l), Box::new(r)));
            }
        }
        Ok(l)
    }

    fn add(&mut self) -> R<Expr> {
        let mut l = self.mul()?;
        loop {
            if self.eat("+") {
                let r = self.mul()?;
                l = Expr::Bin(Op::Add, Box::new(l), Box::new(r));
            } else if self.peek() == '-' {
                self.pos += 1;
                let r = self.mul()?;
                l = Expr::Bin(Op::Sub, Box::new(l), Box::new(r));
            } else {
                return Ok(l);
            }
        }
    }

    fn mul(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = if self.eat("*") {
                Op::Mul
            } else if self.eat("/") {
                Op::Div
            } else if self.eat("%") {
                Op::Rem
            } else {
                return Ok(l);
            };
            let r = self.unary()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
    }

    fn unary(&mut self) -> R<Expr> {
        if self.peek() == '-' {
            self.pos += 1;
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.peek() == '!' && self.peek_at(1) != '=' {
            self.pos += 1;
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> R<Expr> {
        let c = self.peek();
        if c == '(' {
            self.pos += 1;
            let e = self.ternary()?;
            if !self.eat(")") {
                return Err(format!("expected ')' in '{}'", self.text));
            }
            return Ok(e);
        }
        if c == '\'' || c == '"' {
            let mut sb = String::new();
            self.pos += 1;
            while self.pos < self.s.len() && self.s[self.pos] != c {
                if self.s[self.pos] == '\\' && self.pos + 1 < self.s.len() {
                    self.pos += 1;
                    sb.push(match self.s[self.pos] {
                        'n' => '\n',
                        't' => '\t',
                        x => x,
                    });
                } else {
                    sb.push(self.s[self.pos]);
                }
                self.pos += 1;
            }
            if self.pos >= self.s.len() {
                return Err(format!("an unterminated text in '{}'", self.text));
            }
            self.pos += 1;
            return Ok(Expr::Lit(Val::str(&sb)));
        }
        if c.is_ascii_digit() || (c == '.' && self.peek_at(1).is_ascii_digit()) {
            let st = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_ascii_digit() || matches!(self.s[self.pos], '.' | 'e' | 'E'))
            {
                self.pos += 1;
            }
            let t: String = self.s[st..self.pos].iter().collect();
            return parse_double(&t)
                .map(|d| Expr::Lit(Val::Num(d)))
                .ok_or_else(|| format!("'{t}' is not a number in '{}'", self.text));
        }
        if c.is_alphabetic() || c == '_' || c == '$' {
            let st = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_alphanumeric() || matches!(self.s[self.pos], '_' | '$' | '.'))
            {
                self.pos += 1;
            }
            let name: String = self.s[st..self.pos].iter().collect();
            match name.as_str() {
                "true" => return Ok(Expr::Lit(Val::Bool(true))),
                "false" => return Ok(Expr::Lit(Val::Bool(false))),
                "null" => return Ok(Expr::Lit(Val::Null)),
                _ => {}
            }
            if self.peek() == '(' {
                self.pos += 1;
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.ternary()?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    if !self.eat(")") {
                        return Err(format!("expected ')' in '{}'", self.text));
                    }
                }
                return self.call(&name, args);
            }
            let (head, rest) = match name.split_once('.') {
                Some((h, r)) => (h.to_string(), Some(r.to_string())),
                None => (name, None),
            };
            return Ok(Expr::Name(head, rest));
        }
        if c == '\0' {
            return Err(format!("the expression '{}' ends too early", self.text));
        }
        Err(format!("unexpected '{c}' in '{}'", self.text))
    }

    /// A call of the fixed function list, with the number of arguments the function takes.
    fn call(&self, name: &str, args: Vec<Expr>) -> R<Expr> {
        let Some((_, f, arity)) = FUNCTIONS.iter().find(|(n, _, _)| *n == name) else {
            return Err(format!(
                "unknown function '{name}' in '{}' (the spec's functions are a fixed list)",
                self.text
            ));
        };
        if !arity.contains(&args.len()) {
            let counts: Vec<String> = arity.iter().map(|a| a.to_string()).collect();
            return Err(format!(
                "'{name}' takes {} argument(s), not {}, in '{}'",
                counts.join(" or "),
                args.len(),
                self.text
            ));
        }
        // a literal format is checked now: a format outside the spec's subset is a load error
        if *f == Func::Format {
            if let Expr::Lit(Val::Str(fmt)) = &args[1] {
                check_any_format(fmt)?;
            }
        }
        Ok(Expr::Call(*f, args))
    }
}

/// A format whose value's kind is not known when the spec loads (a template part, `format(x, 'N0')`): it must be
/// in the spec's subset for numbers, dates or time spans; the value's own kind decides when it is formatted.
pub fn check_any_format(f: &str) -> R<()> {
    let number = format::check_number_format(f);
    if number.is_ok() || format::check_date_format(f).is_ok() || format::check_span_format(f).is_ok() {
        return Ok(());
    }
    Err(format!(
        "the format '{f}' is not in the spec's subset for numbers, dates or time spans ({})",
        number.unwrap_err()
    ))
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
    if a != b {
        if !a.is_nan() {
            return if a < b { a } else { b };
        }
        return a;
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

/// Math.Round(value, digits) (.NET, MidpointRounding.ToEven): digits 0 to 15; below 1e16 the value is scaled by
/// 10^digits, rounded half to even, and scaled back.
pub fn round_digits(value: f64, digits: i32) -> R<f64> {
    if !(0..=15).contains(&digits) {
        return Err(format!("round: {digits} digits (Math.Round takes 0 to 15)"));
    }
    if value.abs() < 1e16 {
        let p = 10f64.powi(digits);
        return Ok((value * p).round_ties_even() / p);
    }
    Ok(value)
}

/// String.ToUpperInvariant / ToLowerInvariant: the simple (one char to one char) case mapping.
fn map_case(s: &str, upper: bool) -> String {
    s.chars()
        .map(|c| {
            let mut m: Vec<char> = if upper { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
            if m.len() == 1 {
                m.pop().unwrap()
            } else {
                c
            }
        })
        .collect()
}

/// Expr.Compare: == and != compare texts when either side is text (Object.Equals of the two ToString(), null
/// equals only null), null with null, numbers otherwise; the other operators compare numbers.
fn compare(op: Op, a: &Val, b: &Val) -> R<bool> {
    if matches!(op, Op::Eq | Op::Ne) {
        let eq = if matches!(a, Val::Str(_)) || matches!(b, Val::Str(_)) {
            a.text() == b.text()
        } else if *a == Val::Null || *b == Val::Null {
            *a == Val::Null && *b == Val::Null
        } else {
            a.num()? == b.num()?
        };
        return Ok(if op == Op::Eq { eq } else { !eq });
    }
    let (x, y) = (a.num()?, b.num()?);
    Ok(match op {
        Op::Lt => x < y,
        Op::Le => x <= y,
        Op::Gt => x > y,
        _ => x >= y,
    })
}

impl Expr {
    /// Expr.Parse: "=..." or "..." (Templates prefixes the '='); the whole text must be one expression.
    pub fn parse(text: &str) -> R<Expr> {
        let body = text.strip_prefix('=').unwrap_or(text);
        let chars: Vec<char> = body.chars().collect();
        let mut p = Parser { s: &chars, pos: 0, text: body.to_string() };
        let e = p.ternary()?;
        if p.peek() != '\0' || p.pos < chars.len() {
            let rest: String = chars[p.pos.min(chars.len())..].iter().collect();
            return Err(format!("unexpected '{rest}' in expression '{body}'"));
        }
        Ok(e)
    }

    /// Expr.Parse(text, start, out end) over a template's chars: an expression from `start`, stopping where it ends
    /// (a template's ':' or '}'); returns the expression and the char index after it.
    pub fn parse_at(chars: &[char], start: usize) -> R<(Expr, usize)> {
        let mut p = Parser { s: chars, pos: start, text: chars.iter().collect() };
        let e = p.ternary()?;
        Ok((e, p.pos))
    }

    /// Calls `f` with every name the expression reads (head and member path).
    pub fn visit_names(&self, f: &mut dyn FnMut(&str, Option<&str>)) {
        match self {
            Expr::Lit(_) => {}
            Expr::Name(h, m) => f(h, m.as_deref()),
            Expr::Neg(e) | Expr::Not(e) => e.visit_names(f),
            Expr::Bin(_, a, b) => {
                a.visit_names(f);
                b.visit_names(f);
            }
            Expr::Cond(c, a, b) => {
                c.visit_names(f);
                a.visit_names(f);
                b.visit_names(f);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.visit_names(f)),
        }
    }

    /// Evaluates with `names(head, member)` resolving a name (and its member path, if any) and `now` as `now()`'s
    /// DateTime ticks (the engine call's [`crate::motion::Time::now_ticks`]). An error is what the C# delegate would
    /// throw.
    pub fn eval(&self, names: &dyn Fn(&str, Option<&str>) -> R<Val>, now: i64) -> R<Val> {
        Ok(match self {
            Expr::Lit(v) => v.clone(),
            Expr::Name(h, m) => names(h, m.as_deref())?,
            Expr::Neg(e) => Val::Num(-e.eval(names, now)?.num()?),
            Expr::Not(e) => Val::Bool(!e.eval(names, now)?.truthy()?),
            Expr::Bin(Op::And, a, b) => Val::Bool(a.eval(names, now)?.truthy()? && b.eval(names, now)?.truthy()?),
            Expr::Bin(Op::Or, a, b) => Val::Bool(a.eval(names, now)?.truthy()? || b.eval(names, now)?.truthy()?),
            Expr::Bin(op, a, b) => {
                let (x, y) = (a.eval(names, now)?, b.eval(names, now)?);
                match op {
                    Op::Add => {
                        if matches!(x, Val::Str(_)) || matches!(y, Val::Str(_)) {
                            let mut s = x.text().unwrap_or_default();
                            s.push_str(&y.text().unwrap_or_default());
                            Val::Str(Rc::from(s))
                        } else {
                            Val::Num(x.num()? + y.num()?)
                        }
                    }
                    Op::Sub => Val::Num(x.num()? - y.num()?),
                    Op::Mul => Val::Num(x.num()? * y.num()?),
                    Op::Div => Val::Num(x.num()? / y.num()?),
                    Op::Rem => Val::Num(x.num()? % y.num()?), // C# % on doubles is the truncated remainder, as Rust's
                    _ => Val::Bool(compare(*op, &x, &y)?),
                }
            }
            Expr::Cond(c, a, b) => {
                if c.eval(names, now)?.truthy()? {
                    a.eval(names, now)?
                } else {
                    b.eval(names, now)?
                }
            }
            Expr::Call(f, args) => call(*f, args, names, now)?,
        })
    }

    /// Whether the expression is the bare name `value`.
    pub fn is_value(&self) -> bool {
        matches!(self, Expr::Name(h, None) if h == "value")
    }
}

fn call(f: Func, args: &[Expr], names: &dyn Fn(&str, Option<&str>) -> R<Val>, now: i64) -> R<Val> {
    let arg = |i: usize| args[i].eval(names, now);
    let num = |i: usize| -> R<f64> { arg(i)?.num() };
    Ok(match f {
        Func::Abs => Val::Num(num(0)?.abs()),
        Func::Round => {
            if args.len() > 1 {
                let v = num(0)?;
                Val::Num(round_digits(v, num(1)? as i32)?)
            } else {
                Val::Num(num(0)?.round_ties_even())
            }
        }
        Func::Floor => Val::Num(num(0)?.floor()),
        Func::Ceil => Val::Num(num(0)?.ceil()),
        Func::Sqrt => Val::Num(num(0)?.sqrt()),
        Func::Pow => {
            let a = num(0)?;
            Val::Num(a.powf(num(1)?))
        }
        Func::Log => {
            if args.len() > 1 {
                let a = num(0)?;
                Val::Num(log_base(a, num(1)?))
            } else {
                Val::Num(num(0)?.ln())
            }
        }
        Func::Sin => Val::Num(num(0)?.sin()),
        Func::Cos => Val::Num(num(0)?.cos()),
        Func::Min => {
            let a = num(0)?;
            Val::Num(net_min(a, num(1)?))
        }
        Func::Max => {
            let a = num(0)?;
            Val::Num(net_max(a, num(1)?))
        }
        Func::Sign => {
            let v = num(0)?;
            if v.is_nan() {
                return Err("sign(NaN) (Math.Sign throws for NaN)".into());
            }
            Val::Num(if v > 0.0 {
                1.0
            } else if v < 0.0 {
                -1.0
            } else {
                0.0
            })
        }
        Func::If => {
            if arg(0)?.truthy()? {
                arg(1)?
            } else {
                arg(2)?
            }
        }
        Func::Format => {
            let v = arg(0)?;
            if v.formattable() {
                let f = match arg(1)? {
                    Val::Str(s) => Some(s),
                    _ => None,
                };
                Val::Str(Rc::from(v.format(f.as_deref())?))
            } else {
                match v.text() {
                    Some(t) => Val::Str(Rc::from(t)),
                    None => Val::Null,
                }
            }
        }
        Func::Upper | Func::Lower => match arg(0)?.text() {
            Some(t) => Val::Str(Rc::from(map_case(&t, f == Func::Upper))),
            None => Val::Null,
        },
        Func::String => match arg(0)?.text() {
            Some(t) => Val::Str(Rc::from(t)),
            None => Val::Null,
        },
        Func::IsNull => Val::Bool(arg(0)? == Val::Null),
        // under a controlled clock (lvc_set_clock): the Unix epoch plus the clock's milliseconds; else the host's
        // local wall clock (both read once per engine call: Time::now_ticks)
        Func::Now => Val::Date(now),
        Func::Date => match arg(0)? {
            Val::Date(t) => Val::Date(t),
            v => {
                let ticks = v.num()? as i64; // (long)double: saturating, NaN is 0
                if !(0..=MAX_DATE_TICKS).contains(&ticks) {
                    return Err(format!("date({ticks}): the ticks are outside the DateTime range"));
                }
                Val::Date(ticks)
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(text: &str) -> R<Val> {
        let names = |h: &str, m: Option<&str>| -> R<Val> {
            match (h, m) {
                ("value", None) => Ok(Val::Num(2.5)),
                ("model", Some("name")) => Ok(Val::str("Mexico")),
                _ => Err(format!("unknown name '{h}'")),
            }
        };
        Expr::parse(text)?.eval(&names, crate::motion::Time::system().now_ticks())
    }

    #[test]
    fn operators() {
        assert_eq!(eval("1 + 2 * 3").unwrap(), Val::Num(7.0));
        assert_eq!(eval("-value * 2").unwrap(), Val::Num(-5.0));
        assert_eq!(eval("7 % 3").unwrap(), Val::Num(1.0));
        assert_eq!(eval("1 < 2 && !false").unwrap(), Val::Bool(true));
        assert_eq!(eval("value > 2 ? 'big' : 'small'").unwrap(), Val::str("big"));
        assert_eq!(eval("model.name + ': ' + value").unwrap(), Val::str("Mexico: 2.5"));
        assert_eq!(eval("'1' == 1").unwrap(), Val::Bool(true));
        assert_eq!(eval("null == null").unwrap(), Val::Bool(true));
        assert_eq!(eval("'2' * 3").unwrap(), Val::Num(6.0));
        assert_eq!(eval("true + 'x'").unwrap(), Val::str("Truex"));
    }

    #[test]
    fn functions() {
        assert_eq!(eval("round(2.5)").unwrap(), Val::Num(2.0));
        assert_eq!(eval("round(2.675, 2)").unwrap(), Val::Num(2.68));
        assert_eq!(eval("format(1234.5, 'N1')").unwrap(), Val::str("1,234.5"));
        assert_eq!(eval("upper(model.name)").unwrap(), Val::str("MEXICO"));
        assert_eq!(eval("isNull(null)").unwrap(), Val::Bool(true));
        assert_eq!(eval("date(0)").unwrap(), Val::Date(0));
        assert_eq!(eval("if(value, 1, 2)").unwrap(), Val::Num(1.0));
        assert!(eval("sign(0 / 0)").is_err());
        assert!(Expr::parse("foo(1)").is_err());
        assert!(Expr::parse("abs(1, 2)").is_err());
        assert!(Expr::parse("format(1, 'X2')").is_err());
        assert!(Expr::parse("1 +").is_err());
    }
}
