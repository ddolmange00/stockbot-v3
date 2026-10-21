//! The KOSPI200 option block of `ui.macro_panel.v1` (`plan/impl/DESK-1018.md` §3.5 C5 · §5.6):
//! the latest session of `options_chain.v1` (`source_id = krx_open_api`, the KRX Open API daily
//! rows the `options_chain` data job writes), reduced on the server to display facts — no score,
//! no verdict:
//!
//! | key | what | computed from |
//! |---|---|---|
//! | `put_call_volume` | Σ put volume ÷ Σ call volume | every monthly series of the session with a volume |
//! | `put_call_oi` | Σ put open interest ÷ Σ call open interest | every monthly series with an open interest |
//! | `expiries[]` | per contract month: the at-the-money strike, the call and put IV there (the ATM IV term structure, nearest month first), the strike of the largest call and put open interest, the month's two ratios | the month's series |
//! | `chains[]` | per contract month (the nearest [`CHAIN_EXPIRIES`]): the strikes within [`CHAIN_HALF_WIDTH`] of the at-the-money strike, call and put side by side (close, volume, open interest, IV) | the index popover's table (P-08) |
//! | `front_oi` | the nearest contract month's open interest at every strike, call and put (`rows[] {strike, call_oi, put_oi}`, strikes ascending) | the month's series — the open-interest chart |
//!
//! # A ratio over a thin month, an IV with no trade (FIX-1021 B7)
//!
//! A put/call ratio whose call side sums under [`THIN_CALL_SUM`] contracts is still computed and
//! served, with `thin_sample: true` — a far month with a handful of calls gave 135 on
//! 2026-10-21, a number of nothing. A row with no trade that session (KRX gave no close, or a
//! volume of 0) carries KRX's placeholder IV (3.00 on the 202706 at-the-money row): its IV is
//! blank with that reason — at the money and in the chain table alike — never shown as the
//! month's volatility.
//!
//! # At the money
//!
//! The strike nearest the session's 코스피 200 close (`underlying_raw`, KRX `idx/kospi_dd_trd`),
//! the lower of two equally near. No close (the index row was not in its answer) = no
//! at-the-money strike, said so — never a strike guessed from the option prices.
//!
//! # Every blank has its reason
//!
//! A value the source left blank carries the dataset's own code in words (`null_reasons`); a ratio
//! with nothing to divide says why. The IV is KRX's number as it states it (percent by its look —
//! the unit is not documented) and the desk says so.
//!
//! # Attribution (KRX Open API terms Art. 10③)
//!
//! Every value here is KRX's; the block carries `attribution` = "한국거래소 통계정보" and the
//! desk draws it on every screen that shows these values (the macro panel block, the popover
//! table). No export path: the block is a read model of the personal desk (Art. 6② · 11②).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, Months, NaiveDate, TimeZone};
use serde_json::{Value, json};
use stock_domain::canonical::OPTIONS_SOURCE_KRX_DAILY;
use stock_domain::lake::options_chain_partition_segment;
use stock_domain::market::MarketId;
use stock_lake::options_chain::{OptionObservation, generation, read_observations};

use super::blank;
use super::envelope::SourceFile;
use super::market_context::LakeFeatures;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// The canonical lake below the repository root.
pub const CANONICAL_REL: &str = "data/lake/canonical";
/// The underlying this block reads.
pub const UNDERLYING: &str = "K200";
/// Months probed back from the current KST month for the newest committed session.
pub const MONTHS_BACK: u32 = 3;
/// Contract months whose chain table is served (nearest first) [U].
pub const CHAIN_EXPIRIES: usize = 4;
/// Strikes served on each side of the at-the-money strike [U].
pub const CHAIN_HALF_WIDTH: usize = 10;
/// A put/call ratio whose call side sums under this many contracts is `thin_sample` [U].
pub const THIN_CALL_SUM: i64 = 100;
/// The attribution KRX's terms require on a screen built from its data (Art. 10③).
pub const KRX_ATTRIBUTION: &str = "한국거래소 통계정보";
/// A read is redone after this long even when the generation did not move (the admission grace,
/// `stock_lake::options_chain::OPTIONS_CHAIN_ADMISSION_DELAY_NS`, makes rows knowable later).
const REREAD_NS: i64 = 5 * 60 * 1_000_000_000;
/// The feature whose age rule the block's session is judged by (`kr_daily`: the last KR session
/// before today) — the same rule as the K200 put/call cell of the volatility section.
const AGE_FEATURE: &str = "kr_opt_k200_put_call";

