//! The numbers of a KR filing's original (`document.xml`, OpenDART's 공시서류원본): the supply
//! contract (단일판매ㆍ공급계약) and preliminary results (잠정실적) tables, read by rule from the
//! labels beside their `xforms_input` cells (no estimate, no model) — the retired Python's
//! `stockbot/markets/kr/sources/dart_document_metrics.py`, rule for rule (pinned by
//! `tests/fixtures/company_kr/disclosures_parity.json`). DART has no typed JSON for either
//! (2026-08-07 live probe), so the original is the typed source.
//!
//! * [`primary_document`] — which file of the archive is the filing (`extract_document_html`'s
//!   rule): the receipt-named one first, size only a tie-break.
//! * [`parse_supply_contract_html`] · [`parse_preliminary_earnings_html`] — the facts, `None`
//!   when the document states none of them (an honest gap, not a zero).
//! * Text is Python's: `str.split()` white space, character slices, `round()` half to even,
//!   `format(v, ",.2f")` grouping.

use std::sync::LazyLock;

use regex::Regex;

use crate::py_compat::{PyValue, is_py_space, py_fixed, py_float, py_strip};

/// The extractor revision of the kept originals (`filing_documents.v1` `parser_revision`).
pub const PARSER_REVISION: &str = "dart_document_metrics.v2.primary_receipt_first";
/// An archive with more files than this is refused.
pub const MAX_FILES: usize = 30;
/// An archive whose files hold more bytes than this is refused.
pub const MAX_UNCOMPRESSED_BYTES: usize = 20_000_000;
/// OpenDART statuses that mean "no document" (`013` no data, `014` no file): kept as an empty
/// original.
pub const NO_DATA_STATUSES: [&str; 2] = ["013", "014"];

static TR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<tr\b[^>]*>(.*?)</tr\s*>").expect("a valid pattern"));
static SPAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<span\b([^>]*)>(.*?)</span\s*>").expect("a valid pattern"));
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("a valid pattern"));
static UNIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)단위\s*:\s*([^,<]+)").expect("a valid pattern"));
static NOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(상기 계약금액은\s*[A-Z]{3}\s*[\d,\.]+[^.<]{0,40})").expect("a valid pattern")
});
static PERIOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?s)당기실적</span>\s*</td>\s*<td[^>]*>\s*<span class="xforms_input"[^>]*>(\d{4}-\d{2}-\d{2})</span>.*?<span class="xforms_input"[^>]*>(\d{4}-\d{2}-\d{2})</span>"#,
    )
    .expect("a valid pattern")
});

/// `_clean`: tags → a space, no-break spaces → spaces, white space collapsed.
pub fn clean(text: &str) -> String {
    TAG.replace_all(text, " ")
        .replace('\u{a0}', " ")
        .split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The first `n` characters (`text[:n]`).
pub fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// `str.strip()` emptiness: no character but white space.
fn blank(text: &str) -> bool {
    py_strip(text).is_empty()
}

/// Which file of an archive is the filing (`extract_document_html`): of the `.xml` · `.html` ·
/// `.htm` files `(name, text)`, the one named the receipt (3), else one whose name holds it (2),
/// else any (1); a longer text only breaks a tie (an attachment can be larger than the filing).
/// `None` = no such file.
pub fn primary_document<'a>(files: &'a [(String, String)], receipt_no: &str) -> Option<&'a str> {
    let receipt = receipt_no.to_lowercase();
    let mut best: Option<((u8, usize), &str)> = None;
    for (name, text) in files {
        let path = std::path::Path::new(name);
        let suffix = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        if !matches!(suffix.as_str(), "xml" | "html" | "htm") || name.ends_with('/') {
            continue;
        }
        let file = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let stem = path
            .file_stem()
            .and_then(|f| f.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let priority = if stem == receipt {
            3
        } else if file.contains(&receipt) {
            2
        } else {
            1
        };
        let key = (priority, text.chars().count());
        // Python's `max`: the first of equal keys.
        if best.is_none_or(|(held, _)| key > held) {
            best = Some((key, text.as_str()));
        }
    }
    best.map(|(_, text)| text)
}

