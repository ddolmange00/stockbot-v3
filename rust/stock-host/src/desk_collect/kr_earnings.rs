//! `kr_earnings` → `kr_earnings_calendar.json`: the next periodic-report filing of every KR
//! instrument with filed periods, by symbol — the company report's computation, called here (lead
//! 6e 2026-10-14: one computation for the report's calendar and the desk; the port of the Python
//! calendar-quarter estimate, its DART `corpCode.xml` / `list.json` calls and its candidate list
//! went with it).
//!
//! * The periods = the analysis lake's `fundamental_periods`, every KR instrument
//!   (`stock_analysis::read::periods_for`); the fiscal month = what stage 1 states
//!   (`read::fiscal_months_for`: the KIS master's 결산월 by the run's market date).
//! * Each instrument's next filing = `stock_analysis::fiscal_calendar::next_kr_filing` as of the
//!   run (the Seoul date is the function's): `Ahead` → a row, `Overdue` → a row marked `overdue`
//!   (its deadline passed with no receipt known), `NoFilings` → a cause; no fiscal month → a cause.
//! * The consumers pick the symbols they show — the briefing the runner's holdings and open
//!   candidates, the holdings view the holdings — so this file carries no list of its own.
//! * Recomputed only when the periods' generation or the KST / UTC date moved (the file's
//!   `inputs`); the fiscal months are read with them, so a 결산월 recorded between two of those
//!   moves is read at the next one (the KIS master refresh runs before 09:00 KST, the UTC date's).
//!
//! The file (`kr_earnings_calendar.v2`):
//!
//! | key | value |
//! |---|---|
//! | `by_symbol` | symbol → `{symbol, date, deadline, basis ("pattern" L3 · "statutory" L4), estimated, n_samples, report, period_end, overdue}` |
//! | `unavailable` | symbol → `{owner, code, args}` (the reason registry's `collect` codes) |
//! | `kst_date` · `generated_at_utc` · `source` · `inputs` · `row_count` | the run |

use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use stock_analysis::fiscal_calendar::{Basis, KrFiling, NextFiling, next_kr_filing};
use stock_analysis::read::{fiscal_months_for, periods_for};

use super::DeskContext;
use super::clock::iso_utc;
use super::market_data::{AxisOutcome, write_json};
use crate::legacy_import::py::kst_date;

/// The calendar below the state directory.
pub const KR_EARNINGS_CALENDAR_FILE: &str = "kr_earnings_calendar.json";
/// Its `schema`.
pub const KR_EARNINGS_CALENDAR_SCHEMA: &str = "kr_earnings_calendar.v2";
/// The calendar's `source` (what it reads and what it does not).
pub const CALENDAR_SOURCE: &str = "정기보고서 접수일 패턴(L3) · 법정 기한(L4) — 분석 lake 재무 기간 · KIS 마스터 결산월, 잠정실적 · IR 공시는 읽지 않음";
/// The reason registry's owner of the causes below.
pub const CAUSE_OWNER: &str = "collect";
/// No fiscal month is stated for the instrument (`registry/collect.toml`).
pub const FISCAL_MONTH_MISSING: &str = "COLLECT_FISCAL_MONTH_MISSING";
/// No periodic report received by the run (`registry/collect.toml`).
pub const NO_PERIODIC_FILING: &str = "COLLECT_NO_PERIODIC_FILING";

/// The committed generation of the KR periods (the partition's `CURRENT`, read without the data).
fn periods_generation(root: &Path) -> Result<Option<u64>, String> {
    let partition = stock_analysis::ingest::periods_partition("KR");
    let dir = stock_lake::layout::partition_dir(
        root,
        stock_analysis::compute::PERIODS_DATASET,
        &partition,
    )
    .map_err(|error| format!("LakeError: fundamental_periods: {error}"))?;
    stock_lake::layout::read_current(&dir)
        .map_err(|error| format!("LakeError: fundamental_periods CURRENT: {error}"))
}

/// The stored calendar, when it is this schema's (an older file is recomputed).
fn stored(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    (value.get("schema").and_then(Value::as_str) == Some(KR_EARNINGS_CALENDAR_SCHEMA))
        .then_some(value)
}

/// The report the filing is (the company report's words, `report/bundle/sections/calendar.rs`).
fn report_name(quarter: u32) -> String {
    match quarter {
        0 => "사업보고서".to_owned(),
        2 => "반기보고서".to_owned(),
        q => format!("분기보고서 ({q}분기)"),
    }
}

