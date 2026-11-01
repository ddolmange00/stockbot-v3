//! The numbers a report sentence states, with their unit family and rounding tolerance
//! (`plan/impl/COMPANY-REPORT.md` §3-2) — ValueUp verifier-0.2.0's extraction, extended to this
//! report's units, as a hand-written scanner (no regex dependency).
//!
//! # What a number is
//!
//! - **Amounts**: Korean scales `조·억·만·천` (also `천만·백만·십억`), combined (`1조 2,345억원`),
//!   followed by `원` (won) or `달러` (dollars); bare `조`/`억` are won. `$`/`US$` before a number
//!   are dollars, with `k·m·mn·million·b·bn·billion·tn·trillion` after it. Amounts compare in base
//!   units (won, dollars).
//! - **Ratios**: `%` (percent), `%p`·`%P`·`%pt`·`%포인트` (points), `bp`·`bps`, `배`·`x`·`×`
//!   (multiples).
//! - **Shares**: `주` (also after a scale: `1,234만주`) — not `N주간·N주째·N주 연속·N주 전·N주 후`
//!   nor `52주` (weeks).
//! - **Counts**: `건·개사·개·곳·명·회·위·종목`.
//! - **Days**: `일` (checked only where the sentence cites a days value — `checker.rs`).
//! - A **range** `8–12배` / `8~12배`: the first number takes the second's unit.
//!
//! # What is not a number to check
//!
//! Years (`2025년`, a bare 4-digit 1900–2100, `2021–2025`), dates (`2026-10-13`, `2026.10.13`,
//! `10/13`, `10월 13일`), quarters and halves (`1분기`, `3Q25`, `1H`, `Q3`), durations
//! (`N년·N개월·N거래일·N주간·N시·N분·N초`, `N차`), identifiers glued to letters (`FY2025`, `M15`,
//! `10-K`, `8-K`), six-digit instrument codes, and anything inside `[…]`.
//!
//! The tolerance is half the last stated digit times the scale: `1.2조원` = 1.2e12 ± 0.05e12;
//! `12.3%` = 12.3 ± 0.05. The value is unsigned (`12% 감소` ↔ −12 by [`Mention::matches`]).
//!
//! # The stated direction ([`Mention::direction`])
//!
//! A number with a unit may say which way it points, read in this order:
//!
//! 1. an explicit sign glued to it: `+` · `▲` up, `-` · `−` · `▼` down (`-` only where it is not a
//!    range's or an identifier's dash: the character before it is no letter or digit);
//! 2. a direction word right after it — its currency word (`원` · `달러` · `어치`), one particle
//!    (`을` · `를` · `이` · `가` · `씩` · `가량` …) and spaces may stand between: `2,811억원을
//!    순매도` down, `3.48% 내려` down, `1.2% 올랐다` up ([`UP_AFTER`], [`DOWN_AFTER`]);
//!    `…%로` · `…%까지` · `…%에서` say a level reached, not a move — no direction;
//! 3. a direction noun right before it, with one suffix (`률` · `폭` · `액` · `가` …) between:
//!    `순매도 1조원`, `하락률 3%` ([`UP_BEFORE`], [`DOWN_BEFORE`]).
//!
//! [`Mention::agrees`] then tells a cited value whose sign contradicts it (`2,811억원 순매수` against
//! −2,811억). [`polarity`] says whether a text names either direction anywhere (a sentence without
//! a number).

use super::contract::Unit;

/// Which way a number is said to point ([`Mention::direction`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Up, bought, more (`상승` · `순매수` · `+`).
    Up,
    /// Down, sold, less (`하락` · `순매도` · `−`).
    Down,
}

