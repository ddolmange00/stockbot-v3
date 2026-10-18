//! `short_flow` and `short_interest` (section `short`).
//!
//! **Short flow** — the KIS daily short-sale (`FHPST04830000`) and stock-loan (`HHPST074500C0`)
//! rows the open-data job keeps as features (`kr_ssts`, `kr_loan` — `kis_symbol_observe`; a loan
//! row only from 07:00 KST the next day) instead of the two calls of every analysis
//! (`short_flow_loader`, KRP:1550-1598):
//!
//! * The window = the [`FLOW_DAYS`] calendar days to the cutoff's Seoul day (the Python's
//!   `_SHORT_FLOW_LOOKBACK_DAYS`; one KIS call held about a hundred rows of it), rows received by the
//!   cutoff, mapped field for field as `parse_short_sale_rows` / `parse_loan_balances` map the KIS
//!   answer (a sale row needs its quantity or its ratio, a loan row its balance).
//! * The lake holds what the daily job and the install's one-off backfill wrote: a shorter
//!   history is said (`blank_reason`), never padded. STALE when the newest row of both is more
//!   than [`FLOW_FRESH_DAYS`] days before the cutoff's day (the collection stopped).
//!
//! **Short interest** (KRX 공매도 순보유잔고) — lead decision 2026-10-18 (KR map §5-1 (a)): KRX's
//! balance ledger came from a person's manual MDC download (`data/inbox/krx_mdc/short_balance/`
//! → `state/krx_supply_short/short_balance/KR_short_balance_<공표일>.json`) and stopped at
//! [`LEDGER_LAST_DAY`]; automated KRX MDC collection is barred by its terms (terms ledger A6), so a
//! cutoff after that day is UNSUPPORTED with [`STOPPED_CODE`] (the desk drops the block on it).
//! An earlier cutoff reads the preserved ledger as the Python provider read it
//! (`KrxShortBalanceProvider`: the last [`LEDGER_FILES`] publications on or before the cutoff's
//! day, imported by the cutoff, a later file's day replacing an earlier's; `compute_short_signal`
//! over the series; STALE beyond five calendar days).

use std::collections::BTreeMap;
use std::path::Path;

use crate::py_compat::{PyDict, PyValue};
use crate::time::{date_label, parse_date};

use super::{Evidence, Fail, Health, Loaded, Outcome, Request, kst_day, revision};

/// The short-flow evidence source (the Python's, its two TRs).
pub const FLOW_SOURCE: &str = "FHPST04830000+HHPST074500C0";
/// The short-interest evidence source.
pub const INTEREST_SOURCE: &str = "krx_short_interest";
/// The short-sale TR.
pub const SALE_TR: &str = "FHPST04830000";
/// The stock-loan TR.
pub const LOAN_TR: &str = "HHPST074500C0";
/// Calendar days of the flow window.
pub const FLOW_DAYS: i32 = 180;
/// A flow whose newest row is older than this many days before the cutoff's day is STALE.
pub const FLOW_FRESH_DAYS: i32 = 7;
/// The ledger's last publication day.
pub const LEDGER_LAST_DAY: &str = "2026-09-02";
/// The cause code of a cutoff after it.
pub const STOPPED_CODE: &str = "KRX_SHORT_BALANCE_COLLECTION_STOPPED";
/// Why (the evidence's `blank_reason`).
pub const STOPPED_REASON: &str = "KRX 공매도 순보유잔고 수집 중단 2026-09-02 — KRX MDC 자동 수집은 약관상 금지(A6), 사람 손 CSV 만 가능·대체 정본 없음(KIS·Open API 미제공) — 재개는 정민님 결정 항목";
/// Publications the ledger reader takes (`_LEDGER_LOOKBACK_FILES`).
pub const LEDGER_FILES: usize = 15;
/// The ledger directory under the state root.
pub const LEDGER_DIR: &str = "krx_supply_short/short_balance";
/// The ledger file version (`_LEDGER_VERSION`).
pub const LEDGER_VERSION: i64 = 1;
/// The ratio's lookback (`ShortInterestParams.lookback_days`).
pub const LOOKBACK: usize = 5;
/// The cover and surge thresholds.
pub const THRESHOLD: f64 = 0.30;

fn non_negative(v: Option<f64>) -> Option<f64> {
    v.filter(|v| *v >= 0.0)
}