/// `_parse_number`: commas dropped, a parenthesised value negative, `-` · `—` · `해당없음` ·
/// `미해당` none, then `float()`.
pub fn parse_number(raw: Option<&str>) -> Option<f64> {
    let text = py_strip(raw?).replace(',', "");
    if text.is_empty() || matches!(text.as_str(), "-" | "—" | "해당없음" | "미해당") {
        return None;
    }
    let neg = text.starts_with('(') && text.ends_with(')') && text.len() >= 2;
    let body = if neg {
        py_strip(&text[1..text.len() - 1])
    } else {
        text.as_str()
    };
    let value = py_float(body)?;
    Some(if neg { -value } else { value })
}

/// An insertion-ordered label → value map (a Python `dict`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Labels(Vec<(String, String)>);

impl Labels {
    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn contains(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    /// `d[key] = value`: a held key keeps its place.
    fn insert(&mut self, key: &str, value: &str) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value.to_string(),
            None => self.0.push((key.to_string(), value.to_string())),
        }
    }

    /// `d.setdefault(key, value)`.
    fn set_default(&mut self, key: &str, value: &str) {
        if !self.contains(key) {
            self.0.push((key.to_string(), value.to_string()));
        }
    }
}

/// `_label_value_map`: per table row, its label spans against its `xforms_input` values.
pub fn label_value_map(html: &str) -> Labels {
    let mut out = Labels::default();
    for row in TR.captures_iter(html) {
        let row = row.get(1).map_or("", |m| m.as_str());
        let mut labels: Vec<String> = Vec::new();
        let mut values: Vec<String> = Vec::new();
        for span in SPAN.captures_iter(row) {
            let attrs = span.get(1).map_or("", |m| m.as_str());
            let text = clean(span.get(2).map_or("", |m| m.as_str()));
            if text.is_empty() {
                continue;
            }
            if attrs.contains("xforms_input") {
                values.push(text);
            } else {
                labels.push(text);
            }
        }
        if values.is_empty() {
            continue;
        }
        if labels.len() == 1 && values.len() == 1 {
            out.insert(&labels[0], &values[0]);
            continue;
        }
        // Several labels: each label not yet held ↔ the first value (e.g. 계약기간 / 시작일).
        for label in &labels {
            if matches!(
                label.as_str(),
                "시작일" | "종료일" | "당해실적" | "누계실적"
            ) {
                continue;
            }
            if !out.contains(label) {
                out.insert(label, &values[0]);
            }
        }
        if labels.iter().any(|l| l == "시작일") {
            out.insert("시작일", &values[0]);
            if values.len() > 1 {
                out.set_default("종료일", &values[1]);
            }
        }
        if labels.iter().any(|l| l == "종료일") && labels.last().is_some_and(|l| l == "종료일")
        {
            out.insert("종료일", &values[0]);
        }
    }
    out
}

fn stated(value: &str) -> Option<String> {
    let value = py_strip(value);
    (!value.is_empty() && value != "-" && value != "—").then(|| value.to_string())
}

/// `_first_map`: per key, the exact label, else the first label holding it, with a stated value.
pub fn first_map(map: &Labels, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(value) = map.get(key).and_then(stated) {
            return Some(value);
        }
        for (label, value) in &map.0 {
            if label.contains(key)
                && let Some(value) = stated(value)
            {
                return Some(value);
            }
        }
    }
    None
}

/// `f"{n:,}"` of an integer.
fn grouped(n: i128) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// `f"{value:,.{ndigits}f}"`.
fn grouped_fixed(value: f64, ndigits: usize) -> String {
    let text = py_fixed(value, ndigits);
    let (sign, body) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    let int = grouped(int.parse::<i128>().unwrap_or_default());
    match frac {
        Some(f) => format!("{sign}{int}.{f}"),
        None => format!("{sign}{int}"),
    }
}