/// Direction words read right after a number (prefixes of the conjugated forms).
pub const UP_AFTER: [&str; 20] = [
    "순매수",
    "순유입",
    "상승",
    "올라",
    "올랐",
    "오른",
    "오르",
    "올린",
    "플러스",
    "반등",
    "급등",
    "강세",
    "증가",
    "늘어",
    "늘었",
    "늘린",
    "샀",
    "사들",
    "뛰었",
    "치솟",
];
/// See [`UP_AFTER`].
pub const DOWN_AFTER: [&str; 27] = [
    "순매도",
    "순유출",
    "하락",
    "내려",
    "내렸",
    "내린",
    "내리",
    "떨어",
    "마이너스",
    "급락",
    "약세",
    "감소",
    "줄어",
    "줄었",
    "줄인",
    "팔았",
    "팔아",
    "팔고",
    "팔며",
    "빠졌",
    "빠져",
    "빠진",
    "밀려",
    "밀렸",
    "밀린",
    "추락",
    "폭락",
];
/// Direction nouns read right before a number.
pub const UP_BEFORE: [&str; 7] = ["순매수", "순유입", "상승", "플러스", "반등", "급등", "증가"];
/// See [`UP_BEFORE`].
pub const DOWN_BEFORE: [&str; 8] = [
    "순매도",
    "순유출",
    "하락",
    "마이너스",
    "급락",
    "감소",
    "추락",
    "폭락",
];
/// Particles a direction word after a number may follow (longest first).
const AFTER_PARTICLES: [&str; 18] = [
    "어치를",
    "어치가",
    "어치",
    "가량",
    "정도",
    "넘게",
    "남짓",
    "안팎",
    "이나",
    "만큼",
    "을",
    "를",
    "이",
    "가",
    "은",
    "는",
    "씩",
    "나",
];
/// Suffixes between a direction noun and the number after it.
const BEFORE_SUFFIXES: [&str; 10] = ["액", "폭", "률", "분", "세", "가", "는", "은", "이", "도"];

/// Whether `text` names an upward and a downward direction anywhere ([`UP_AFTER`] ·
/// [`DOWN_AFTER`] and the nouns).
pub fn polarity(text: &str) -> (bool, bool) {
    let up = UP_AFTER.iter().chain(&UP_BEFORE).any(|w| text.contains(w));
    let down = DOWN_AFTER
        .iter()
        .chain(&DOWN_BEFORE)
        .any(|w| text.contains(w));
    (up, down)
}

/// A number's unit family — what it may be compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// Won.
    Krw,
    /// Dollars.
    Usd,
    /// Percent.
    Pct,
    /// Percentage points.
    Pp,
    /// Basis points.
    Bp,
    /// Multiples.
    Multiple,
    /// Shares.
    Shares,
    /// Counts.
    Count,
    /// Days.
    Days,
}

/// The family an evidence unit compares in, `None` for text and dates.
pub fn family_of(unit: Unit) -> Option<Family> {
    Some(match unit {
        Unit::Krw => Family::Krw,
        Unit::Usd => Family::Usd,
        Unit::Pct => Family::Pct,
        Unit::Pp => Family::Pp,
        Unit::Bp => Family::Bp,
        Unit::Multiple => Family::Multiple,
        Unit::Shares => Family::Shares,
        Unit::Count => Family::Count,
        Unit::Days => Family::Days,
        Unit::Text | Unit::Date => return None,
    })
}

/// One number a sentence states.
#[derive(Clone, Debug, PartialEq)]
pub struct Mention {
    /// The text it was read from (`1조 2,345억원`).
    pub raw: String,
    /// Its absolute value in the family's base unit.
    pub value: f64,
    /// Its family; `None` = no unit or counter.
    pub family: Option<Family>,
    /// Half the last stated digit, in the base unit.
    pub tolerance: f64,
    /// The direction the text gives it (module doc, "The stated direction"); `None` = none said
    /// (always `None` for a number without a unit and for a range's first number).
    pub direction: Option<Direction>,
}

impl Mention {
    /// Does `value` (same family, base unit) round to this mention? The sign is not compared —
    /// [`Mention::agrees`] is.
    pub fn matches(&self, value: f64) -> bool {
        let slack = 1e-9 * value.abs().max(1.0);
        (self.value - value.abs()).abs() <= self.tolerance + slack
    }

    /// Does `value`'s sign fit the direction the text gives the number? `true` when it gives none
    /// or the value is 0.
    pub fn agrees(&self, value: f64) -> bool {
        match self.direction {
            None => true,
            _ if value == 0.0 => true,
            Some(Direction::Up) => value > 0.0,
            Some(Direction::Down) => value < 0.0,
        }
    }
}