fn positive(v: Option<f64>) -> Option<f64> {
    v.filter(|v| *v > 0.0)
}

fn yyyymmdd(day: i32) -> String {
    date_label(day).replace('-', "")
}

/// A day's sale row (`parse_short_sale_rows`); `None` without its quantity and ratio.
pub fn sale_row(date: &str, cells: &BTreeMap<String, Option<f64>>) -> Option<PyValue> {
    let get = |k: &str| cells.get(k).copied().flatten();
    let short_qty = non_negative(get("ssts_cntg_qty"));
    let ratio = non_negative(get("ssts_vol_rlim"));
    if short_qty.is_none() && ratio.is_none() {
        return None;
    }
    let f = |v: Option<f64>| v.map_or(PyValue::Null, PyValue::Float);
    let mut d = PyDict::new();
    d.set("date", date);
    d.set("close", f(positive(get("stck_clpr"))));
    d.set("short_qty", f(short_qty));
    d.set("short_value", f(non_negative(get("ssts_tr_pbmn"))));
    d.set("short_volume_ratio_pct", f(ratio));
    d.set(
        "short_value_ratio_pct",
        f(non_negative(get("ssts_tr_pbmn_rlim"))),
    );
    d.set("short_avg_price", f(positive(get("avrg_prc"))));
    d.set(
        "accum_short_qty",
        f(non_negative(get("acml_ssts_cntg_qty"))),
    );
    d.set(
        "accum_short_ratio_pct",
        f(non_negative(get("acml_ssts_cntg_qty_rlim"))),
    );
    d.set("volume", f(non_negative(get("acml_vol"))));
    d.set("trade_value", f(non_negative(get("acml_tr_pbmn"))));
    Some(PyValue::Dict(d))
}

/// A day's loan row (`parse_loan_balances`) and its balance; `None` without a balance.
pub fn loan_row(date: &str, cells: &BTreeMap<String, Option<f64>>) -> Option<(PyValue, f64)> {
    let get = |k: &str| cells.get(k).copied().flatten();
    let balance = non_negative(get("rmnd_stcn"))?;
    let f = |v: Option<f64>| v.map_or(PyValue::Null, PyValue::Float);
    let mut d = PyDict::new();
    d.set("date", date);
    d.set("new_qty", f(non_negative(get("new_stcn"))));
    d.set("redeem_qty", f(non_negative(get("rdmp_stcn"))));
    d.set("balance_qty", balance);
    d.set("balance_change_qty", f(get("prdy_rmnd_vrss")));
    d.set("balance_value", f(non_negative(get("rmnd_amt"))));
    d.set("close", f(positive(get("stck_prpr"))));
    Some((PyValue::Dict(d), balance))
}

