//! `stock-filings kis-etf-holdings` (lead 6e 2026-10-15; `docs/research/2026-10-15-nport-analysis-models.md`
//! §4): every KR ETF's composition (PDF) — KIS `FHKST121600C0` ETF 구성종목시세, HTS [0245] — once a
//! day after the close, into `kr_etf_holdings.v1` (`stock_analysis::kr_etf_holdings`).
//!
//! * The ETFs ([`universe`]): every instrument the KR symbol master states as `ETF` (provider
//!   `kis`) at the run, by its KRX code; a component code resolves to the KR listing with that
//!   code (exactly one, else none).
//! * What is asked ([`plan`]): the ETFs not read today (Seoul) first, in code order, at most
//!   `--max-calls`; a re-run the same day reads only what is left.
//! * One call per ETF (`FID_COND_MRKT_DIV_CODE=J`, `FID_COND_SCR_DIV_CODE=11216`). The answer's
//!   `output1` is the fund (price, NAV, net assets, creation unit, declared component count),
//!   `output2` its components in order; a component count below the declared one is kept as
//!   read, the two counts side by side (`declared_components`, `returned_components`).
//! * The client is the collector's account-less quote client (`stock_stream::rest::KisRest`,
//!   the second quote key when configured, the token through the shared cache, its own pace).
//!   A failed answer is a `FUND` row `FAILED:<code>` (never replacing a block read that day);
//!   twenty in a row stop the run. Committed every [`FLUSH`] ETFs.
//! * The first answer read is kept in the report verbatim (`sample` — public quotes, no key) so
//!   the first run states KIS's units before anyone reads them.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde_json::Value;
use stock_analysis::kr_etf_holdings::{EMPTY, EtfRow, OK, commit_day, read_day, read_etfs};
use stock_analysis::nport::exact_decimal;
use stock_stream::tape::QuoteApi;
use stock_symbol::{InstrumentClass, SymbolMaster, Venue};

/// The TR's path.
pub const COMPONENT_PATH: &str = "/uapi/etfetn/v1/quotations/inquire-component-stock-price";
/// The TR.
pub const COMPONENT_TR: &str = "FHKST121600C0";
/// Its screen code.
pub const COMPONENT_SCREEN: &str = "11216";
/// The master's provider.
pub const PROVIDER: &str = "kis";
/// Failures in a row that stop the run.
pub const STOP_AFTER_FAILURES: usize = 20;
/// ETFs per commit.
pub const FLUSH: usize = 200;
/// A run's default call limit (every KR ETF, ≈ 1,000, with room).
pub const MAX_CALLS: usize = 1_500;

/// The ETFs and the component codes a run resolves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Universe {
    /// (KRX code, instrument id) of every ETF, by code.
    pub etfs: Vec<(String, String)>,
    /// KRX code → the one KR instrument listed under it.
    pub listings: HashMap<String, String>,
}

/// The universe at `at_ns` (module doc).
pub fn universe(master: &SymbolMaster, at_ns: i64) -> Universe {
    let mut etfs: Vec<(String, String)> = master
        .instruments_of_class(PROVIDER, InstrumentClass::Etf, at_ns)
        .into_iter()
        .filter_map(|id| {
            let code = master.venue_symbol_at(PROVIDER, Venue::Krx, &id, at_ns)?;
            Some((code, id.as_str().to_string()))
        })
        .collect();
    etfs.sort();
    etfs.dedup();
    let mut seen: HashMap<String, Option<String>> = HashMap::new();
    for listing in master.records() {
        if listing.provider_id() != PROVIDER
            || listing.venue() != Some(Venue::Krx)
            || !listing.is_valid_at(at_ns)
        {
            continue;
        }
        let id = listing.instrument().as_str().to_string();
        seen.entry(listing.symbol().to_string())
            .and_modify(|held| {
                if held.as_deref() != Some(id.as_str()) {
                    *held = None;
                }
            })
            .or_insert(Some(id));
    }
    Universe {
        etfs,
        listings: seen
            .into_iter()
            .filter_map(|(code, id)| Some((code, id?)))
            .collect(),
    }
}

/// The ETFs to read: those without a block read on the day, in code order, at most `max_calls`.
pub fn plan(
    universe: &Universe,
    read: &BTreeSet<String>,
    max_calls: usize,
) -> Vec<(String, String)> {
    universe
        .etfs
        .iter()
        .filter(|(code, _)| !read.contains(code))
        .take(max_calls)
        .cloned()
        .collect()
}

fn text<'a>(object: &'a Value, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn number(object: &Value, key: &str) -> Option<(i64, u8)> {
    text(object, key).and_then(exact_decimal)
}

