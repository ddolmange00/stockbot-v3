//! `consensus` — the KIS analysts' opinions `stock-filings kis-consensus` keeps (the union of
//! `FHKST663300C0` 종목투자의견 and `FHKST663400C0` 증권사별 투자의견, provider cache `source=kis`,
//! `opinions_<code>`: each row the KIS answer verbatim plus `first_seen_at_ns` and `source_tr`)
//! instead of the two calls of every analysis (`consensus_loader`, KRP:1368-1480;
//! `fetch_consensus_opinions`, `parse_consensus_opinions`, `build_consensus_snapshot`).
//!
//! * The raw rows, not `consensus.v1` TARGET rows: the snapshot needs the prior opinion, the
//!   opinion codes, the close and both divergences, which `consensus.v1` does not keep.
//! * Rows first seen by the cutoff, dated within [`WINDOW_DAYS`] of the cutoff's Seoul day; parsed
//!   as `parse_consensus_opinions` (a row needs its day, firm and opinion; `change` from the prior
//!   opinion's text; a 0 or blank target is none) and folded as `merge_consensus_opinions` (one per
//!   day · firm · opinion · target, the fuller row kept).
//! * The summary = `summarize_consensus_targets` (each firm's newest, targets of the
//!   [`RECENCY_DAYS`] window, `consensus_targets.v2`); the opinions newest first.
//! * **Basis** (O-26, 2026-11-04): a target is on the price basis of its day. Each opinion row
//!   states the close KIS quoted with it (`stck_prdy_clpr`, the session before its day — 98.5 %
//!   of 3,980 rows since 05-01 equal the lake's close of that session exactly); against the
//!   analysis D1 view's close of that session (the corporate-action ledger's factors folded back
//!   — the basis the price beside the target is on) the ratio is 1 unless a split, bonus issue,
//!   reverse split or rights offering moved the basis since. A firm's newest target off by more
//!   than [`BASIS_TOLERANCE`] is left out of the summary (`target_basis_moved_count`, its
//!   opinion `basis_moved_ratio`) — never re-based, never averaged with the other basis
//!   (183300: 5:2 split + bonus, targets of 05-06~05-26 at 5× the close). An opinion whose
//!   session the view does not hold (cut, before the window, no book) is kept unchecked
//!   (`target_basis_unchecked_count`).
//! * STALE when the newest opinion is more than [`FRESH_DAYS`] days old. The FnSpace fallback is
//!   dropped (lead 2026-10-18 §5-5: no document used it).
//! * `row_cap_reached` = false: the kept union grows past one call's hundred rows, and the
//!   collector does not record a capped answer (said in the report).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::py_compat::{PyDict, PyValue, py_sum};
use crate::time::date_label;

use super::{Evidence, Fail, Loaded, Outcome, Request, kst_day, revision};

/// The opinion TR.
pub const OPINION_TR: &str = "FHKST663300C0";
/// The by-securities TR.
pub const BYSEC_TR: &str = "FHKST663400C0";
/// The evidence source when nothing is read.
pub const SOURCE: &str = "FHKST663300C0+FHKST663400C0";
/// The window, days (`_CONSENSUS_LOOKBACK_DAYS`).
pub const WINDOW_DAYS: i32 = 365;
/// The targets' recency window (`CONSENSUS_TARGET_RECENCY_WINDOW_DAYS`).
pub const RECENCY_DAYS: i32 = 180;
/// The newest opinion older than this many days = STALE.
pub const FRESH_DAYS: i32 = 90;
/// The largest |view close ÷ stated close − 1| of a target on today's basis (module doc): KIS's
/// stated close equals the lake's exactly when nothing moved the basis; the widest gap measured
/// without a corporate action was 1.22 % (09-28 rows, 034020), the smallest basis move 1.57 %
/// (247540, a factor of 0.98425 on every row since 05-06).
pub const BASIS_TOLERANCE: f64 = 0.015;
/// The calendar days before an opinion's day its session may lie (a long KRX holiday).
const BASIS_LOOKBACK_DAYS: i32 = 10;

/// Whether an opinion's target is on the basis of the price it is compared with (module doc).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Basis {
    /// The view's close of its session equals the stated close within [`BASIS_TOLERANCE`].
    Same,
    /// The view's close ÷ the stated close — off by more than [`BASIS_TOLERANCE`].
    Moved(f64),
    /// No stated close, or no view close of its session.
    Unchecked,
}

