//! .NET's number, date and time formatting, the subset the ported labelers use, in the invariant culture (the
//! oracle runs with InvariantGlobalization):
//! - Labelers.Default (Log10_6) and the custom numeric format "######0.#######" for doubles: the value is first
//!   converted to 15 significant digits (.NET's DoublePrecisionCustomFormat), then rounded half-up on those
//!   decimal digits to the 7 decimals of the format; '#' digits drop the trailing zeros. A negative value keeps
//!   its sign even when it rounds to zero (.NET Core 3.0+ prints "-0").
//! - double.ToString() (the shortest round-trip digits, "G" layout), "N<n>" and "C<n>" (Dragon4 with a cutoff:
//!   the exact value rounded half to even at the last decimal, as Rust's `{:.n}`).
//! - DateTime and TimeSpan custom formats (the tokens of DateTimeFormat.FormatCustomized and
//!   TimeSpanFormat.FormatCustomized that the corpus uses), "d" for dates and the default TimeSpan "c".

/// 15 significant digits of |v| (no trailing zeros) and the decimal exponent of the first digit.
fn digits15(v: f64) -> (Vec<u8>, i32) {
    let (d, exp) = Digits::of(v);
    (d.as_slice().to_vec(), exp)
}

/// Decimal digits on the stack: 15 significant digits and a carry.
struct Digits {
    d: [u8; 16],
    len: usize,
}

/// A small text written on the stack (a float's "{:.14e}").
struct StackText {
    b: [u8; 32],
    len: usize,
}

impl std::fmt::Write for StackText {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.len + s.len();
        if end > self.b.len() {
            return Err(std::fmt::Error);
        }
        self.b[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

impl Digits {
    /// [`digits15`], without allocating.
    fn of(v: f64) -> (Digits, i32) {
        use std::fmt::Write;
        let mut s = StackText { b: [0; 32], len: 0 };
        write!(s, "{:.14e}", v.abs()).expect("an exponent form fits in 32 bytes");
        let s = std::str::from_utf8(&s.b[..s.len]).unwrap();
        let (mant, exp) = s.split_once('e').unwrap();
        let exp: i32 = exp.parse().unwrap();
        let mut d = Digits { d: [0; 16], len: 0 };
        for c in mant.bytes().filter(|c| c.is_ascii_digit()) {
            d.push(c - b'0');
        }
        while d.len > 1 && d.d[d.len - 1] == 0 {
            d.len -= 1;
        }
        (d, exp)
    }

    fn as_slice(&self) -> &[u8] {
        &self.d[..self.len]
    }

    fn push(&mut self, x: u8) {
        self.d[self.len] = x;
        self.len += 1;
    }

    fn get(&self, k: usize) -> Option<u8> {
        self.as_slice().get(k).copied()
    }
}

/// value.ToString("######0.#######" + suffix).
pub fn custom_7(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    if !value.is_finite() {
        return if value.is_nan() {
            "NaN".into()
        } else if value > 0.0 {
            "∞".into()
        } else {
            "-∞".into()
        };
    }
    let (mut d, mut exp) = Digits::of(value);
    // the digit at index k has weight 10^(exp - k); keep the digits with weight >= 10^-7
    let keep = exp + 1 + 7;
    if keep < d.len as i32 {
        if keep < 0 {
            d.len = 0;
        } else {
            let round_up = d.d[keep as usize] >= 5;
            d.len = keep as usize;
            if round_up {
                // carry
                let mut i = d.len;
                loop {
                    if i == 0 {
                        // insert(0, 1)
                        d.d.copy_within(0..d.len, 1);
                        d.d[0] = 1;
                        d.len += 1;
                        exp += 1;
                        break;
                    }
                    i -= 1;
                    if d.d[i] == 9 {
                        d.d[i] = 0;
                    } else {
                        d.d[i] += 1;
                        break;
                    }
                }
                if keep == 0 && d.len == 0 {
                    d.push(1);
                    exp += 1;
                }
            }
        }
        while d.len > 1 && d.d[d.len - 1] == 0 {
            d.len -= 1;
        }
        if d.as_slice().iter().all(|&x| x == 0) {
            d.len = 0;
        }
    }
    let mut out = String::with_capacity(24);
    if value < 0.0 {
        out.push('-');
    }
    if d.len == 0 {
        out.push('0');
        return out;
    }
    // integer part
    if exp < 0 {
        out.push('0');
    } else {
        for k in 0..=exp {
            let digit = d.get(k as usize).unwrap_or(0);
            out.push((b'0' + digit) as char);
        }
    }
    // fraction
    let mut frac = [b'0'; 7];
    let first_frac = exp + 1; // index of the first fractional digit
    for (f, k) in frac.iter_mut().zip(first_frac..(first_frac + 7)) {
        let digit = if k < 0 { 0 } else { d.get(k as usize).unwrap_or(0) };
        *f = b'0' + digit;
    }
    let n = frac.iter().rposition(|&c| c != b'0').map_or(0, |i| i + 1);
    if n > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&frac[..n]).unwrap());
    }
    out
}