/// What one ETF's answer becomes: its `FUND` row and a `COMPONENT` row per `output2` row.
///
/// # Errors
///
/// An answer without an `output2` array (the TR's contract broke).
pub fn parse(
    answer: &Value,
    (code, id): (&str, &str),
    day: i32,
    received_ns: i64,
    collected_ns: i64,
    listings: &HashMap<String, String>,
) -> Result<Vec<EtfRow>, String> {
    let Some(components) = answer.get("output2").and_then(Value::as_array) else {
        return Err(format!("{code}: output2 is not an array"));
    };
    let head = match answer.get("output1") {
        Some(Value::Array(rows)) => rows.first().cloned().unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    };
    let base = EtfRow {
        as_of_date: day,
        etf_code: code.to_string(),
        etf_instrument_id: Some(id.to_string()),
        available_at_ns: received_ns,
        collected_at_ns: collected_ns,
        ..EtfRow::default()
    };
    let mut rows = vec![EtfRow {
        row_kind: "FUND".to_string(),
        price: number(&head, "stck_prpr"),
        nav: number(&head, "nav"),
        net_assets: number(&head, "etf_ntas_ttam"),
        cu_units: number(&head, "etf_cu_unit_scrt_cnt"),
        declared_components: number(&head, "etf_cnfg_issu_cnt")
            .filter(|(_, scale)| *scale == 0)
            .map(|(raw, _)| raw),
        returned_components: Some(components.len() as i64),
        status: Some((if components.is_empty() { EMPTY } else { OK }).to_string()),
        ..base.clone()
    }];
    for (line, row) in components.iter().enumerate() {
        let component_code = text(row, "stck_shrn_iscd").map(str::to_string);
        rows.push(EtfRow {
            row_kind: "COMPONENT".to_string(),
            line_no: Some(i32::try_from(line).unwrap_or(i32::MAX)),
            component_instrument_id: component_code
                .as_ref()
                .and_then(|c| listings.get(c).cloned()),
            component_code,
            component_name: text(row, "hts_kor_isnm").map(str::to_string),
            weight: number(row, "etf_cnfg_issu_rlim"),
            valuation: number(row, "etf_vltn_amt"),
            price: number(row, "stck_prpr"),
            ..base.clone()
        });
    }
    Ok(rows)
}

/// What a run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    /// ETFs planned.
    pub planned: usize,
    /// Calls made.
    pub calls: usize,
    /// ETFs read (`OK` or `EMPTY`).
    pub read: usize,
    /// Of them, with no component.
    pub empty: usize,
    /// Read with fewer components than declared.
    pub short: usize,
    /// Component rows.
    pub components: usize,
    /// Of them, resolved to a KR instrument.
    pub resolved: usize,
    /// Failures by code.
    pub failed: std::collections::BTreeMap<&'static str, usize>,
    /// Why the run stopped early.
    pub stopped: Option<&'static str>,
    /// Commits that wrote a generation.
    pub generations: Vec<u64>,
    /// The first answer read, verbatim (`output1` and the first `output2` row).
    pub sample: Option<Value>,
}

/// Reads `etfs` through `api` and commits them to `day`'s partition of `analysis` every
/// [`FLUSH`] ETFs (module doc).
///
/// # Errors
///
/// The clock, or a refused commit (what was committed before it stays).
pub async fn run<A: QuoteApi>(
    api: &mut A,
    analysis: &Path,
    universe: &Universe,
    etfs: &[(String, String)],
    day: i32,
    collected_ns: i64,
) -> Result<Run, String> {
    let mut run = Run {
        planned: etfs.len(),
        ..Run::default()
    };
    let mut pending: Vec<EtfRow> = Vec::new();
    let mut in_block = 0;
    let mut failures_in_row = 0;
    let flush = |pending: &mut Vec<EtfRow>, run: &mut Run| -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        let written =
            commit_day(analysis, day, std::mem::take(pending)).map_err(|e| e.to_string())?;
        if written.written {
            run.generations.push(written.generation);
        }
        Ok(())
    };
    for (code, id) in etfs {
        run.calls += 1;
        let params = [
            ("FID_COND_MRKT_DIV_CODE", "J"),
            ("FID_INPUT_ISCD", code.as_str()),
            ("FID_COND_SCR_DIV_CODE", COMPONENT_SCREEN),
        ];
        let answer = api.get(COMPONENT_PATH, COMPONENT_TR, &params).await;
        let received = api.now_ns().map_err(|e| e.to_string())?;
        let parsed = match answer {
            Ok(answer) => parse(
                &answer,
                (code, id),
                day,
                received,
                collected_ns,
                &universe.listings,
            )
            .map(|rows| (rows, answer))
            .map_err(|_| "OUTPUT2_NOT_ARRAY"),
            Err(error) => Err(error.code()),
        };
        match parsed {
            Ok((rows, answer)) => {
                failures_in_row = 0;
                run.read += 1;
                let fund = &rows[0];
                run.empty += usize::from(fund.status.as_deref() == Some(EMPTY));
                run.short += usize::from(
                    fund.declared_components
                        .is_some_and(|declared| fund.returned_components < Some(declared)),
                );
                run.components += rows.len() - 1;
                run.resolved += rows
                    .iter()
                    .filter(|r| r.component_instrument_id.is_some())
                    .count();
                if run.sample.is_none() {
                    run.sample = Some(serde_json::json!({
                        "etf": code,
                        "output1": answer.get("output1").cloned().unwrap_or(Value::Null),
                        "output2_first": answer
                            .get("output2")
                            .and_then(Value::as_array)
                            .and_then(|rows| rows.first().cloned())
                            .unwrap_or(Value::Null),
                    }));
                }
                pending.extend(rows);
            }
            Err(code_of_failure) => {
                *run.failed.entry(code_of_failure).or_default() += 1;
                failures_in_row += 1;
                pending.push(EtfRow {
                    as_of_date: day,
                    row_kind: "FUND".to_string(),
                    etf_code: code.clone(),
                    etf_instrument_id: Some(id.clone()),
                    status: Some(format!("FAILED:{code_of_failure}")),
                    available_at_ns: received,
                    collected_at_ns: collected_ns,
                    ..EtfRow::default()
                });
                if failures_in_row >= STOP_AFTER_FAILURES {
                    run.stopped = Some("KIS_FAILED_IN_ROW");
                    break;
                }
            }
        }
        in_block += 1;
        if in_block >= FLUSH {
            flush(&mut pending, &mut run)?;
            in_block = 0;
        }
    }
    flush(&mut pending, &mut run)?;
    Ok(run)
}