/// One `ConsensusOpinion`.
#[derive(Clone, Debug, PartialEq)]
pub struct Opinion {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The firm.
    pub firm: String,
    /// Its opinion.
    pub opinion: String,
    /// NEW · MAINTAINED · CHANGED.
    pub change: &'static str,
    /// `invt_opnn_cls_code`.
    pub opinion_code: Option<String>,
    /// `rgbf_invt_opnn`.
    pub prior_opinion: Option<String>,
    /// `rgbf_invt_opnn_cls_code` (with a prior only).
    pub prior_opinion_code: Option<String>,
    /// `hts_goal_prc`, positive.
    pub target_price: Option<f64>,
    /// `stck_prdy_clpr`, positive.
    pub close_price: Option<f64>,
    /// `dprt`.
    pub divergence_pct: Option<f64>,
    /// `nday_dprt`.
    pub nday_divergence_pct: Option<f64>,
    /// The TR that first answered it.
    pub source_tr: Option<String>,
    /// Its target's price basis against the analysis view ([`basis_of`]).
    pub basis: Basis,
}

impl Opinion {
    fn filled(&self) -> usize {
        // `_filled_fields`: the to_dict values that are not None (date, firm, opinion, change
        // always are).
        4 + [
            self.opinion_code.is_some(),
            self.prior_opinion.is_some(),
            self.prior_opinion_code.is_some(),
            self.target_price.is_some(),
            self.close_price.is_some(),
            self.divergence_pct.is_some(),
            self.nday_divergence_pct.is_some(),
            self.source_tr.is_some(),
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }

    fn to_py(&self) -> PyValue {
        let s = |v: &Option<String>| v.as_deref().map_or(PyValue::Null, PyValue::from);
        let f = |v: Option<f64>| v.map_or(PyValue::Null, PyValue::Float);
        let mut d = PyDict::new();
        d.set("date", self.date.as_str());
        d.set("firm", self.firm.as_str());
        d.set("opinion", self.opinion.as_str());
        d.set("change", self.change);
        d.set("opinion_code", s(&self.opinion_code));
        d.set("prior_opinion", s(&self.prior_opinion));
        d.set("prior_opinion_code", s(&self.prior_opinion_code));
        d.set("target_price", f(self.target_price));
        d.set("close_price", f(self.close_price));
        d.set("divergence_pct", f(self.divergence_pct));
        d.set("nday_divergence_pct", f(self.nday_divergence_pct));
        d.set("source_tr", s(&self.source_tr));
        if let Basis::Moved(ratio) = self.basis {
            d.set("basis_moved_ratio", PyValue::Float(ratio));
        }
        PyValue::Dict(d)
    }
}

/// `o`'s basis against `closes` — the analysis D1 view's closes by session (`Date32`): its stated
/// close against the view's close of the last session before its day, within
/// [`BASIS_LOOKBACK_DAYS`] (module doc).
pub fn basis_of(o: &Opinion, closes: Option<&BTreeMap<i32, f64>>) -> Basis {
    let (Some(stated), Some(closes), Some(day)) =
        (o.close_price, closes, crate::time::parse_date(&o.date).ok())
    else {
        return Basis::Unchecked;
    };
    match closes.range(..day).next_back() {
        Some((session, view)) if day - session <= BASIS_LOOKBACK_DAYS && *view > 0.0 => {
            let ratio = view / stated;
            if (ratio - 1.0).abs() > BASIS_TOLERANCE {
                Basis::Moved(ratio)
            } else {
                Basis::Same
            }
        }
        _ => Basis::Unchecked,
    }
}

fn text(v: &Value) -> Option<String> {
    let t = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Null | Value::Bool(false) => String::new(),
        other => other.to_string(),
    };
    (!t.is_empty()).then_some(t)
}

fn number(v: &Value) -> Option<f64> {
    let t = match v {
        Value::String(s) => s.replace(',', "").trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    t.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn iso_date(v: &Value) -> Option<String> {
    let digits: String = text(v)?.chars().filter(char::is_ascii_digit).collect();
    (digits.len() >= 8)
        .then(|| format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]))
        // A day that is no civil date is no row (the contract refuses it).
        .filter(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok())
}