/// `round(value)` (half to even) as an integer.
fn py_round_int(value: f64) -> i128 {
    value.round_ties_even() as i128
}

/// `_fmt_krw`: 원 → 조 · 억 · 만 원.
pub fn fmt_krw(value: f64) -> String {
    let abs = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };
    if abs >= 1_0000_0000_0000.0 {
        format!("{sign}{}조원", py_fixed(abs / 1_0000_0000_0000.0, 2))
    } else if abs >= 1_0000_0000.0 {
        format!("{sign}{}억원", py_fixed(abs / 1_0000_0000.0, 1))
    } else if abs >= 1_0000.0 {
        format!("{sign}{}만원", py_fixed(abs / 1_0000.0, 0))
    } else {
        format!("{sign}{}원", grouped_fixed(abs, 0))
    }
}

/// `_fmt_num`: an integral value grouped, else two decimals grouped.
pub fn fmt_num(value: f64) -> String {
    if (value - value.round_ties_even()).abs() < 1e-9 {
        grouped(py_round_int(value))
    } else {
        grouped_fixed(value, 2)
    }
}

/// `_fmt_signed_pct`.
pub fn fmt_signed_pct(value: f64) -> String {
    let sign = if value > 0.0 { "+" } else { "" };
    format!("{sign}{}%", py_fixed(value, 2))
}

/// `str(float)`.
fn float_text(value: f64) -> String {
    PyValue::Float(value).py_str()
}

/// What a 단일판매ㆍ공급계약 original states (`SupplyContractFacts`); `None` = not stated.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SupplyContract {
    /// 계약금액 총액(원).
    pub contract_amount_krw: Option<f64>,
    /// 최근 매출액(원).
    pub recent_sales_krw: Option<f64>,
    /// 매출액 대비(%).
    pub sales_ratio_pct: Option<f64>,
    /// 계약상대방.
    pub counterparty: Option<String>,
    /// 판매ㆍ공급지역.
    pub region: Option<String>,
    /// 계약기간 시작일.
    pub start_date: Option<String>,
    /// 계약기간 종료일.
    pub end_date: Option<String>,
    /// 판매ㆍ공급계약 내용.
    pub subject: Option<String>,
    /// The currency note of the body (`상기 계약금액은 USD …`).
    pub currency_note: Option<String>,
}

impl SupplyContract {
    /// `summary_line()`.
    pub fn summary_line(&self) -> String {
        let mut parts: Vec<String> = vec!["공급계약".to_string()];
        if let Some(amount) = self.contract_amount_krw {
            parts.push(fmt_krw(amount));
        }
        if let Some(ratio) = self.sales_ratio_pct {
            parts.push(format!("매출대비 {}%", py_fixed(ratio, 2)));
        }
        if let Some(c) = self.counterparty.as_deref().filter(|c| !c.is_empty()) {
            parts.push(c.to_string());
        }
        if let Some(r) = self.region.as_deref().filter(|r| !r.is_empty()) {
            parts.push(r.to_string());
        }
        let (start, end) = (
            self.start_date.as_deref().filter(|s| !s.is_empty()),
            self.end_date.as_deref().filter(|s| !s.is_empty()),
        );
        if start.is_some() || end.is_some() {
            parts.push(format!("{}~{}", start.unwrap_or("?"), end.unwrap_or("?")));
        }
        if let Some(note) = self.currency_note.as_deref().filter(|n| !n.is_empty()) {
            parts.push(head(note, 40));
        }
        parts.join(" · ")
    }