/// The direction words of [`Mention::direction`] around the number at `start..end` (`start` = its
/// first digit, or the `$`).
fn direction_at(chars: &[char], start: usize, end: usize) -> Option<Direction> {
    // 1. An explicit sign glued to it.
    if let Some(p) = start.checked_sub(1) {
        let before = p
            .checked_sub(1)
            .and_then(|q| chars.get(q))
            .is_some_and(char::is_ascii_alphanumeric);
        match chars[p] {
            '+' | '▲' => return Some(Direction::Up),
            '▼' | '−' => return Some(Direction::Down),
            '-' if !before => return Some(Direction::Down),
            _ => {}
        }
    }
    // 2. A word right after it.
    let tail: String = chars[end.min(chars.len())..].iter().take(24).collect();
    let mut tail = tail.trim_start_matches(' ');
    for currency in ["원", "달러"] {
        if let Some(rest) = tail.strip_prefix(currency) {
            tail = rest;
            break;
        }
    }
    let mut rest = tail.trim_start_matches(' ');
    for particle in AFTER_PARTICLES {
        if let Some(after) = rest.strip_prefix(particle) {
            rest = after;
            break;
        }
    }
    let rest = rest.trim_start_matches(' ');
    if UP_AFTER.iter().any(|w| rest.starts_with(w)) {
        return Some(Direction::Up);
    }
    if DOWN_AFTER.iter().any(|w| rest.starts_with(w)) {
        return Some(Direction::Down);
    }
    // 3. A noun right before it.
    let head: String = chars[..start.min(chars.len())]
        .iter()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let head = head.trim_end_matches(' ');
    let noun = |text: &str| {
        if UP_BEFORE.iter().any(|w| text.ends_with(w)) {
            Some(Direction::Up)
        } else if DOWN_BEFORE.iter().any(|w| text.ends_with(w)) {
            Some(Direction::Down)
        } else {
            None
        }
    };
    noun(head).or_else(|| {
        BEFORE_SUFFIXES
            .iter()
            .find_map(|s| head.strip_suffix(s))
            .and_then(noun)
    })
}

/// A parsed numeral: its value, the decimals stated, its digits without commas, and where it ends.
struct Numeral {
    value: f64,
    decimals: u32,
    digits: usize,
    commas: bool,
    end: usize,
}

fn numeral(chars: &[char], start: usize) -> Option<Numeral> {
    let mut i = start;
    let mut text = String::new();
    let mut commas = false;
    let mut digits = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            text.push(c);
            digits += 1;
            i += 1;
        } else if c == ','
            && digits > 0
            && chars[i + 1..]
                .iter()
                .take(3)
                .filter(|d| d.is_ascii_digit())
                .count()
                == 3
            && chars.get(i + 4).is_none_or(|d| !d.is_ascii_digit())
        {
            commas = true;
            i += 1;
        } else {
            break;
        }
    }
    if digits == 0 {
        return None;
    }
    let mut decimals = 0;
    if chars.get(i) == Some(&'.') && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
        text.push('.');
        i += 1;
        while let Some(c) = chars.get(i).filter(|c| c.is_ascii_digit()) {
            text.push(*c);
            decimals += 1;
            i += 1;
        }
    }
    Some(Numeral {
        value: text.parse().ok()?,
        decimals,
        digits,
        commas,
        end: i,
    })
}

fn rest(chars: &[char], at: usize) -> String {
    chars[at.min(chars.len())..].iter().take(12).collect()
}

fn is_letter(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphabetic())
}

/// Skip one plain space.
fn skip_space(chars: &[char], at: usize) -> usize {
    if chars.get(at) == Some(&' ') {
        at + 1
    } else {
        at
    }
}

/// What follows a numeral: the family, the scale, and where the unit ends; `Excluded` for a year,
/// date, period or identifier; `Bare` for nothing.
enum Suffix {
    Unit {
        family: Family,
        scale: f64,
        end: usize,
    },
    /// A Korean scale without a currency or counter (`3만`): scaled, unitless.
    Scaled {
        scale: f64,
        end: usize,
    },
    Excluded,
    Bare,
}