/// The `null_reasons` codes in words (`stock_domain::canonical::OPTIONS_NULL_CODES`).
fn code_text(code: &str) -> &'static str {
    match code {
        "NOT_IN_SOURCE" => "KRX 일별 응답에 없는 값",
        "FIELD_ABSENT" => "KRX 응답에 그 필드가 없었음",
        "SOURCE_BLANK" => "KRX 가 빈 칸으로 줌(그날 체결 없음 등)",
        "SOURCE_ZERO" => "KRX 가 0 으로 줌 — 옵션 가격·변동성의 0 은 값이 아님",
        "UNDERLYING_ABSENT" => "KRX 지수 응답에 코스피 200 행이 없었음",
        _ => "수집 작업이 빈 까닭을 남기지 않음",
    }
}

/// The reader the materializer keeps between ticks: the newest committed month of the daily
/// rows, re-read when its generation moves.
#[derive(Debug)]
pub struct K200Options {
    root: PathBuf,
    /// `(partition, generation)` of what `observations` holds.
    read_from: Option<(String, u64)>,
    /// When `observations` was read (ns) — a read inside a commit's admission grace misses rows
    /// that become knowable later without a new generation, so a read older than [`REREAD_NS`]
    /// is read again.
    read_at_ns: i64,
    observations: Vec<OptionObservation>,
    problem: Option<String>,
    /// A newer month that did not read while an older one did (G2-T3 L9): the block shows the
    /// older month and says the newer one was skipped, and why — never dropped.
    skipped: Option<String>,
    probed: bool,
}

impl K200Options {
    /// A reader over `<repo_root>/data/lake/canonical`; nothing is read until [`K200Options::refresh`].
    pub fn new(repo_root: &Path) -> K200Options {
        K200Options {
            root: repo_root.join(CANONICAL_REL),
            read_from: None,
            observations: Vec::new(),
            read_at_ns: 0,
            problem: None,
            skipped: None,
            probed: false,
        }
    }

    /// The newest month (of the current KST month and [`MONTHS_BACK`] before it) with a committed
    /// generation; re-read only when that partition or its generation moved.
    pub fn refresh(&mut self, now_us: i64) {
        self.probed = true;
        let now_ns = now_us.saturating_mul(1_000);
        let mut problems = Vec::new();
        for month in month_labels(now_ns) {
            let partition = options_chain_partition_segment(
                MarketId::Kr.code(),
                UNDERLYING,
                OPTIONS_SOURCE_KRX_DAILY,
                &month,
            );
            let current = match generation(&self.root, &partition) {
                Ok(None) => continue,
                Ok(Some(current)) => current,
                Err(error) => {
                    problems.push(format!("{month} 월 구획의 현재 판을 읽지 못함 — {error}"));
                    continue;
                }
            };
            if self.read_from.as_ref() == Some(&(partition.clone(), current))
                && self.problem.is_none()
                && now_ns.saturating_sub(self.read_at_ns) < REREAD_NS
            {
                return;
            }
            match read_observations(&self.root, &partition, now_ns) {
                Ok(rows) if rows.is_empty() => {
                    // Committed but nothing knowable yet (the admission grace): an older month.
                    continue;
                }
                Ok(rows) => {
                    self.observations = rows;
                    self.read_from = Some((partition, current));
                    self.read_at_ns = now_ns;
                    self.problem = None;
                    self.skipped = (!problems.is_empty()).then(|| {
                        format!(
                            "더 새 달을 읽지 못해 {month} 월 판을 보임 — {}",
                            problems.join(" · ")
                        )
                    });
                    return;
                }
                Err(error) => {
                    problems.push(format!("{month} 월 구획을 읽지 못함 — {error}"));
                }
            }
        }
        self.observations.clear();
        self.read_from = None;
        self.skipped = None;
        self.problem = (!problems.is_empty()).then(|| problems.join(" · "));
    }