/// One kept row as `parse_consensus_opinions` reads it; `None` without its day, firm or opinion.
pub fn parse(row: &Value) -> Option<Opinion> {
    let date = iso_date(&row["stck_bsop_date"])?;
    let firm = text(&row["mbcr_name"])?;
    let opinion = text(&row["invt_opnn"])?;
    let prior = text(&row["rgbf_invt_opnn"]);
    let change = match &prior {
        None => "NEW",
        Some(p) if *p == opinion => "MAINTAINED",
        Some(_) => "CHANGED",
    };
    Some(Opinion {
        date,
        firm,
        change,
        opinion_code: text(&row["invt_opnn_cls_code"]),
        prior_opinion_code: prior
            .as_ref()
            .and_then(|_| text(&row["rgbf_invt_opnn_cls_code"])),
        prior_opinion: prior,
        opinion,
        target_price: number(&row["hts_goal_prc"]).filter(|v| *v > 0.0),
        close_price: number(&row["stck_prdy_clpr"]).filter(|v| *v > 0.0),
        divergence_pct: number(&row["dprt"]),
        nday_divergence_pct: number(&row["nday_dprt"]),
        source_tr: text(&row["source_tr"]),
        basis: Basis::Unchecked,
    })
}

/// `merge_consensus_opinions`: one per (day, firm, opinion, target), the fuller row kept; by
/// (day, firm) ascending.
pub fn merge(opinions: Vec<Opinion>) -> Vec<Opinion> {
    let mut best: Vec<Opinion> = Vec::new();
    let mut at: BTreeMap<(String, String, String, Option<u64>), usize> = BTreeMap::new();
    for item in opinions {
        let key = (
            item.date.clone(),
            item.firm.clone(),
            item.opinion.clone(),
            item.target_price.map(f64::to_bits),
        );
        match at.get(&key) {
            Some(&i) => {
                if item.filled() > best[i].filled() {
                    best[i] = item;
                }
            }
            None => {
                at.insert(key, best.len());
                best.push(item);
            }
        }
    }
    best.sort_by(|a, b| (&a.date, &a.firm).cmp(&(&b.date, &b.firm)));
    best
}

/// `summarize_consensus_targets` + `build_consensus_snapshot` over `ordered` (newest first, all
/// on or before `window_end`).
fn snapshot(
    request: &Request,
    ordered: &[Opinion],
    rev: &str,
    window_start: &str,
    window_end: &str,
    sources: &[&str],
) -> PyValue {
    let mut latest_by_firm: Vec<&Opinion> = Vec::new();
    let mut firms: BTreeSet<&str> = BTreeSet::new();
    for item in ordered {
        if firms.insert(item.firm.as_str()) {
            latest_by_firm.push(item);
        }
    }
    // A firm's newest target on another price basis is not averaged with the rest (module doc).
    let moved = latest_by_firm
        .iter()
        .filter(|o| o.target_price.is_some() && matches!(o.basis, Basis::Moved(_)))
        .count();
    let unchecked = latest_by_firm
        .iter()
        .filter(|o| o.target_price.is_some() && o.basis == Basis::Unchecked)
        .count();
    let mut dated_targets: Vec<&Opinion> = latest_by_firm
        .iter()
        .copied()
        .filter(|o| o.target_price.is_some() && !matches!(o.basis, Basis::Moved(_)))
        .collect();
    dated_targets.sort_by(|a, b| a.date.cmp(&b.date));
    let end_day = crate::time::parse_date(window_end).unwrap_or(i32::MIN);
    let cutoff = date_label(end_day - RECENCY_DAYS);
    let fresh: Vec<&Opinion> = dated_targets
        .iter()
        .copied()
        .filter(|o| o.date >= cutoff)
        .collect();
    let adopted = if fresh.is_empty() {
        &dated_targets
    } else {
        &fresh
    };
    let mut prices: Vec<f64> = fresh.iter().filter_map(|o| o.target_price).collect();
    prices.sort_by(f64::total_cmp);
    let median = (!prices.is_empty()).then(|| {
        let mid = prices.len() / 2;
        if prices.len() % 2 == 1 {
            prices[mid]
        } else {
            (prices[mid - 1] + prices[mid]) / 2.0
        }
    });
    let avg = (!prices.is_empty()).then(|| py_sum(&prices) / prices.len() as f64);
    let history: BTreeSet<&str> = ordered
        .iter()
        .filter(|o| o.target_price.is_some())
        .map(|o| o.firm.as_str())
        .collect();
    let f = |v: Option<f64>| v.map_or(PyValue::Null, PyValue::Float);
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev);
    d.set("window_start", window_start);
    d.set("window_end", window_end);
    d.set(
        "opinions",
        PyValue::List(ordered.iter().map(Opinion::to_py).collect()),
    );
    d.set("sources", PyValue::str_list(sources));
    d.set("latest_date", ordered[0].date.as_str());
    d.set("firm_count", latest_by_firm.len() as i64);
    d.set("target_price_sample", prices.len() as i64);
    d.set("target_price_avg", f(avg));
    d.set("target_price_median", f(median));
    d.set("target_price_high", f(prices.last().copied()));
    d.set("target_price_low", f(prices.first().copied()));
    d.set(
        "changed_count",
        latest_by_firm
            .iter()
            .filter(|o| o.change == "CHANGED")
            .count() as i64,
    );
    d.set("row_cap_reached", false);
    d.set("target_firm_count", dated_targets.len() as i64);
    d.set(
        "target_latest_date",
        adopted
            .last()
            .map_or(PyValue::Null, |o| PyValue::from(o.date.as_str())),
    );
    d.set(
        "target_oldest_date",
        adopted
            .first()
            .map_or(PyValue::Null, |o| PyValue::from(o.date.as_str())),
    );
    d.set("targets_stale", fresh.is_empty());
    d.set("recency_window_days", i64::from(RECENCY_DAYS));
    d.set("recommendations", PyValue::List(Vec::new()));
    d.set("aggregate_opinion_score", PyValue::Null);
    d.set("adopted_target_firm_count", fresh.len() as i64);
    d.set("history_target_firm_count", history.len() as i64);
    d.set("target_basis_moved_count", moved as i64);
    d.set("target_basis_unchecked_count", unchecked as i64);
    d.set("target_summary_revision", "consensus_targets.v3");
    PyValue::Dict(d)
}

