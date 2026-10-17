//! `stock-filings kis-consensus` (RPT-N3 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the KR analysts' opinions — KIS `FHKST663300C0` 종목투자의견 and
//! `FHKST663400C0` 증권사별 투자의견 (each firm's opinion and target price, by the day it was
//! issued, a year back) — of every KR instrument, once a day, for `stock-analysis consensus
//! --market KR` and the KR company analysis's consensus section.
//!
//! * Two calls an instrument, as the Python `fetch_consensus_opinions` (the company_analysis KR
//!   port, lead 6e 2026-10-15): the opinion TR, then the by-securities TR (`FID_DIV_CLS_CODE=0`),
//!   folded into one union — the same opinion from both is one row ([`merge`]). The second call
//!   failing keeps the first's rows and is counted (`bysec_failed`), as the Python keeps its
//!   primary answer; the first failing reads nothing for the instrument.
//! * Kept as the union of every opinion row seen, one provider-cache entry per instrument
//!   (`source=kis`, kind `opinions`, key `opinions_<code>`): each row the response's verbatim plus
//!   `first_seen_at_ns` — when this system first saw it (the opinion's own day is
//!   `stck_bsop_date`; this system knew it from its first read) — and `source_tr`, the TR that
//!   first answered it. A row is one firm's opinion of one day: the Python's identity
//!   (`stck_bsop_date`, `mbcr_name`, `invt_opnn`, the target price as a positive number — 0, empty
//!   or not a number = none stated); a read adds the rows not yet kept, and a field a kept row
//!   lacks that the same opinion's newer answer states is filled in (the Python keeps the fuller
//!   row) without moving its first sighting. So the entry's size follows the opinions, not the
//!   reads (a daily copy of the year-long answer would grow the cache by tens of megabytes a day).
//! * What is asked ([`plan`]): every instrument not read on the day (Seoul), never read first,
//!   then the longest unread.
//! * The client is the collector's account-less quote client (`stock_stream::rest::KisRest`,
//!   `KIS_QUOTE_*` first, the token through the shared cache, its own pace). Twenty answers in a
//!   row failing stops the run (a key, a permission or the TR refusing every call).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};
use stock_stream::tape::QuoteApi;

/// The opinion TR's path.
pub const OPINION_PATH: &str = "/uapi/domestic-stock/v1/quotations/invest-opinion";
/// The opinion TR.
pub const OPINION_TR: &str = "FHKST663300C0";
/// Its screen code.
pub const OPINION_SCREEN: &str = "16633";
/// The by-securities opinion TR's path.
pub const BYSEC_PATH: &str = "/uapi/domestic-stock/v1/quotations/invest-opbysec";
/// The by-securities opinion TR.
pub const BYSEC_TR: &str = "FHKST663400C0";
/// Its screen code.
pub const BYSEC_SCREEN: &str = "16634";
/// The days back each read asks.
pub const LOOKBACK_DAYS: i64 = 365;
/// Failures in a row that stop the run.
pub const STOP_AFTER_FAILURES: usize = 20;
/// Entries written per cache put.
pub const FLUSH: usize = 200;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_kis_consensus";

/// The cache key of an instrument's opinions.
pub fn key(code: &str) -> String {
    format!("opinions_{code}")
}

/// An instrument's kept opinions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    /// The rows, each the response's plus `first_seen_at_ns`.
    pub rows: Vec<Value>,
    /// The last read, UTC ns.
    pub last_read_ns: i64,
}

/// Every instrument's kept opinions (the `source=kis` opinions partitions read once).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashMap<String, Kept>, String> {
    let mut out = HashMap::new();
    for bucket in 0..buckets_of("opinions") {
        let partition = format!("source=kis/kind=opinions/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        for row in rows {
            let Some(code) = row.cache_key.strip_prefix("opinions_") else {
                continue;
            };
            let Ok(record) = serde_json::from_str::<Value>(&row.record) else {
                continue;
            };
            out.insert(
                code.to_owned(),
                Kept {
                    rows: record["rows"].as_array().cloned().unwrap_or_default(),
                    last_read_ns: record["last_read_at_ns"]
                        .as_i64()
                        .unwrap_or(row.written_at_ns),
                },
            );
        }
    }
    Ok(out)
}