    /// The `source.files` entry of the read.
    pub fn file(&self) -> SourceFile {
        let base = format!("{CANONICAL_REL}/options_chain");
        let (status, blank_reason) = if let Some(problem) = &self.problem {
            (SourceStatus::Unreadable, Some(problem.clone()))
        } else if self.read_from.is_none() {
            (
                SourceStatus::Missing,
                Some("코스피200 옵션 일별 자료가 아직 없음 — 일별 수집 작업이 쓰기 전".to_string()),
            )
        } else {
            (SourceStatus::Ok, self.skipped.clone())
        };
        SourceFile {
            name: "options_chain_krx",
            path: self
                .read_from
                .as_ref()
                .map_or(base.clone(), |(partition, _)| format!("{base}/{partition}")),
            mtime: None,
            status,
            blank_reason,
        }
    }

    /// The block (module doc) at `now_ns`.
    pub fn block(&self, lake: &LakeFeatures, now_ns: i64) -> Value {
        let mut out = summarize(&self.observations);
        out["source"] = json!("KRX_OPENAPI");
        out["attribution"] = json!(KRX_ATTRIBUTION);
        let session = self.observations.iter().map(|o| o.session).max();
        if let Some(day) = session {
            let label = session_open_ns(day);
            let (stale, rule, _) = lake.daily_age(MarketId::Kr, AGE_FEATURE, label, now_ns);
            out["stale"] = json!(stale);
            out["stale_rule"] = json!(rule);
        } else {
            out["stale"] = Value::Null;
            out["stale_rule"] = Value::Null;
        }
        // The newer month skipped is said on the block (G2-T3 L9), not only on the file line.
        out["skipped_month"] = self.skipped.clone().map_or(Value::Null, Value::String);
        let problem = self.problem.clone();
        let probed = self.probed;
        blank::reason_nulls(&mut out, |key| match (&problem, probed) {
            (Some(problem), _) => blank::error(
                "코스피200 옵션 일별 자료를 읽지 못함",
                "lake options_chain",
                problem,
                None,
            ),
            (None, _) if key == "skipped_month" => {
                blank::not_applicable("건너뛴 달 없음 — 가장 새 달을 읽음")
            }
            (None, false) => blank::not_ready("아직 읽지 않음(첫 틱 전)", None, None, ""),
            (None, true) if session.is_none() => blank::not_ready(
                "코스피200 옵션 일별 자료가 아직 없음 — 한국거래소 일별 수집 작업이 쓰기 전",
                None,
                None,
                "",
            ),
            _ => blank::unjudgeable(
                format!("코스피200 옵션 요약의 {key} 값이 비어 있음"),
                "options_chain.v1",
                "값 없음",
            ),
        });
        out
    }
}

/// `YYYY-MM` of the KST month of `now_ns` and the [`MONTHS_BACK`] before it, newest first.
fn month_labels(now_ns: i64) -> Vec<String> {
    let kst = chrono::FixedOffset::east_opt(9 * 3600).expect("KST");
    let now = chrono::DateTime::from_timestamp_nanos(now_ns).with_timezone(&kst);
    let Some(first) = NaiveDate::from_ymd_opt(now.year(), now.month(), 1) else {
        return Vec::new();
    };
    (0..=MONTHS_BACK)
        .filter_map(|back| first.checked_sub_months(Months::new(back)))
        .map(|month| format!("{:04}-{:02}", month.year(), month.month()))
        .collect()
}

/// 09:00 KST of `day` — the daily label of the KR features the age rule reads.
fn session_open_ns(day: NaiveDate) -> i64 {
    let kst = chrono::FixedOffset::east_opt(9 * 3600).expect("KST");
    day.and_hms_opt(9, 0, 0)
        .and_then(|at| kst.from_local_datetime(&at).single())
        .and_then(|at| at.timestamp_nanos_opt())
        .unwrap_or(0)
}

