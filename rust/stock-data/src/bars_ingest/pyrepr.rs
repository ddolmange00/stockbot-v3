//! The Python `repr()` text the collectors' messages embed (`f"{bar}"` of a key tuple,
//! `f"{entry!r}"` of a lineage entry, `f"{sorted(...)}"` of a column list). Messages reach job
//! manifests, so the text is part of the contract.

/// `str.isprintable()` for one character, as CPython decides it for the characters a key or a
/// lineage entry can plausibly hold: C0/C1 controls, the separators other than the ASCII space,
/// the format characters in common use, surrogates and unassigned private-use are not printable.
fn printable(ch: char) -> bool {
    let c = ch as u32;
    !(c < 0x20
        || (0x7f..0xa1).contains(&c)
        || c == 0xad
        || c == 0x1680
        || (0x2000..=0x200f).contains(&c)
        || (0x2028..=0x202f).contains(&c)
        || (0x205f..=0x206f).contains(&c)
        || c == 0x3000
        || c == 0xfeff
        || (0xfff9..=0xfffb).contains(&c)
        || (0xe000..=0xf8ff).contains(&c))
}

/// `repr(str)`: single quotes unless the text holds `'` and no `"`.
pub fn str_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if !printable(c) => {
                let code = c as u32;
                if code <= 0xff {
                    out.push_str(&format!("\\x{code:02x}"));
                } else if code <= 0xffff {
                    out.push_str(&format!("\\u{code:04x}"));
                } else {
                    out.push_str(&format!("\\U{code:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `repr(list[str])`: `['a', 'b']`.
pub fn str_list_repr<S: AsRef<str>>(items: &[S]) -> String {
    let inner: Vec<String> = items.iter().map(|s| str_repr(s.as_ref())).collect();
    format!("[{}]", inner.join(", "))
}

/// `repr(float)` — CPython's shortest round-trip text (`float_repr_style == 'short'`): fixed
/// notation while the decimal point position is in `(-4, 16]`, scientific (`1e+16`, `1.5e-05`)
/// outside it, `.0` added to an integral fixed value, `nan` / `inf` / `-inf`.
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    // Rust's `{:e}` is the shortest round-trip digit string too; only the layout differs.
    let sci = format!("{:e}", value.abs());
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let decpt = exponent + 1;
    let body = if decpt <= -4 || decpt > 16 {
        let (first, rest) = digits.split_at(1);
        let fraction = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let e = decpt - 1;
        let e_sign = if e < 0 { '-' } else { '+' };
        format!("{first}{fraction}e{e_sign}{:02}", e.abs())
    } else if decpt <= 0 {
        format!("0.{}{digits}", "0".repeat(decpt.unsigned_abs() as usize))
    } else if decpt as usize >= digits.len() {
        format!("{digits}{}.0", "0".repeat(decpt as usize - digits.len()))
    } else {
        let (int_part, frac_part) = digits.split_at(decpt as usize);
        format!("{int_part}.{frac_part}")
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_repr_is_cpythons() {
        for (value, text) in [
            (0.1, "0.1"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (1.5e-5, "1.5e-05"),
            (0.0001, "0.0001"),
            (-0.0, "-0.0"),
            (0.0, "0.0"),
            (3.0, "3.0"),
            (1.5e300, "1.5e+300"),
            (123456789.123, "123456789.123"),
            (12345.678901234567, "12345.678901234567"),
            (2.5e-7, "2.5e-07"),
            (1e22, "1e+22"),
            (-12.5, "-12.5"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (100.0, "100.0"),
        ] {
            assert_eq!(float_repr(value), text, "{value:?}");
        }
    }

    #[test]
    fn quotes_and_escapes_like_cpython() {
        assert_eq!(str_repr("A'B"), "\"A'B\"");
        assert_eq!(str_repr("q\"'x"), "'q\"\\'x'");
        assert_eq!(str_repr("t\tz\\"), "'t\\tz\\\\'");
        assert_eq!(str_repr("삼성"), "'삼성'");
        assert_eq!(str_repr("a\u{a0}b\u{7}"), "'a\\xa0b\\x07'");
        assert_eq!(str_list_repr(&["quality"]), "['quality']");
        assert_eq!(str_list_repr::<&str>(&[]), "[]");
    }
}