    /// `filing_tags()`.
    pub fn filing_tags(&self) -> Vec<String> {
        let mut tags = vec!["metric:supply_contract".to_string()];
        if let Some(amount) = self.contract_amount_krw {
            tags.push(format!("amount_krw:{}", py_round_int(amount)));
        }
        if let Some(sales) = self.recent_sales_krw {
            tags.push(format!("recent_sales_krw:{}", py_round_int(sales)));
        }
        if let Some(ratio) = self.sales_ratio_pct {
            tags.push(format!("sales_ratio_pct:{}", py_fixed(ratio, 4)));
        }
        if let Some(c) = self.counterparty.as_deref().filter(|c| !c.is_empty()) {
            tags.push(format!("counterparty:{}", head(c, 80)));
        }
        if let Some(r) = self.region.as_deref().filter(|r| !r.is_empty()) {
            tags.push(format!("region:{}", head(r, 40)));
        }
        if let Some(s) = self.start_date.as_deref().filter(|s| !s.is_empty()) {
            tags.push(format!("start:{s}"));
        }
        if let Some(e) = self.end_date.as_deref().filter(|e| !e.is_empty()) {
            tags.push(format!("end:{e}"));
        }
        tags
    }
}

/// What a 잠정실적(공정공시) original states (`PreliminaryEarningsFacts`), in the document's unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreliminaryEarnings {
    /// The table's unit (`억원` …).
    pub unit: Option<String>,
    /// 매출액 (or 영업수익).
    pub revenue: Option<f64>,
    /// 영업이익.
    pub operating_income: Option<f64>,
    /// 당기순이익.
    pub net_income: Option<f64>,
    /// 매출액 YoY %.
    pub revenue_yoy_pct: Option<f64>,
    /// 영업이익 YoY %.
    pub operating_income_yoy_pct: Option<f64>,
    /// 당기순이익 YoY %.
    pub net_income_yoy_pct: Option<f64>,
    /// 당기실적 시작일.
    pub period_start: Option<String>,
    /// 당기실적 종료일.
    pub period_end: Option<String>,
}

impl PreliminaryEarnings {
    /// `summary_line()`.
    pub fn summary_line(&self) -> String {
        let unit = self
            .unit
            .as_deref()
            .filter(|u| !u.is_empty())
            .unwrap_or("원");
        let mut parts: Vec<String> = vec!["잠정실적".to_string()];
        if let (Some(s), Some(e)) = (
            self.period_start.as_deref().filter(|s| !s.is_empty()),
            self.period_end.as_deref().filter(|e| !e.is_empty()),
        ) {
            parts.push(format!("{s}~{e}"));
        }
        for (label, value, yoy) in [
            ("매출", self.revenue, self.revenue_yoy_pct),
            (
                "영업이익",
                self.operating_income,
                self.operating_income_yoy_pct,
            ),
            ("순이익", self.net_income, self.net_income_yoy_pct),
        ] {
            if let Some(value) = value {
                let mut chunk = format!("{label} {}{unit}", fmt_num(value));
                if let Some(yoy) = yoy {
                    chunk.push_str(&format!(" (YoY {})", fmt_signed_pct(yoy)));
                }
                parts.push(chunk);
            }
        }
        parts.join(" · ")
    }

    /// `filing_tags()`.
    pub fn filing_tags(&self) -> Vec<String> {
        let mut tags = vec!["metric:prelim_earnings".to_string()];
        if let Some(unit) = self.unit.as_deref().filter(|u| !u.is_empty()) {
            tags.push(format!("unit:{unit}"));
        }
        for (key, value) in [
            ("revenue", self.revenue),
            ("op_income", self.operating_income),
            ("net_income", self.net_income),
            ("revenue_yoy_pct", self.revenue_yoy_pct),
            ("op_yoy_pct", self.operating_income_yoy_pct),
            ("net_yoy_pct", self.net_income_yoy_pct),
        ] {
            if let Some(value) = value {
                tags.push(format!("{key}:{}", float_text(value)));
            }
        }
        if let Some(s) = self.period_start.as_deref().filter(|s| !s.is_empty()) {
            tags.push(format!("period_start:{s}"));
        }
        if let Some(e) = self.period_end.as_deref().filter(|e| !e.is_empty()) {
            tags.push(format!("period_end:{e}"));
        }
        tags
    }
}