/// The short-flow section from the two sets' rows by day (module doc).
pub fn flow_from(
    request: &Request,
    sales: &BTreeMap<i32, BTreeMap<String, Option<f64>>>,
    loans: &BTreeMap<i32, BTreeMap<String, Option<f64>>>,
) -> Outcome {
    let end = kst_day(request);
    let start = end - FLOW_DAYS;
    let in_window = |day: &i32| *day >= start && *day <= end;
    let sale_rows: Vec<(i32, PyValue)> = sales
        .iter()
        .filter(|(d, _)| in_window(d))
        .filter_map(|(d, cells)| sale_row(&date_label(*d), cells).map(|r| (*d, r)))
        .collect();
    let loan_rows: Vec<(i32, PyValue, f64)> = loans
        .iter()
        .filter(|(d, _)| in_window(d))
        .filter_map(|(d, cells)| loan_row(&date_label(*d), cells).map(|(r, b)| (*d, r, b)))
        .collect();
    if sale_rows.is_empty() && loan_rows.is_empty() {
        return Err(Fail::Empty(format!(
            "features kr_ssts·kr_loan 에 컷오프 전 {FLOW_DAYS}일({}~{}) 행 없음",
            date_label(start),
            date_label(end)
        )));
    }
    let mut sources: Vec<&str> = Vec::new();
    if !sale_rows.is_empty() {
        sources.push(SALE_TR);
    }
    if !loan_rows.is_empty() {
        sources.push(LOAN_TR);
    }
    let rev = revision(
        "kis_short_flow_",
        &format!(
            "{}|{}|{}|{}|{}|{}|{}",
            request.symbol,
            yyyymmdd(start),
            yyyymmdd(end),
            sale_rows.len(),
            loan_rows.len(),
            sale_rows
                .last()
                .map(|(d, _)| date_label(*d))
                .unwrap_or_default(),
            loan_rows
                .last()
                .map(|(_, _, b)| PyValue::Float(*b).py_str())
                .unwrap_or_default()
        ),
    );
    let mut notes: Vec<String> = Vec::new();
    if loan_rows.is_empty() {
        notes.push("features kr_loan 행 없음 — 공매도 거래만 수록".to_string());
    }
    let first = sale_rows
        .first()
        .map(|r| r.0)
        .into_iter()
        .chain(loan_rows.first().map(|r| r.0))
        .min()
        .unwrap_or(end);
    let newest = sale_rows
        .last()
        .map(|r| r.0)
        .into_iter()
        .chain(loan_rows.last().map(|r| r.0))
        .max()
        .unwrap_or(end);
    // A window the lake does not reach back over: said, not padded (a week of slack).
    if first > start + 7 {
        notes.push(format!(
            "lake 깊이 {}~ — 창 {FLOW_DAYS}일({}~) 중 앞 구간 미적재",
            date_label(first),
            date_label(start)
        ));
    }
    let stale = end - newest > FLOW_FRESH_DAYS;
    if stale {
        notes.push(format!(
            "최신 행 {} (기준일 대비 {}일 경과 — 수집 정체)",
            date_label(newest),
            end - newest
        ));
    }
    let evidence = Evidence::usable(
        "short_flow",
        &sources.join("+"),
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        stale,
        Some(1.0),
        (!notes.is_empty()).then(|| notes.join(" · ")),
    );
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set(
        "sale_rows",
        PyValue::List(sale_rows.into_iter().map(|(_, r)| r).collect()),
    );
    d.set(
        "loan_rows",
        PyValue::List(loan_rows.into_iter().map(|(_, r, _)| r).collect()),
    );
    d.set("sources", PyValue::str_list(&sources));
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

/// `short_flow` of `request` (module doc).
pub fn flow(lakes: super::Lakes<'_>, request: &Request) -> Outcome {
    let Some(id) = super::lake::instrument_id(lakes.canonical, &request.symbol, request.cutoff_ns)?
    else {
        return Err(Fail::Unavailable(format!(
            "KR 심볼 마스터에 {} 시점의 {} 행 없음 — kr_ssts·kr_loan 을 연결할 수 없음",
            request.pit_cutoff, request.symbol
        )));
    };
    let end = kst_day(request);
    let read = |set: &str| {
        super::lake::facts(
            lakes.features,
            set,
            &id,
            request.cutoff_ns,
            end - FLOW_DAYS,
            end,
        )
    };
    let sales = super::lake::by_day(read("kr_ssts")?);
    let loans = super::lake::by_day(read("kr_loan")?);
    flow_from(request, &sales, &loans)
}

// ── short interest ──────────────────────────────────────────────────────────────────────────

/// One balance day (`ShortBalanceDay`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BalanceDay {
    /// `Date32`.
    pub day: i32,
    /// 공매도잔고 / 상장주식수, %.
    pub ratio_pct: f64,
    /// 공매도잔고 수량 (`None` = not stated).
    pub balance_qty: Option<f64>,
}

/// What `compute_short_signal` measures of a balance series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    /// The newest ratio, %.
    pub ratio_pct: f64,
    /// `(current − prior) / prior` against [`LOOKBACK`] observations back (`None` = too few, or no
    /// positive prior).
    pub rel_change: Option<f64>,
    /// The cover half-signal (`−rel_change ≥` [`THRESHOLD`]).
    pub cover: bool,
    /// The surge tag (`rel_change ≥` [`THRESHOLD`]).
    pub surge: bool,
    /// The newest balance quantity.
    pub balance_qty: Option<f64>,
    /// The newest day (`Date32`).
    pub day: i32,
}

