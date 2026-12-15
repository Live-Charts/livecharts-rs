//! The numeric part of the spec's expression language (oracle/LiveChartsSpec/Expr.cs): number literals, names
//! with member access (`index`, `model.population`), unary minus, `* / %`, `+ -` and parentheses, evaluated in
//! double as Expr.Num does. Mappings and the point animation delay use it; the rest of the language (text,
//! calls, comparisons, templates) is step 3 and is rejected when a spec is loaded.

use crate::json::Json;

type R<T> = Result<T, String>;

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Name(String, Option<String>),
    Neg(Box<Expr>),
    Bin(u8, Box<Expr>, Box<Expr>),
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
            if matches!(name, "true" | "false" | "null") || self.peek() == b'(' {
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
        })
    }
}