const KOREAN_SCALES: [(&str, f64); 10] = [
    ("천억", 1e11),
    ("백억", 1e10),
    ("십억", 1e9),
    ("천만", 1e7),
    ("백만", 1e6),
    ("십만", 1e5),
    ("조", 1e12),
    ("억", 1e8),
    ("만", 1e4),
    ("천", 1e3),
];

const DOLLAR_SCALES: [(&str, f64); 9] = [
    ("trillion", 1e12),
    ("billion", 1e9),
    ("million", 1e6),
    ("thousand", 1e3),
    ("tn", 1e12),
    ("bn", 1e9),
    ("mn", 1e6),
    ("b", 1e9),
    ("m", 1e6),
];

const PERIOD_WORDS: [&str; 10] = [
    "거래일",
    "개월",
    "분기",
    "반기",
    "년",
    "월",
    "시",
    "분",
    "초",
    "차",
];

const COUNTERS: [&str; 7] = ["개사", "종목", "건", "개", "곳", "명", "회"];

/// After a Korean scale or a plain numeral: the currency or counter that follows.
fn after_amount(chars: &[char], at: usize) -> Option<(Family, usize)> {
    let at_space = skip_space(chars, at);
    let tail = rest(chars, at);
    let tail_space = rest(chars, at_space);
    if tail.starts_with('원') {
        return Some((Family::Krw, at + 1));
    }
    for (word, family) in [("달러", Family::Usd), ("불", Family::Usd)] {
        if tail.starts_with(word) {
            return Some((family, at + word.chars().count()));
        }
        if tail_space.starts_with(word) {
            return Some((family, at_space + word.chars().count()));
        }
    }
    if tail.starts_with('주') && !shares_word_is_period(&tail) {
        return Some((Family::Shares, at + 1));
    }
    for counter in COUNTERS {
        if tail.starts_with(counter) {
            return Some((Family::Count, at + counter.chars().count()));
        }
    }
    None
}

/// `N주간·N주째·N주차·N주 연속·N주 전·N주 후` are weeks.
fn shares_word_is_period(tail: &str) -> bool {
    ["주간", "주째", "주차", "주 연속", "주 전", "주 후", "주 만"]
        .iter()
        .any(|word| tail.starts_with(word))
}