/// The section from the kept rows `rows` (module doc), no view to check the basis against.
pub fn from_rows(request: &Request, rows: &[Value]) -> Outcome {
    from_rows_on(request, rows, None)
}

/// The section from the kept rows `rows`, each target's basis checked against `closes` — the
/// analysis D1 view's closes of the symbol by session (module doc).
pub fn from_rows_on(
    request: &Request,
    rows: &[Value],
    closes: Option<&BTreeMap<i32, f64>>,
) -> Outcome {
    let end_day = kst_day(request);
    let (window_start, window_end) = (date_label(end_day - WINDOW_DAYS), date_label(end_day));
    let seen: Vec<Opinion> = rows
        .iter()
        .filter(|r| {
            r["first_seen_at_ns"]
                .as_i64()
                .is_some_and(|ns| ns <= request.cutoff_ns)
        })
        .filter_map(parse)
        .filter(|o| o.date >= window_start && o.date <= window_end)
        .collect();
    let mut merged = merge(seen);
    for o in &mut merged {
        o.basis = basis_of(o, closes);
    }
    if merged.is_empty() {
        return Err(Fail::Empty(
            "KIS 공식 투자의견 최근 1년 데이터 없음(kis-consensus 보관 의견 — 컷오프까지 본 것)"
                .to_string(),
        ));
    }
    let mut sources: Vec<&str> = Vec::new();
    for tr in [OPINION_TR, BYSEC_TR] {
        if merged.iter().any(|o| o.source_tr.as_deref() == Some(tr)) {
            sources.push(tr);
        }
    }
    if sources.is_empty() {
        sources.push(OPINION_TR);
    }
    let last = &merged[merged.len() - 1];
    let repr =
        |v: Option<f64>| v.map_or_else(|| "None".to_string(), |v| PyValue::Float(v).py_str());
    let rev = revision(
        "kis_consensus_",
        &format!(
            "{}|{}|{}|{}|{}|{}|{}",
            request.symbol,
            window_start.replace('-', ""),
            window_end.replace('-', ""),
            merged.len(),
            last.date,
            last.firm,
            repr(last.target_price)
        ),
    );
    let mut ordered = merged.clone();
    ordered.sort_by(|a, b| b.date.cmp(&a.date));
    let payload = snapshot(
        request,
        &ordered,
        &rev,
        &window_start,
        &window_end,
        &sources,
    );
    let latest = crate::time::parse_date(&ordered[0].date).unwrap_or(end_day);
    let gap = end_day - latest;
    let evidence = Evidence::usable(
        "consensus",
        &sources.join("+"),
        rev.clone(),
        vec![rev],
        &request.pit_cutoff,
        gap > FRESH_DAYS,
        Some(1.0),
        (gap > FRESH_DAYS).then(|| {
            format!(
                "최신 투자의견 {} (기준일 대비 {gap}일 경과)",
                ordered[0].date
            )
        }),
    );
    Ok(Loaded { evidence, payload })
}