/// Labelers.Log10_6.
pub fn default_label(value: f64) -> String {
    let l = if value == 0.0 { 0 } else { value.abs().log10() as i32 };
    if l >= 6 {
        return format!("{} M", custom_7(value / 10f64.powf(6.0)));
    }
    if l <= -6 {
        return format!("{} µ", custom_7(value * 10f64.powf(6.0)));
    }
    custom_7(value)
}

/// The invariant culture's symbols for NaN and the infinities (NumberFormatInfo.InvariantInfo), which every
/// number format prints for them.
fn non_finite(v: f64) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v > 0.0 {
        "Infinity".into()
    } else {
        "-Infinity".into()
    }
}

/// double.ToString() / ToString("R") / ToString("G"): the shortest round-trip digits, fixed notation unless the
/// number has more than 17 integer digits (DoublePrecisionMax) or its first digit is below 10^-4: then
/// "d.dddE+XX".
pub fn double_default(v: f64) -> String {
    if !v.is_finite() {
        return non_finite(v);
    }
    let neg = v.is_sign_negative();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if v == 0.0 {
        out.push('0');
        return out;
    }
    let e = format!("{:e}", v.abs());
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let digits: Vec<u8> = mant.bytes().filter(|c| c.is_ascii_digit()).collect();
    let scale = exp + 1;
    if !(-3..=17).contains(&scale) {
        out.push(digits[0] as char);
        if digits.len() > 1 {
            out.push('.');
            out.extend(digits[1..].iter().map(|&d| d as char));
        }
        out.push('E');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exp.abs()));
        return out;
    }
    if scale <= 0 {
        out.push_str("0.");
        for _ in 0..(-scale) {
            out.push('0');
        }
        out.extend(digits.iter().map(|&d| d as char));
        return out;
    }
    for k in 0..scale as usize {
        out.push(digits.get(k).map(|&d| d as char).unwrap_or('0'));
    }
    if digits.len() > scale as usize {
        out.push('.');
        out.extend(digits[scale as usize..].iter().map(|&d| d as char));
    }
    out
}

/// The digits of |v| with `decimals` fixed decimals, the integer part grouped by 3 with ','.
fn grouped(v: f64, decimals: usize) -> String {
    let s = format!("{:.*}", decimals, v.abs());
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (s, None),
    };
    let mut out = String::new();
    let n = int.len();
    for (k, c) in int.chars().enumerate() {
        if k > 0 && (n - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(&f);
    }
    out
}

/// value.ToString("N<decimals>") (invariant: "-n").
pub fn number(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return non_finite(v);
    }
    let g = grouped(v, decimals);
    if v.is_sign_negative() {
        format!("-{g}")
    } else {
        g
    }
}

/// value.ToString("C<decimals>") (invariant: "¤n", negative "(¤n)").
pub fn currency(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return non_finite(v);
    }
    let g = grouped(v, decimals);
    if v.is_sign_negative() {
        format!("(¤{g})")
    } else {
        format!("¤{g}")
    }
}

/// value.ToString("F<decimals>") (invariant: "-n", no grouping).
pub fn fixed(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return non_finite(v);
    }
    let s = format!("{:.*}", decimals, v.abs());
    if v.is_sign_negative() {
        format!("-{s}")
    } else {
        s
    }
}

