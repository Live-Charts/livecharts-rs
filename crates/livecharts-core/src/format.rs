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
    let s = format!("{:.14e}", v.abs());
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let mut d: Vec<u8> = mant.bytes().filter(|c| c.is_ascii_digit()).map(|c| c - b'0').collect();
    while d.len() > 1 && *d.last().unwrap() == 0 {
        d.pop();
    }
    (d, exp)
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
    let (mut d, mut exp) = digits15(value);
    // the digit at index k has weight 10^(exp - k); keep the digits with weight >= 10^-7
    let keep = exp + 1 + 7;
    if keep < d.len() as i32 {
        if keep < 0 {
            d.clear();
        } else {
            let round_up = d[keep as usize] >= 5;
            d.truncate(keep as usize);
            if round_up {
                // carry
                let mut i = d.len();
                loop {
                    if i == 0 {
                        d.insert(0, 1);
                        exp += 1;
                        break;
                    }
                    i -= 1;
                    if d[i] == 9 {
                        d[i] = 0;
                    } else {
                        d[i] += 1;
                        break;
                    }
                }
                if keep == 0 && d.is_empty() {
                    d.push(1);
                    exp += 1;
                }
            }
        }
        while d.len() > 1 && *d.last().unwrap() == 0 {
            d.pop();
        }
        if d.iter().all(|&x| x == 0) {
            d.clear();
        }
    }
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    if d.is_empty() {
        out.push('0');
        return out;
    }
    // integer part
    if exp < 0 {
        out.push('0');
    } else {
        for k in 0..=exp {
            let digit = d.get(k as usize).copied().unwrap_or(0);
            out.push((b'0' + digit) as char);
        }
    }
    // fraction
    let mut frac = String::new();
    let first_frac = exp + 1; // index of the first fractional digit
    for k in first_frac..(first_frac + 7) {
        let digit = if k < 0 { 0 } else { d.get(k as usize).copied().unwrap_or(0) };
        frac.push((b'0' + digit) as char);
    }
    let frac = frac.trim_end_matches('0');
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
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

/// double.ToString() / ToString("R"): the shortest round-trip digits, fixed notation unless the decimal exponent
/// is 15 or more (more than max(digits, 15) integer digits) or below -4: then "d.dddE+XX".
pub fn double_default(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "∞".into() } else { "-∞".into() };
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
    let max_digits = (digits.len() as i32).max(15);
    if scale > max_digits || scale < -3 {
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
        if k > 0 && (n - k) % 3 == 0 {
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
        return double_default(v);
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
        return double_default(v);
    }
    let g = grouped(v, decimals);
    if v.is_sign_negative() {
        format!("(¤{g})")
    } else {
        format!("¤{g}")
    }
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

/// DateTime.ToString(format) for a DateTime of `ticks` (Kind Unspecified), invariant culture: the standard format
/// "d" and the custom tokens d..dddd, M..MMMM, y..yyyyy, H/HH, h/hh, m/mm, s/ss, f.., F.., t/tt, quotes, '\\',
/// '/' and ':'. Anything else is an error (the formats of step 3).
pub fn date_time(ticks: i64, format: &str) -> Result<String, String> {
    let format = match format {
        "" => "MM/dd/yyyy HH:mm:ss",
        "d" => "MM/dd/yyyy",
        f if f.chars().count() == 1 => return Err(format!("the date format '{f}' is step 3 (formatting)")),
        f => f,
    };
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
                    out.push_str(part.trim_end_matches('0'));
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
            'g' | 'K' | 'z' | '%' => return Err(format!("the date format token '{c}' is step 3 (formatting)")),
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// TimeSpan.ToString(format) for `ticks`, invariant culture: the default "c" ([-][d.]hh:mm:ss[.fffffff]) and the
/// custom tokens d.., h/hh, m/mm, s/ss, f.., F.. and quoted or escaped literals (TimeSpan formats have no other
/// literals: anything else is a FormatException in .NET, an error here).
pub fn time_span(ticks: i64, format: &str) -> Result<String, String> {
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
    if format.chars().count() == 1 {
        return Err(format!("the time span format '{format}' is step 3 (formatting)"));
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
        assert_eq!(double_default(1e15), "1E+15");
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
