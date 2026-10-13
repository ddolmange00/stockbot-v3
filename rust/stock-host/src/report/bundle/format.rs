//! How the bundle shows a number (`Evidence::display`): the form the LLM copies and the checker
//! reads back. The one invariant: the checker's scanner reads every display as one mention of
//! its own unit family whose tolerance covers the exact value (`tests` below holds it).
//!
//! | unit | display |
//! |---|---|
//! | KRW amount ≥ 1조 | `1조 2,346억원` (억 rounded) |
//! | KRW amount ≥ 1억 | `3,456억원` |
//! | KRW below 1억 (prices) | `71,300원` |
//! | USD ≥ $1bn | `$1.23bn` |
//! | USD ≥ $1mn | `$850.2mn` |
//! | USD below | `$45.20` |
//! | pct / pp / bp | `12.3%` · `3.2%p` · `25bp` |
//! | multiple | `8.5배` |
//! | shares | `12,345,678주` |
//! | count / days | `3건` · `45일` |

use stock_analysis::report::contract::Unit;

/// `1234567` → `1,234,567` (integer part only).
fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `value` with `decimals` places, the integer part grouped.
fn fixed(value: f64, decimals: u32) -> String {
    let text = format!("{:.*}", decimals as usize, value.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let int = grouped(int.parse().unwrap_or(0));
    if frac.is_empty() {
        int
    } else {
        format!("{int}.{frac}")
    }
}

fn sign(value: f64) -> &'static str {
    if value < 0.0 { "-" } else { "" }
}

/// The display of `value` in `unit` with `decimals` places (ratios), and the decimals the display
/// actually states.
pub fn display(value: f64, unit: Unit, decimals: u32) -> String {
    let s = sign(value);
    let a = value.abs();
    match unit {
        Unit::Krw => {
            if a >= 1e12 {
                let eok = (a / 1e8).round();
                let jo = (eok / 1e4).floor();
                let rest = eok - jo * 1e4;
                if rest == 0.0 {
                    format!("{s}{}조원", fixed(jo, 0))
                } else {
                    format!("{s}{}조 {}억원", fixed(jo, 0), fixed(rest, 0))
                }
            } else if a >= 1e8 {
                format!("{s}{}억원", fixed(a / 1e8, 0))
            } else {
                format!("{s}{}원", fixed(a, 0))
            }
        }
        Unit::Usd => {
            if a >= 1e9 {
                format!("{s}${}bn", fixed(a / 1e9, 2))
            } else if a >= 1e6 {
                format!("{s}${}mn", fixed(a / 1e6, 1))
            } else {
                format!("{s}${}", fixed(a, 2))
            }
        }
        Unit::Pct => format!("{s}{}%", fixed(a, decimals)),
        Unit::Pp => format!("{s}{}%p", fixed(a, decimals)),
        Unit::Bp => format!("{s}{}bp", fixed(a, 0)),
        Unit::Multiple => format!("{s}{}배", fixed(a, decimals)),
        Unit::Shares => format!("{s}{}주", fixed(a, 0)),
        Unit::Count => format!("{s}{}건", fixed(a, 0)),
        Unit::Days => format!("{s}{}일", fixed(a, 0)),
        Unit::Text | Unit::Date => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_analysis::report::numbers::{family_of, mentions};

    #[test]
    fn known_displays() {
        assert_eq!(display(1_234_567_000_000.0, Unit::Krw, 0), "1조 2,346억원");
        assert_eq!(display(2_000_000_000_000.0, Unit::Krw, 0), "2조원");
        assert_eq!(display(345_600_000_000.0, Unit::Krw, 0), "3,456억원");
        assert_eq!(display(71_300.0, Unit::Krw, 0), "71,300원");
        assert_eq!(display(-5_000_000_000.0, Unit::Krw, 0), "-50억원");
        assert_eq!(display(1_234_000_000.0, Unit::Usd, 0), "$1.23bn");
        assert_eq!(display(850_200_000.0, Unit::Usd, 0), "$850.2mn");
        assert_eq!(display(45.2, Unit::Usd, 0), "$45.20");
        assert_eq!(display(12.34, Unit::Pct, 1), "12.3%");
        assert_eq!(display(-3.21, Unit::Pp, 1), "-3.2%p");
        assert_eq!(display(8.46, Unit::Multiple, 1), "8.5배");
        assert_eq!(display(12_345_678.0, Unit::Shares, 0), "12,345,678주");
    }

    /// The invariant: every display reads back as one mention of its unit's family that matches
    /// the exact value.
    #[test]
    fn every_display_reads_back_as_its_own_value() {
        let cases: &[(f64, Unit, u32)] = &[
            (1_234_567_000_000.0, Unit::Krw, 0),
            (999_999_999_999.0, Unit::Krw, 0),
            (1_000_049_000_000.0, Unit::Krw, 0),
            (345_612_345_678.0, Unit::Krw, 0),
            (123_456_789.0, Unit::Krw, 0),
            (71_300.0, Unit::Krw, 0),
            (-5_123_456_789.0, Unit::Krw, 0),
            (1_234_567_890.0, Unit::Usd, 0),
            (850_249_000.0, Unit::Usd, 0),
            (45.204, Unit::Usd, 0),
            (12.345, Unit::Pct, 1),
            (0.04, Unit::Pct, 2),
            (-3.21, Unit::Pp, 1),
            (25.4, Unit::Bp, 0),
            (8.46, Unit::Multiple, 1),
            (12_345_678.0, Unit::Shares, 0),
            (3.0, Unit::Count, 0),
            (45.0, Unit::Days, 0),
        ];
        for (value, unit, decimals) in cases {
            let text = display(*value, *unit, *decimals);
            let found = mentions(&text);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert_eq!(found[0].family, family_of(*unit), "{text}");
            assert!(
                found[0].matches(*value),
                "{text} does not match {value}: {found:?}"
            );
        }
    }
}