/// value.ToString("P<decimals>") (invariant: "n %", negative "-n %"). .NET scales the decimal digits, not the
/// double: the exact value with `decimals + 2` decimals, the decimal point moved two places right.
pub fn percent(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return non_finite(v);
    }
    let s = format!("{:.*}", decimals + 2, v.abs());
    let (int, frac) = s.split_once('.').unwrap();
    let mut int = format!("{int}{}", &frac[..2]);
    let frac = &frac[2..];
    while int.len() > 1 && int.starts_with('0') {
        int.remove(0);
    }
    let mut out = String::new();
    if v.is_sign_negative() {
        out.push('-');
    }
    group_into(&mut out, &int);
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    out.push_str(" %");
    out
}

/// The spec's "D<digits>": an integral double as the integer it is (long.ToString("D<digits>"): at least `digits`
/// digits, zero-padded, "-" when negative). .NET has no "D" for doubles (a FormatException); the spec defines it
/// for doubles that hold an integer, and any other value is an error.
pub fn integer(v: f64, digits: usize) -> Result<String, String> {
    if !v.is_finite() || v.fract() != 0.0 || v.abs() >= 9.2e18 {
        return Err(format!("the format 'D' needs an integer, and {} is not one", double_default(v)));
    }
    let i = v as i64;
    let mut out = String::new();
    if i < 0 {
        out.push('-');
    }
    out.push_str(&format!("{:0width$}", i.unsigned_abs(), width = digits));
    Ok(out)
}