fn suffix(chars: &[char], end: usize, dollar: bool, n: &Numeral) -> Suffix {
    let at = skip_space(chars, end);
    let tail = rest(chars, at);
    let tight = rest(chars, end);
    // Korean scales, glued to the numeral (also after `$`: `$3억`). A spaced word (`8 조정`) is
    // not a scale.
    for (word, scale) in KOREAN_SCALES {
        if tight.starts_with(word) {
            let after = end + word.chars().count();
            if dollar {
                return Suffix::Unit {
                    family: Family::Usd,
                    scale,
                    end: after,
                };
            }
            return match after_amount(chars, after) {
                Some((family, unit_end)) => Suffix::Unit {
                    family,
                    scale,
                    end: unit_end,
                },
                None if scale >= 1e8 => Suffix::Unit {
                    family: Family::Krw,
                    scale,
                    end: after,
                },
                None => Suffix::Scaled { scale, end: after },
            };
        }
    }
    if dollar {
        for (word, scale) in DOLLAR_SCALES {
            if tail.starts_with(word) && !is_letter(chars.get(at + word.len())) {
                return Suffix::Unit {
                    family: Family::Usd,
                    scale,
                    end: at + word.len(),
                };
            }
        }
        return Suffix::Unit {
            family: Family::Usd,
            scale: 1.0,
            end,
        };
    }
    for (word, family) in [
        ("%포인트", Family::Pp),
        ("%pt", Family::Pp),
        ("%p", Family::Pp),
        ("%P", Family::Pp),
    ] {
        if tight.starts_with(word) {
            return Suffix::Unit {
                family,
                scale: 1.0,
                end: end + word.chars().count(),
            };
        }
    }
    if tight.starts_with('%') {
        return Suffix::Unit {
            family: Family::Pct,
            scale: 1.0,
            end: end + 1,
        };
    }
    for word in ["bps", "bp"] {
        if tail.starts_with(word) && !is_letter(chars.get(at + word.len())) {
            return Suffix::Unit {
                family: Family::Bp,
                scale: 1.0,
                end: at + word.len(),
            };
        }
    }
    if tight.starts_with('배') || tail.starts_with('배') {
        let start = if tight.starts_with('배') { end } else { at };
        return Suffix::Unit {
            family: Family::Multiple,
            scale: 1.0,
            end: start + 1,
        };
    }
    if (tight.starts_with('x') || tight.starts_with('X') || tight.starts_with('×'))
        && !is_letter(chars.get(end + 1))
    {
        return Suffix::Unit {
            family: Family::Multiple,
            scale: 1.0,
            end: end + 1,
        };
    }
    // Weeks: `52주` (the 52-week range) and `N주간`… are periods, not shares.
    let fifty_two = n.decimals == 0 && n.digits == 2 && (n.value - 52.0).abs() < 0.5;
    if tight.starts_with('주') && (fifty_two || shares_word_is_period(&tight)) {
        return Suffix::Excluded;
    }
    if tight.starts_with('위') {
        return Suffix::Unit {
            family: Family::Count,
            scale: 1.0,
            end: end + 1,
        };
    }
    if tight.starts_with('일') && !tight.starts_with("일부") {
        return Suffix::Unit {
            family: Family::Days,
            scale: 1.0,
            end: end + 1,
        };
    }
    for word in PERIOD_WORDS {
        if tight.starts_with(word) {
            return Suffix::Excluded;
        }
    }
    if let Some((family, unit_end)) = after_amount(chars, end) {
        return Suffix::Unit {
            family,
            scale: 1.0,
            end: unit_end,
        };
    }
    // Quarters and halves glued after (`3Q25`, `1H`), identifiers (`10-K`, `8-K`).
    if is_letter(chars.get(end)) || (chars.get(end) == Some(&'-') && is_letter(chars.get(end + 1)))
    {
        return Suffix::Excluded;
    }
    Suffix::Bare
}

/// A year: a bare 4-digit integer 1900–2100.
fn is_year(n: &Numeral) -> bool {
    n.decimals == 0 && n.digits == 4 && !n.commas && (1900.0..=2100.0).contains(&n.value)
}

const RANGE_MARKS: [char; 4] = ['-', '–', '~', '∼'];