/// `compute_short_signal` (lookback [`LOOKBACK`], thresholds [`THRESHOLD`]); `None` when the
/// newest ratio is not finite and non-negative.
pub fn signal(days: &[BalanceDay]) -> Option<Signal> {
    let latest = days.last()?;
    // The contract's ratio is finite and non-negative, a quantity non-negative when stated.
    let current = Some(latest.ratio_pct).filter(|v| v.is_finite() && *v >= 0.0)?;
    let base = Signal {
        ratio_pct: current,
        rel_change: None,
        cover: false,
        surge: false,
        balance_qty: latest.balance_qty.filter(|v| v.is_finite() && *v >= 0.0),
        day: latest.day,
    };
    if days.len() < LOOKBACK + 1 {
        return Some(base);
    }
    let prior = days[days.len() - 1 - LOOKBACK].ratio_pct;
    if !prior.is_finite() || prior <= 0.0 {
        return Some(base);
    }
    let rel = (current - prior) / prior;
    Some(Signal {
        rel_change: Some(rel),
        cover: -rel >= THRESHOLD,
        surge: rel >= THRESHOLD,
        ..base
    })
}

/// The ledger series of `symbol` at the cutoff (module doc), ascending.
///
/// # Errors
///
/// The ledger directory cannot be listed.
pub fn ledger_days(
    state: &Path,
    symbol: &str,
    request: &Request,
) -> std::io::Result<Vec<BalanceDay>> {
    let dir = state.join(LEDGER_DIR);
    let day = kst_day(request);
    let mut files: Vec<(i32, std::path::PathBuf)> = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let path = entry?.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if let Some(d) = name
                    .strip_prefix("KR_short_balance_")
                    .and_then(|s| s.strip_suffix(".json"))
                    .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|s| parse_date(&format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..])).ok())
                    && d <= day
                {
                    files.push((d, path));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    files.sort();
    let skip = files.len().saturating_sub(LEDGER_FILES);
    let mut merged: BTreeMap<i32, BalanceDay> = BTreeMap::new();
    for (_, path) in &files[skip..] {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if doc["version"].as_i64() != Some(LEDGER_VERSION) {
            continue;
        }
        let imported = doc["imported_at_utc"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .and_then(|t| t.timestamp_nanos_opt());
        if imported.is_none_or(|ns| ns > request.cutoff_ns) {
            continue;
        }
        for row in doc["bars"][symbol].as_array().into_iter().flatten() {
            let Some(d) = row["date"]
                .as_str()
                .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| parse_date(&format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..])).ok())
            else {
                continue;
            };
            let Some(ratio) = row["short_ratio_pct"].as_f64() else {
                continue;
            };
            merged.insert(
                d,
                BalanceDay {
                    day: d,
                    ratio_pct: ratio,
                    balance_qty: row["balance_qty"].as_f64(),
                },
            );
        }
    }
    Ok(merged.into_values().collect())
}

/// The STOPPED evidence (module doc).
pub fn stopped() -> Evidence {
    Evidence {
        error_code: Some(STOPPED_CODE.to_string()),
        ..Evidence::unsupported("short", STOPPED_REASON)
    }
}

/// `short_interest` of `request` (module doc).
pub fn interest(lakes: super::Lakes<'_>, request: &Request) -> Outcome {
    let last = parse_date(LEDGER_LAST_DAY).unwrap_or(i32::MAX);
    if kst_day(request) > last {
        return Err(Fail::Unavailable(STOPPED_REASON.to_string()));
    }
    let days = ledger_days(lakes.state, &request.symbol, request)
        .map_err(|_| Fail::Broken("LedgerReadError".to_string()))?;
    interest_from(request, &days)
}