fn iso(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

/// Four decimals — a ratio of counts.
#[allow(clippy::cast_precision_loss)]
fn ratio(numerator: i64, denominator: i64) -> Option<f64> {
    (denominator > 0)
        .then(|| ((numerator as f64 / denominator as f64) * 10_000.0).round() / 10_000.0)
}

/// Σ of `pick` per side over `rows`, and how many rows had no value.
struct Sums {
    put: i64,
    call: i64,
    blank: usize,
}

fn sums(rows: &[&OptionObservation], pick: impl Fn(&OptionObservation) -> Option<i64>) -> Sums {
    let mut out = Sums {
        put: 0,
        call: 0,
        blank: 0,
    };
    for row in rows {
        match pick(row) {
            Some(value) if row.right == "PUT" => out.put = out.put.saturating_add(value),
            Some(value) => out.call = out.call.saturating_add(value),
            None => out.blank += 1,
        }
    }
    out
}

/// A put/call ratio object with its reason when blank; `thin_sample` when its call side is under
/// [`THIN_CALL_SUM`] (the value is kept).
fn ratio_object(sums: &Sums, what: &str) -> Value {
    let value = ratio(sums.put, sums.call);
    let mut out = json!({
        "value": value,
        "put": sums.put,
        "call": sums.call,
        "rows_without_value": sums.blank,
        "thin_sample": sums.call < THIN_CALL_SUM,
    });
    if value.is_none() {
        out["value_blank_reason"] = blank::unjudgeable(
            format!("콜 {what} 합이 0 — 비율을 낼 수 없음"),
            "options_chain.v1",
            "콜 합 0",
        );
    }
    out
}

/// The at-the-money strike (× 1000) of `strikes` for `underlying`: the nearest, the lower of two.
#[allow(clippy::cast_precision_loss)]
fn atm_strike(strikes: &BTreeSet<i64>, underlying: f64) -> Option<i64> {
    strikes.iter().copied().min_by(|a, b| {
        let da = (*a as f64 / 1000.0 - underlying).abs();
        let db = (*b as f64 / 1000.0 - underlying).abs();
        da.total_cmp(&db).then(a.cmp(b))
    })
}

/// Whether `row` had no trade that session: KRX gave no close, or a volume of 0.
fn untraded(row: &OptionObservation) -> bool {
    row.close.is_none() || row.volume == Some(0)
}

/// A row's IV as served: KRX's number, or why it is blank — the source left it blank, or the row
/// had no trade ([`untraded`]: the IV KRX states for it is a placeholder, module doc).
fn traded_iv(row: &OptionObservation) -> Result<f64, Value> {
    if untraded(row) {
        return Err(blank::unjudgeable(
            "그날 체결 없는 행(종가 없음 또는 거래량 0) — KRX 가 적은 IV 는 자리값이라 변동성으로 쓰지 않음",
            "options_chain.v1 close_raw · volume",
            "체결 없음",
        ));
    }
    row.iv.ok_or_else(|| {
        let code = row.blank_code("iv_raw").unwrap_or("SOURCE_BLANK");
        blank::unjudgeable(code_text(code), "options_chain.v1", code)
    })
}

/// One side's cell of the chain table.
fn side_cell(row: Option<&&OptionObservation>) -> Value {
    let Some(row) = row else {
        return json!({
            "listed": false,
            "close": null,
            "close_blank_reason": blank::not_applicable("그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)"),
            "volume": null,
            "volume_blank_reason": blank::not_applicable("그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)"),
            "open_interest": null,
            "open_interest_blank_reason": blank::not_applicable("그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)"),
            "iv": null,
            "iv_blank_reason": blank::not_applicable("그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)"),
        });
    };
    let iv = traded_iv(row);
    let mut cell = json!({
        "listed": true,
        "close": row.close,
        "volume": row.volume,
        "open_interest": row.open_interest,
        "iv": iv.as_ref().ok(),
    });
    for (key, column) in [
        ("close", "close_raw"),
        ("volume", "volume"),
        ("open_interest", "open_interest"),
    ] {
        if cell[key].is_null() {
            let code = row.blank_code(column).unwrap_or("SOURCE_BLANK");
            cell[format!("{key}_blank_reason")] =
                blank::unjudgeable(code_text(code), "options_chain.v1", code);
        }
    }
    if let Err(why) = iv {
        cell["iv_blank_reason"] = why;
    }
    cell
}

/// The nearest month's open interest at every strike (`front_oi`, module doc): call and put side
/// by side, strikes ascending; a side KRX did not list or gave no open interest for is `null`
/// with why.
fn front_oi(month: &str, rows: &[&OptionObservation], strikes: &BTreeSet<i64>) -> Value {
    let oi = |strike: i64, right: &str| -> (Value, Option<Value>) {
        match rows
            .iter()
            .find(|row| row.strike_milli == strike && row.right == right)
        {
            None => (
                Value::Null,
                Some(blank::not_applicable(
                    "그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)",
                )),
            ),
            Some(row) => match row.open_interest {
                Some(value) => (json!(value), None),
                None => {
                    let code = row.blank_code("open_interest").unwrap_or("SOURCE_BLANK");
                    (
                        Value::Null,
                        Some(blank::unjudgeable(
                            code_text(code),
                            "options_chain.v1",
                            code,
                        )),
                    )
                }
            },
        }
    };
    let table: Vec<Value> = strikes
        .iter()
        .map(|strike| {
            #[allow(clippy::cast_precision_loss)]
            let shown = *strike as f64 / 1000.0;
            let (call, call_why) = oi(*strike, "CALL");
            let (put, put_why) = oi(*strike, "PUT");
            let mut row = json!({"strike": shown, "call_oi": call, "put_oi": put});
            if let Some(why) = call_why {
                row["call_oi_blank_reason"] = why;
            }
            if let Some(why) = put_why {
                row["put_oi_blank_reason"] = why;
            }
            row
        })
        .collect();
    json!({"expiry": month, "rows": table})
}

/// The largest open interest of one side: `{strike, open_interest}`, the lower strike of a tie.
fn max_oi(rows: &[&OptionObservation], right: &str) -> Value {
    let best = rows
        .iter()
        .filter(|row| row.right == right)
        .filter_map(|row| row.open_interest.map(|oi| (oi, row.strike_milli)))
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    match best {
        Some((oi, strike)) if oi > 0 => {
            #[allow(clippy::cast_precision_loss)]
            let strike = strike as f64 / 1000.0;
            json!({ "strike": strike, "open_interest": oi })
        }
        _ => json!({
            "strike": null,
            "strike_blank_reason": blank::unjudgeable(
                "이 월물의 그 옆에 미결제약정이 있는 행이 없음",
                "options_chain.v1",
                "미결제 없음",
            ),
            "open_interest": null,
            "open_interest_blank_reason": blank::unjudgeable(
                "이 월물의 그 옆에 미결제약정이 있는 행이 없음",
                "options_chain.v1",
                "미결제 없음",
            ),
        }),
    }
}

/// The block's facts from the observations of the newest session in `observations` (module doc).
pub fn summarize(observations: &[OptionObservation]) -> Value {
    let Some(session) = observations.iter().map(|o| o.session).max() else {
        return json!({
            "session": null,
            "available_at": null,
            "underlying": null,
            "scope": "MONTHLY_REGULAR",
            "put_call_volume": null,
            "put_call_oi": null,
            "expiries": [],
            "chains": [],
            "front_oi": null,
            "degraded_rows": 0,
        });
    };
    let day: Vec<&OptionObservation> = observations
        .iter()
        .filter(|o| o.session == session && o.observed_at_ns.is_none())
        .collect();
    let available = day.iter().map(|o| o.available_at_ns).max();
    // The session's 코스피 200 close: every row of the day carries the same one (one answer).
    let underlying = day.iter().find_map(|o| o.underlying_price);
    let underlying_code = day
        .iter()
        .find_map(|o| o.blank_code("underlying_raw"))
        .unwrap_or("UNDERLYING_ABSENT");
    let mut by_month: BTreeMap<&str, Vec<&OptionObservation>> = BTreeMap::new();
    for row in &day {
        by_month
            .entry(row.expiry_month.as_str())
            .or_default()
            .push(row);
    }
    let mut expiries = Vec::new();
    let mut chains = Vec::new();
    let mut front = Value::Null;
    for (index, (month, rows)) in by_month.iter().enumerate() {
        let strikes: BTreeSet<i64> = rows.iter().map(|row| row.strike_milli).collect();
        if index == 0 {
            front = front_oi(month, rows, &strikes);
        }
        let atm = underlying.and_then(|close| atm_strike(&strikes, close));
        let at = |right: &str| {
            atm.and_then(|strike| {
                rows.iter()
                    .find(|row| row.strike_milli == strike && row.right == right)
            })
        };
        let iv_at = |right: &str| match (atm, at(right)) {
            (None, _) => (
                None,
                Some(blank::unjudgeable(
                    format!(
                        "기초자산 종가가 없어 등가격 행사가를 정할 수 없음 — {}",
                        code_text(underlying_code)
                    ),
                    "options_chain.v1 underlying_raw",
                    underlying_code,
                )),
            ),
            (Some(_), None) => (
                None,
                Some(blank::not_applicable(
                    "등가격 행사가에 이 옆의 KRX 행이 없음",
                )),
            ),
            (Some(_), Some(row)) => match traded_iv(row) {
                Ok(iv) => (Some(iv), None),
                Err(why) => (None, Some(why)),
            },
        };
        let (call_iv, call_why) = iv_at("CALL");
        let (put_iv, put_why) = iv_at("PUT");
        #[allow(clippy::cast_precision_loss)]
        let atm_value = atm.map(|strike| strike as f64 / 1000.0);
        let mut entry = json!({
            "expiry": month,
            "series": rows.len(),
            "atm_strike": atm_value,
            "call_iv": call_iv,
            "put_iv": put_iv,
            "max_oi_call": max_oi(rows, "CALL"),
            "max_oi_put": max_oi(rows, "PUT"),
            "put_call_volume": ratio_object(&sums(rows, |r| r.volume), "거래량"),
            "put_call_oi": ratio_object(&sums(rows, |r| r.open_interest), "미결제약정"),
        });
        if let Some(why) = call_why {
            entry["call_iv_blank_reason"] = why;
        }
        if let Some(why) = put_why {
            entry["put_iv_blank_reason"] = why;
        }
        if atm.is_none() {
            entry["atm_strike_blank_reason"] = blank::unjudgeable(
                format!(
                    "기초자산(코스피 200) 종가가 없어 등가격 행사가를 정할 수 없음 — {}",
                    code_text(underlying_code)
                ),
                "options_chain.v1 underlying_raw",
                underlying_code,
            );
        }
        expiries.push(entry);
        if index < CHAIN_EXPIRIES {
            chains.push(chain_table(month, rows, &strikes, atm, underlying_code));
        }
    }
    let mut out = json!({
        "session": session.to_string(),
        "available_at": available.map_or(Value::Null, iso),
        "underlying": underlying,
        "scope": "MONTHLY_REGULAR",
        "put_call_volume": ratio_object(&sums(&day, |r| r.volume), "거래량"),
        "put_call_oi": ratio_object(&sums(&day, |r| r.open_interest), "미결제약정"),
        "expiries": expiries,
        "chains": chains,
        "front_oi": front,
        "degraded_rows": day.iter().filter(|o| o.quality == "DEGRADED").count(),
    });
    if underlying.is_none() {
        out["underlying_blank_reason"] = blank::unjudgeable(
            code_text(underlying_code),
            "options_chain.v1 underlying_raw",
            underlying_code,
        );
    }
    out
}

/// One contract month's chain table around the at-the-money strike.
fn chain_table(
    month: &str,
    rows: &[&OptionObservation],
    strikes: &BTreeSet<i64>,
    atm: Option<i64>,
    underlying_code: &str,
) -> Value {
    let Some(atm) = atm else {
        return json!({
            "expiry": month,
            "atm_strike": null,
            "atm_strike_blank_reason": blank::unjudgeable(
                format!("기초자산 종가가 없어 등가격을 정할 수 없음 — {}", code_text(underlying_code)),
                "options_chain.v1 underlying_raw",
                underlying_code,
            ),
            "rows": [],
            "rows_blank_reason": blank::unjudgeable(
                "등가격 행사가가 없어 표의 가운데를 정할 수 없음 — 행사가를 지어내지 않음",
                "options_chain.v1 underlying_raw",
                underlying_code,
            ),
        });
    };
    let ordered: Vec<i64> = strikes.iter().copied().collect();
    let centre = ordered.iter().position(|s| *s == atm).unwrap_or(0);
    let from = centre.saturating_sub(CHAIN_HALF_WIDTH);
    let to = (centre + CHAIN_HALF_WIDTH + 1).min(ordered.len());
    let table: Vec<Value> = ordered[from..to]
        .iter()
        .map(|strike| {
            let side = |right: &str| {
                rows.iter()
                    .find(|row| row.strike_milli == *strike && row.right == right)
            };
            #[allow(clippy::cast_precision_loss)]
            let shown = *strike as f64 / 1000.0;
            json!({
                "strike": shown,
                "atm": *strike == atm,
                "call": side_cell(side("CALL")),
                "put": side_cell(side("PUT")),
            })
        })
        .collect();
    #[allow(clippy::cast_precision_loss)]
    let atm_value = atm as f64 / 1000.0;
    json!({ "expiry": month, "atm_strike": atm_value, "rows": table })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(
        month: &str,
        right: &str,
        strike: i64,
        volume: i64,
        oi: i64,
        iv: Option<f64>,
    ) -> OptionObservation {
        let mut null_reasons = BTreeMap::new();
        if iv.is_none() {
            null_reasons.insert("iv_raw".to_string(), "SOURCE_ZERO".to_string());
        }
        OptionObservation {
            instrument_id: format!("K200-{month}-{}-{strike}", &right[..1]),
            underlying: "K200".to_string(),
            expiry_month: month.to_string(),
            right: right.to_string(),
            strike_milli: strike,
            exchange_code: None,
            session: NaiveDate::from_ymd_opt(2026, 10, 16).expect("date"),
            source_id: "krx_open_api".to_string(),
            observed_at_ns: None,
            close: Some(1.0),
            bid: None,
            ask: None,
            iv,
            delta: None,
            theoretical: None,
            underlying_price: Some(746.4),
            volume: Some(volume),
            open_interest: Some(oi),
            null_reasons,
            available_at_ns: 1_792_192_800_000_000_000,
            quality: "HEALTHY".to_string(),
            revision: 0,
        }
    }

    fn fixture() -> Vec<OptionObservation> {
        vec![
            obs("202611", "CALL", 745_000, 100, 900, Some(20.5)),
            obs("202611", "PUT", 745_000, 300, 1_200, Some(22.0)),
            obs("202611", "CALL", 747_500, 50, 3_000, Some(19.8)),
            obs("202611", "PUT", 747_500, 10, 400, None),
            obs("202611", "CALL", 750_000, 0, 3_000, Some(19.1)),
            obs("202612", "CALL", 745_000, 20, 100, Some(21.0)),
            obs("202612", "PUT", 745_000, 40, 500, Some(23.0)),
        ]
    }

    #[test]
    fn the_ratios_are_put_over_call_of_every_monthly_series() {
        let block = summarize(&fixture());
        assert_eq!(block["session"], "2026-10-16");
        // puts 300 + 10 + 40 = 350, calls 100 + 50 + 0 + 20 = 170
        assert_eq!(block["put_call_volume"]["value"], json!(2.0588));
        assert_eq!(block["put_call_volume"]["put"], 350);
        // OI puts 1200 + 400 + 500 = 2100, calls 900 + 3000 + 3000 + 100 = 7000
        assert_eq!(block["put_call_oi"]["value"], json!(0.3));
    }

    #[test]
    fn the_term_structure_reads_the_atm_strike_of_each_month() {
        let block = summarize(&fixture());
        let nov = &block["expiries"][0];
        assert_eq!(nov["expiry"], "202611");
        // 746.4 is nearer 747.5 (1.1) than 745 (1.4)
        assert_eq!(nov["atm_strike"], json!(747.5));
        assert_eq!(nov["call_iv"], json!(19.8));
        assert!(nov["put_iv"].is_null());
        assert_eq!(nov["put_iv_blank_reason"]["quality"], "SOURCE_ZERO");
        // the largest call OI ties at 3,000 (747.5 and 750): the lower strike
        assert_eq!(nov["max_oi_call"]["strike"], json!(747.5));
        assert_eq!(nov["max_oi_put"]["strike"], json!(745.0));
        let dec = &block["expiries"][1];
        assert_eq!(dec["atm_strike"], json!(745.0));
        assert_eq!(dec["put_iv"], json!(23.0));
    }

    #[test]
    fn the_chain_table_centres_on_the_atm_strike_and_marks_unlisted_sides() {
        let block = summarize(&fixture());
        let table = &block["chains"][0]["rows"];
        assert_eq!(table.as_array().map(Vec::len), Some(3));
        assert_eq!(table[1]["atm"], json!(true));
        let lone = &table[2];
        assert_eq!(lone["strike"], json!(750.0));
        assert_eq!(lone["put"]["listed"], json!(false));
        assert!(lone["put"]["close_blank_reason"].is_object());
    }

    #[test]
    fn without_the_index_close_no_atm_strike_is_invented() {
        let mut rows = fixture();
        for row in &mut rows {
            row.underlying_price = None;
            row.null_reasons.insert(
                "underlying_raw".to_string(),
                "UNDERLYING_ABSENT".to_string(),
            );
        }
        let block = summarize(&rows);
        assert!(block["underlying"].is_null());
        assert_eq!(
            block["underlying_blank_reason"]["quality"],
            "UNDERLYING_ABSENT"
        );
        assert!(block["expiries"][0]["atm_strike"].is_null());
        assert!(block["expiries"][0]["call_iv"].is_null());
        assert_eq!(block["chains"][0]["rows"], json!([]));
        assert!(block["chains"][0]["rows_blank_reason"].is_object());
        // the ratios do not need the index
        assert_eq!(block["put_call_oi"]["value"], json!(0.3));
    }

    /// FIX-1021 B7: an at-the-money row with no trade carries KRX's placeholder IV (3.00 on the
    /// 202706 row of 2026-10-21) — blank with why, in the term structure and the chain table.
    #[test]
    fn a_placeholder_iv_of_an_untraded_row_is_blank() {
        let mut rows = fixture();
        for right in ["CALL", "PUT"] {
            let mut far = obs("202706", right, 747_500, 0, 3, Some(300.0));
            far.close = None;
            rows.push(far);
        }
        let block = summarize(&rows);
        let far = &block["expiries"][2];
        assert_eq!(far["expiry"], "202706");
        assert_eq!(far["atm_strike"], json!(747.5));
        assert!(far["call_iv"].is_null() && far["put_iv"].is_null());
        assert_eq!(far["call_iv_blank_reason"]["quality"], "체결 없음");
        // The traded month keeps KRX's number; the untraded 750 call of November is blank too.
        assert_eq!(block["expiries"][0]["call_iv"], json!(19.8));
        let lone = &block["chains"][0]["rows"][2];
        assert!(lone["call"]["iv"].is_null());
        assert_eq!(lone["call"]["iv_blank_reason"]["quality"], "체결 없음");
    }

    /// FIX-1021 B7: a ratio over fewer than 100 calls is kept and marked `thin_sample`.
    #[test]
    fn a_ratio_over_few_calls_is_kept_and_marked_thin() {
        let block = summarize(&fixture());
        let dec = &block["expiries"][1];
        // December: call volume 20 → thin; call OI 100 → not thin.
        assert_eq!(dec["put_call_volume"]["value"], json!(2.0));
        assert_eq!(dec["put_call_volume"]["thin_sample"], json!(true));
        assert_eq!(dec["put_call_oi"]["thin_sample"], json!(false));
        assert_eq!(block["put_call_oi"]["thin_sample"], json!(false));
    }

    /// FIX-1021 B7: the front month's open interest at every strike, call and put.
    #[test]
    fn the_front_month_oi_is_served_per_strike() {
        let block = summarize(&fixture());
        let front = &block["front_oi"];
        assert_eq!(front["expiry"], "202611");
        let rows = front["rows"].as_array().unwrap();
        let strikes: Vec<f64> = rows.iter().map(|r| r["strike"].as_f64().unwrap()).collect();
        assert_eq!(strikes, [745.0, 747.5, 750.0]);
        assert_eq!(rows[0]["call_oi"], json!(900));
        assert_eq!(rows[0]["put_oi"], json!(1_200));
        assert_eq!(rows[2]["call_oi"], json!(3_000));
        assert!(rows[2]["put_oi"].is_null());
        assert_eq!(rows[2]["put_oi_blank_reason"]["code"], "NOT_APPLICABLE");
    }

    #[test]
    fn nothing_read_is_a_blank_block_not_zeros() {
        let block = summarize(&[]);
        assert!(block["put_call_volume"].is_null());
        assert_eq!(block["expiries"], json!([]));
    }
}