/// Every number `text` states, in order.
pub fn mentions(text: &str) -> Vec<Mention> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    // A range's first number waiting for the second's unit.
    let mut pending: Option<(usize, Numeral)> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '[' {
            i = chars[i..]
                .iter()
                .position(|c| *c == ']')
                .map_or(chars.len(), |p| i + p + 1);
            continue;
        }
        if !c.is_ascii_digit() {
            i += 1;
            continue;
        }
        // An identifier glued to letters (`FY2025`, `M15`, `D1`, `Q3`, `H1`).
        if is_letter(i.checked_sub(1).and_then(|p| chars.get(p))) {
            while chars
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '.')
            {
                i += 1;
            }
            continue;
        }
        let Some(n) = numeral(&chars, i) else {
            i += 1;
            continue;
        };
        let start = i;
        // Dotted and slashed dates (`2026.10.13`, `10/13`), dashed dates (`2026-10-13`, `2026-10`).
        if chars.get(n.end) == Some(&'.') && chars.get(n.end + 1).is_some_and(char::is_ascii_digit)
        {
            i = skip_run(&chars, n.end);
            continue;
        }
        if chars.get(n.end) == Some(&'/') && chars.get(n.end + 1).is_some_and(char::is_ascii_digit)
        {
            i = skip_run(&chars, n.end);
            continue;
        }
        // `10월 13일`: a month, then its day.
        if rest(&chars, n.end).starts_with('월') {
            let after = skip_space(&chars, n.end + 1);
            i = match numeral(&chars, after) {
                Some(day) if rest(&chars, day.end).starts_with('일') => day.end + 1,
                _ => n.end + 1,
            };
            continue;
        }
        let dollar = dollar_before(&chars, start);
        // A range: `8–12배`, `2021–2025`, `2026-10-13`.
        if !dollar && chars.get(n.end).is_some_and(|c| RANGE_MARKS.contains(c)) {
            let second_at = skip_space(&chars, n.end + 1);
            if let Some(second) = numeral(&chars, second_at) {
                if is_year(&n) && (is_year(&second) || second.digits <= 2) {
                    // Years, or a date `YYYY-MM[-DD]`.
                    i = skip_run(&chars, n.end);
                    continue;
                }
                flush_bare(&chars, &mut pending, &mut out);
                pending = Some((start, n));
                i = second_at;
                continue;
            }
        }
        match suffix(&chars, n.end, dollar, &n) {
            Suffix::Unit { family, scale, end } => {
                // `1조 2,345억원`: a trillion followed by a number of hundred millions.
                let trillion = scale >= 1e12;
                let (value, tolerance, end) = if trillion {
                    combined_trillion(&chars, end, &n).unwrap_or((
                        n.value * scale,
                        half_digit(n.decimals) * scale,
                        end,
                    ))
                } else {
                    (n.value * scale, half_digit(n.decimals) * scale, end)
                };
                let family = if trillion && family == Family::Krw {
                    unit_after_combined(&chars, end).unwrap_or(family)
                } else {
                    family
                };
                if let Some((first_start, first)) = pending.take() {
                    out.push(Mention {
                        raw: chars[first_start..first.end].iter().collect(),
                        value: first.value * scale,
                        family: Some(family),
                        tolerance: half_digit(first.decimals) * scale,
                        direction: None,
                    });
                }
                let raw_start = if dollar {
                    dollar_start(&chars, start)
                } else {
                    start
                };
                out.push(Mention {
                    raw: chars[raw_start..end.min(chars.len())].iter().collect(),
                    value,
                    family: Some(family),
                    tolerance,
                    direction: direction_at(&chars, raw_start, end),
                });
                i = end;
            }
            Suffix::Scaled { scale, end } => {
                flush_bare(&chars, &mut pending, &mut out);
                out.push(Mention {
                    raw: chars[start..end].iter().collect(),
                    value: n.value * scale,
                    family: None,
                    tolerance: half_digit(n.decimals) * scale,
                    direction: None,
                });
                i = end;
            }
            Suffix::Excluded => {
                pending = None;
                i = skip_run(&chars, n.end);
            }
            Suffix::Bare => {
                flush_bare(&chars, &mut pending, &mut out);
                let code = n.decimals == 0 && n.digits == 6 && !n.commas;
                if !is_year(&n) && !code {
                    out.push(Mention {
                        raw: chars[start..n.end].iter().collect(),
                        value: n.value,
                        family: None,
                        tolerance: half_digit(n.decimals),
                        direction: None,
                    });
                }
                i = n.end;
            }
        }
    }
    flush_bare(&chars, &mut pending, &mut out);
    out
}

/// A range's first number whose second had no unit: unitless.
fn flush_bare(chars: &[char], pending: &mut Option<(usize, Numeral)>, out: &mut Vec<Mention>) {
    if let Some((start, first)) = pending.take()
        && !is_year(&first)
    {
        out.push(Mention {
            raw: chars[start..first.end].iter().collect(),
            value: first.value,
            family: None,
            tolerance: half_digit(first.decimals),
            direction: None,
        });
    }
}

/// `1조 2,345억[원]`: the trillion and the hundred millions as one amount, toleranced at the last.
fn combined_trillion(chars: &[char], at: usize, first: &Numeral) -> Option<(f64, f64, usize)> {
    let next = skip_space(chars, at);
    let second = numeral(chars, next)?;
    for (word, scale) in [("억", 1e8), ("만", 1e4)] {
        if rest(chars, second.end).starts_with(word) {
            let mut end = second.end + 1;
            if chars.get(end) == Some(&'원') {
                end += 1;
            }
            return Some((
                first.value * 1e12 + second.value * scale,
                half_digit(second.decimals) * scale,
                end,
            ));
        }
    }
    None
}