/// `parse_supply_contract_html`.
pub fn parse_supply_contract_html(html: &str) -> Option<SupplyContract> {
    if blank(html) || !(html.contains("공급계약") || html.contains("계약금액")) {
        return None;
    }
    let map = label_value_map(html);
    let first = |keys: &[&str]| first_map(&map, keys);
    let amount =
        parse_number(first(&["계약금액 총액(원)", "확정 계약금액", "계약금액"]).as_deref());
    let sales = parse_number(first(&["최근 매출액(원)", "최근 매출액"]).as_deref());
    let ratio = parse_number(first(&["매출액 대비(%)", "매출액대비(%)", "대비(%)"]).as_deref());
    let mut counterparty = first(&["3. 계약상대방", "계약상대방"]);
    if counterparty.as_deref().is_none_or(|c| c == "미해당") {
        counterparty = first(&["계약상대방"]);
    }
    let region = first(&["4. 판매ㆍ공급지역", "판매ㆍ공급지역", "공급지역"]);
    let start = first(&["시작일"]);
    let end = first(&["종료일"]);
    let subject = first(&[
        "1. 판매ㆍ공급계약 내용",
        "판매ㆍ공급계약 내용",
        "1. 판매ㆍ공급내역",
        "판매ㆍ공급내역",
        "계약 내용",
    ]);
    let note = NOTE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| clean(m.as_str()));
    if amount.is_none()
        && sales.is_none()
        && ratio.is_none()
        && counterparty.is_none()
        && region.is_none()
        && start.is_none()
        && end.is_none()
        && subject.is_none()
    {
        return None;
    }
    Some(SupplyContract {
        contract_amount_krw: amount,
        recent_sales_krw: sales,
        sales_ratio_pct: ratio,
        counterparty: counterparty.filter(|c| c != "미해당"),
        region,
        start_date: start,
        end_date: end,
        subject,
        currency_note: note,
    })
}

/// `_metric_current_and_yoy`: `metric`'s 당해실적 row — the current value and its YoY % (the
/// sixth value of the full layout; a shorter one: the last value under 10,000 in magnitude).
pub fn metric_current_and_yoy(html: &str, metric: &str) -> (Option<f64>, Option<f64>) {
    let pattern = format!(
        r"(?is){}</span>\s*</td>\s*<td[^>]*>\s*<span[^>]*>당해실적</span>\s*</td>\s*(.*?)</tr>",
        regex::escape(metric)
    );
    let Ok(re) = Regex::new(&pattern) else {
        return (None, None);
    };
    let Some(row) = re.captures(html).and_then(|c| c.get(1)) else {
        return (None, None);
    };
    let values: Vec<String> = SPAN
        .captures_iter(row.as_str())
        .filter(|c| {
            c.get(1)
                .is_some_and(|a| a.as_str().contains("xforms_input"))
        })
        .map(|c| clean(c.get(2).map_or("", |m| m.as_str())))
        .collect();
    let current = parse_number(values.first().map(String::as_str));
    let yoy = if values.len() >= 6 {
        parse_number(Some(&values[5]))
    } else if values.len() >= 3 {
        values[1..]
            .iter()
            .rev()
            .find_map(|item| parse_number(Some(item)).filter(|n| n.abs() < 10000.0))
    } else {
        None
    };
    (current, yoy)
}