/// A row's identity (module doc): its day, firm, opinion and target — the target as the Python's
/// `_positive` reads it (a positive number, else none stated), so the two TRs' spellings of one
/// opinion are one row.
fn identity(row: &Value) -> (String, String, String, String) {
    let text = |name: &str| row[name].as_str().unwrap_or_default().trim().to_owned();
    let target = text("hts_goal_prc")
        .replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.to_string())
        .unwrap_or_default();
    (
        text("stck_bsop_date"),
        text("mbcr_name"),
        text("invt_opnn"),
        target,
    )
}

/// Whether `value` states something (not null, not blank text).
fn stated(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    }
}

/// `kept` with the rows of `answers` (each a response, whose `output`, and the TR that gave it)
/// it does not hold, each marked first seen at `received_ns` with its TR; a kept row's unstated
/// field the same opinion's answer states, filled in (module doc); and how many rows were added.
/// In day order (newest first), then firm.
pub fn merge(
    kept: Option<&Kept>,
    answers: &[(&Value, &str)],
    received_ns: i64,
) -> (Vec<Value>, usize) {
    let mut rows: Vec<Value> = kept.map(|k| k.rows.clone()).unwrap_or_default();
    let mut at: HashMap<(String, String, String, String), usize> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| (identity(row), index))
        .collect();
    let mut added = 0;
    for (answer, tr) in answers {
        for row in answer["output"].as_array().into_iter().flatten() {
            let Some(fields) = row.as_object() else {
                continue;
            };
            let id = identity(row);
            if id.0.is_empty() || id.1.is_empty() || id.2.is_empty() {
                continue;
            }
            if let Some(&index) = at.get(&id) {
                if let Some(held) = rows[index].as_object_mut() {
                    for (name, value) in fields {
                        if stated(value) && !held.get(name).is_some_and(stated) {
                            held.insert(name.clone(), value.clone());
                        }
                    }
                }
                continue;
            }
            let mut kept_row = fields.clone();
            kept_row.insert("first_seen_at_ns".into(), json!(received_ns));
            kept_row.insert("source_tr".into(), json!(tr));
            at.insert(id, rows.len());
            rows.push(Value::Object(kept_row));
            added += 1;
        }
    }
    rows.sort_by(|a, b| {
        let (x, y) = (identity(a), identity(b));
        y.0.cmp(&x.0)
            .then(x.1.cmp(&y.1))
            .then(x.2.cmp(&y.2))
            .then(x.3.cmp(&y.3))
    });
    (rows, added)
}

/// What to read (module doc): every code not read on `today` (Seoul), never read first, then the
/// longest unread.
pub fn plan(codes: &[String], held: &HashMap<String, Kept>, today: NaiveDate) -> Vec<String> {
    let day_of = |ns: i64| {
        chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
            .with_timezone(&chrono_tz::Asia::Seoul)
            .date_naive()
    };
    let mut out: Vec<(Option<i64>, &String)> = codes
        .iter()
        .filter_map(|code| match held.get(code) {
            None => Some((None, code)),
            Some(kept) if day_of(kept.last_read_ns) < today => {
                Some((Some(kept.last_read_ns), code))
            }
            Some(_) => None,
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, code)| code.clone()).collect()
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Codes planned.
    pub planned: usize,
    /// Requests made.
    pub calls: usize,
    /// Answers kept.
    pub kept: usize,
    /// Opinion rows added.
    pub added: usize,
    /// Answers with no opinion row.
    pub empty: usize,
    /// Failed answers of the opinion TR, by the client's code (the instrument not read).
    pub failed: BTreeMap<&'static str, usize>,
    /// Failed answers of the by-securities TR, by the client's code (the opinion TR's rows kept).
    pub bysec_failed: BTreeMap<&'static str, usize>,
    /// Why the run stopped early.
    pub stopped: Option<&'static str>,
    /// Codes left for the next run.
    pub left: usize,
}

