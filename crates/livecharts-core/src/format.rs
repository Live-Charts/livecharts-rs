//! Labelers.Default (Log10_6) and .NET's custom numeric format "######0.#######" for doubles: the value is
//! first converted to 15 significant digits (.NET's DoublePrecisionCustomFormat), then rounded half-up on those
//! decimal digits to the 7 decimals of the format; '#' digits drop the trailing zeros. A negative value keeps its
//! sign even when it rounds to zero (.NET Core 3.0+ prints "-0").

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

#[cfg(test)]
mod tests {
    use super::*;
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