/// `parse_preliminary_earnings_html`.
pub fn parse_preliminary_earnings_html(html: &str) -> Option<PreliminaryEarnings> {
    if blank(html) || !(html.contains("잠정") || html.contains("당해실적")) {
        return None;
    }
    if !["매출액", "영업이익", "당기순이익", "영업수익"]
        .iter()
        .any(|k| html.contains(k))
    {
        return None;
    }
    let unit = UNIT.captures(html).and_then(|c| c.get(1)).map(|m| {
        let text = py_strip(m.as_str());
        py_strip(text.split(',').next().unwrap_or_default()).to_string()
    });
    let rev_label = if html.contains("매출액") {
        "매출액"
    } else if html.contains("영업수익") {
        "영업수익"
    } else {
        "매출액"
    };
    let (revenue, rev_yoy) = metric_current_and_yoy(html, rev_label);
    let (op, op_yoy) = metric_current_and_yoy(html, "영업이익");
    let (net, net_yoy) = metric_current_and_yoy(html, "당기순이익");
    let map = label_value_map(html);
    let mut period_start = first_map(&map, &["당기실적"]);
    let mut period_end = None;
    if let Some(c) = PERIOD.captures(html) {
        period_start = c.get(1).map(|m| m.as_str().to_string());
        period_end = c.get(2).map(|m| m.as_str().to_string());
    }
    if revenue.is_none() && op.is_none() && net.is_none() {
        return None;
    }
    Some(PreliminaryEarnings {
        unit,
        revenue,
        operating_income: op,
        net_income: net,
        revenue_yoy_pct: rev_yoy,
        operating_income_yoy_pct: op_yoy,
        net_income_yoy_pct: net_yoy,
        period_start,
        period_end,
    })
}

/// `title_wants_supply_metrics`.
pub fn title_wants_supply_metrics(title: &str) -> bool {
    ["단일판매", "공급계약", "공급계약체결"]
        .iter()
        .any(|k| title.contains(k))
}

/// `title_wants_earnings_metrics`.
pub fn title_wants_earnings_metrics(title: &str) -> bool {
    [
        "잠정실적",
        "영업(잠정)실적",
        "연결재무제표기준영업",
        "연결재무제표기준영업(잠정)",
    ]
    .iter()
    .any(|k| title.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_formats_are_pythons() {
        assert_eq!(parse_number(Some(" 1,234 ")), Some(1234.0));
        assert_eq!(parse_number(Some("(3.5)")), Some(-3.5));
        assert_eq!(parse_number(Some("-")), None);
        assert_eq!(parse_number(Some("미해당")), None);
        assert_eq!(parse_number(Some("abc")), None);
        assert_eq!(fmt_krw(4_500_000_000.0), "45.0억원");
        assert_eq!(fmt_krw(1_234_567_890_123.0), "1.23조원");
        assert_eq!(fmt_krw(-25_000.0), "-2만원");
        assert_eq!(fmt_krw(1_234.0), "1,234원");
        assert_eq!(fmt_num(1_714_995.0), "1,714,995");
        assert_eq!(fmt_num(-1234.5), "-1,234.50");
        assert_eq!(fmt_signed_pct(130.0), "+130.00%");
        assert_eq!(fmt_signed_pct(-2.5), "-2.50%");
        assert_eq!(grouped(-1_000_000), "-1,000,000");
        assert_eq!(py_round_int(2.5), 2);
    }

    #[test]
    fn the_primary_file_is_the_receipts() {
        let files = vec![
            ("20260101000001.xml".to_string(), "본문".to_string()),
            ("audit_attachment.xml".to_string(), "첨부 ".repeat(500)),
            ("image.jpg".to_string(), "x".repeat(9_000)),
        ];
        assert_eq!(primary_document(&files, "20260101000001"), Some("본문"));
        let others = vec![
            ("a.xml".to_string(), "짧음".to_string()),
            ("b.htm".to_string(), "더 긴 본문".to_string()),
            ("c.xml".to_string(), "또 다른 본".to_string()),
        ];
        assert_eq!(
            primary_document(&others, "20260101000001"),
            Some("더 긴 본문")
        );
        assert_eq!(primary_document(&files[2..], "20260101000001"), None);
    }
}