/// One instrument's row.
fn row(symbol: &str, next: &NextFiling, overdue: bool) -> Value {
    json!({
        "symbol": symbol,
        "date": next.on.to_string(),
        "deadline": next.deadline.to_string(),
        "basis": match next.basis {
            Basis::Pattern => "pattern",
            Basis::Statutory => "statutory",
        },
        "estimated": true,
        "n_samples": next.samples,
        "report": report_name(next.quarter),
        "period_end": next.period_end.to_string(),
        "overdue": overdue,
    })
}

/// A cause of the reason registry (no arguments).
fn cause(code: &str) -> Value {
    json!({"owner": CAUSE_OWNER, "code": code, "args": {}})
}

/// The calendar of `periods` (instrument → its filed periods) and `months` (instrument → its
/// fiscal month) as of `as_of_ns`: `(by_symbol, unavailable)` (module doc).
pub fn calendar(
    periods: &std::collections::HashMap<String, Vec<stock_analysis::staging::PeriodRow>>,
    months: &std::collections::HashMap<String, u32>,
    as_of_ns: i64,
) -> (Map<String, Value>, Map<String, Value>) {
    let mut ids: Vec<&String> = periods.keys().collect();
    ids.sort();
    let mut by_symbol = Map::new();
    let mut unavailable = Map::new();
    for id in ids {
        let Some(month) = months.get(id) else {
            unavailable.insert(id.clone(), cause(FISCAL_MONTH_MISSING));
            continue;
        };
        match next_kr_filing(&periods[id], *month, as_of_ns) {
            KrFiling::Ahead(next) => {
                by_symbol.insert(id.clone(), row(id, &next, false));
            }
            KrFiling::Overdue(next) => {
                by_symbol.insert(id.clone(), row(id, &next, true));
            }
            KrFiling::NoFilings => {
                unavailable.insert(id.clone(), cause(NO_PERIODIC_FILING));
            }
        }
    }
    (by_symbol, unavailable)
}