/// `consensus` of `request` (module doc).
pub fn load(request: &Request, batch: &super::Batch) -> Outcome {
    let held = batch
        .opinions
        .as_ref()
        .map_err(|_| Fail::Broken("LakeReadError".to_string()))?;
    match held.get(&request.symbol) {
        Some(Ok(rows)) => {
            let closes = batch
                .book
                .as_ref()
                .ok()
                .map(|book| book.closes(&request.symbol))
                .filter(|closes| !closes.is_empty());
            from_rows_on(request, rows, closes.as_ref())
        }
        Some(Err(_)) => Err(Fail::Broken("InvalidCachedRecord".to_string())),
        None => Err(Fail::Empty(format!(
            "KIS 투자의견 미수집(provider_cache kis opinions_{} 없음 — stock-filings kis-consensus)",
            request.symbol
        ))),
    }
}

/// A symbol's kept opinion rows, or why its record does not read.
pub type Kept = std::result::Result<Vec<Value>, String>;

/// The kept opinions of `symbols` (the provider cache's `opinions_<code>` records, one read of each
/// partition for the batch): absent = not collected.
///
/// # Errors
///
/// The cache cannot be read.
pub fn read_batch(
    analysis: &std::path::Path,
    symbols: &[String],
) -> crate::error::Result<std::collections::HashMap<String, Kept>> {
    let keys: Vec<String> = symbols.iter().map(|s| format!("opinions_{s}")).collect();
    let found = crate::provider_cache::get(analysis, "kis", &keys)?;
    Ok(symbols
        .iter()
        .filter_map(|symbol| {
            let row = found.get(&format!("opinions_{symbol}"))?;
            let kept = serde_json::from_str::<Value>(&row.record)
                .map(|record| record["rows"].as_array().cloned().unwrap_or_default())
                .map_err(|_| "InvalidCachedRecord".to_string());
            Some((symbol.clone(), kept))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opinions_fold_and_summarize_as_the_python_contract() {
        // 2026-10-15T23:00Z = 2026-10-16 KST.
        let request = Request::new("005930", 1_792_105_200_000_000_000);
        let rows = vec![
            serde_json::json!({"stck_bsop_date": "20261010", "mbcr_name": "삼성", "invt_opnn": "BUY",
                "rgbf_invt_opnn": "BUY", "hts_goal_prc": "100000", "first_seen_at_ns": 1, "source_tr": "FHKST663300C0"}),
            serde_json::json!({"stck_bsop_date": "20261010", "mbcr_name": "삼성", "invt_opnn": "BUY",
                "rgbf_invt_opnn": "BUY", "hts_goal_prc": "100000", "nday_dprt": "-3.1",
                "first_seen_at_ns": 2, "source_tr": "FHKST663400C0"}),
            serde_json::json!({"stck_bsop_date": "20260901", "mbcr_name": "NH", "invt_opnn": "HOLD",
                "rgbf_invt_opnn": "BUY", "hts_goal_prc": "0", "first_seen_at_ns": 3}),
            serde_json::json!({"stck_bsop_date": "20250101", "mbcr_name": "KB", "invt_opnn": "BUY",
                "hts_goal_prc": "90000", "first_seen_at_ns": 4}),
            serde_json::json!({"stck_bsop_date": "20261014", "mbcr_name": "미래", "invt_opnn": "BUY",
                "hts_goal_prc": "120000", "first_seen_at_ns": i64::MAX}),
        ];
        let done = from_rows(&request, &rows).expect("consensus");
        let d = done.payload.as_dict().expect("dict");
        let opinions = d
            .get("opinions")
            .and_then(PyValue::as_list)
            .expect("opinions");
        assert_eq!(opinions.len(), 2, "folded, windowed, seen by the cutoff");
        let first = opinions[0].as_dict().expect("first");
        assert_eq!(
            first.get("nday_divergence_pct"),
            Some(&PyValue::Float(-3.1)),
            "the fuller row"
        );
        assert_eq!(
            first.get("change").and_then(PyValue::as_str),
            Some("MAINTAINED")
        );
        assert_eq!(d.get("firm_count"), Some(&PyValue::Int(2)));
        assert_eq!(d.get("target_price_avg"), Some(&PyValue::Float(100_000.0)));
        assert_eq!(d.get("changed_count"), Some(&PyValue::Int(1)));
        // The kept rows' first-answering TRs (the fuller 삼성 row came from the by-securities TR).
        assert_eq!(done.evidence.source, "FHKST663400C0");
    }

    /// O-26 (2026-11-04, variant scan): a firm's newest target stated on another price basis —
    /// its stated close against the view's close of the same session off by more than the
    /// tolerance (183300: 5:2 split + bonus issue after the targets) — is left out of the
    /// summary and named; one whose session the view does not hold is kept unchecked; the rest
    /// (267260's −48 %: no corporate action, the stated close = the lake's) stand as they are.
    #[test]
    fn a_target_on_another_price_basis_is_left_out_of_the_summary_and_named() {
        // 2026-11-03T23:00Z = 2026-11-04 KST.
        let request = Request::new("183300", 1_793_746_800_000_000_000);
        let day = |t: &str| crate::time::parse_date(t).expect("a date");
        let row = |date: &str, firm: &str, target: &str, close: &str, seen: i64| {
            serde_json::json!({"stck_bsop_date": date, "mbcr_name": firm, "invt_opnn": "BUY",
                "hts_goal_prc": target, "stck_prdy_clpr": close, "first_seen_at_ns": seen})
        };
        let rows = vec![
            // Before the split: KIS stated 90,200; the view (on today's basis) has 36,146.
            row("20260526", "KB", "220000", "90200", 1),
            // After it: the stated close is the view's.
            row("20260915", "NH", "30000", "22100", 2),
            row("20261020", "삼성", "26000", "21000", 3),
            // A session the view does not hold (before its window): unchecked, kept.
            row("20260107", "미래", "28000", "20000", 4),
        ];
        let closes: BTreeMap<i32, f64> = [
            (day("2026-05-25"), 36_146.0),
            (day("2026-09-14"), 22_100.0),
            (day("2026-10-17"), 21_150.0),
        ]
        .into_iter()
        .collect();
        let done = from_rows_on(&request, &rows, Some(&closes)).expect("consensus");
        let d = done.payload.as_dict().expect("dict");
        assert_eq!(d.get("target_basis_moved_count"), Some(&PyValue::Int(1)));
        assert_eq!(
            d.get("target_basis_unchecked_count"),
            Some(&PyValue::Int(1))
        );
        // NH 30,000 · 삼성 26,000 (within 0.71 %) — KB's 220,000 is out (미래 is past the 180-day
        // recency window, its target unchecked and not adopted).
        assert_eq!(d.get("target_price_sample"), Some(&PyValue::Int(2)));
        assert_eq!(d.get("target_price_high"), Some(&PyValue::Float(30_000.0)));
        assert_eq!(
            d.get("target_summary_revision").and_then(PyValue::as_str),
            Some("consensus_targets.v3")
        );
        let opinions = d
            .get("opinions")
            .and_then(PyValue::as_list)
            .expect("opinions");
        let kb = opinions
            .iter()
            .filter_map(PyValue::as_dict)
            .find(|o| o.get("firm").and_then(PyValue::as_str) == Some("KB"))
            .expect("KB stays listed");
        match kb.get("basis_moved_ratio") {
            Some(PyValue::Float(r)) => assert!((r - 36_146.0 / 90_200.0).abs() < 1e-12),
            other => panic!("{other:?}"),
        }
        assert!(opinions.iter().filter_map(PyValue::as_dict).all(|o| {
            o.get("firm").and_then(PyValue::as_str) == Some("KB")
                || o.get("basis_moved_ratio").is_none()
        }));
        // No view at all: every target unchecked, nothing left out.
        let none = from_rows(&request, &rows).expect("consensus");
        let d = none.payload.as_dict().expect("dict");
        assert_eq!(d.get("target_basis_moved_count"), Some(&PyValue::Int(0)));
        assert_eq!(
            d.get("target_basis_unchecked_count"),
            Some(&PyValue::Int(4))
        );
    }
}
