//! `short_interest` (section `short`) and `short_flow` — FINRA's figures from the features lake
//! (84's Rust collectors: `stock-filings finra-shint` → `us_shint`, `stock-filings finra-regsho` →
//! `us_regsho`) instead of the FINRA files downloaded on every analysis (`short_loader`,
//! `short_flow_loader`, PUB:880-1018).
//!
//! * The instrument is the ticker's symbol-master id at the cutoff (the collectors key by it).
//! * Short interest: the latest settlement whose rows were available by the cutoff, its position
//!   over the SEC share count the analysis lake states
//!   ([`crate::nport_models::shares_outstanding`]) — the Python's ratio, denominator provenance,
//!   change basis and 45-day staleness. The lake's availability (the file's `Last-Modified`) keeps
//!   a back-dated cutoff from reading a report before FINRA posted it (the Python filtered by the
//!   settlement date).
//! * Short flow: the newest trade day among the last five US sessions with the instrument's row
//!   available by the cutoff — one sale row (short volume, the ratio over the total volume, the
//!   total volume), the facilities named in the note.

use std::collections::BTreeMap;

use chrono::{Datelike, Weekday};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{FEATURES_DATASET, instrument_features_segment};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};

use crate::feature_commit::month_of;
use crate::nport_models::{SYMBOL_PROVIDER, shares_outstanding};
use crate::py_compat::{PyDict, PyValue};
use crate::time::{date_label, date_of, date32, day_start_ns, session_date};

use super::{Evidence, Fail, Loaded, Outcome, Request, revision};

/// Months of `us_shint` read back from the cutoff (a report is semi-monthly).
pub const SHINT_MONTHS: i32 = 3;
/// The sessions back a short-flow row may come from (the Python's five candidate bars).
pub const FLOW_SESSIONS: usize = 5;

/// The ticker's symbol-master id at `at_ns` (`None` = the master does not know it then).
///
/// # Errors
///
/// The master cannot be read.
pub fn instrument_id(
    canonical: &std::path::Path,
    ticker: &str,
    at_ns: i64,
) -> crate::error::Result<Option<String>> {
    use stock_symbol::Resolver;

    let master = stock_symbol::arrow_io::load_committed_cached(canonical, MarketId::Us)
        .map_err(|e| crate::error::invalid(format!("US symbol master: {e}")))?;
    Ok(master
        .resolve(&stock_symbol::ResolveQuery::any_venue(
            SYMBOL_PROVIDER,
            ticker,
            at_ns,
        ))
        .instrument()
        .map(|id| id.as_str().to_string()))
}

/// One feature row of the instrument.
#[derive(Clone, Debug)]
struct Fact {
    day: i32,
    feature: String,
    exact: Option<f64>,
    value: Option<f64>,
}