/// The ETFs read on `day` already (a re-run's plan skips them).
///
/// # Errors
///
/// The day's partition cannot be read.
pub fn read_today(analysis: &Path, day: i32) -> Result<BTreeSet<String>, String> {
    read_day(analysis, day)
        .map(|rows| read_etfs(&rows))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_a_fund_row_and_its_components_in_order() {
        let answer = serde_json::json!({
            "rt_cd": "0",
            "output1": {"stck_prpr": "10250", "nav": "10250.12", "etf_ntas_ttam": "53210",
                        "etf_cu_unit_scrt_cnt": "50000", "etf_cnfg_issu_cnt": "3"},
            "output2": [
                {"stck_shrn_iscd": "005930", "hts_kor_isnm": "삼성전자", "stck_prpr": "71200",
                 "etf_vltn_amt": "1234567", "etf_cnfg_issu_rlim": "30.10"},
                {"stck_shrn_iscd": "", "hts_kor_isnm": "원화예금", "etf_cnfg_issu_rlim": "0.2"}
            ]
        });
        let listings: HashMap<String, String> =
            [("005930".to_string(), "KR-000000015".to_string())].into();
        let rows =
            parse(&answer, ("069500", "KR-000000999"), 20_741, 7, 5, &listings).expect("parsed");
        assert_eq!(rows.len(), 3);
        let fund = &rows[0];
        assert_eq!(fund.row_kind, "FUND");
        assert_eq!(fund.nav, Some((1_025_012, 2)));
        assert_eq!(fund.cu_units, Some((50_000, 0)));
        assert_eq!(
            (fund.declared_components, fund.returned_components),
            (Some(3), Some(2)),
            "kept as read, both counts stated"
        );
        assert_eq!(fund.status.as_deref(), Some(OK));
        assert_eq!(fund.available_at_ns, 7);
        let samsung = &rows[1];
        assert_eq!(samsung.line_no, Some(0));
        assert_eq!(samsung.weight, Some((301, 1)), "30.10 normalized");
        assert_eq!(samsung.valuation, Some((1_234_567, 0)));
        assert_eq!(
            samsung.component_instrument_id.as_deref(),
            Some("KR-000000015")
        );
        let cash = &rows[2];
        assert_eq!(cash.component_code, None);
        assert_eq!(cash.component_instrument_id, None);
        assert_eq!(cash.component_name.as_deref(), Some("원화예금"));
        assert!(
            parse(
                &serde_json::json!({"output1": {}}),
                ("1", "x"),
                0,
                0,
                0,
                &listings
            )
            .is_err()
        );
        let empty = parse(
            &serde_json::json!({"output2": []}),
            ("1", "x"),
            0,
            0,
            0,
            &listings,
        )
        .expect("an empty answer");
        assert_eq!(empty[0].status.as_deref(), Some(EMPTY));
    }

    #[test]
    fn a_rerun_plans_only_what_is_left() {
        let universe = Universe {
            etfs: vec![
                ("069500".to_string(), "KR-1".to_string()),
                ("102110".to_string(), "KR-2".to_string()),
                ("114800".to_string(), "KR-3".to_string()),
            ],
            listings: HashMap::new(),
        };
        let read: BTreeSet<String> = ["102110".to_string()].into();
        let planned = plan(&universe, &read, 10);
        let planned: Vec<&str> = planned.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(planned, ["069500", "114800"]);
        assert_eq!(plan(&universe, &read, 1).len(), 1);
    }
}