/// The integer digits `int` grouped by 3 with ','.
fn group_into(out: &mut String, int: &str) {
    let n = int.len();
    for (k, c) in int.chars().enumerate() {
        if k > 0 && (n - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
}

/// A standard numeric format of the spec's subset: a letter and up to two digits of precision ("N", "N2", "P0").
/// Returns the letter (upper case) and the precision, None for a custom pattern; an error for a standard format
/// outside the subset (.NET's other letters, "G" or "R" with a precision, more than two digits).
fn standard_number(f: &str) -> Result<Option<(char, Option<usize>)>, String> {
    let mut chars = f.chars();
    let Some(c) = chars.next() else { return Ok(None) };
    let rest = chars.as_str();
    if !c.is_ascii_alphabetic() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let upper = c.to_ascii_uppercase();
    let outside = || {
        format!(
            "the number format '{f}' is not in the spec's subset (N, F, P, C, D with 0 to 99 decimals, G, R, \
             or a custom pattern of 0 # . , % and quoted text)"
        )
    };
    if rest.len() > 2 {
        return Err(outside());
    }
    let precision = if rest.is_empty() { None } else { Some(rest.parse::<usize>().unwrap()) };
    match upper {
        'N' | 'F' | 'P' | 'C' | 'D' => Ok(Some((upper, precision))),
        'G' | 'R' if precision.is_none() => Ok(Some((upper, None))),
        _ => Err(outside()),
    }
}

/// Checks a custom numeric pattern against the spec's subset: digit placeholders `0` and `#`, `.`, `,`, `%`,
/// quoted text ('...' or "...") and `\\` escapes; every other character is copied. Sections (`;`), exponents
/// (`E`, `e`) and per mille (`‰`) are outside the subset.
fn check_custom_number(f: &[char]) -> Result<(), String> {
    let text: String = f.iter().collect();
    let mut i = 0;
    while i < f.len() {
        match f[i] {
            ';' | 'E' | 'e' | '‰' => {
                return Err(format!(
                "'{}' in the number format '{text}' is not in the spec's subset (no sections, exponents or per mille)",
                f[i]
            ))
            }
            '\'' | '"' => {
                let q = f[i];
                i += 1;
                while i < f.len() && f[i] != q {
                    i += 1;
                }
                if i >= f.len() {
                    return Err(format!("an unterminated quote in the number format '{text}'"));
                }
            }
            '\\' => {
                i += 1;
                if i >= f.len() {
                    return Err(format!("a trailing '\\\\' in the number format '{text}'"));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

/// Whether a format is in the spec's number subset (checked when a spec is loaded).
pub fn check_number_format(f: &str) -> Result<(), String> {
    match standard_number(f)? {
        Some(_) => Ok(()),
        None => check_custom_number(&f.chars().collect::<Vec<_>>()),
    }
}

/// double.ToString(format), invariant culture, for the formats of the spec's subset (SPEC.md 4a): the default
/// (empty, "G", "R"), "N", "F", "P", "C" and "D" with an optional precision of 0 to 99, and custom patterns.
pub fn format_number(v: f64, f: &str) -> Result<String, String> {
    if f.is_empty() {
        return Ok(double_default(v));
    }
    match standard_number(f)? {
        Some(('N', p)) => Ok(number(v, p.unwrap_or(2))),
        Some(('F', p)) => Ok(fixed(v, p.unwrap_or(2))),
        Some(('P', p)) => Ok(percent(v, p.unwrap_or(2))),
        Some(('C', p)) => Ok(currency(v, p.unwrap_or(2))),
        Some(('D', p)) => integer(v, p.unwrap_or(0)),
        // "g" and "r" write the exponent's 'e' in lower case
        Some(_) if f.starts_with(['g', 'r']) => Ok(double_default(v).replace('E', "e")),
        Some(_) => Ok(double_default(v)),
        None => {
            let chars: Vec<char> = f.chars().collect();
            check_custom_number(&chars)?;
            Ok(if v.is_finite() { custom_number(v, &chars) } else { non_finite(v) })
        }
    }
}

/// Number.RoundNumber for the custom formats: keeps the digits before `pos`, rounding half up on the next digit
/// (the custom formats round the 15 significant digits again, not the exact value); no digits left is zero.
fn round_digits(digits: &mut Vec<u8>, scale: &mut i32, pos: i32) {
    let mut i = 0usize;
    while (i as i32) < pos && i < digits.len() {
        i += 1;
    }
    if i as i32 == pos && i < digits.len() && digits[i] >= 5 {
        while i > 0 && digits[i - 1] == 9 {
            i -= 1;
        }
        if i > 0 {
            digits[i - 1] += 1;
        } else {
            *scale += 1;
            digits.clear();
            digits.push(1);
            i = 1;
        }
    } else {
        while i > 0 && digits[i - 1] == 0 {
            i -= 1;
        }
    }
    if i == 0 {
        *scale = 0;
    }
    digits.truncate(i);
}

/// Number.NumberToStringFormat (one section, no exponent) for a finite double: the value as 15 significant digits
/// (DoublePrecisionCustomFormat), scaled by `%` and by the commas before the decimal point, rounded at the last
/// placeholder, then written through the pattern.
fn custom_number(v: f64, f: &[char]) -> String {
    let (mut digits, mut scale) = if v == 0.0 {
        (Vec::new(), 0)
    } else {
        let (d, e) = digits15(v);
        (d, e + 1)
    };
    let negative = v.is_sign_negative();

    let mut digit_count = 0i32;
    let mut decimal_pos = -1i32;
    let mut first_digit = i32::MAX;
    let mut last_digit = 0i32;
    let mut thousand_pos = -1i32;
    let mut thousand_count = 0i32;
    let mut thousand_seps = false;
    let mut scale_adjust = 0i32;
    let mut src = 0;
    while src < f.len() {
        let ch = f[src];
        src += 1;
        match ch {
            '#' => digit_count += 1,
            '0' => {
                if first_digit == i32::MAX {
                    first_digit = digit_count;
                }
                digit_count += 1;
                last_digit = digit_count;
            }
            '.' => {
                if decimal_pos < 0 {
                    decimal_pos = digit_count;
                }
            }
            ',' => {
                if digit_count > 0 && decimal_pos < 0 {
                    if thousand_pos >= 0 {
                        if thousand_pos == digit_count {
                            thousand_count += 1;
                            continue;
                        }
                        thousand_seps = true;
                    }
                    thousand_pos = digit_count;
                    thousand_count = 1;
                }
            }
            '%' => scale_adjust += 2,
            '\'' | '"' => {
                while src < f.len() {
                    let c = f[src];
                    src += 1;
                    if c == ch {
                        break;
                    }
                }
            }
            '\\' if src < f.len() => src += 1,
            _ => {}
        }
    }
    if decimal_pos < 0 {
        decimal_pos = digit_count;
    }
    if thousand_pos >= 0 {
        if thousand_pos == decimal_pos {
            scale_adjust -= thousand_count * 3;
        } else {
            thousand_seps = true;
        }
    }
    if !digits.is_empty() {
        scale += scale_adjust;
        let pos = scale + digit_count - decimal_pos;
        round_digits(&mut digits, &mut scale, pos);
    } else {
        scale = 0;
    }

    let first_digit = if first_digit < decimal_pos { decimal_pos - first_digit } else { 0 };
    let last_digit = if last_digit > decimal_pos { decimal_pos - last_digit } else { 0 };
    let mut dig_pos = scale.max(decimal_pos);
    let mut adjust = scale - decimal_pos;

    // where the group separators go (the invariant culture's groups of 3), counted in digits from the point
    let mut seps: Vec<i32> = Vec::new();
    if thousand_seps {
        let mut total = 3;
        let total_digits = dig_pos + if adjust < 0 { adjust } else { 0 };
        let num_digits = first_digit.max(total_digits);
        while num_digits > total {
            seps.push(total);
            total += 3;
        }
    }
    let mut sep_ctr = seps.len() as i32 - 1;

    let mut out = String::new();
    let mut cur = 0usize;
    let mut decimal_written = false;
    let mut src = 0;
    let push_digit = |out: &mut String, d: char, dig_pos: i32, sep_ctr: &mut i32| {
        out.push(d);
        if thousand_seps && dig_pos > 1 && *sep_ctr >= 0 && dig_pos == seps[*sep_ctr as usize] + 1 {
            out.push(',');
            *sep_ctr -= 1;
        }
    };
    while src < f.len() {
        let ch = f[src];
        src += 1;
        if adjust > 0 && matches!(ch, '#' | '0' | '.') {
            while adjust > 0 {
                let d = if cur < digits.len() {
                    cur += 1;
                    (b'0' + digits[cur - 1]) as char
                } else {
                    '0'
                };
                push_digit(&mut out, d, dig_pos, &mut sep_ctr);
                dig_pos -= 1;
                adjust -= 1;
            }
        }
        match ch {
            '#' | '0' => {
                let d = if adjust < 0 {
                    adjust += 1;
                    if dig_pos <= first_digit {
                        Some('0')
                    } else {
                        None
                    }
                } else if cur < digits.len() {
                    cur += 1;
                    Some((b'0' + digits[cur - 1]) as char)
                } else if dig_pos > last_digit {
                    Some('0')
                } else {
                    None
                };
                if let Some(d) = d {
                    push_digit(&mut out, d, dig_pos, &mut sep_ctr);
                }
                dig_pos -= 1;
            }
            '.' => {
                if dig_pos != 0 || decimal_written {
                    continue;
                }
                if last_digit < 0 || (decimal_pos < digit_count && cur < digits.len()) {
                    out.push('.');
                    decimal_written = true;
                }
            }
            '%' => out.push('%'),
            ',' => {}
            '\'' | '"' => {
                while src < f.len() && f[src] != ch {
                    out.push(f[src]);
                    src += 1;
                }
                if src < f.len() {
                    src += 1;
                }
            }
            '\\' => {
                if src < f.len() {
                    out.push(f[src]);
                    src += 1;
                }
            }
            c => out.push(c),
        }
    }
    // the sign goes first, unless nothing else was written ("#" formats -0.4 as "")
    if negative && !out.is_empty() {
        out.insert(0, '-');
    }
    out
}

pub const TICKS_PER_MS: i64 = 10_000;
pub const TICKS_PER_SECOND: i64 = 10_000_000;
pub const TICKS_PER_DAY: i64 = 864_000_000_000;

/// The civil date (year, month, day) of a day number counted from 0001-01-01 (proleptic Gregorian).
fn civil(days: i64) -> (i64, u32, u32) {
    // days from 0000-03-01
    let z = days + 306;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// The number of times the character at `i` repeats from there.
fn repeat(f: &[char], i: usize) -> usize {
    let c = f[i];
    let mut n = 1;
    while i + n < f.len() && f[i + n] == c {
        n += 1;
    }
    n
}

/// A quoted literal ('...' or "...", with '\' escapes) from `i` (the quote): the text and the position after it.
fn quoted(f: &[char], i: usize) -> Result<(String, usize), String> {
    let q = f[i];
    let mut out = String::new();
    let mut k = i + 1;
    while k < f.len() && f[k] != q {
        if f[k] == '\\' && k + 1 < f.len() {
            k += 1;
        }
        out.push(f[k]);
        k += 1;
    }
    if k >= f.len() {
        return Err("an unterminated quote in a format".into());
    }
    Ok((out, k + 1))
}

/// The pattern of a date format of the spec's subset: a standard format ("" and "G" the general long, "d", "D",
/// "t", "T", "g", in the invariant culture) or a checked custom pattern.
fn date_pattern(format: &str) -> Result<&str, String> {
    let outside = |what: String| {
        format!(
            "{what} is not in the spec's subset of date formats (the standard d, D, t, T, g, G, or a pattern of \
             yyyy yy y MMMM MMM MM M dddd ddd dd d HH H hh h mm m ss s tt t f F, separators and quoted text)"
        )
    };
    let pattern = match format {
        "" | "G" => return Ok("MM/dd/yyyy HH:mm:ss"),
        "d" => return Ok("MM/dd/yyyy"),
        "D" => return Ok("dddd, dd MMMM yyyy"),
        "t" => return Ok("HH:mm"),
        "T" => return Ok("HH:mm:ss"),
        "g" => return Ok("MM/dd/yyyy HH:mm"),
        f if f.chars().count() == 1 => return Err(outside(format!("the date format '{f}'"))),
        f => f,
    };
    let f: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < f.len() {
        let c = f[i];
        let n = repeat(&f, i);
        let max = match c {
            'd' | 'M' => 4,
            'y' => 5,
            'H' | 'h' | 'm' | 's' | 't' => 2,
            'f' | 'F' => 7,
            '\'' | '"' => {
                i = quoted(&f, i)?.1;
                continue;
            }
            '\\' => {
                if i + 1 >= f.len() {
                    return Err(format!("a trailing '\\\\' in the date format '{pattern}'"));
                }
                i += 2;
                continue;
            }
            '%' => return Err(outside(format!("'%' in the date format '{pattern}'"))),
            c if c.is_alphabetic() => return Err(outside(format!("'{c}' in the date format '{pattern}'"))),
            _ => {
                i += 1;
                continue;
            }
        };
        if n > max {
            return Err(outside(format!(
                "'{}' in the date format '{pattern}'",
                f[i..i + n].iter().collect::<String>()
            )));
        }
        i += n;
    }
    Ok(pattern)
}

/// Whether a format is in the spec's date subset (checked when a spec is loaded).
pub fn check_date_format(format: &str) -> Result<(), String> {
    date_pattern(format).map(|_| ())
}

/// DateTime.ToString(format) for a DateTime of `ticks` (Kind Unspecified), invariant culture, for the formats of
/// the spec's subset (SPEC.md 4a; anything else is an error): the standard d, D, t, T, g, G, and the custom tokens
/// d..dddd, M..MMMM, y..yyyyy, H/HH, h/hh, m/mm, s/ss, f.., F.., t/tt, quotes, '\\' and literal separators.
pub fn date_time(ticks: i64, format: &str) -> Result<String, String> {
    let format = date_pattern(format)?;
    let days = ticks.div_euclid(TICKS_PER_DAY);
    let (year, month, day) = civil(days);
    let tod = ticks.rem_euclid(TICKS_PER_DAY);
    let hour = tod / (3600 * TICKS_PER_SECOND);
    let minute = tod / (60 * TICKS_PER_SECOND) % 60;
    let second = tod / TICKS_PER_SECOND % 60;
    let fraction = tod % TICKS_PER_SECOND;
    let f: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < f.len() {
        let c = f[i];
        let n = repeat(&f, i);
        match c {
            'd' => {
                match n {
                    1 => out.push_str(&day.to_string()),
                    2 => out.push_str(&format!("{day:02}")),
                    3 => out.push_str(&DAYS[((days + 1).rem_euclid(7)) as usize][..3]),
                    _ => out.push_str(DAYS[((days + 1).rem_euclid(7)) as usize]),
                }
                i += n;
            }
            'M' => {
                match n {
                    1 => out.push_str(&month.to_string()),
                    2 => out.push_str(&format!("{month:02}")),
                    3 => out.push_str(&MONTHS[month as usize - 1][..3]),
                    _ => out.push_str(MONTHS[month as usize - 1]),
                }
                i += n;
            }
            'y' => {
                match n {
                    1 => out.push_str(&(year % 100).to_string()),
                    2 => out.push_str(&format!("{:02}", year % 100)),
                    _ => out.push_str(&format!("{:0width$}", year, width = n)),
                }
                i += n;
            }
            'H' | 'h' | 'm' | 's' => {
                let v = match c {
                    'H' => hour,
                    'h' => {
                        let h = hour % 12;
                        if h == 0 {
                            12
                        } else {
                            h
                        }
                    }
                    'm' => minute,
                    _ => second,
                };
                out.push_str(&if n == 1 { v.to_string() } else { format!("{v:02}") });
                i += n.min(2);
            }
            'f' | 'F' => {
                if n > 7 {
                    return Err("more than 7 fraction digits in a date format".into());
                }
                let digits = format!("{:07}", fraction);
                let part = &digits[..n];
                if c == 'F' {
                    let part = part.trim_end_matches('0');
                    if part.is_empty() && out.ends_with('.') {
                        // no fraction to write: DateTimeFormat drops the '.' before it too
                        out.pop();
                    }
                    out.push_str(part);
                } else {
                    out.push_str(part);
                }
                i += n;
            }
            't' => {
                let ampm = if hour < 12 { "AM" } else { "PM" };
                out.push_str(if n == 1 { &ampm[..1] } else { ampm });
                i += n;
            }
            '/' | ':' => {
                out.push(c);
                i += 1;
            }
            '\'' | '"' => {
                let (lit, next) = quoted(&f, i)?;
                out.push_str(&lit);
                i = next;
            }
            '\\' => {
                if i + 1 >= f.len() {
                    return Err("a trailing '\\' in a date format".into());
                }
                out.push(f[i + 1]);
                i += 2;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// Whether a format is in the spec's time span subset: "" or "c" (the constant format), or a custom pattern of
/// d (1 to 8), h/hh, m/mm, s/ss, f and F (1 to 7), quoted text and '\\' escapes (TimeSpan formats have no other
/// literals: anything else is a FormatException in .NET).
pub fn check_span_format(format: &str) -> Result<(), String> {
    if format.is_empty() || format == "c" {
        return Ok(());
    }
    let outside = |what: String| {
        format!(
            "{what} is not in the spec's subset of time span formats (c, or a pattern of d h hh m mm s ss f F, \
             quoted text and \\\\ escapes)"
        )
    };
    if format.chars().count() == 1 {
        return Err(outside(format!("the time span format '{format}'")));
    }
    let f: Vec<char> = format.chars().collect();
    let mut i = 0;
    while i < f.len() {
        let c = f[i];
        let n = repeat(&f, i);
        let max = match c {
            'd' => 8,
            'h' | 'm' | 's' => 2,
            'f' | 'F' => 7,
            '\'' | '"' => {
                i = quoted(&f, i)?.1;
                continue;
            }
            '\\' => {
                if i + 1 >= f.len() {
                    return Err(format!("a trailing '\\\\' in the time span format '{format}'"));
                }
                i += 2;
                continue;
            }
            _ => return Err(outside(format!("'{c}' in the time span format '{format}'"))),
        };
        if n > max {
            return Err(outside(format!(
                "'{}' in the time span format '{format}'",
                f[i..i + n].iter().collect::<String>()
            )));
        }
        i += n;
    }
    Ok(())
}

/// TimeSpan.ToString(format) for `ticks`, invariant culture: the default "c" ([-][d.]hh:mm:ss[.fffffff]) and the
/// custom tokens d.., h/hh, m/mm, s/ss, f.., F.. and quoted or escaped literals (TimeSpan formats have no other
/// literals: anything else is a FormatException in .NET, an error here).
pub fn time_span(ticks: i64, format: &str) -> Result<String, String> {
    check_span_format(format)?;
    let neg = ticks < 0;
    let t = ticks.unsigned_abs() as i64;
    let days = t / TICKS_PER_DAY;
    let hours = t / (3600 * TICKS_PER_SECOND) % 24;
    let minutes = t / (60 * TICKS_PER_SECOND) % 60;
    let seconds = t / TICKS_PER_SECOND % 60;
    let fraction = t % TICKS_PER_SECOND;
    if format.is_empty() || format == "c" {
        let mut out = String::new();
        if neg {
            out.push('-');
        }
        if days != 0 {
            out.push_str(&format!("{days}."));
        }
        out.push_str(&format!("{hours:02}:{minutes:02}:{seconds:02}"));
        if fraction != 0 {
            out.push_str(&format!(".{fraction:07}"));
        }
        return Ok(out);
    }
    let f: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < f.len() {
        let c = f[i];
        let n = repeat(&f, i);
        match c {
            'd' => {
                if n > 8 {
                    return Err("too many 'd' in a time span format".into());
                }
                out.push_str(&format!("{:0width$}", days, width = n));
                i += n;
            }
            'h' | 'm' | 's' => {
                if n > 2 {
                    return Err(format!("too many '{c}' in a time span format"));
                }
                let v = match c {
                    'h' => hours,
                    'm' => minutes,
                    _ => seconds,
                };
                out.push_str(&if n == 1 { v.to_string() } else { format!("{v:02}") });
                i += n;
            }
            'f' | 'F' => {
                if n > 7 {
                    return Err("more than 7 fraction digits in a time span format".into());
                }
                let digits = format!("{:07}", fraction);
                let part = &digits[..n];
                if c == 'F' {
                    out.push_str(part.trim_end_matches('0'));
                } else {
                    out.push_str(part);
                }
                i += n;
            }
            '\'' | '"' => {
                let (lit, next) = quoted(&f, i)?;
                out.push_str(&lit);
                i = next;
            }
            '\\' => {
                if i + 1 >= f.len() {
                    return Err("a trailing '\\' in a time span format".into());
                }
                out.push(f[i + 1]);
                i += 2;
            }
            _ => return Err(format!("'{c}' in the time span format '{format}' (a FormatException in .NET)")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn net_formats() {
        assert_eq!(double_default(100.0), "100");
        assert_eq!(double_default(0.1), "0.1");
        assert_eq!(double_default(-55800.0), "-55800");
        assert_eq!(double_default(1e15), "1000000000000000");
        assert_eq!(double_default(1e17), "1E+17");
        assert_eq!(double_default(123456789012345.0), "123456789012345");
        assert_eq!(double_default(0.0001), "0.0001");
        assert_eq!(double_default(0.00001), "1E-05");
        assert_eq!(double_default(1.5e-7), "1.5E-07");
        assert_eq!(number(1000.0, 2), "1,000.00");
        assert_eq!(number(0.1, 2), "0.10");
        assert_eq!(number(1234567.891, 2), "1,234,567.89");
        assert_eq!(number(-12.5, 0), "-12");
        assert_eq!(currency(150.0, 2), "¤150.00");
        assert_eq!(currency(-150.0, 2), "(¤150.00)");
        let jan1_2021 = 737790 * TICKS_PER_DAY;
        assert_eq!(date_time(jan1_2021, "MMMM dd").unwrap(), "January 01");
        assert_eq!(date_time(jan1_2021, "d").unwrap(), "01/01/2021");
        assert_eq!(date_time(jan1_2021, "dddd, MMM d yyyy").unwrap(), "Friday, Jan 1 2021");
        assert_eq!(date_time(0, "yyyy-MM-dd HH:mm:ss.fff").unwrap(), "0001-01-01 00:00:00.000");
        assert_eq!(date_time(59 * TICKS_PER_DAY, "MM/dd").unwrap(), "03/01");
        assert_eq!(time_span(10_000, "fff").unwrap(), "001");
        assert_eq!(time_span(15 * TICKS_PER_SECOND + 20_000, "").unwrap(), "00:00:15.0020000");
        assert_eq!(time_span(10_000, "fff'ms'").unwrap(), "001ms");
        assert!(time_span(10_000, "fff x").is_err());
    }

    #[test]
    fn formats() {
        assert_eq!(custom_7(0.5), "0.5");
        assert_eq!(custom_7(6.0), "6");
        assert_eq!(custom_7(-1.5), "-1.5");
        assert_eq!(custom_7(1.0000000000000002), "1");
        assert_eq!(custom_7(0.30000000000000004), "0.3");
        assert_eq!(custom_7(123.456789012), "123.456789");
        assert_eq!(custom_7(0.00000005), "0.0000001");
        assert_eq!(custom_7(0.00000004), "0");
        assert_eq!(custom_7(9.99999999), "10");
        assert_eq!(custom_7(-1.1102230246251565e-16), "-0");
    }
}