/// The instrument's rows of feature set `set` available by the cutoff, over `days_back` days.
fn facts(
    features: &std::path::Path,
    set: &str,
    id: &str,
    request: &Request,
    days_back: i32,
) -> crate::error::Result<Vec<Fact>> {
    let tz = chrono_tz::America::New_York;
    let last = request.et_day();
    let mut months: Vec<String> = Vec::new();
    for day in (last - days_back)..=(last + 1) {
        if let Some(ns) = day_start_ns(tz, day) {
            let month = month_of(ns)?;
            if !months.contains(&month) {
                months.push(month);
            }
        }
    }
    let mut out = Vec::new();
    for month in months {
        let partition = instrument_features_segment(MarketId::Us, set, &month);
        let dir = layout::partition_dir(features, FEATURES_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let read = read_partition_where(
            features,
            FEATURES_DATASET,
            &partition,
            Verify::Sha256,
            StringEq {
                column: "instrument_id",
                value: id,
            },
        )?;
        if let Some(q) = read.quarantined.first() {
            return Err(crate::error::invalid(format!(
                "{FEATURES_DATASET}/{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        let rows = feature_rows(&read.batches)
            .map_err(|e| crate::error::invalid(format!("{set}: {e}")))?;
        for row in rows {
            if row.instrument_id != id
                || row.available_at_ns > request.cutoff_ns
                || row.ts_ns > request.cutoff_ns
            {
                continue;
            }
            let Some(day) = session_date(tz, row.ts_ns).map(date32) else {
                continue;
            };
            out.push(Fact {
                day,
                feature: row.feature_id.to_string(),
                exact: row
                    .value_raw
                    .zip(row.value_scale)
                    .map(|(raw, scale)| raw as f64 / 10_f64.powi(i32::from(scale))),
                value: row.value,
            });
        }
    }
    Ok(out)
}

fn repr(value: Option<f64>) -> String {
    value.map_or_else(|| "None".to_string(), |v| PyValue::Float(v).py_str())
}

/// `short_interest` (module doc).
pub fn interest(lakes: super::Lakes<'_>, request: &Request) -> Outcome {
    let Some(id) = instrument_id(lakes.canonical, &request.symbol, request.cutoff_ns)? else {
        return Err(Fail::Unavailable(format!(
            "미장 심볼 마스터에 {} 시점의 {} 행 없음 — FINRA short interest 를 연결할 수 없음.",
            request.pit_cutoff, request.symbol
        )));
    };
    let rows = facts(lakes.features, "us_shint", &id, request, SHINT_MONTHS * 31)?;
    // settlement day → (position, prior position, change %)
    type Interest = (Option<f64>, Option<f64>, Option<f64>);
    let mut by_day: BTreeMap<i32, Interest> = BTreeMap::new();
    for row in rows {
        let slot = by_day.entry(row.day).or_default();
        match row.feature.as_str() {
            "us_shint__short_position" => slot.0 = row.exact,
            "us_shint__prior_short_position" => slot.1 = row.exact,
            "us_shint__change_pct" => slot.2 = row.value,
            _ => {}
        }
    }
    let Some((&day, &(Some(current), previous, change))) = by_day
        .iter()
        .rev()
        .find(|(_, (position, _, _))| position.is_some_and(|p| p >= 0.0))
    else {
        return Err(Fail::Unavailable(
            "FINRA consolidated short interest에 PIT 이전 종목 행이 없음(features us_shint — stock-filings finra-shint) — 원천 정지: 약관, Public 자격 계정 대기(수집 작업 정지 2026-10-18 — 자격 없는 FINRA 파일 수집은 약관상 불가)."
                .to_string(),
        ));
    };
    let Some(shares) = shares_outstanding(lakes.analysis, &request.symbol, request.cutoff_ns)?
    else {
        return Err(Fail::Unavailable(
            "FINRA short-interest 비율 분모인 SEC 발행/가중평균 주식수 정본이 없음.".to_string(),
        ));
    };
    let denominator = shares.value.raw as f64 / 10_f64.powi(i32::from(shares.value.scale));
    if !(denominator.is_finite() && denominator > 0.0) {
        return Err(Fail::Unavailable(
            "FINRA short-interest 비율 분모인 SEC 주식수가 0 이하.".to_string(),
        ));
    }
    Ok(interest_from(
        request,
        &ShortInterestInputs {
            day,
            current,
            previous,
            change,
            denominator,
            basis: shares.basis.clone(),
            denominator_date: shares.as_of.clone(),
        },
    ))
}

/// What a short-interest section is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortInterestInputs {
    /// The settlement day (`Date32`).
    pub day: i32,
    /// Shares short then.
    pub current: f64,
    /// The previous settlement's.
    pub previous: Option<f64>,
    /// FINRA's change percent.
    pub change: Option<f64>,
    /// The SEC share count.
    pub denominator: f64,
    /// Its basis (`SEC_DILUTED_WAVG`, `SEC_COMMON_OUTSTANDING`, …).
    pub basis: String,
    /// Its date.
    pub denominator_date: String,
}

/// The short-interest section of `inputs` (the Python's ratio, revision and staleness).
pub fn interest_from(request: &Request, inputs: &ShortInterestInputs) -> Loaded {
    let ShortInterestInputs {
        day,
        current,
        previous,
        change,
        denominator,
        ref basis,
        ref denominator_date,
    } = *inputs;
    let settlement = date_label(day);
    let ratio = current / denominator * 100.0;
    let rev = revision(
        "finra_short_",
        &format!(
            "{}|{settlement}|{}|{}|{}|{}|{}",
            request.symbol,
            repr(Some(current)),
            repr(previous),
            repr(Some(denominator)),
            basis,
            denominator_date
        ),
    );
    let gap_days = request.et_day() - day;
    let evidence = Evidence::usable(
        "short",
        "finra_consolidated_short_interest+sec_shares",
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        gap_days > 45,
        Some(1.0),
        Some("FINRA 반월 잔고이며 SEC 주식수 분모와 기준일이 다를 수 있음".to_string()),
    );
    let mut d = PyDict::new();
    d.set("data_date", settlement.as_str());
    d.set("observed_at", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("short_ratio_pct", ratio);
    d.set("balance_qty", current);
    d.set(
        "rel_change_pct",
        change.map_or(PyValue::Null, PyValue::Float),
    );
    d.set("cover_signal", false);
    d.set("surge_risk", false);
    d.set("ratio_denominator_qty", denominator);
    d.set("ratio_denominator_date", denominator_date.as_str());
    d.set("ratio_denominator_basis", basis.as_str());
    d.set("change_basis", "PREVIOUS_SEMIMONTHLY_SETTLEMENT");
    Loaded {
        evidence,
        payload: PyValue::Dict(d),
    }
}

/// The last `n` US sessions on or before `day` (weekdays that are not exchange holidays).
fn us_sessions(day: i32, n: usize) -> Vec<i32> {
    let mut out = Vec::new();
    let mut d = day;
    let mut holidays: BTreeMap<i32, std::collections::BTreeSet<chrono::NaiveDate>> =
        BTreeMap::new();
    while out.len() < n && d > day - 40 {
        if let Some(date) = date_of(d) {
            let weekend = matches!(date.weekday(), Weekday::Sat | Weekday::Sun);
            let closed = holidays
                .entry(date.year())
                .or_insert_with(|| {
                    stock_data::calendar::us_rules::us_market_holidays(date.year())
                        .unwrap_or_default()
                })
                .contains(&date);
            if !weekend && !closed {
                out.push(d);
            }
        }
        d -= 1;
    }
    out
}

/// `short_flow` (module doc).
pub fn flow(lakes: super::Lakes<'_>, request: &Request) -> Outcome {
    let Some(id) = instrument_id(lakes.canonical, &request.symbol, request.cutoff_ns)? else {
        return Err(Fail::Unavailable(format!(
            "미장 심볼 마스터에 {} 시점의 {} 행 없음 — FINRA RegSHO 를 연결할 수 없음.",
            request.pit_cutoff, request.symbol
        )));
    };
    let sessions = us_sessions(request.et_day(), FLOW_SESSIONS);
    let rows = facts(lakes.features, "us_regsho", &id, request, 40)?;
    // trade day → (short, total, facilities)
    type Volume = (Option<f64>, Option<f64>, Vec<String>);
    let mut by_day: BTreeMap<i32, Volume> = BTreeMap::new();
    for row in rows {
        let slot = by_day.entry(row.day).or_default();
        match row.feature.as_str() {
            "us_regsho__short_volume" => slot.0 = row.exact,
            "us_regsho__total_volume" => slot.1 = row.exact,
            other => {
                if let Some(code) = other.strip_prefix("us_regsho__facility_")
                    && row.value.is_some_and(|v| v != 0.0)
                {
                    slot.2.push(code.to_ascii_uppercase());
                }
            }
        }
    }
    let found = sessions.iter().find_map(|day| {
        by_day.get(day).and_then(|(short, total, facilities)| {
            let (short, total) = ((*short)?, (*total)?);
            (short >= 0.0 && total > 0.0).then(|| (*day, short, total, facilities.clone()))
        })
    });
    let Some((day, short, total, mut facilities)) = found else {
        return Err(Fail::Unavailable(
            "최근 5개 완료 거래일 FINRA RegSHO에 해당 종목의 PIT 이전 거래 행이 없음(features us_regsho — stock-filings finra-regsho) — 원천 정지: 약관, Public 자격 계정 대기(설치 때 수집 작업을 등록하지 않음 2026-10-18 — 자격 없는 FINRA 파일 수집은 약관상 불가)."
                .to_string(),
        ));
    };
    Ok(flow_from(request, day, short, total, &mut facilities))
}

/// The short-flow section of one trade day's row (the Python's sale row and revision).
pub fn flow_from(
    request: &Request,
    day: i32,
    short: f64,
    total: f64,
    facilities: &mut Vec<String>,
) -> Loaded {
    facilities.sort();
    facilities.dedup();
    let date = date_label(day);
    let rev = revision(
        "finra_regsho_",
        &format!("{date}:{}:{}", repr(Some(short)), repr(Some(total))),
    );
    let mut note =
        "FINRA TRF/ADF 공개거래만 포함하며 거래소 전체 공매도량이 아님; 대차잔고 원천은 없음"
            .to_string();
    if !facilities.is_empty() {
        note.push_str(&format!("; 보고 시설 {}", facilities.join(", ")));
    }
    let evidence = Evidence::usable(
        "short_flow",
        "finra_regsho_consolidated_nms",
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        false,
        Some(1.0),
        Some(note),
    );
    let mut row = PyDict::new();
    row.set("date", date.as_str());
    row.set("close", PyValue::Null);
    row.set("short_qty", short);
    row.set("short_value", PyValue::Null);
    row.set("short_volume_ratio_pct", short / total * 100.0);
    row.set("short_value_ratio_pct", PyValue::Null);
    row.set("short_avg_price", PyValue::Null);
    row.set("accum_short_qty", PyValue::Null);
    row.set("accum_short_ratio_pct", PyValue::Null);
    row.set("volume", total);
    row.set("trade_value", PyValue::Null);
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("sale_rows", PyValue::List(vec![PyValue::Dict(row)]));
    d.set("loan_rows", PyValue::List(Vec::new()));
    d.set(
        "sources",
        PyValue::str_list(&["finra_regsho_consolidated_nms"]),
    );
    Loaded {
        evidence,
        payload: PyValue::Dict(d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_sessions_skip_weekends_and_holidays() {
        // 2026-07-06 is a Monday; 2026-07-03 (Friday) is the Independence Day holiday observed.
        let monday = crate::time::parse_date("2026-07-06").expect("day");
        let got: Vec<String> = us_sessions(monday, 3).into_iter().map(date_label).collect();
        assert_eq!(got, vec!["2026-07-06", "2026-07-02", "2026-07-01"]);
    }
}