/// `short_interest` of `request` from its ledger series `days` (ascending) — no I/O.
pub fn interest_from(request: &Request, days: &[BalanceDay]) -> Outcome {
    let Some(Signal {
        ratio_pct: ratio,
        rel_change: rel,
        cover,
        surge,
        balance_qty: qty,
        day: data_day,
    }) = signal(days)
    else {
        return Err(Fail::Empty(
            "KRX 공매도 잔고 조회 결과 유효 데이터 없음".to_string(),
        ));
    };
    let repr =
        |v: Option<f64>| v.map_or_else(|| "None".to_string(), |v| PyValue::Float(v).py_str());
    let rev = revision(
        "krx_short_",
        &format!(
            "{}|{}|{}|{}",
            request.symbol,
            yyyymmdd(data_day),
            PyValue::Float(ratio).py_str(),
            repr(qty)
        ),
    );
    let gap = kst_day(request) - data_day;
    let evidence = Evidence::usable(
        "short",
        INTEREST_SOURCE,
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        gap > 5,
        Some(1.0),
        None,
    );
    let mut d = PyDict::new();
    d.set("data_date", date_label(data_day));
    d.set("observed_at", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("short_ratio_pct", ratio);
    d.set("balance_qty", qty.map_or(PyValue::Null, PyValue::Float));
    d.set(
        "rel_change_pct",
        rel.map_or(PyValue::Null, |r| PyValue::Float(r * 100.0)),
    );
    d.set("cover_signal", cover);
    d.set("surge_risk", surge);
    d.set("ratio_denominator_qty", PyValue::Null);
    d.set("ratio_denominator_date", PyValue::Null);
    d.set("ratio_denominator_basis", PyValue::Null);
    d.set("change_basis", PyValue::Null);
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

/// The `short` section's evidence and payload, the stopped ledger's cause code attached.
pub fn interest_section(lakes: super::Lakes<'_>, request: &Request) -> (Evidence, Option<PyValue>) {
    match interest(lakes, request) {
        Ok(loaded) => (loaded.evidence, Some(loaded.payload)),
        Err(Fail::Unavailable(why)) if why == STOPPED_REASON => (stopped(), None),
        Err(fail) => (fail.evidence("short", INTEREST_SOURCE), None),
    }
}

/// Whether `evidence` is the stopped ledger's.
pub fn is_stopped(evidence: &Evidence) -> bool {
    evidence.health == Health::Unsupported && evidence.error_code.as_deref() == Some(STOPPED_CODE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(pairs: &[(&str, f64)]) -> BTreeMap<String, Option<f64>> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), Some(*v)))
            .collect()
    }

    #[test]
    fn flow_rows_map_the_kis_fields_and_the_window_is_180_days() {
        // 2026-10-15T23:00Z = 2026-10-16 08:00 KST.
        let request = Request::new("005930", 1_792_105_200_000_000_000);
        let day = |t: &str| parse_date(t).expect("day");
        let mut sales = BTreeMap::new();
        sales.insert(
            day("2026-10-15"),
            cells(&[
                ("ssts_cntg_qty", 1_700_722.0),
                ("ssts_vol_rlim", 3.1),
                ("stck_clpr", 252_221.0),
            ]),
        );
        sales.insert(day("2026-03-01"), cells(&[("ssts_cntg_qty", 1.0)]));
        let mut loans = BTreeMap::new();
        loans.insert(
            day("2026-10-14"),
            cells(&[("rmnd_stcn", 94_663_584.0), ("prdy_rmnd_vrss", -5.0)]),
        );
        let done = flow_from(&request, &sales, &loans).expect("flow");
        let d = done.payload.as_dict().expect("dict");
        let sale = d
            .get("sale_rows")
            .and_then(PyValue::as_list)
            .expect("sales");
        assert_eq!(sale.len(), 1, "the March row is outside the window");
        assert_eq!(
            sale[0].as_dict().and_then(|r| r.get("short_qty")),
            Some(&PyValue::Float(1_700_722.0))
        );
        assert_eq!(done.evidence.source, "FHPST04830000+HHPST074500C0");
        assert!(
            done.evidence
                .blank_reason
                .as_deref()
                .is_some_and(|r| r.contains("lake 깊이"))
        );
    }

    #[test]
    fn the_signal_is_the_python_kernel_and_a_late_cutoff_is_stopped() {
        let days: Vec<BalanceDay> = (0..6)
            .map(|i| BalanceDay {
                day: 20_000 + i,
                ratio_pct: if i == 0 { 1.0 } else { 1.5 },
                balance_qty: Some(10.0),
            })
            .collect();
        let s = signal(&days).expect("signal");
        assert_eq!(s.ratio_pct, 1.5);
        assert_eq!(s.rel_change, Some(0.5));
        assert!(!s.cover && s.surge);
        assert!(
            signal(&days[..3]).is_some_and(|s| s.rel_change.is_none()),
            "fewer than lookback + 1"
        );
        let late = Request::new("005930", 1_792_105_200_000_000_000);
        let lakes = super::super::Lakes {
            canonical: Path::new("/nonexistent"),
            analysis: Path::new("/nonexistent"),
            features: Path::new("/nonexistent"),
            state: Path::new("/nonexistent"),
            observe: Path::new("/nonexistent"),
        };
        let (evidence, payload) = interest_section(lakes, &late);
        assert!(is_stopped(&evidence) && payload.is_none());
    }
}