/// The currency after a combined amount (`… 달러`), when it is not won.
fn unit_after_combined(chars: &[char], at: usize) -> Option<Family> {
    let tail = rest(chars, skip_space(chars, at));
    tail.starts_with("달러").then_some(Family::Usd)
}

fn dollar_before(chars: &[char], start: usize) -> bool {
    let mut p = start;
    if p > 0 && chars[p - 1] == ' ' {
        p -= 1;
    }
    p > 0 && chars[p - 1] == '$'
}

fn dollar_start(chars: &[char], start: usize) -> usize {
    let mut p = start;
    if p > 0 && chars[p - 1] == ' ' {
        p -= 1;
    }
    p = p.saturating_sub(1);
    if p >= 2 && chars[p - 2] == 'U' && chars[p - 1] == 'S' {
        p -= 2;
    }
    p
}

/// Past a run of digits, separators and Korean period words.
fn skip_run(chars: &[char], mut at: usize) -> usize {
    while chars.get(at).is_some_and(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '-' | '–' | '~' | '∼')
    }) {
        at += 1;
    }
    at
}

fn half_digit(decimals: u32) -> f64 {
    0.5 * 10f64.powi(-(decimals as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> (f64, Option<Family>, f64) {
        let found = mentions(text);
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        (found[0].value, found[0].family, found[0].tolerance)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-6 * b.abs().max(1.0)
    }

    #[test]
    fn korean_amounts() {
        let (v, f, t) = one("매출은 1조 2,345억원이다");
        assert!(close(v, 1.2345e12) && close(t, 0.5e8));
        assert_eq!(f, Some(Family::Krw));
        let (v, f, t) = one("영업이익 1.2조원");
        assert!(close(v, 1.2e12) && close(t, 0.05e12));
        assert_eq!(f, Some(Family::Krw));
        let (v, f, _) = one("순이익 3,456억");
        assert!(close(v, 3.456e11));
        assert_eq!(f, Some(Family::Krw));
        let (v, f, t) = one("주가 71,300원");
        assert!(close(v, 71_300.0) && close(t, 0.5));
        assert_eq!(f, Some(Family::Krw));
        let (v, f, _) = one("3천만원");
        assert!(close(v, 3e7));
        assert_eq!(f, Some(Family::Krw));
        let (v, f, _) = one("미전환 1,234만주");
        assert!(close(v, 1.234e7));
        assert_eq!(f, Some(Family::Shares));
        let (v, f, _) = one("투자 3억 달러");
        assert!(close(v, 3e8));
        assert_eq!(f, Some(Family::Usd));
    }

    #[test]
    fn dollars() {
        let (v, f, t) = one("revenue of $1.2bn");
        assert!(close(v, 1.2e9) && close(t, 0.05e9));
        assert_eq!(f, Some(Family::Usd));
        let (v, f, t) = one("종가 $45.20");
        assert!(close(v, 45.2) && close(t, 0.005));
        assert_eq!(f, Some(Family::Usd));
        let (v, _, _) = one("US$ 850 million");
        assert!(close(v, 8.5e8));
    }

    #[test]
    fn ratios_and_counts() {
        assert_eq!(one("마진 12.3%").1, Some(Family::Pct));
        assert_eq!(one("3.2%p 개선").1, Some(Family::Pp));
        assert_eq!(one("25bp 인하").1, Some(Family::Bp));
        assert_eq!(one("PER 8.5배").1, Some(Family::Multiple));
        assert_eq!(one("EV/EBITDA 6.1x").1, Some(Family::Multiple));
        assert_eq!(one("공시 3건").1, Some(Family::Count));
        assert_eq!(one("피어 4개사").1, Some(Family::Count));
        assert_eq!(one("업계 1위").1, Some(Family::Count));
        assert_eq!(one("재고일수 45일").1, Some(Family::Days));
        let (v, f, _) = one("−12% 감소");
        assert!(close(v, 12.0));
        assert_eq!(f, Some(Family::Pct));
    }

    #[test]
    fn a_range_takes_the_second_unit() {
        let found = mentions("PER 밴드 8–12배");
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|m| m.family == Some(Family::Multiple)));
        assert!(close(found[0].value, 8.0) && close(found[1].value, 12.0));
    }

    #[test]
    fn years_dates_periods_and_ids_are_not_checked() {
        for text in [
            "2025년 실적",
            "2021–2025 평균",
            "2026-10-13 공시",
            "2026.10.13 기준",
            "10월 13일 발표",
            "3Q25 실적",
            "1분기 매출",
            "5년 평균",
            "12개월 선행",
            "52주 최고가",
            "3주간 상승",
            "FY2025 기준",
            "M15 봉",
            "10-K 위험 요인",
            "8-K 공시",
            "005930 삼성전자",
            "2025 회계연도",
            "1차 지지선",
            "[FIN-2025A-REV]",
        ] {
            assert_eq!(mentions(text), Vec::new(), "{text}");
        }
    }

    #[test]
    fn a_bare_number_is_unitless() {
        let found = mentions("점수는 7이다");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].family, None);
        assert_eq!(mentions("3만 정도")[0].family, None);
    }

    #[test]
    fn several_in_one_sentence() {
        let found =
            mentions("2025년 매출 1조 2,000억원, 영업이익률 12.3%, PER 8.5배 [FIN-2025A-REV]");
        let families: Vec<_> = found.iter().map(|m| m.family).collect();
        assert_eq!(
            families,
            vec![Some(Family::Krw), Some(Family::Pct), Some(Family::Multiple)]
        );
    }

    #[test]
    fn a_number_says_its_direction_by_sign_word_after_or_noun_before() {
        let dir = |text: &str| -> Vec<Option<Direction>> {
            mentions(text).iter().map(|m| m.direction).collect()
        };
        let up = Some(Direction::Up);
        let down = Some(Direction::Down);
        assert_eq!(dir("외국인이 2,811억원을 순매도했다"), vec![down]);
        assert_eq!(dir("외국인이 1조 2,300억 원을 순매수했다"), vec![up]);
        assert_eq!(dir("1,200억원어치를 사들였다"), vec![up]);
        assert_eq!(dir("코스피가 3.48% 내려 마감"), vec![down]);
        assert_eq!(dir("VIX 가 12.9%나 올랐다"), vec![up]);
        assert_eq!(dir("코스피 −3.48%"), vec![down]);
        assert_eq!(dir("perp +0.29%"), vec![up]);
        assert_eq!(dir("▼1.2%"), vec![down]);
        assert_eq!(dir("순매도 규모가 줄어 1조원"), vec![None]);
        assert_eq!(dir("외국인 순매도 1조원"), vec![down]);
        assert_eq!(dir("하락률 3.5%"), vec![down]);
        assert_eq!(dir("순매수액 500억원"), vec![up]);
        // A level reached, a range's dash and an identifier's dash say no direction.
        assert_eq!(dir("금리가 4.94%로 내려왔다"), vec![None]);
        assert_eq!(dir("3-5% 정도"), vec![None, None]);
        assert_eq!(dir("D-3일"), vec![None]);
        assert_eq!(dir("점수는 7이다"), vec![None]);
        // A cited value's sign against it.
        let m = &mentions("2,811억원을 순매수")[0];
        assert!(m.matches(-281_100_000_000.0) && !m.agrees(-281_100_000_000.0));
        assert!(m.agrees(281_100_000_000.0) && m.agrees(0.0));
        assert!(mentions("4.94%로 내려")[0].agrees(4.94));
        assert_eq!(polarity("외국인이 순매수로 돌아섰다"), (true, false));
        assert_eq!(polarity("외국인은 팔고 기관은 순매수"), (true, true));
        assert_eq!(polarity("변동성이 크다"), (false, false));
    }

    #[test]
    fn rounding_tolerance() {
        let m = &mentions("1.2조원")[0];
        assert!(m.matches(1_234_567_000_000.0));
        assert!(!m.matches(1_260_000_000_000.0));
        let m = &mentions("12.3%")[0];
        assert!(m.matches(12.34) && m.matches(-12.26) && !m.matches(12.4));
    }
}
