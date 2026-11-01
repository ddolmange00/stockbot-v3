//! The KOSPI200 option block of `ui.macro_panel.v1` (`plan/impl/DESK-1018.md` §3.5 C5 · §5.6):
//! the latest session of `options_chain.v1` (`source_id = krx_open_api`, the KRX Open API daily
//! rows the `options_chain` data job writes), reduced on the server to display facts — no score,
//! no verdict:
//!
//! | key | what | computed from |
//! |---|---|---|
//! | `put_call_volume` | Σ put volume ÷ Σ call volume | every monthly series of the session with a volume |
//! | `put_call_oi` | Σ put open interest ÷ Σ call open interest | every monthly series with an open interest |
//! | `expiries[]` | per contract month: the at-the-money strike, the call and put IV there (the ATM IV term structure, nearest month first), the strike of the largest call and put open interest, the month's two ratios; its last trading day (`expiry_date`) and the sessions left through it (`sessions_to_expiry`: today while its close is ahead, then the open days through it) | the month's series; the KRX rule (second Thursday, the previous open day when closed — `stock_data::event_windows::kr_option_expiry`) on the deployment's KR trading-day calendar ([`K200Options::block`]) |
//! | `chains[]` | per contract month (the nearest [`CHAIN_EXPIRIES`]): the strikes within [`CHAIN_HALF_WIDTH`] of the at-the-money strike, call and put side by side (close, volume, open interest, IV) | the index popover's table (P-08) |
//! | `front_oi` | the nearest contract month's open interest at every strike, call and put (`rows[] {strike, call_oi, put_oi}`, strikes ascending) | the month's series — the open-interest chart |
//! | `reading` | the block's reading in sentences ([`READING_RULE`], `authority = EXPLANATION_ONLY`): `lines[] {topic, scope, text, numbers}` — "Reading" below | the facts above |
//!
//! # Reading (정민님 2026-10-25 "옵션도 해석 필요")
//!
//! Fixed rules, no model, each sentence with the numbers it rests on; a description of the
//! session, not a signal — the runner, the screening and every score never read it. `scope` says which
//! figure a line is: `FRONT_MONTH` (the nearest contract month) or `ALL_MONTHS` (every monthly
//! series) — the two put/call ratios differ (0.43 against 1.19 on 2026-10-23).
//!
//! | `topic` | rule |
//! |---|---|
//! | `PUT_CALL_OI` | Σ put OI ÷ Σ call OI of the scope, the larger side's multiple of the other (풋 우위 · 콜 우위); a call side under [`THIN_CALL_SUM`] is said to be thin |
//! | `PUT_CALL_DIVERGENCE` | only when the front month and all months lean opposite ways: the month holding most of the side all months lean to, its share and its own ratio |
//! | `OI_WALLS` | within [`WALL_BAND`] of the 코스피 200 close: the largest call OI above the close (read as resistance) and the largest put OI below it (read as support), the nearer strike of a tie; the month's overall largest of a side is named when it is larger |
//! | `MAX_PAIN` | the listed strike minimising Σ call OI × max(0, S − K) + Σ put OI × max(0, K − S) over the front month (the lower of a tie); a row whose OI the source left blank stops it (never counted as 0) |
//! | `IV_SKEW` | the traded put nearest close × (1 − [`SKEW_DISTANCE`]) against the traded call nearest close × (1 + [`SKEW_DISTANCE`]) — KRX's IV as stated (unit undocumented); the at-the-money pair beside it |
//!
//! A line that cannot be said is `text: null` with its cause (no close, a blank OI, an untraded
//! row) — never a filler sentence.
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
use stock_data::calendar::{TradingDayVerdict, trading_days_between};
use stock_data::event_windows::{OpenDaySearch, kr_option_expiry};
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
/// The version of the block's reading (`reading`) rules.
pub const READING_RULE: &str = "k200-options-reading.2026-10-25.1";
/// The open-interest walls are looked for within this fraction of the 코스피 200 close [U].
pub const WALL_BAND: f64 = 0.10;
/// The IV skew compares the put and the call this fraction away from the close [U].
pub const SKEW_DISTANCE: f64 = 0.05;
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

    /// The monthly put/call of open interest of every session this reader holds — every monthly
    /// series of the session summed (all months, not the front month's: 1.18 against the front
    /// month's 0.47 on 2026-10-30), from the newest partition month's rows ([`summarize`]'s
    /// `put_call_oi`, session by session), oldest first; a session whose
    /// call side sums to 0 is left out (`ui.market_direction.v1`'s option read ranks today's among
    /// them).
    pub fn put_call_oi_sessions(&self) -> Vec<(NaiveDate, f64)> {
        let mut days: Vec<NaiveDate> = self.observations.iter().map(|o| o.session).collect();
        days.sort_unstable();
        days.dedup();
        days.into_iter()
            .filter_map(|day| {
                let rows: Vec<&OptionObservation> = self
                    .observations
                    .iter()
                    .filter(|o| o.session == day && o.observed_at_ns.is_none())
                    .collect();
                let oi = sums(&rows, |r| r.open_interest);
                ratio(oi.put, oi.call).map(|value| (day, value))
            })
            .collect()
    }

    /// The block (module doc) at `now_ns`; each contract month's last trading day and the open days
    /// to it are read on `calendar` (the deployment's KR trading-day calendar, or why there is none
    /// — [`expiry_days`]).
    pub fn block(&self, lake: &LakeFeatures, now_ns: i64, calendar: ExpiryCalendar<'_>) -> Value {
        let mut out = summarize(&self.observations);
        expiry_days(
            &mut out,
            calendar,
            kst_today(now_ns),
            kst_before_close(now_ns),
        );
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

/// The KR trading-day calendar a block's expiry days are read on (the deployment's, through
/// `--shadow-config`), or why there is none.
pub type ExpiryCalendar<'a> = Result<&'a dyn TradingDayVerdict, &'a str>;

/// The KST date of `now_ns`.
/// Whether the KR regular session's close (15:30 KST) is still ahead at `now_ns` — today counts
/// toward [`expiry_days`]' sessions left only then (and only on an open day).
fn kst_before_close(now_ns: i64) -> bool {
    use chrono::Timelike;
    let kst = chrono::FixedOffset::east_opt(9 * 3600).expect("KST");
    let t = chrono::DateTime::from_timestamp_nanos(now_ns).with_timezone(&kst);
    t.hour() * 60 + t.minute() < 15 * 60 + 30
}

fn kst_today(now_ns: i64) -> NaiveDate {
    let kst = chrono::FixedOffset::east_opt(9 * 3600).expect("KST");
    chrono::DateTime::from_timestamp_nanos(now_ns)
        .with_timezone(&kst)
        .date_naive()
}

/// Puts on every `expiries[]` entry of `out` its last trading day (`expiry_date`,
/// [`kr_option_expiry`]: the month's second Thursday, the previous open day when it is closed) and
/// the sessions left through it (`sessions_to_expiry`): today when it is an open day and its close
/// is still ahead (`before_close`), then every open day after it through the last trading day — the
/// desk count (lead 2026-11-01 on 정민님's leave): 1 on the last day before its close, 0 after it.
/// Both read on `calendar`. A month the calendar cannot answer for is `null` with why — never a date
/// from the weekday rule alone, never a partial count.
fn expiry_days(
    out: &mut Value,
    calendar: ExpiryCalendar<'_>,
    today: NaiveDate,
    before_close: bool,
) {
    let Some(expiries) = out.get_mut("expiries").and_then(Value::as_array_mut) else {
        return;
    };
    for entry in expiries.iter_mut() {
        let month = entry["expiry"].as_str().unwrap_or_default().to_string();
        let day = calendar
            .map_err(|why| {
                blank::not_ready(
                    format!("최종거래일을 셀 KR 거래일 달력이 없음 — {why}"),
                    None,
                    None,
                    "",
                )
            })
            .and_then(|calendar| last_trading_day(&month, calendar).map(|day| (day, calendar)));
        let (date, sessions) = match day {
            Ok((day, calendar)) => {
                let today_left = before_close && calendar.is_open_day(today) == Some(true);
                (
                    Ok(day),
                    sessions_after(today, day, calendar).map(|n| n + u32::from(today_left)),
                )
            }
            Err(why) => (Err(why.clone()), Err(why)),
        };
        match date {
            Ok(day) => entry["expiry_date"] = json!(day.to_string()),
            Err(why) => {
                entry["expiry_date"] = Value::Null;
                entry["expiry_date_blank_reason"] = why;
            }
        }
        match sessions {
            Ok(n) => entry["sessions_to_expiry"] = json!(n),
            Err(why) => {
                entry["sessions_to_expiry"] = Value::Null;
                entry["sessions_to_expiry_blank_reason"] = why;
            }
        }
    }
}

/// The last trading day of contract month `month` (`YYYYMM`) on `calendar`.
fn last_trading_day(month: &str, calendar: &dyn TradingDayVerdict) -> Result<NaiveDate, Value> {
    let year = month.get(..4).and_then(|y| y.parse::<i32>().ok());
    let number = month.get(4..).and_then(|m| m.parse::<u32>().ok());
    let (Some(year), Some(number)) = (year, number) else {
        return Err(blank::unjudgeable(
            format!("월물 표기 {month} 가 YYYYMM 이 아니어서 최종거래일을 정하지 못함"),
            "options_chain.v1 expiry_month",
            "형식 불일치",
        ));
    };
    match kr_option_expiry(year, number, calendar) {
        Ok(OpenDaySearch::Found(day)) => Ok(day),
        Ok(OpenDaySearch::Unresolved(reason)) => Err(blank::unjudgeable(
            format!(
                "{} 최종거래일(둘째 목요일 또는 그 앞 개장일)의 개장 여부가 배포 설정의 KR 거래일 달력에 없음",
                month_text(month)
            ),
            "KR 거래일 달력(--shadow-config)",
            reason.code(),
        )),
        Err(error) => Err(blank::error(
            format!("{} 최종거래일을 계산하지 못함", month_text(month)),
            "stock_data::event_windows::kr_option_expiry",
            &error.to_string(),
            None,
        )),
    }
}

/// The open days after `today` through `day` on `calendar` (0 when `day` is today).
fn sessions_after(
    today: NaiveDate,
    day: NaiveDate,
    calendar: &dyn TradingDayVerdict,
) -> Result<u32, Value> {
    if day < today {
        return Err(blank::not_applicable(format!(
            "최종거래일 {day} 이 지남 — 다음 일별 자료가 오기 전 지난 월물"
        )));
    }
    match trading_days_between(calendar, today, day) {
        Ok(Some(n)) => Ok(n),
        Ok(None) => Err(blank::not_ready(
            format!(
                "{today} 부터 {day} 사이에 배포 설정의 KR 거래일 달력이 모르는 날이 있어 거래일을 세지 않음"
            ),
            None,
            None,
            "",
        )),
        Err(error) => Err(blank::error(
            "만기까지 거래일을 세지 못함",
            "stock_data::calendar::trading_days_between",
            &error.to_string(),
            None,
        )),
    }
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
            "reading": null,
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
    let all_oi = sums(&day, |r| r.open_interest);
    let reading = reading(&by_month, &all_oi, underlying, underlying_code);
    let mut out = json!({
        "session": session.to_string(),
        "available_at": available.map_or(Value::Null, iso),
        "underlying": underlying,
        "scope": "MONTHLY_REGULAR",
        "put_call_volume": ratio_object(&sums(&day, |r| r.volume), "거래량"),
        "put_call_oi": ratio_object(&all_oi, "미결제약정"),
        "expiries": expiries,
        "chains": chains,
        "front_oi": front,
        "reading": reading,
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

/// `202611` → `2026년 11월물`.
fn month_text(month: &str) -> String {
    match (month.get(..4), month.get(4..6)) {
        (Some(year), Some(m)) => format!("{year}년 {}월물", m.trim_start_matches('0')),
        _ => format!("{month}월물"),
    }
}

/// `1234567` → `1,234,567` (a sign kept).
fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// A strike × 1000 as KRX writes it: `900`, `862.5`, `1,595`.
fn strike_text(milli: i64) -> String {
    let whole = thousands(milli.div_euclid(1000));
    match milli.rem_euclid(1000) {
        0 => whole,
        frac => format!("{whole}.{}", format!("{frac:03}").trim_end_matches('0')),
    }
}

/// A strike × 1000 as a number.
#[allow(clippy::cast_precision_loss)]
fn strike_value(milli: i64) -> f64 {
    milli as f64 / 1000.0
}

/// `level` against `close` in percent, one decimal, signed (`+4.3%` · `−7.3%`).
fn gap_text(level: f64, close: f64) -> (f64, String) {
    let pct = ((level / close - 1.0) * 1000.0).round() / 10.0;
    let text = if pct > 0.0 {
        format!("+{pct:.1}%")
    } else if pct < 0.0 {
        format!("−{:.1}%", -pct)
    } else {
        "0.0%".to_string()
    };
    (pct, text)
}

/// One reading line: its sentence and the numbers it rests on, or why it has none.
fn reading_line(topic: &str, scope: &str, said: Result<(String, Value), Value>) -> Value {
    match said {
        Ok((text, numbers)) => {
            json!({"topic": topic, "scope": scope, "text": text, "numbers": numbers})
        }
        Err(why) => json!({
            "topic": topic,
            "scope": scope,
            "text": null,
            "text_blank_reason": why.clone(),
            "numbers": null,
            "numbers_blank_reason": why,
        }),
    }
}

/// Which side an open-interest sum leans to: `PUT` · `CALL` · `EVEN`.
fn lean(sums: &Sums) -> &'static str {
    match sums.put.cmp(&sums.call) {
        std::cmp::Ordering::Greater => "PUT",
        std::cmp::Ordering::Less => "CALL",
        std::cmp::Ordering::Equal => "EVEN",
    }
}

/// The put/call open-interest sentence of `scope_words` (근월물 · 전체 월물).
#[allow(clippy::cast_precision_loss)]
fn put_call_line(sums: &Sums, scope_words: &str) -> Result<(String, Value), Value> {
    let Some(value) = ratio(sums.put, sums.call) else {
        return Err(blank::unjudgeable(
            format!("{scope_words} 콜 미결제 합이 0 — 풋/콜 비율을 낼 수 없음"),
            "options_chain.v1 open_interest",
            "콜 합 0",
        ));
    };
    let side = match lean(sums) {
        "PUT" => format!(
            "풋이 콜의 {:.2}배 — 풋 우위",
            sums.put as f64 / sums.call as f64
        ),
        "CALL" if sums.put > 0 => format!(
            "콜이 풋의 {:.2}배 — 콜 우위",
            sums.call as f64 / sums.put as f64
        ),
        "CALL" => "풋 미결제 0 — 콜만 쌓임".to_string(),
        _ => "풋·콜 미결제가 같음".to_string(),
    };
    let thin = sums.call < THIN_CALL_SUM;
    let caveat = if thin {
        format!(" · 콜 {}계약뿐이라 표본이 얇음", thousands(sums.call))
    } else {
        String::new()
    };
    Ok((
        format!(
            "{scope_words} 미결제 풋/콜 {value:.2} — 콜 {} · 풋 {}계약, {side}{caveat}",
            thousands(sums.call),
            thousands(sums.put)
        ),
        json!({
            "put_call_oi": value,
            "call_oi": sums.call,
            "put_oi": sums.put,
            "lean": lean(sums),
            "thin_sample": thin,
        }),
    ))
}

/// When the front month and all months lean opposite ways: the month holding most of the side
/// all months lean to.
#[allow(clippy::cast_precision_loss)]
fn divergence_line(
    by_month: &BTreeMap<&str, Vec<&OptionObservation>>,
    front: &Sums,
    all: &Sums,
) -> Option<Value> {
    let (front_lean, all_lean) = (lean(front), lean(all));
    if front_lean == all_lean || front_lean == "EVEN" || all_lean == "EVEN" {
        return None;
    }
    let right_put = all_lean == "PUT";
    let (month, month_sums) = by_month
        .iter()
        .map(|(month, rows)| (*month, sums(rows, |r| r.open_interest)))
        .max_by_key(|(_, s)| if right_put { s.put } else { s.call })?;
    let (held, total, word) = if right_put {
        (month_sums.put, all.put, "풋")
    } else {
        (month_sums.call, all.call, "콜")
    };
    let share = if total > 0 {
        ((held as f64 / total as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let month_ratio = ratio(month_sums.put, month_sums.call);
    let ratio_words = month_ratio.map_or_else(
        || "콜 0 — 비율 없음".to_string(),
        |r| format!("풋/콜 {r:.2}"),
    );
    Some(reading_line(
        "PUT_CALL_DIVERGENCE",
        "ALL_MONTHS",
        Ok((
            format!(
                "근월물과 전체 월물이 반대 방향 — {word} 미결제가 가장 많은 월물은 {}({word} {}계약 · 전체 {word}의 {share:.1}% · {ratio_words})",
                month_text(month),
                thousands(held)
            ),
            {
                let mut numbers = json!({
                    "month": month,
                    "side": if right_put { "PUT" } else { "CALL" },
                    "open_interest": held,
                    "share_pct": share,
                    "month_put_call_oi": month_ratio,
                });
                blank::reason_nulls(&mut numbers, |_| {
                    blank::unjudgeable(
                        format!("{} 콜 미결제 합이 0 — 비율을 낼 수 없음", month_text(month)),
                        "options_chain.v1 open_interest",
                        "콜 합 0",
                    )
                });
                numbers
            },
        )),
    ))
}

/// The largest open interest of `right` among `rows` whose strike passes `keep`: `(strike × 1000,
/// open interest)`, the strike nearer `close` on a tie.
fn wall(
    rows: &[&OptionObservation],
    right: &str,
    close: f64,
    keep: impl Fn(f64) -> bool,
) -> Option<(i64, i64)> {
    rows.iter()
        .filter(|row| row.right == right && keep(strike_value(row.strike_milli)))
        .filter_map(|row| row.open_interest.map(|oi| (row.strike_milli, oi)))
        .filter(|(_, oi)| *oi > 0)
        .max_by(|a, b| {
            let da = (strike_value(a.0) - close).abs();
            let db = (strike_value(b.0) - close).abs();
            a.1.cmp(&b.1).then(db.total_cmp(&da))
        })
}

/// The front month's open-interest walls within [`WALL_BAND`] of the close: the largest call
/// above (read as resistance), the largest put below (read as support); the month's overall
/// largest call or put when it sits outside the band is named too.
fn walls_line(
    month: &str,
    rows: &[&OptionObservation],
    close: f64,
) -> Result<(String, Value), Value> {
    let (low, high) = (close * (1.0 - WALL_BAND), close * (1.0 + WALL_BAND));
    let call = wall(rows, "CALL", close, |k| k > close && k <= high);
    let put = wall(rows, "PUT", close, |k| k < close && k >= low);
    if call.is_none() && put.is_none() {
        return Err(blank::unjudgeable(
            format!(
                "{} 종가 위·아래 {:.0}% 안에 미결제약정이 있는 행이 없음",
                month_text(month),
                WALL_BAND * 100.0
            ),
            "options_chain.v1 open_interest",
            "미결제 없음",
        ));
    }
    let side = |found: Option<(i64, i64)>, word: &str, role: &str| match found {
        Some((strike, oi)) => {
            let (_, gap) = gap_text(strike_value(strike), close);
            format!(
                "{word} {} ({}계약, {gap}) = {role}",
                strike_text(strike),
                thousands(oi)
            )
        }
        None => format!("{word} 쪽은 띠 안에 미결제 있는 행이 없음"),
    };
    let mut text = format!(
        "{} 종가 {close:.2} 위·아래 {:.0}% 안 미결제 최대 — {} · {}",
        month_text(month),
        WALL_BAND * 100.0,
        side(call, "콜", "위쪽 저항으로 읽히는 자리"),
        side(put, "풋", "아래쪽 지지로 읽히는 자리"),
    );
    let mut outside = Vec::new();
    for (right, word, inside) in [("CALL", "콜", call), ("PUT", "풋", put)] {
        let overall = wall(rows, right, close, |_| true);
        if let Some((strike, oi)) = overall
            && inside.is_none_or(|(_, held)| oi > held)
        {
            let (_, gap) = gap_text(strike_value(strike), close);
            outside.push(format!(
                "{word} {} ({}계약, {gap})",
                strike_text(strike),
                thousands(oi)
            ));
        }
    }
    if !outside.is_empty() {
        text.push_str(&format!(
            " · 월물 전체로는 {} 가 가장 많음",
            outside.join(" · ")
        ));
    }
    let side_value = |found: Option<(i64, i64)>| {
        found.map_or(Value::Null, |(strike, oi)| {
            json!({"strike": strike_value(strike), "open_interest": oi, "gap_pct": gap_text(strike_value(strike), close).0})
        })
    };
    let mut numbers = json!({
        "close": close,
        "band_pct": WALL_BAND * 100.0,
        "call_wall": side_value(call),
        "put_wall": side_value(put),
    });
    blank::reason_nulls(&mut numbers, |key| {
        blank::unjudgeable(
            format!(
                "{} 종가 위·아래 {:.0}% 안 {} 쪽에 미결제 있는 행이 없음",
                month_text(month),
                WALL_BAND * 100.0,
                if key == "call_wall" { "콜" } else { "풋" }
            ),
            "options_chain.v1 open_interest",
            "미결제 없음",
        )
    });
    Ok((text, numbers))
}

/// The front month's max pain: the listed strike at which the options' intrinsic value at expiry,
/// Σ call OI × max(0, S − K) + Σ put OI × max(0, K − S), is smallest (the lower strike of a tie).
/// A row whose open interest the source left blank stops it — never counted as 0.
#[allow(clippy::cast_precision_loss)]
fn max_pain_line(
    month: &str,
    rows: &[&OptionObservation],
    close: Option<f64>,
) -> Result<(String, Value), Value> {
    let blank_rows: Vec<&&OptionObservation> = rows
        .iter()
        .filter(|row| row.open_interest.is_none())
        .collect();
    if let Some(first) = blank_rows.first() {
        let code = first.blank_code("open_interest").unwrap_or("SOURCE_BLANK");
        return Err(blank::unjudgeable(
            format!(
                "{} {}개 행의 미결제약정이 비어 있어 맥스페인을 계산하지 않음 — {}",
                month_text(month),
                blank_rows.len(),
                code_text(code)
            ),
            "options_chain.v1 open_interest",
            code,
        ));
    }
    let strikes: BTreeSet<i64> = rows.iter().map(|row| row.strike_milli).collect();
    let pay = |settle: f64| -> f64 {
        rows.iter()
            .map(|row| {
                let k = strike_value(row.strike_milli);
                let oi = row.open_interest.unwrap_or(0) as f64;
                if row.right == "PUT" {
                    oi * (k - settle).max(0.0)
                } else {
                    oi * (settle - k).max(0.0)
                }
            })
            .sum()
    };
    let total_oi: i64 = rows.iter().filter_map(|row| row.open_interest).sum();
    if total_oi <= 0 {
        return Err(blank::unjudgeable(
            format!("{} 미결제약정 합이 0 — 맥스페인 없음", month_text(month)),
            "options_chain.v1 open_interest",
            "미결제 없음",
        ));
    }
    let best = strikes
        .iter()
        .map(|strike| (*strike, pay(strike_value(*strike))))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let Some((strike, _)) = best else {
        return Err(blank::unjudgeable(
            format!("{} 행사가가 없음", month_text(month)),
            "options_chain.v1 strike",
            "행 없음",
        ));
    };
    let level = strike_value(strike);
    let (gap, gap_words) = match close {
        Some(close) => {
            let (pct, text) = gap_text(level, close);
            (json!(pct), format!(" · 종가 {close:.2} 대비 {text}"))
        }
        None => (Value::Null, String::new()),
    };
    let mut numbers =
        json!({"max_pain": level, "close": close, "gap_pct": gap, "open_interest": total_oi});
    if close.is_none() {
        let why = blank::unjudgeable(
            "KRX 지수 응답에 코스피 200 종가가 없어 차이를 내지 않음",
            "options_chain.v1 underlying_raw",
            "UNDERLYING_ABSENT",
        );
        numbers["close_blank_reason"] = why.clone();
        numbers["gap_pct_blank_reason"] = why;
    }
    Ok((
        format!(
            "{} 맥스페인 {} — 만기 정산가가 여기면 옵션 매수 쪽 내재가치 합이 가장 작음{gap_words}",
            month_text(month),
            strike_text(strike)
        ),
        numbers,
    ))
}

/// The listed row of `right` nearest `level` (the lower strike of a tie).
fn nearest<'a>(
    rows: &[&'a OptionObservation],
    right: &str,
    level: f64,
) -> Option<&'a OptionObservation> {
    rows.iter()
        .copied()
        .filter(|row| row.right == right)
        .min_by(|a, b| {
            let da = (strike_value(a.strike_milli) - level).abs();
            let db = (strike_value(b.strike_milli) - level).abs();
            da.total_cmp(&db).then(a.strike_milli.cmp(&b.strike_milli))
        })
}

/// The front month's IV skew: the put nearest close × (1 − [`SKEW_DISTANCE`]) against the call
/// nearest close × (1 + [`SKEW_DISTANCE`]), each a traded row ([`traded_iv`]); the at-the-money
/// pair beside it when both traded.
fn skew_line(
    month: &str,
    rows: &[&OptionObservation],
    close: f64,
    atm: Option<i64>,
) -> Result<(String, Value), Value> {
    let away = SKEW_DISTANCE * 100.0;
    let put = nearest(rows, "PUT", close * (1.0 - SKEW_DISTANCE));
    let call = nearest(rows, "CALL", close * (1.0 + SKEW_DISTANCE));
    let (Some(put), Some(call)) = (put, call) else {
        return Err(blank::not_applicable(format!(
            "{} 에 풋 또는 콜 행이 없음 — 스큐를 비교할 짝 없음",
            month_text(month)
        )));
    };
    let iv = |row: &OptionObservation, word: &str| {
        traded_iv(row).map_err(|why| {
            let text = why["text"].as_str().unwrap_or("IV 없음").to_string();
            blank::unjudgeable(
                format!(
                    "{} {word} {} 행 IV 없음 — {text}",
                    month_text(month),
                    strike_text(row.strike_milli)
                ),
                "options_chain.v1 iv_raw",
                why["quality"].as_str().unwrap_or("값 없음"),
            )
        })
    };
    let put_iv = iv(put, "풋")?;
    let call_iv = iv(call, "콜")?;
    let diff = ((put_iv - call_iv) * 10.0).round() / 10.0;
    let lean = if diff > 0.0 {
        format!("풋이 {diff:.1} 높음 — 하락 대비 풋이 더 비싸게 거래됨")
    } else if diff < 0.0 {
        format!("콜이 {:.1} 높음 — 상승 쪽 콜이 더 비싸게 거래됨", -diff)
    } else {
        "풋·콜 IV 같음".to_string()
    };
    let at = |right: &str| {
        atm.and_then(|strike| {
            rows.iter()
                .find(|row| row.strike_milli == strike && row.right == right)
        })
        .and_then(|row| traded_iv(row).ok())
    };
    let atm_words = match (atm, at("CALL"), at("PUT")) {
        (Some(strike), Some(c), Some(p)) => {
            format!(" (등가격 {} 콜 {c:.1} · 풋 {p:.1})", strike_text(strike))
        }
        _ => String::new(),
    };
    Ok((
        format!(
            "{} 종가 {away:.0}% 바깥 IV(KRX 표기) — 풋 {} {put_iv:.1} · 콜 {} {call_iv:.1}: {lean}{atm_words}",
            month_text(month),
            strike_text(put.strike_milli),
            strike_text(call.strike_milli)
        ),
        json!({
            "distance_pct": away,
            "put_strike": strike_value(put.strike_milli),
            "put_iv": put_iv,
            "call_strike": strike_value(call.strike_milli),
            "call_iv": call_iv,
            "put_minus_call": diff,
        }),
    ))
}

/// The block's reading (`reading`, [`READING_RULE`]): fixed rules over the session's facts, each
/// sentence with the numbers it rests on — a description, not a signal (no score, nothing the
/// runner or the screens read).
fn reading(
    by_month: &BTreeMap<&str, Vec<&OptionObservation>>,
    all_oi: &Sums,
    close: Option<f64>,
    underlying_code: &str,
) -> Value {
    let Some((month, rows)) = by_month.iter().next() else {
        return Value::Null;
    };
    let front_oi = sums(rows, |r| r.open_interest);
    let no_close = || {
        blank::unjudgeable(
            format!(
                "코스피 200 종가가 없어 종가 기준 줄을 쓰지 않음 — {}",
                code_text(underlying_code)
            ),
            "options_chain.v1 underlying_raw",
            underlying_code,
        )
    };
    let strikes: BTreeSet<i64> = rows.iter().map(|row| row.strike_milli).collect();
    let atm = close.and_then(|c| atm_strike(&strikes, c));
    let front_words = format!("근월물({})", month_text(month));
    let mut lines = vec![
        reading_line(
            "PUT_CALL_OI",
            "FRONT_MONTH",
            put_call_line(&front_oi, &front_words),
        ),
        reading_line(
            "PUT_CALL_OI",
            "ALL_MONTHS",
            put_call_line(all_oi, "전체 월물"),
        ),
    ];
    if let Some(line) = divergence_line(by_month, &front_oi, all_oi) {
        lines.push(line);
    }
    lines.push(reading_line(
        "OI_WALLS",
        "FRONT_MONTH",
        close.map_or_else(|| Err(no_close()), |c| walls_line(month, rows, c)),
    ));
    lines.push(reading_line(
        "MAX_PAIN",
        "FRONT_MONTH",
        max_pain_line(month, rows, close),
    ));
    lines.push(reading_line(
        "IV_SKEW",
        "FRONT_MONTH",
        close.map_or_else(|| Err(no_close()), |c| skew_line(month, rows, c, atm)),
    ));
    json!({
        "rule": READING_RULE,
        "authority": "EXPLANATION_ONLY",
        "front_month": month,
        "lines": lines,
    })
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

    fn line<'a>(block: &'a Value, topic: &str, scope: &str) -> &'a Value {
        block["reading"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["topic"] == topic && l["scope"] == scope)
            .unwrap_or_else(|| panic!("no {topic} {scope} line"))
    }

    /// 정민님 2026-10-25 "옵션도 해석 필요": the two put/call ratios are labelled by scope.
    #[test]
    fn the_reading_labels_the_front_month_and_all_months_ratios() {
        let block = summarize(&fixture());
        assert_eq!(block["reading"]["rule"], READING_RULE);
        assert_eq!(block["reading"]["authority"], "EXPLANATION_ONLY");
        let front = line(&block, "PUT_CALL_OI", "FRONT_MONTH");
        // November: calls 900 + 3,000 + 3,000 = 6,900, puts 1,200 + 400 = 1,600.
        assert_eq!(front["numbers"]["put_call_oi"], json!(0.2319));
        assert_eq!(front["numbers"]["lean"], "CALL");
        assert_eq!(
            front["text"],
            "근월물(2026년 11월물) 미결제 풋/콜 0.23 — 콜 6,900 · 풋 1,600계약, 콜이 풋의 4.31배 — 콜 우위"
        );
        let all = line(&block, "PUT_CALL_OI", "ALL_MONTHS");
        assert_eq!(all["numbers"]["put_call_oi"], json!(0.3));
        // Both lean to calls: no divergence line.
        let lines = block["reading"]["lines"].as_array().unwrap();
        assert!(lines.iter().all(|l| l["topic"] != "PUT_CALL_DIVERGENCE"));
    }

    #[test]
    fn opposite_leans_name_the_month_that_holds_the_puts() {
        let mut rows = fixture();
        rows.push(obs("202612", "PUT", 740_000, 5, 20_000, Some(25.0)));
        let block = summarize(&rows);
        assert_eq!(
            line(&block, "PUT_CALL_OI", "ALL_MONTHS")["numbers"]["lean"],
            "PUT"
        );
        let gap = line(&block, "PUT_CALL_DIVERGENCE", "ALL_MONTHS");
        assert_eq!(gap["numbers"]["month"], "202612");
        // December puts 500 + 20,000 of all 22,100.
        assert_eq!(gap["numbers"]["open_interest"], 20_500);
        assert_eq!(gap["numbers"]["share_pct"], json!(92.8));
        assert!(gap["text"].as_str().unwrap().contains("2026년 12월물"));
    }

    #[test]
    fn walls_max_pain_and_skew_are_read_from_the_front_month() {
        let block = summarize(&fixture());
        let walls = line(&block, "OI_WALLS", "FRONT_MONTH");
        // Calls above 746.4: 747.5 and 750 tie at 3,000 — the nearer; puts below: 745.
        assert_eq!(walls["numbers"]["call_wall"]["strike"], json!(747.5));
        assert_eq!(walls["numbers"]["put_wall"]["strike"], json!(745.0));
        assert_eq!(walls["numbers"]["put_wall"]["gap_pct"], json!(-0.2));
        // Max pain: 745 pays 400 × 2.5 = 1,000; 747.5 pays 900 × 2.5; 750 pays more.
        let pain = line(&block, "MAX_PAIN", "FRONT_MONTH");
        assert_eq!(pain["numbers"]["max_pain"], json!(745.0));
        assert_eq!(pain["numbers"]["gap_pct"], json!(-0.2));
        // The 750 call (the one nearest close × 1.05) had no trade: no skew, said why.
        let skew = line(&block, "IV_SKEW", "FRONT_MONTH");
        assert!(skew["text"].is_null());
        assert_eq!(skew["text_blank_reason"]["quality"], "체결 없음");
        let mut traded = fixture();
        traded[4].volume = Some(7);
        let block = summarize(&traded);
        let skew = line(&block, "IV_SKEW", "FRONT_MONTH");
        assert_eq!(skew["numbers"]["put_strike"], json!(745.0));
        assert_eq!(skew["numbers"]["call_strike"], json!(750.0));
        // put 22.0 − call 19.1
        assert_eq!(skew["numbers"]["put_minus_call"], json!(2.9));
        assert!(skew["text"].as_str().unwrap().contains("풋이 2.9 높음"));
    }

    #[test]
    fn a_blank_open_interest_stops_the_max_pain_and_no_close_stops_the_walls() {
        let mut rows = fixture();
        rows[0].open_interest = None;
        rows[0]
            .null_reasons
            .insert("open_interest".to_string(), "SOURCE_BLANK".to_string());
        for row in &mut rows {
            row.underlying_price = None;
        }
        let block = summarize(&rows);
        let pain = line(&block, "MAX_PAIN", "FRONT_MONTH");
        assert!(pain["text"].is_null());
        assert_eq!(pain["text_blank_reason"]["quality"], "SOURCE_BLANK");
        let walls = line(&block, "OI_WALLS", "FRONT_MONTH");
        assert!(walls["text"].is_null());
        assert_eq!(walls["text_blank_reason"]["code"], "UNJUDGEABLE");
    }

    #[test]
    fn strikes_and_counts_are_written_as_krx_writes_them() {
        assert_eq!(strike_text(862_500), "862.5");
        assert_eq!(strike_text(1_595_000), "1,595");
        assert_eq!(strike_text(747_500), "747.5");
        assert_eq!(thousands(118_550), "118,550");
        assert_eq!(month_text("202611"), "2026년 11월물");
    }

    #[test]
    fn nothing_read_is_a_blank_block_not_zeros() {
        let block = summarize(&[]);
        assert!(block["put_call_volume"].is_null());
        assert_eq!(block["expiries"], json!([]));
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    /// Weekdays open 2026-10-01 … 2026-11-30, except 11-12 (a closed second Thursday).
    fn calendar() -> stock_data::calendar::TradingDaySet {
        let (from, to) = (day("2026-10-01"), day("2026-11-30"));
        let open = from
            .iter_days()
            .take_while(|d| *d <= to)
            .filter(|d| d.weekday().num_days_from_monday() < 5 && *d != day("2026-11-12"))
            .collect();
        stock_data::calendar::TradingDaySet::kr(open, (from, to), "t").unwrap()
    }

    #[test]
    fn each_month_names_its_last_trading_day_and_the_sessions_to_it() {
        let cal = calendar();
        let at = |today: &str, before_close: bool| {
            let mut block = summarize(&fixture());
            expiry_days(
                &mut block,
                Ok(&cal as &dyn TradingDayVerdict),
                day(today),
                before_close,
            );
            block
        };
        let on = |today: &str| at(today, false);
        let block = on("2026-11-01");
        let nov = &block["expiries"][0];
        // The second Thursday (11-12) is closed: the previous open day.
        assert_eq!(nov["expiry_date"], "2026-11-11");
        // 11-02 … 11-06 and 11-09 … 11-11.
        assert_eq!(nov["sessions_to_expiry"], 8);
        // December is past the calendar's range: no date from the weekday rule alone.
        let dec = &block["expiries"][1];
        assert!(dec["expiry_date"].is_null());
        assert_eq!(dec["expiry_date_blank_reason"]["code"], "UNJUDGEABLE");
        assert!(dec["sessions_to_expiry"].is_null());
        // An open day before its close counts itself: 11-02 in session = 11-02 … 11-06, 11-09 … 11-11.
        assert_eq!(
            at("2026-11-02", true)["expiries"][0]["sessions_to_expiry"],
            8
        );
        assert_eq!(
            at("2026-11-02", false)["expiries"][0]["sessions_to_expiry"],
            7
        );
        // A closed day never counts itself, before 15:30 or not (11-01 is a Sunday).
        assert_eq!(
            at("2026-11-01", true)["expiries"][0]["sessions_to_expiry"],
            8
        );
        // The last day: 1 before its close, 0 after it; a day after it is a month gone by.
        assert_eq!(
            at("2026-11-11", true)["expiries"][0]["sessions_to_expiry"],
            1
        );
        assert_eq!(on("2026-11-11")["expiries"][0]["sessions_to_expiry"], 0);
        let after = on("2026-11-13");
        assert!(after["expiries"][0]["sessions_to_expiry"].is_null());
        assert_eq!(
            after["expiries"][0]["sessions_to_expiry_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        // No calendar: both blank, and why.
        let mut block = summarize(&fixture());
        expiry_days(
            &mut block,
            Err("배포 설정 미지정"),
            day("2026-11-01"),
            false,
        );
        let nov = &block["expiries"][0];
        assert!(nov["expiry_date"].is_null());
        assert_eq!(nov["expiry_date_blank_reason"]["code"], "NOT_READY");
        assert_eq!(nov["sessions_to_expiry_blank_reason"]["code"], "NOT_READY");
    }
}