/// Reads `codes` (two calls each, at most `max_calls` calls) through `api`, merging each
/// instrument's answers into its entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
pub async fn run<A: QuoteApi>(
    api: &mut A,
    lake: &Path,
    held: &HashMap<String, Kept>,
    codes: &[String],
    max_calls: usize,
    today: NaiveDate,
) -> Result<Run, String> {
    let mut run = Run {
        planned: codes.len(),
        ..Run::default()
    };
    let from = (today - chrono::Duration::days(LOOKBACK_DAYS))
        .format("%Y%m%d")
        .to_string();
    let to = today.format("%Y%m%d").to_string();
    let mut pending: Vec<CacheRow> = Vec::new();
    let mut failures_in_row = 0;
    let mut reached = 0;
    for code in codes {
        if run.calls + 2 > max_calls {
            break;
        }
        reached += 1;
        run.calls += 1;
        let params = [
            ("FID_COND_MRKT_DIV_CODE", "J"),
            ("FID_COND_SCR_DIV_CODE", OPINION_SCREEN),
            ("FID_INPUT_ISCD", code.as_str()),
            ("FID_INPUT_DATE_1", from.as_str()),
            ("FID_INPUT_DATE_2", to.as_str()),
        ];
        let answer = api.get(OPINION_PATH, OPINION_TR, &params).await;
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                *run.failed.entry(error.code()).or_default() += 1;
                failures_in_row += 1;
                if failures_in_row >= STOP_AFTER_FAILURES {
                    run.stopped = Some("KIS_FAILED_IN_ROW");
                    break;
                }
                continue;
            }
        };
        failures_in_row = 0;
        run.calls += 1;
        let bysec_params = [
            ("FID_COND_MRKT_DIV_CODE", "J"),
            ("FID_COND_SCR_DIV_CODE", BYSEC_SCREEN),
            ("FID_INPUT_ISCD", code.as_str()),
            ("FID_DIV_CLS_CODE", "0"),
            ("FID_INPUT_DATE_1", from.as_str()),
            ("FID_INPUT_DATE_2", to.as_str()),
        ];
        let bysec = match api.get(BYSEC_PATH, BYSEC_TR, &bysec_params).await {
            Ok(answer) => Some(answer),
            Err(error) => {
                *run.bysec_failed.entry(error.code()).or_default() += 1;
                None
            }
        };
        let received = api.now_ns().map_err(|e| e.to_string())?;
        let mut answers: Vec<(&Value, &str)> = vec![(&answer, OPINION_TR)];
        let mut trs = vec![OPINION_TR];
        if let Some(bysec) = &bysec {
            answers.push((bysec, BYSEC_TR));
            trs.push(BYSEC_TR);
        }
        let (rows, added) = merge(held.get(code), &answers, received);
        run.empty += usize::from(
            answers
                .iter()
                .all(|(one, _)| one["output"].as_array().is_none_or(Vec::is_empty)),
        );
        run.added += added;
        let record = json!({"code": code, "trs": trs, "rows": rows,
            "last_read_at_ns": received});
        pending.push(
            entry("kis", &key(code), record.to_string(), WRITER, received)
                .map_err(|e| e.to_string())?,
        );
        run.kept += 1;
        if pending.len() >= FLUSH {
            put(lake, std::mem::take(&mut pending), received)
                .map_err(|e| format!("provider_cache put: {e}"))?;
        }
    }
    if !pending.is_empty() {
        let at = api.now_ns().map_err(|e| e.to_string())?;
        put(lake, pending, at).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    run.left = codes.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chrono::NaiveDate;
    use serde_json::json;

    use super::{Kept, merge, plan};

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    fn opinion(date: &str, firm: &str, target: &str) -> serde_json::Value {
        json!({"stck_bsop_date": date, "mbcr_name": firm, "invt_opnn": "매수",
               "invt_opnn_cls_code": "2", "hts_goal_prc": target, "stck_prdy_clpr": "70000"})
    }

    /// A read adds only the rows not kept, each marked when first seen; the kept ones keep their
    /// first sighting; the union runs newest day first, then firm.
    #[test]
    fn a_read_adds_only_new_opinions() {
        let first = json!({"output": [opinion("20261001", "B증권", "90000"), opinion("20260901", "A증권", "85000")]});
        let (rows, added) = merge(None, &[(&first, super::OPINION_TR)], 10);
        assert_eq!(added, 2);
        let kept = Kept {
            rows,
            last_read_ns: 10,
        };
        let second = json!({"output": [
            opinion("20261013", "A증권", "95000"),
            opinion("20261001", "B증권", "90000"),
            {"stck_bsop_date": "", "mbcr_name": "X"}
        ]});
        let (rows, added) = merge(Some(&kept), &[(&second, super::OPINION_TR)], 20);
        assert_eq!(added, 1);
        let read: Vec<(&str, &str, i64)> = rows
            .iter()
            .map(|row| {
                (
                    row["stck_bsop_date"].as_str().expect("a day"),
                    row["mbcr_name"].as_str().expect("a firm"),
                    row["first_seen_at_ns"].as_i64().expect("seen"),
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                ("20261013", "A증권", 20),
                ("20261001", "B증권", 10),
                ("20260901", "A증권", 10)
            ]
        );
    }

    /// The two TRs' answers fold into one union (the Python `merge_consensus_opinions`): the same
    /// opinion — its target spelled differently — is one row, kept with the TR that first gave it
    /// and filled with a field only the other states; an opinion only the second states is added
    /// with that TR; a row without a firm or an opinion is no row.
    #[test]
    fn the_two_trs_fold_into_one_union() {
        let opinion_tr = json!({"output": [opinion("20261010", "A증권", "90000")]});
        let mut same = opinion("20261010", "A증권", "90000.00");
        same["nday_dprt"] = json!("-3.2");
        let bysec_tr = json!({"output": [
            same,
            opinion("20261008", "C증권", "0"),
            {"stck_bsop_date": "20261009", "mbcr_name": "", "invt_opnn": "매수"}
        ]});
        let (rows, added) = merge(
            None,
            &[
                (&opinion_tr, super::OPINION_TR),
                (&bysec_tr, super::BYSEC_TR),
            ],
            30,
        );
        assert_eq!(added, 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["mbcr_name"], "A증권");
        assert_eq!(rows[0]["source_tr"], super::OPINION_TR);
        assert_eq!(rows[0]["hts_goal_prc"], "90000");
        assert_eq!(rows[0]["nday_dprt"], "-3.2");
        assert_eq!(rows[1]["mbcr_name"], "C증권");
        assert_eq!(rows[1]["source_tr"], super::BYSEC_TR);
        assert_eq!(rows[1]["first_seen_at_ns"], 30);
    }

    /// Never read first, then the longest unread; a code read today waits.
    #[test]
    fn the_plan_reads_each_code_once_a_day() {
        let codes: Vec<String> = ["000660", "005930", "035720"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let at = |text: &str| {
            day(text)
                .and_hms_opt(3, 0, 0)
                .expect("a time")
                .and_utc()
                .timestamp_nanos_opt()
                .expect("in range")
        };
        let held = HashMap::from([
            (
                "000660".to_owned(),
                Kept {
                    rows: Vec::new(),
                    last_read_ns: at("2026-10-13"),
                },
            ),
            (
                "005930".to_owned(),
                Kept {
                    rows: Vec::new(),
                    last_read_ns: at("2026-10-14"),
                },
            ),
        ]);
        assert_eq!(plan(&codes, &held, day("2026-10-14")), ["035720", "000660"]);
    }
}
