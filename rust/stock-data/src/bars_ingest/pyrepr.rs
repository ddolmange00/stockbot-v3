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

/// The shortest round-trip decimal digits of a finite, non-negative `magnitude` and the position
/// of the decimal point (`0.0123` → `("123", -1)`, `1234.5` → `("12345", 4)`, `0.0` → `("0", 1)`),
/// as CPython's `repr` chooses them: of the shortest digit strings that read back to the double,
/// the one nearest its exact value, an exact tie to the **even** last digit.
///
/// The digits come from `ryu` (`serde_json`'s float text), which breaks that tie the same way.
/// Rust's own shortest formatter (`{:e}`) rounds an exact tie up: the double
/// 1778145600000000.25 has two 17-digit candidates, `…000.2` and `…000.3`; CPython and `ryu`
/// write `1778145600000000.2`, `format!("{:e}")` gives `1.7781456000000003e15` (2026-10-18: the
/// `metric_evaluations` digest of a KR market cap differed from the Python one by that digit).
fn shortest_digits(magnitude: f64) -> (String, i32) {
    let text = serde_json::Number::from_f64(magnitude).map_or_else(
        // Not reached: the caller passes finite values only (`from_f64` refuses NaN and ±Inf).
        || format!("{magnitude:e}"),
        |number| number.to_string(),
    );
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().unwrap_or(0)),
        None => (text.as_str(), 0),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all: String = int_part.chars().chain(frac_part.chars()).collect();
    let point = i32::try_from(int_part.len()).unwrap_or(i32::MAX) + exponent;
    let leading = all.chars().take_while(|c| *c == '0').count();
    let digits = all[leading..].trim_end_matches('0');
    if digits.is_empty() {
        return ("0".to_string(), 1);
    }
    (
        digits.to_string(),
        point - i32::try_from(leading).unwrap_or(i32::MAX),
    )
}

/// `repr(float)` — CPython's shortest round-trip text (`float_repr_style == 'short'`): fixed
/// notation while the decimal point position is in `(-4, 16]`, scientific (`1e+16`, `1.5e-05`)
/// outside it, `.0` added to an integral fixed value, `nan` / `inf` / `-inf`. The digits are
/// [`shortest_digits`]' (an exact tie to the even digit, as CPython).
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let (digits, decpt) = shortest_digits(value.abs());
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
            // Exact ties between two shortest candidates go to the even digit (CPython 3.12
            // `repr`); Rust's `{:e}` rounds every tie up (…0.3 and …5.3 here — it agrees only
            // where the upper candidate is the even one, …4.8).
            // (Sums of exact literals: a long literal with its exact tail would trip clippy's
            // excessive_precision, which compares it with Rust's own rounded-up text.)
            (1_778_145_600_000_000.0 + 0.25, "1778145600000000.2"),
            (1_125_899_906_842_624.0 + 0.75, "1125899906842624.8"),
            (1_125_899_906_842_625.0 + 0.25, "1125899906842625.2"),
            (4_503_599_627_370_495.0 + 0.5, "4503599627370495.5"),
            // A tie at an ordinary magnitude: 64 + 2^-15 (CPython 3.12.10).
            (64.0 + 0.000_030_517_578_125, "64.00003051757812"),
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