/// The `kr_earnings` axis (module doc).
///
/// # Errors
///
/// `--analysis-root` not given; the analysis lake unreadable or without committed KR periods;
/// the file not written.
pub fn kr_earnings<H, A>(
    ctx: &DeskContext<H, A>,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    if ctx.analysis_root.as_os_str().is_empty() {
        return Err(
            "NotConfigured: --analysis-root not given (the analysis lake the calendar reads)"
                .into(),
        );
    }
    let root = ctx.analysis_root.as_path();
    let path = ctx.state_dir.join(KR_EARNINGS_CALENDAR_FILE);
    let as_of_ns = now
        .timestamp_nanos_opt()
        .ok_or_else(|| "ValueError: the run instant is out of range".to_owned())?;
    let kst = kst_date(now.timestamp_micros()).unwrap_or_default();
    let inputs = json!({
        "periods_generation": periods_generation(root)?,
        "kst_date": kst,
        "utc_date": now.date_naive().to_string(),
    });
    if let Some(held) = stored(&path)
        && held.get("inputs") == Some(&inputs)
    {
        let count = held
            .get("by_symbol")
            .and_then(Value::as_object)
            .map(|rows| i64::try_from(rows.len()).unwrap_or(i64::MAX));
        return Ok(AxisOutcome::new("OK", count));
    }
    let Some((_, periods)) = periods_for(root, "KR", None)
        .map_err(|error| format!("LakeError: fundamental_periods: {error}"))?
    else {
        return Err(
            "NotProduced: the analysis lake holds no committed KR fundamental_periods".into(),
        );
    };
    let months = fiscal_months_for(root, "KR", as_of_ns, None)
        .map_err(|error| format!("LakeError: fiscal months: {error}"))?;
    let (by_symbol, unavailable) = calendar(&periods, &months, as_of_ns);
    let count = i64::try_from(by_symbol.len()).unwrap_or(i64::MAX);
    let document = json!({
        "schema": KR_EARNINGS_CALENDAR_SCHEMA,
        "kst_date": kst,
        "generated_at_utc": iso_utc(ctx.now()),
        "source": CALENDAR_SOURCE,
        "inputs": inputs,
        "row_count": count,
        "by_symbol": by_symbol,
        "unavailable": unavailable,
    });
    write_json(&path, &document)?;
    Ok(AxisOutcome::new("OK", Some(count)))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{FakeHttp, ScriptedKis, context_in, scratch_dir};
    use super::*;
    use chrono::NaiveDate;
    use stock_analysis::ingest::ingest_periods;
    use stock_analysis::staging::{PERIOD_NUMBER_COLUMNS, PeriodRow};
    use stock_analysis::time::date32;

    /// A KR annual period filed on `filed` (the stage-1 row shape, `tests/pipeline.rs` `annual`).
    fn annual(symbol: &str, year: i32, filed: NaiveDate) -> PeriodRow {
        let mut numbers = vec![None; PERIOD_NUMBER_COLUMNS.len()];
        let at = PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|c| *c == "total_equity")
            .expect("column");
        numbers[at] = Some(1_000.0);
        PeriodRow {
            instrument_id: symbol.into(),
            market: "KR".into(),
            period: format!("{year}FY"),
            period_type: "ANNUAL".into(),
            fiscal_year: year,
            fiscal_quarter: None,
            statement_scope: "CONSOLIDATED".into(),
            currency: "KRW".into(),
            unit: 1,
            income_basis: Some("ANNUAL".into()),
            cash_flow_basis: Some("ANNUAL".into()),
            flow_receipt: None,
            cash_flow_derivation: None,
            coverage: 0.5,
            proxy_fields: vec![],
            numbers,
            source_id: "opendart_multi_account".into(),
            source_revision: format!("dartmulti:{symbol}:{year}"),
            available_date: Some(date32(filed)),
            ingested_at_ns: 2,
            quality: "HEALTHY".into(),
            revision: 0,
        }
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("date")
    }

    /// The computation is the report's: a fiscal month gives a row (its day, deadline and basis
    /// in the old row's words), none gives the registry cause; no receipt gives the other cause.
    #[test]
    fn rows_and_causes_from_the_shared_computation() {
        let mut periods = std::collections::HashMap::new();
        periods.insert(
            "005930".to_owned(),
            vec![
                annual("005930", 2024, day(2025, 3, 12)),
                annual("005930", 2025, day(2026, 3, 11)),
            ],
        );
        periods.insert(
            "000660".to_owned(),
            vec![annual("000660", 2025, day(2026, 3, 14))],
        );
        periods.insert("035720".to_owned(), Vec::new());
        let mut months = std::collections::HashMap::new();
        months.insert("005930".to_owned(), 12);
        months.insert("035720".to_owned(), 12);
        let as_of = DateTime::parse_from_rfc3339("2026-10-14T03:00:00Z")
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns");
        let (by_symbol, unavailable) = calendar(&periods, &months, as_of);
        let samsung = by_symbol["005930"].as_object().expect("a row");
        assert_eq!(samsung["symbol"], json!("005930"));
        assert!(matches!(
            samsung["basis"].as_str(),
            Some("pattern" | "statutory")
        ));
        assert_eq!(samsung["estimated"], json!(true));
        for key in [
            "date",
            "deadline",
            "period_end",
            "report",
            "n_samples",
            "overdue",
        ] {
            assert!(samsung.contains_key(key), "{key}");
        }
        assert_eq!(unavailable["000660"]["code"], json!(FISCAL_MONTH_MISSING));
        assert_eq!(unavailable["000660"]["owner"], json!(CAUSE_OWNER));
        assert_eq!(unavailable["035720"]["code"], json!(NO_PERIODIC_FILING));
    }

    /// The axis reads the lake, writes the v2 file, and the next run of the same inputs keeps it;
    /// without `--analysis-root` it fails by name.
    #[test]
    fn the_axis_writes_once_per_inputs() {
        let root = scratch_dir("kr-earnings-v2");
        let lake = root.join("analysis");
        let state = root.join("state");
        std::fs::create_dir_all(&state).expect("state");
        ingest_periods(
            &lake,
            "KR",
            &[
                annual("005930", 2024, day(2025, 3, 12)),
                annual("005930", 2025, day(2026, 3, 11)),
            ],
        )
        .expect("periods");
        let mut ctx = context_in(
            FakeHttp::default(),
            Err::<ScriptedKis, _>("no KIS".into()),
            (state.clone(), root.join("observe")),
            "2026-10-14T03:00:00Z",
        );
        let now = ctx.now();
        assert!(
            kr_earnings(&ctx, now)
                .expect_err("not configured")
                .starts_with("NotConfigured: ")
        );
        ctx.analysis_root = lake;
        let first = kr_earnings(&ctx, now).expect("written");
        let path = state.join(KR_EARNINGS_CALENDAR_FILE);
        let written: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("file")).expect("json");
        assert_eq!(written["schema"], json!(KR_EARNINGS_CALENDAR_SCHEMA));
        assert_eq!(written["kst_date"], json!("2026-10-14"));
        let placed = written["by_symbol"].get("005930").is_some()
            || written["unavailable"].get("005930").is_some();
        assert!(placed, "every instrument with periods is placed once");
        assert_eq!(first, AxisOutcome::new("OK", written["row_count"].as_i64()));
        let before = std::fs::read(&path).expect("file");
        assert_eq!(
            kr_earnings(&ctx, now).expect("kept"),
            AxisOutcome::new("OK", written["row_count"].as_i64())
        );
        assert_eq!(
            std::fs::read(&path).expect("file"),
            before,
            "same inputs: not rewritten"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
