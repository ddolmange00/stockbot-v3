//! `ui.runtime_measure.v1` — the goal measurements of `plan/impl/TRADING-PIPELINE.md` §16 (lead
//! 46 2026-10-13, moved from ec): the Shadow book read against the owner's targets, one market at
//! a time, read on request (`/api/v1/runtime/measure?market=KR|US[&account=]`).
//!
//! Like `review.rs` it reads only what the runner and execd persisted, through the owners' own
//! types: the account's `runtime_nav_point` rows, its lots replayed by the execution kernel's
//! ledger (`review::ledger` — the same realized P&L the review shows), the fills' times, the lots'
//! `position_state` (1R and sleeve) and the `CAPITAL_DECISION` link each lot was opened on
//! (`capital:<candidate>@<at>` = the lot id's `lot:<candidate>@<at>`). It decides nothing. Every
//! value it cannot give carries why (정민님 2026-10-13 04:1x) — never a `0`: a blank reason of the
//! SB-52 contract (`surface_http::blank` closed codes, lead 6e 2026-10-14) with this model's own
//! code below kept as its `cause`.
//!
//! | block | what | none when |
//! |---|---|---|
//! | `weekly` | per ISO week (the market-local session date), the flow-adjusted mark-to-market NAV (`valuation_nav − cumulative_flow`) from the previous week's last session-close point to the week's last, %, and where it falls against the owner's 10–30 % band (`BELOW` / `IN` / `ABOVE`) — after fees and taxes (the ledger's one fee value carries both) | `NO_PRIOR_WEEK_POINT` · `VALUATION_NAV_MISSING` (the point's own reason) · `NAV_NOT_POSITIVE` |
//! | `winners` | per week and overall, the share of the closed lots' net realized P&L the largest one and three lots carry, % (realized only — an open lot's mark is not a result yet) | `NO_CLOSED_LOT` · `TOTAL_NOT_POSITIVE` (a share of a non-positive total is no share) · `FILL_TIMES_UNREADABLE` (weeks) |
//! | `r_stats` | per week and per axis (`playbook` · `grade` · `regime` · `zone` — the opening link's `score_playbook_*` · `score_grade_*` · `score_regime_*` · `zone_hold_at_e_basis_*` stamps — and the interval axes `sector_heat` · `high52w` · `zone_hold` cut from the same link's numbers, [`interval_of`]), over the closed `SWING` lots with a 1R: n, win rate, mean R, payoff ratio, expectancy R; lots without a 1R are counted, not averaged | `NO_R` · `AXIS_NOT_STAMPED` (a lot opened before the stamp existed) · `NO_LOSS` / `NO_WIN` (the payoff ratio) |
//! | `recalibration` | `LOCKED`: per (playbook, regime) cell, the closed lots with an R, whether n ≥ 100 (STR-32 §0-2), the step caps by confidence (weight priors §4-0-5: strong ±0.02, medium ±0.04, weak ±0.08, cited — the rows' confidence is the priors' table, not in code), the registered recalibration searches | nothing is run here |
//! | `capacity` | per week, of the sized `CAPITAL_DECISION`s: the ADV cap binding (`qty == adv_cap_qty`, the cap the planner applied before the notional cap), its share, and — record only, the sizing unchanged — the order quantity over the five- and ten-level ask depth of the book as of the decision (`BOOK.DEPTH`, the runner's quotes lake read at the link's instant) | `ADV_ABSENT` · `BOOK_DEPTH_LAKE_UNREADABLE` · `BOOK_DEPTH_MISSING` (no book knowable then) · the book's own cause (`BOOK_NO_LADDER` …) |
//! | `capture` | the missed-movers producer's sessions (`stock-analysis capture`, `mover_capture.v1` in the analysis lake, read with `stock_analysis::capture::read_range` over the last [`WEEKS`] weeks): per ISO week and over the window, the movers, the denominator `seen` (the runner ran that session, `runner_seen`), the share that reached candidate / watch / caught (`ENTRY` or `HELD` — `Stage` order), the misses' five most frequent `(cause_source, cause_code)`; the newest session's movers (largest change first, [`CAPTURE_LATEST_ROWS`]) | `CAPTURE_NOT_PRODUCED` (no session in the window) · `CAPTURE_UNREADABLE` · `NO_SEEN_MOVER` (a rate with no denominator) |
//!
//! Limits stated in the contract (`limits[]`): `watch` is a candidate's persisted `entry_state`
//! (`WATCH`/`ARMED`) — the HOT demand keeps no history; the weekly NAV reads only the session-close
//! points the runner recorded (a session it did not see is a missing date, never a point).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;

use super::read::{self, Position};
use super::review::{fill_times, home_for, ledger, positions_of};
use super::{Answer, check_market, open_all, sql_refused};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;

/// `ui.runtime_measure.v1`.
pub const RUNTIME_MEASURE: &str = "ui.runtime_measure.v1";
/// The rule this read model follows (bump on any change of a definition).
pub const MEASURE_RULE: &str = "runtime-measure.2026-10-13.1";
/// Weeks the weekly blocks carry, the newest.
pub const WEEKS: usize = 26;
/// The owner's weekly target band, % (정민님 2026-10-13 15:2x: 10–30 % a week).
pub const TARGET_BAND_PCT: (f64, f64) = (10.0, 30.0);
/// Closed lots with an R a (playbook, regime) cell needs before it may be recalibrated (STR-32 §0-2).
pub const RECALIBRATION_MIN_N: usize = 100;
/// The recalibration step caps by confidence (weight priors §4-0-5, `[U]`).
pub const RECALIBRATION_STEP_CAPS: [(&str, f64); 3] =
    [("STRONG", 0.02), ("MEDIUM", 0.04), ("WEAK", 0.08)];

/// Why a value has none: a stable code and what was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    /// The code.
    pub code: &'static str,
    /// What was read, in words.
    pub detail: String,
}

fn gap(code: &'static str, detail: impl Into<String>) -> Gap {
    Gap {
        code,
        detail: detail.into(),
    }
}

/// A [`Gap`] as a blank reason of the SB-52 contract (`surface_http::blank`, lead 6e 2026-10-14):
/// the closed code it belongs to, its sentence, and this model's own code kept as `cause`.
fn gap_json(gap: &Gap) -> Value {
    let text = gap.detail.as_str();
    let mut reason = match gap.code {
        "NO_NAV_POINT"
        | "NO_PRIOR_WEEK_POINT"
        | "NO_CLOSED_LOT"
        | "CAPTURE_NOT_PRODUCED"
        | "NO_SEEN_MOVER" => blank::not_ready(text, None, None, ""),
        "CAPTURE_UNREADABLE" => blank::error(text, "data/lake/analysis/mover_capture", text, None),
        "NO_LOSS" | "NO_WIN" => blank::not_applicable(text),
        "FILL_TIMES_UNREADABLE" => blank::error(text, read::EXECUTION_DB, text, None),
        "BOOK_DEPTH_LAKE_UNREADABLE" => blank::error(
            text,
            "shadow config runner.quotes · quotes lake",
            text,
            None,
        ),
        "NAV_NOT_POSITIVE" => blank::unjudgeable(
            text,
            "runtime_nav_point valuation_nav − cumulative_flow",
            "0 이하",
        ),
        "VALUATION_NAV_MISSING" => {
            blank::unjudgeable(text, "runtime_nav_point valuation_nav", "평가액 없음")
        }
        "TOTAL_NOT_POSITIVE" => blank::unjudgeable(text, "닫힌 lot 순실현 손익 합", "0 이하"),
        "NO_R" => blank::unjudgeable(text, "position_state 1R (SWING lot)", "R 없음"),
        "ADV_ABSENT" => blank::unjudgeable(text, "CAPITAL_DECISION adv_cap_qty", "ADV 없음"),
        _ => blank::unjudgeable(text, "BOOK.DEPTH (quotes lake, 결정 시각)", gap.code),
    };
    reason["cause"] = json!(gap.code);
    reason
}

/// `YYYY-Www`, the ISO week of `date`.
pub fn iso_week(date: NaiveDate) -> String {
    let week = date.iso_week();
    format!("{:04}-W{:02}", week.year(), week.week())
}

/// Where a weekly return falls against [`TARGET_BAND_PCT`].
pub fn band_of(return_pct: f64) -> &'static str {
    if return_pct < TARGET_BAND_PCT.0 {
        "BELOW"
    } else if return_pct > TARGET_BAND_PCT.1 {
        "ABOVE"
    } else {
        "IN"
    }
}

/// One session-close point as the weekly return reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct NavPoint {
    /// The session's market-local date.
    pub session_date: NaiveDate,
    /// `valuation_nav − cumulative_flow`, or why none (the point's `valuation_reason`).
    pub nav_adjusted: Result<f64, Gap>,
}

/// One ISO week's return (module doc, `weekly`).
#[derive(Clone, Debug, PartialEq)]
pub struct WeekReturn {
    /// `YYYY-Www`.
    pub week: String,
    /// The previous week's last point (the start), when there is one.
    pub from_date: Option<NaiveDate>,
    /// The week's last point (the end).
    pub to_date: NaiveDate,
    /// The return, %, or why none.
    pub return_pct: Result<f64, Gap>,
}

/// The weekly returns of `points` (module doc): one row per ISO week that has a point, from the
/// previous week's last point to the week's last, oldest first.
pub fn weekly_returns(points: &[NavPoint]) -> Vec<WeekReturn> {
    let mut sorted: Vec<&NavPoint> = points.iter().collect();
    sorted.sort_by_key(|point| point.session_date);
    let mut last_of_week: BTreeMap<String, &NavPoint> = BTreeMap::new();
    for point in &sorted {
        last_of_week.insert(iso_week(point.session_date), point);
    }
    let mut out = Vec::new();
    let mut previous: Option<&NavPoint> = None;
    for (week, end) in last_of_week {
        let return_pct = match previous {
            None => Err(gap(
                "NO_PRIOR_WEEK_POINT",
                "앞 주에 세션 마감 점이 없음 — 이 주의 시작 NAV 가 없다",
            )),
            Some(start) => match (&start.nav_adjusted, &end.nav_adjusted) {
                (Err(why), _) | (_, Err(why)) => Err(why.clone()),
                (Ok(start_nav), _) if *start_nav <= 0.0 => Err(gap(
                    "NAV_NOT_POSITIVE",
                    format!("시작 NAV {start_nav} 가 0 이하 — 수익률을 내지 않음"),
                )),
                (Ok(start_nav), Ok(end_nav)) => Ok((end_nav / start_nav - 1.0) * 100.0),
            },
        };
        out.push(WeekReturn {
            week,
            from_date: previous.map(|point| point.session_date),
            to_date: end.session_date,
            return_pct,
        });
        previous = Some(end);
    }
    out
}

/// The shares of the largest one and three of `pnls` in their total, % (module doc, `winners`).
pub fn winner_shares(pnls: &[f64]) -> Result<(f64, f64), Gap> {
    if pnls.is_empty() {
        return Err(gap("NO_CLOSED_LOT", "이 기간에 닫힌 lot 없음"));
    }
    let total: f64 = pnls.iter().sum();
    if total <= 0.0 {
        return Err(gap(
            "TOTAL_NOT_POSITIVE",
            format!("이 기간 닫힌 lot 순실현 손익 합 {total} 이 0 이하 — 몫을 내지 않음"),
        ));
    }
    let mut sorted = pnls.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let top = |k: usize| sorted.iter().take(k).sum::<f64>() / total * 100.0;
    Ok((top(1), top(3)))
}

/// The R statistics of a set of closed lots (module doc, `r_stats`).
#[derive(Clone, Debug, PartialEq)]
pub struct RStats {
    /// Lots with an R.
    pub n: usize,
    /// Lots counted without an R (no 1R).
    pub n_without_r: usize,
    /// Share of the lots with an R above 0, %.
    pub win_rate_pct: Result<f64, Gap>,
    /// Mean R.
    pub mean_r: Result<f64, Gap>,
    /// Mean winning R over the absolute mean losing R.
    pub payoff_ratio: Result<f64, Gap>,
    /// win rate × mean win R − loss rate × |mean loss R| (= the mean R).
    pub expectancy_r: Result<f64, Gap>,
}

/// [`RStats`] of `rs` (the lots' R) and `without` lots that had none.
pub fn r_stats(rs: &[f64], without: usize) -> RStats {
    let n = rs.len();
    if n == 0 {
        // No closed lot at all is "not yet" (NOT_READY), not "lots without an R".
        let none = if without == 0 {
            gap("NO_CLOSED_LOT", "닫힌 lot 없음")
        } else {
            gap(
                "NO_R",
                format!("닫힌 lot {without}개 중 1R 이 있는 lot 없음"),
            )
        };
        return RStats {
            n,
            n_without_r: without,
            win_rate_pct: Err(none.clone()),
            mean_r: Err(none.clone()),
            payoff_ratio: Err(none.clone()),
            expectancy_r: Err(none),
        };
    }
    let wins: Vec<f64> = rs.iter().copied().filter(|r| *r > 0.0).collect();
    let losses: Vec<f64> = rs.iter().copied().filter(|r| *r < 0.0).collect();
    let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;
    let win_rate = wins.len() as f64 / n as f64;
    let loss_rate = losses.len() as f64 / n as f64;
    let payoff_ratio = match (wins.is_empty(), losses.is_empty()) {
        (true, _) => Err(gap("NO_WIN", "이긴 lot 없음 — 손익비의 분자가 없음")),
        (_, true) => Err(gap("NO_LOSS", "진 lot 없음 — 손익비의 분모가 없음")),
        _ => Ok(mean(&wins) / mean(&losses).abs()),
    };
    let expectancy = win_rate * if wins.is_empty() { 0.0 } else { mean(&wins) }
        - loss_rate
            * if losses.is_empty() {
                0.0
            } else {
                mean(&losses).abs()
            };
    RStats {
        n,
        n_without_r: without,
        win_rate_pct: Ok(win_rate * 100.0),
        mean_r: Ok(mean(rs)),
        payoff_ratio,
        expectancy_r: Ok(expectancy),
    }
}

/// The order quantity over an ask depth, %; `None` for a non-positive depth.
pub fn depth_ratio_pct(qty: i64, ask_depth: i64) -> Option<f64> {
    (ask_depth > 0).then(|| qty as f64 / ask_depth as f64 * 100.0)
}

fn value_or_gap(value: &Result<f64, Gap>) -> (Value, Value) {
    match value {
        Ok(value) => (json!(value), Value::Null),
        Err(gap) => (Value::Null, gap_json(gap)),
    }
}

fn r_stats_json(key: &str, stats: &RStats) -> Value {
    let (win_rate, win_rate_blank) = value_or_gap(&stats.win_rate_pct);
    let (mean_r, mean_r_blank) = value_or_gap(&stats.mean_r);
    let (payoff, payoff_blank) = value_or_gap(&stats.payoff_ratio);
    let (expectancy, expectancy_blank) = value_or_gap(&stats.expectancy_r);
    json!({
        "key": key,
        "n": stats.n,
        "n_without_r": stats.n_without_r,
        "win_rate_pct": win_rate, "win_rate_pct_blank_reason": win_rate_blank,
        "mean_r": mean_r, "mean_r_blank_reason": mean_r_blank,
        "payoff_ratio": payoff, "payoff_ratio_blank_reason": payoff_blank,
        "expectancy_r": expectancy, "expectancy_r_blank_reason": expectancy_blank,
    })
}

fn as_f64(value: Fixed) -> f64 {
    value.raw() as f64 / 10_f64.powi(i32::from(value.scale()))
}

/// One link's numeric labels: `(raw, scale)` by label.
type NumericLabels = BTreeMap<String, (i64, u32)>;

/// The numeric labels of every `CAPITAL_DECISION` link, by link item id.
fn capital_links(conn: &Connection) -> rusqlite::Result<BTreeMap<String, NumericLabels>> {
    let mut stmt =
        conn.prepare("SELECT item_json FROM decision_tape_link WHERE kind = 'CAPITAL_DECISION'")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let Ok(item) = serde_json::from_str::<Value>(&row?) else {
            continue;
        };
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        let labels: NumericLabels = item["numeric"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                Some((
                    n["label"].as_str()?.to_owned(),
                    (
                        n["raw"].as_i64()?,
                        u32::try_from(n["scale"].as_u64()?).ok()?,
                    ),
                ))
            })
            .collect();
        out.insert(id.to_owned(), labels);
    }
    Ok(out)
}

/// The capital link id a lot was opened on (module doc).
fn capital_id_of(lot_id: &str) -> Option<String> {
    lot_id
        .strip_prefix("lot:")
        .map(|rest| format!("capital:{rest}"))
}

/// The decision instant a capital link id names (`…@<ns>`).
fn decided_at(capital_id: &str) -> Option<i64> {
    capital_id.rsplit_once('@')?.1.parse().ok()
}

/// The value of an axis on a link: the suffix of its one-hot `<prefix><value>` label.
fn axis_of(labels: &BTreeMap<String, (i64, u32)>, prefix: &str) -> Option<String> {
    labels
        .iter()
        .find(|(label, (raw, _))| *raw == 1 && label.starts_with(prefix))
        .map(|(label, _)| label[prefix.len()..].to_ascii_uppercase())
}

/// The axes `r_stats` is cut by, with their label prefix.
const AXES: [(&str, &str); 4] = [
    ("playbook", "score_playbook_"),
    ("grade", "score_grade_"),
    ("regime", "score_regime_"),
    ("zone", "zone_hold_at_e_basis_"),
];

/// The axes cut from a link's numbers into intervals ([`interval_of`]; TRADING-PIPELINE §16
/// "섹터 열기·52주·존 hold 구간별 R"), after [`AXES`] in `r_stats.axes`.
pub const INTERVAL_AXES: [&str; 3] = ["sector_heat", "high52w", "zone_hold"];

/// A number stamped on the link at its scale.
fn link_number(labels: &BTreeMap<String, (i64, u32)>, label: &str) -> Option<f64> {
    labels
        .get(label)
        .map(|(raw, scale)| *raw as f64 / 10_f64.powi(i32::try_from(*scale).unwrap_or(0)))
}

/// The producer's cause a row has none for (`score_missing_<id>__<CAUSE>`) as an interval key
/// (`MISSING_<CAUSE>`).
fn missing_of(labels: &BTreeMap<String, (i64, u32)>, id: &str) -> Option<String> {
    let prefix = format!("score_missing_{id}__");
    labels
        .keys()
        .find_map(|label| label.strip_prefix(&prefix))
        .map(|cause| format!("MISSING_{cause}"))
}

/// The interval of an [`INTERVAL_AXES`] axis on a link (`None` = not stamped — a lot opened
/// before the row existed):
/// * `sector_heat` — the sector hot-count row's normalized reading `f` (`score_f_sector_hot_count`)
///   in thirds: `F_0_33` · `F_33_67` · `F_67_100`;
/// * `high52w` — the close over the 52-week high (`score_raw_high52w_nearness`, raw — a new-high
///   day is over 1): `NEW_HIGH` (≥ 1) · `WITHIN_5` (≥ 0.95) · `WITHIN_15` (≥ 0.85) · `BELOW_15`;
/// * `zone_hold` — the hold at E's stated band state (`score_state_zone_hold_at_e__<CODE>`, e.g.
///   `NO_BAND_AT_E`), else its `f` in quarters: `F_0_25` … `F_75_100`.
///
/// A row the card could not read is the producer's cause (`MISSING_<CAUSE>`), never a bucket.
pub fn interval_of(labels: &BTreeMap<String, (i64, u32)>, axis: &str) -> Option<String> {
    use stock_strategy::playbook::score::{HIGH52W_NEARNESS, SECTOR_HOT_COUNT, ZONE_HOLD_AT_E};
    fn f_bucket(f: f64, edges: &[(f64, &'static str)], last: &'static str) -> String {
        edges
            .iter()
            .find(|(edge, _)| f < *edge)
            .map_or(last, |(_, key)| *key)
            .to_owned()
    }
    match axis {
        "sector_heat" => link_number(labels, &format!("score_f_{SECTOR_HOT_COUNT}"))
            .map(|f| {
                f_bucket(
                    f,
                    &[(1.0 / 3.0, "F_0_33"), (2.0 / 3.0, "F_33_67")],
                    "F_67_100",
                )
            })
            .or_else(|| missing_of(labels, SECTOR_HOT_COUNT)),
        "high52w" => link_number(labels, "score_raw_high52w_nearness")
            .map(|raw| {
                if raw >= 1.0 {
                    "NEW_HIGH"
                } else if raw >= 0.95 {
                    "WITHIN_5"
                } else if raw >= 0.85 {
                    "WITHIN_15"
                } else {
                    "BELOW_15"
                }
                .to_owned()
            })
            .or_else(|| missing_of(labels, HIGH52W_NEARNESS)),
        "zone_hold" => {
            let state = format!("score_state_{ZONE_HOLD_AT_E}__");
            labels
                .keys()
                .find_map(|label| label.strip_prefix(&state).map(str::to_owned))
                .or_else(|| {
                    link_number(labels, &format!("score_f_{ZONE_HOLD_AT_E}")).map(|f| {
                        f_bucket(
                            f,
                            &[(0.25, "F_0_25"), (0.5, "F_25_50"), (0.75, "F_50_75")],
                            "F_75_100",
                        )
                    })
                })
                .or_else(|| missing_of(labels, ZONE_HOLD_AT_E))
        }
        _ => None,
    }
}

/// The NAV points of `account_id`, oldest first.
fn nav_points(conn: &Connection, account_id: &str) -> rusqlite::Result<Vec<NavPoint>> {
    let mut stmt = conn.prepare(
        "SELECT session_date, cumulative_flow_raw, scale, valuation_nav, valuation_reason \
         FROM runtime_nav_point WHERE account_id = ?1 ORDER BY session_date",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (date, flow, scale, nav, reason) = row?;
        let Ok(session_date) = date.parse::<NaiveDate>() else {
            continue;
        };
        let flow = flow as f64 / 10_f64.powi(i32::try_from(scale).unwrap_or(0));
        let nav_adjusted = match nav.as_deref().map(str::parse::<f64>) {
            Some(Ok(nav)) if nav.is_finite() => Ok(nav - flow),
            _ => Err(gap(
                "VALUATION_NAV_MISSING",
                reason.unwrap_or_else(|| {
                    format!("{date}: 평가액 NAV 없음(러너가 사유를 남기지 않음)")
                }),
            )),
        };
        out.push(NavPoint {
            session_date,
            nav_adjusted,
        });
    }
    Ok(out)
}

/// The runner's quotes lake as the shadow config names it (`runner.quotes`), when it does.
/// The intraday flow panel (`analysis::flow_intraday`) reads the same root and bucket count.
pub(crate) fn quotes_lake(config: &super::RuntimeConfig) -> Result<(PathBuf, u16), Gap> {
    let path = config.shadow_configs.first().ok_or_else(|| {
        gap(
            "BOOK_DEPTH_LAKE_UNREADABLE",
            "배포 설정(--shadow-config)이 없어 quotes lake 경로가 정해지지 않음",
        )
    })?;
    let doc: Value = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| {
            gap(
                "BOOK_DEPTH_LAKE_UNREADABLE",
                format!("배포 설정 {} 를 읽지 못함", path.display()),
            )
        })?;
    let quotes = &doc["runner"]["quotes"];
    match (
        quotes["source"].as_str(),
        quotes["lake_root"].as_str(),
        quotes["buckets"]
            .as_u64()
            .and_then(|b| u16::try_from(b).ok()),
    ) {
        (Some("LAKE"), Some(root), Some(buckets)) => Ok((PathBuf::from(root), buckets)),
        _ => Err(gap(
            "BOOK_DEPTH_LAKE_UNREADABLE",
            "배포 설정이 quotes lake(runner.quotes, source LAKE)를 지정하지 않음",
        )),
    }
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    stock_data::calendar::local_datetime(at_ns, stock_data::calendar::market_tz(market))
        .date_naive()
}

/// The capture counts of a set of movers (module doc, `capture`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureCounts {
    /// Sessions read.
    pub sessions: usize,
    /// Movers in them.
    pub movers: usize,
    /// Movers of a session the runner was running (`runner_seen`) — the denominator.
    pub seen: usize,
    /// Of `seen`, the movers whose deepest stage reached each stage or a deeper one:
    /// candidate, watch, entered (`ENTRY` or `HELD` — the move was caught).
    pub at_least: [usize; 3],
    /// The misses (`seen`, below `ENTRY`) by `(cause_source, cause_code)`.
    pub causes: BTreeMap<(String, String), usize>,
}

impl CaptureCounts {
    /// Adds one session's rows.
    pub fn add(&mut self, rows: &[stock_analysis::capture::CaptureRow]) {
        use stock_analysis::capture::Stage;
        self.sessions += 1;
        for row in rows {
            self.movers += 1;
            if !row.runner_seen {
                continue;
            }
            self.seen += 1;
            for (slot, stage) in [Stage::Candidate, Stage::Watch, Stage::Entry]
                .into_iter()
                .enumerate()
            {
                if row.stage >= stage {
                    self.at_least[slot] += 1;
                }
            }
            if row.stage < Stage::Entry {
                let source = row.cause_source.clone().unwrap_or_default();
                let code = row.cause_code.clone().unwrap_or_default();
                *self.causes.entry((source, code)).or_default() += 1;
            }
        }
    }

    /// The counts as published: each rate with its reason when there is no denominator, the
    /// misses' five most frequent causes.
    fn to_value(&self) -> Value {
        let rate = |n: usize| {
            if self.seen == 0 {
                (Value::Null, self.no_seen())
            } else {
                (json!(n as f64 / self.seen as f64 * 100.0), Value::Null)
            }
        };
        let (candidate, candidate_why) = rate(self.at_least[0]);
        let (watch, watch_why) = rate(self.at_least[1]);
        let (caught, caught_why) = rate(self.at_least[2]);
        let mut causes: Vec<(&(String, String), &usize)> = self.causes.iter().collect();
        causes.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        json!({
            "sessions": self.sessions,
            "movers": self.movers,
            "seen": self.seen,
            "not_seen": self.movers - self.seen,
            "candidate_or_better": self.at_least[0],
            "candidate_pct": candidate, "candidate_pct_blank_reason": candidate_why,
            "watch_or_better": self.at_least[1],
            "watch_pct": watch, "watch_pct_blank_reason": watch_why,
            "caught": self.at_least[2],
            "caught_pct": caught, "caught_pct_blank_reason": caught_why,
            "top_causes": causes.iter().take(5).map(|((source, code), n)| json!({
                "cause_source": source, "cause_code": code, "n": n,
            })).collect::<Vec<_>>(),
        })
    }

    fn no_seen(&self) -> Value {
        gap_json(&gap(
            "NO_SEEN_MOVER",
            if self.movers == 0 {
                "급등 종목 없음 — 이 기간 기준 이상 오른 종목이 없음".to_owned()
            } else {
                format!(
                    "급등 종목 {}개 모두 러너가 돌지 않은 세션 — 포착률 분모 0",
                    self.movers
                )
            },
        ))
    }
}

/// The capture block (module doc): the `mover_capture.v1` sessions of the last [`WEEKS`] weeks
/// through `today` (`stock_analysis::capture::read_range`, the analysis lake under `root`), per
/// ISO week and over the window, and the newest session's movers.
fn capture_block(root: &Path, market: &str, today: NaiveDate) -> Value {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let day = |date: NaiveDate| {
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or(date);
        i32::try_from((date - epoch).num_days()).unwrap_or(i32::MAX)
    };
    let to = day(today);
    let from = to.saturating_sub(i32::try_from(WEEKS * 7).unwrap_or(i32::MAX));
    let basis = "stock-analysis capture(mover_capture.v1) — 분모 = 러너가 돈 세션의 급등 종목(runner_seen), 포착 = 그날 진입(ENTRY) 또는 보유(HELD), 원인 = 진입 전 단계의 cause_source·cause_code";
    let sessions = match stock_analysis::capture::read_range(&lake, market, from, to) {
        Ok(sessions) => sessions,
        Err(error) => {
            return json!({
                "weekly": null, "cumulative": null, "latest": null, "threshold_pct": null,
                "rule": null, "basis": basis,
                "blank_reason": gap_json(&gap("CAPTURE_UNREADABLE", format!("mover_capture 파티션을 읽지 못함 — {error}"))),
            });
        }
    };
    if sessions.is_empty() {
        return json!({
            "weekly": null, "cumulative": null, "latest": null, "threshold_pct": null,
            "rule": null, "basis": basis,
            "blank_reason": gap_json(&gap("CAPTURE_NOT_PRODUCED", format!("최근 {WEEKS}주에 놓친 급등주 일일 생산자(stock-analysis capture) 결과가 없음"))),
        });
    }
    let mut weeks: BTreeMap<String, CaptureCounts> = BTreeMap::new();
    let mut all = CaptureCounts::default();
    for (date, rows) in &sessions {
        weeks.entry(iso_week(*date)).or_default().add(rows);
        all.add(rows);
    }
    let weekly: Vec<Value> = weeks
        .iter()
        .rev()
        .map(|(week, counts)| {
            let mut row = counts.to_value();
            row["week"] = json!(week);
            row
        })
        .collect();
    let (latest_date, latest_rows) = &sessions[sessions.len() - 1];
    let mut latest: Vec<&stock_analysis::capture::CaptureRow> = latest_rows.iter().collect();
    latest.sort_by(|a, b| b.change_pct.total_cmp(&a.change_pct));
    let latest: Vec<Value> = latest
        .iter()
        .copied()
        .take(CAPTURE_LATEST_ROWS)
        .map(capture_row)
        .collect();
    let first = sessions.iter().flat_map(|(_, rows)| rows).next();
    json!({
        "weekly": weekly,
        "cumulative": all.to_value(),
        "latest": {
            "session": latest_date.to_string(),
            "rows": latest,
            "rows_total_count": latest_rows.len(),
        },
        "threshold_pct": first.map(|row| row.threshold_pct),
        "threshold_pct_blank_reason": first.is_none().then(|| gap_json(&gap("NO_SEEN_MOVER", "읽은 세션에 급등 종목 행이 없음 — 기준을 싣지 않음"))),
        "rule": first.map(|row| row.capture_rule.clone()),
        "rule_blank_reason": first.is_none().then(|| gap_json(&gap("NO_SEEN_MOVER", "읽은 세션에 급등 종목 행이 없음 — 규칙 판을 싣지 않음"))),
        "basis": basis,
        "blank_reason": null,
    })
}

/// Movers of the newest session the capture block carries (largest change first).
pub const CAPTURE_LATEST_ROWS: usize = 40;

/// One mover as the desk lists it (the producer's columns, no new judgement).
fn capture_row(row: &stock_analysis::capture::CaptureRow) -> Value {
    let caught = row.stage >= stock_analysis::capture::Stage::Entry;
    let setup_scan = row.cause_source.as_deref() == Some("SETUP_SCAN");
    let mut out = json!({
        "instrument_id": row.instrument_id,
        "runner_instrument": row.runner_instrument,
        "change_pct": row.change_pct,
        "stage": row.stage.code(),
        "runner_seen": row.runner_seen,
        "cause_source": row.cause_source,
        "cause_code": row.cause_code,
        "cause_detail": row.cause_detail,
        "nearest_setup": row.nearest_setup,
        "nearest_distance_atr": row.nearest_distance_atr,
        "first_rank_list": row.first_rank_list,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "runner_instrument" => blank::not_applicable("러너 유니버스에 이 종목 id 없음"),
        "cause_source" | "cause_code" | "cause_detail" if caught => {
            blank::not_applicable("포착됨(진입·보유) — 놓친 원인 없음")
        }
        "nearest_setup" | "nearest_distance_atr" if setup_scan => blank::not_applicable(
            "셋업 판정에 가까운 셋업 없음 — 구조가 없거나 판정할 수 없는 창(cause_code 가 그 사유)",
        ),
        "nearest_setup" | "nearest_distance_atr" => {
            blank::not_applicable("셋업 판정 원인이 아님 — 가장 가까운 셋업은 셋업 판정에만 있음")
        }
        "first_rank_list" => blank::not_applicable("그날 순위 목록에 오르지 않음"),
        _ => blank::unjudgeable(
            "생산자(stock-analysis capture) 행에 이 값 없음",
            "mover_capture.v1",
            "값 없음",
        ),
    });
    out
}

/// `ui.runtime_measure.v1` of the account `account=` names (`None` = the default) — module doc.
/// `root` = the repository root (the analysis lake's `mover_capture` sessions, `capture`).
pub fn measure_for(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    root: &Path,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
) -> Answer {
    let _ = names;
    let market = check_market(market)?;
    let market_id = if market == "KR" {
        MarketId::Kr
    } else {
        MarketId::Us
    };
    let opened = open_all(config);
    let limits = json!([
        {"code": "WATCH_IS_ENTRY_STATE", "text": "watch = 후보의 저장된 entry_state(WATCH/ARMED) — HOT 요구는 이력이 없다"},
        {"code": "NAV_SESSION_CLOSE_ONLY", "text": "주간 수익은 러너가 기록한 세션 마감 점만 읽는다 — 러너가 보지 못한 세션은 빈 날짜다"},
    ]);
    let home = match home_for(&opened, market, account)? {
        Ok(home) => home,
        Err(reason) => {
            return Ok((
                json!({
                    "market": market, "account_id": null, "currency": null, "rule": MEASURE_RULE,
                    "weekly": null, "winners": null, "r_stats": null, "recalibration": null,
                    "capacity": null, "capture": null, "limits": limits,
                    "blank_reason": reason,
                }),
                opened.files,
            ));
        }
    };
    let account = &home.account;
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;
    let mut defects = Vec::new();

    // 1. Weekly return.
    let points = nav_points(&tx, &account.account_id).map_err(sql_refused)?;
    let weeks = weekly_returns(&points);
    let weekly_rows: Vec<Value> = weeks
        .iter()
        .rev()
        .take(WEEKS)
        .map(|week| {
            let (value, blank) = value_or_gap(&week.return_pct);
            json!({
                "week": week.week,
                "from_date": week.from_date.map(|d| d.to_string()),
                "to_date": week.to_date.to_string(),
                "return_pct": value,
                "band": week.return_pct.as_ref().ok().map(|pct| band_of(*pct)),
                "blank_reason": blank,
            })
        })
        .collect();
    let weekly = json!({
        "rows": weekly_rows,
        "target_band_pct": [TARGET_BAND_PCT.0, TARGET_BAND_PCT.1],
        "basis": "runtime_nav_point valuation_nav − cumulative_flow (Shadow = OPENING_IMMUTABLE, 흐름 0); 원장 fee = 수수료·세금 한 값이라 비용 후",
        "blank_reason": points.is_empty().then(|| gap_json(&gap("NO_NAV_POINT", "세션 마감 NAV 점 없음 — 러너가 이 계좌의 세션 마감을 아직 기록하지 않음"))),
    });

    // The lots, their close times, their 1R, their opening links.
    let (lots, _) = ledger(&tx, &account.account_id, &mut defects).map_err(sql_refused)?;
    let times = match home.execution {
        Some(exec) => Ok(fill_times(exec, &account.account_id).map_err(sql_refused)?),
        None => Err(gap(
            "FILL_TIMES_UNREADABLE",
            format!("{} 를 읽지 못해 체결 시각 없음", read::EXECUTION_DB),
        )),
    };
    let states: BTreeMap<String, Position> = positions_of(&tx, &account.account_id, &mut defects)
        .map_err(sql_refused)?
        .into_iter()
        .map(|p| (p.position_id.clone(), p))
        .collect();
    let links = capital_links(&tx).map_err(sql_refused)?;
    tx.finish().map_err(sql_refused)?;

    struct Closed<'l> {
        week: Option<String>,
        pnl: f64,
        r: Option<f64>,
        labels: Option<&'l BTreeMap<String, (i64, u32)>>,
    }
    let closed: Vec<Closed<'_>> = lots
        .iter()
        .filter(|lot| lot.closed)
        .map(|lot| {
            let closed_at = times.as_ref().ok().and_then(|times| {
                lot.fills
                    .iter()
                    .filter_map(|fill| times.get(&fill.fill_id).copied())
                    .max()
            });
            let state = states
                .get(&format!("{}:{}", account.account_id, lot.lot_id))
                .map(|p| &p.state);
            let pnl = as_f64(lot.realized);
            let r = state
                .filter(|s| s.sleeve().code() == "SWING")
                .map(|s| as_f64(s.initial_risk_1r()))
                .filter(|risk| *risk > 0.0)
                .map(|risk| pnl / risk);
            Closed {
                week: closed_at.map(|at| iso_week(local_date(market_id, at))),
                pnl,
                r,
                labels: capital_id_of(&lot.lot_id).and_then(|id| links.get(&id)),
            }
        })
        .collect();

    // 2. Winners.
    let shares_json = |pnls: &[f64]| match winner_shares(pnls) {
        Ok((one, three)) => {
            json!({"top1_share_pct": one, "top3_share_pct": three, "n_lots": pnls.len(), "blank_reason": null})
        }
        Err(why) => {
            json!({"top1_share_pct": null, "top3_share_pct": null, "n_lots": pnls.len(), "blank_reason": gap_json(&why)})
        }
    };
    let all_pnls: Vec<f64> = closed.iter().map(|c| c.pnl).collect();
    let weeks_of_closed: BTreeSet<&str> = closed.iter().filter_map(|c| c.week.as_deref()).collect();
    let winners = json!({
        "cumulative": shares_json(&all_pnls),
        "weekly": match &times {
            Err(why) => json!({"rows": null, "blank_reason": gap_json(why)}),
            Ok(_) => json!({"rows": weeks_of_closed.iter().rev().take(WEEKS).map(|week| {
                let pnls: Vec<f64> = closed.iter().filter(|c| c.week.as_deref() == Some(*week)).map(|c| c.pnl).collect();
                let mut row = shares_json(&pnls);
                row["week"] = json!(week);
                row
            }).collect::<Vec<_>>(), "blank_reason": null}),
        },
        "basis": "닫힌 lot 의 순실현 손익(LotLedger 재생, 수수료·세금 후); 미실현 제외",
    });

    // 4. R statistics.
    let stats_of = |set: &[&Closed<'_>]| {
        let rs: Vec<f64> = set.iter().filter_map(|c| c.r).collect();
        r_stats(&rs, set.len() - rs.len())
    };
    let weekly_r: Vec<Value> = match &times {
        Err(_) => Vec::new(),
        Ok(_) => weeks_of_closed
            .iter()
            .rev()
            .take(WEEKS)
            .map(|week| {
                let set: Vec<&Closed<'_>> = closed
                    .iter()
                    .filter(|c| c.week.as_deref() == Some(*week))
                    .collect();
                r_stats_json(week, &stats_of(&set))
            })
            .collect(),
    };
    let mut axes = serde_json::Map::new();
    let one_hot = AXES.map(|(axis, prefix)| (axis, Some(prefix)));
    let interval = INTERVAL_AXES.map(|axis| (axis, None));
    for (axis, prefix) in one_hot.into_iter().chain(interval) {
        let mut groups: BTreeMap<String, Vec<&Closed<'_>>> = BTreeMap::new();
        for c in &closed {
            let key = c
                .labels
                .and_then(|labels| match prefix {
                    Some(prefix) => axis_of(labels, prefix),
                    None => interval_of(labels, axis),
                })
                .unwrap_or_else(|| "AXIS_NOT_STAMPED".to_owned());
            groups.entry(key).or_default().push(c);
        }
        axes.insert(
            axis.to_owned(),
            json!(
                groups
                    .iter()
                    .map(|(key, set)| r_stats_json(key, &stats_of(set)))
                    .collect::<Vec<_>>()
            ),
        );
    }
    let all_refs: Vec<&Closed<'_>> = closed.iter().collect();
    let r_block = json!({
        "all": r_stats_json("ALL", &stats_of(&all_refs)),
        "weekly": weekly_r,
        "weekly_blank_reason": times.as_ref().err().map(gap_json),
        "axes": axes,
        "basis": "닫힌 SWING lot 중 position_state 1R 이 있는 것; 축 = lot 을 연 CAPITAL_DECISION 의 score_playbook_*·score_grade_*·score_regime_*·zone_hold_at_e_basis_* 표지, 구간 축 = 같은 링크의 score_f_sector_hot_count(섹터 열기, f 3구간)·score_raw_high52w_nearness(52주 고점 대비, 4구간)·score_f_zone_hold_at_e(존 hold, f 4구간 또는 상태 코드) — 값이 없으면 생산자의 MISSING 원인",
    });

    // 5. Recalibration skeleton (locked: nothing runs here).
    let mut cells: BTreeMap<(String, String), usize> = BTreeMap::new();
    for c in closed.iter().filter(|c| c.r.is_some()) {
        let axis = |prefix| {
            c.labels
                .and_then(|labels| axis_of(labels, prefix))
                .unwrap_or_else(|| "AXIS_NOT_STAMPED".to_owned())
        };
        *cells
            .entry((axis("score_playbook_"), axis("score_regime_")))
            .or_default() += 1;
    }
    let searches: i64 = home
        .runtime
        .query_row(
            "SELECT count(*) FROM trial_registry WHERE substr(trial_id, 1, 14) = 'recalibration:'",
            [],
            |r| r.get(0),
        )
        .map_err(sql_refused)?;
    let recalibration = json!({
        "status": "LOCKED",
        "min_n": RECALIBRATION_MIN_N,
        "cells": cells.iter().map(|((playbook, regime), n)| json!({
            "playbook": playbook, "regime": regime, "n": n,
            "eligible": *n >= RECALIBRATION_MIN_N,
        })).collect::<Vec<_>>(),
        "step_caps": RECALIBRATION_STEP_CAPS.iter().map(|(confidence, cap)| json!({"confidence": confidence, "cap": cap})).collect::<Vec<_>>(),
        "step_caps_source": "docs/research/2026-10-13-weight-priors-literature.md §4-0-5 [U] — 행별 확신도는 그 문서의 표",
        "searches": searches,
        "searches_basis": "trial_registry 의 recalibration: 접두 행",
    });

    // 6. Capacity (record only).
    let lake = quotes_lake(config);
    let mut lake_quotes = lake.as_ref().ok().and_then(|(root, buckets)| {
        crate::composition::quotes::LakeQuotes::with_buckets(root, *buckets).ok()
    });
    #[derive(Default)]
    struct WeekCapacity {
        sized: usize,
        adv_binding: usize,
        adv_absent: usize,
        ratios5: Vec<f64>,
        ratios10: Vec<f64>,
        depth_gaps: BTreeMap<&'static str, usize>,
    }
    let mut capacity_weeks: BTreeMap<String, WeekCapacity> = BTreeMap::new();
    for (id, labels) in &links {
        let Some(at) = decided_at(id) else { continue };
        let Some((qty, _)) = labels.get("qty") else {
            continue;
        };
        let instrument = id
            .strip_prefix("capital:")
            .and_then(|rest| rest.split(':').next())
            .unwrap_or_default()
            .to_owned();
        if opened
            .instruments
            .market(&instrument)
            .is_some_and(|m| m != market)
        {
            continue;
        }
        let week = capacity_weeks
            .entry(iso_week(local_date(market_id, at)))
            .or_default();
        week.sized += 1;
        match labels.get("adv_cap_qty") {
            Some((cap, _)) if cap == qty => week.adv_binding += 1,
            Some(_) => {}
            None => week.adv_absent += 1,
        }
        let depth = match (&lake, lake_quotes.as_mut()) {
            (Err(why), _) => Err(why.code),
            (Ok(_), None) => Err("BOOK_DEPTH_LAKE_UNREADABLE"),
            (Ok(_), Some(quotes)) => {
                use crate::composition::runner::QuoteSource;
                match quotes.book_depth(market_id, &instrument, at) {
                    Ok(Some(depth)) => match depth.cause {
                        Some(cause) if depth.ask_sum5.is_none() => Err(cause),
                        _ => Ok(depth),
                    },
                    Ok(None) => Err("BOOK_DEPTH_MISSING"),
                    Err(_) => Err("BOOK_DEPTH_LAKE_UNREADABLE"),
                }
            }
        };
        match depth {
            Ok(depth) => {
                if let Some(ratio) = depth.ask_sum5.and_then(|ask| depth_ratio_pct(*qty, ask)) {
                    week.ratios5.push(ratio);
                }
                if let Some(ratio) = depth.ask_sum10.and_then(|ask| depth_ratio_pct(*qty, ask)) {
                    week.ratios10.push(ratio);
                }
            }
            Err(code) => *week.depth_gaps.entry(code).or_default() += 1,
        }
    }
    let median = |values: &mut Vec<f64>| {
        values.sort_by(f64::total_cmp);
        (!values.is_empty()).then(|| values[values.len() / 2])
    };
    // Why a week's depth median is blank: the most frequent cause among its decisions (a book cause,
    // BOOK_DEPTH_MISSING or the lake), or no level of that depth on any book read.
    let depth_blank = |gaps: &BTreeMap<&'static str, usize>, levels: &str| {
        let cause = gaps
            .iter()
            .max_by_key(|(_, n)| **n)
            .map_or("BOOK_DEPTH_MISSING", |(code, _)| *code);
        let counted = if gaps.is_empty() {
            "원인 기록 없음 — 읽은 호가에 그 단수까지의 매도 잔량이 없음".to_owned()
        } else {
            gaps.iter()
                .map(|(code, n)| format!("{code} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        gap_json(&gap(
            cause,
            format!(
                "이 주 결정 중 {levels}단 매도 호가 깊이를 잰 것이 없음 — 원인별 결정 수: {counted}"
            ),
        ))
    };
    let capacity = json!({
        "rows": capacity_weeks.into_iter().rev().take(WEEKS).map(|(week, mut c)| {
            let binding_pct = (c.sized > c.adv_absent).then(|| c.adv_binding as f64 / (c.sized - c.adv_absent) as f64 * 100.0);
            let ask5 = median(&mut c.ratios5);
            let ask10 = median(&mut c.ratios10);
            json!({
                "week": week, "sized": c.sized,
                "adv_binding": c.adv_binding, "adv_absent": c.adv_absent,
                "adv_binding_pct": binding_pct,
                "adv_binding_pct_blank_reason": binding_pct.is_none().then(|| gap_json(&gap("ADV_ABSENT", "이 주 결정 중 ADV 상한(adv_cap_qty)이 있는 결정 없음"))),
                "qty_over_ask5_pct_median": ask5,
                "qty_over_ask5_pct_median_blank_reason": ask5.is_none().then(|| depth_blank(&c.depth_gaps, "5")),
                "qty_over_ask10_pct_median": ask10,
                "qty_over_ask10_pct_median_blank_reason": ask10.is_none().then(|| depth_blank(&c.depth_gaps, "10")),
                "depth_measured": c.ratios5.len(),
                "depth_gaps": c.depth_gaps,
            })
        }).collect::<Vec<_>>(),
        "basis": "ADV 묶임 = qty == adv_cap_qty(계획이 명목 상한 전에 적용한 ADV 상한); 호가 깊이 = 결정 시각의 BOOK.DEPTH(quotes lake) — 기록 전용, 사이징 불변",
        "lake_blank_reason": lake.as_ref().err().map(gap_json),
    });

    let capture = capture_block(
        root,
        market,
        local_date(market_id, now_us.saturating_mul(1_000)),
    );
    let _ = defects;
    Ok((
        json!({
            "market": market,
            "account_id": account.account_id,
            "currency": account.currency,
            "rule": MEASURE_RULE,
            "weekly": weekly,
            "winners": winners,
            "r_stats": r_block,
            "recalibration": recalibration,
            "capacity": capacity,
            "capture": capture,
            "limits": limits,
            "blank_reason": null,
        }),
        opened.files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().expect("date")
    }

    fn point(text: &str, nav: f64) -> NavPoint {
        NavPoint {
            session_date: date(text),
            nav_adjusted: Ok(nav),
        }
    }

    /// Two weeks: the first has no earlier point; the second runs from the first week's last
    /// close (Fri 2026-10-09, 100) to its own last (Tue 2026-10-13, 112): +12 %, inside the band.
    #[test]
    fn a_week_runs_from_the_previous_weeks_last_close_to_its_own() {
        let weeks = weekly_returns(&[
            point("2026-10-08", 98.0),
            point("2026-10-09", 100.0),
            point("2026-10-12", 105.0),
            point("2026-10-13", 112.0),
        ]);
        assert_eq!(weeks.len(), 2);
        assert_eq!(
            weeks[0].return_pct.as_ref().unwrap_err().code,
            "NO_PRIOR_WEEK_POINT"
        );
        assert_eq!(weeks[1].week, "2026-W42");
        assert_eq!(weeks[1].from_date, Some(date("2026-10-09")));
        let pct = *weeks[1].return_pct.as_ref().expect("a return");
        assert!((pct - 12.0).abs() < 1e-9, "{pct}");
        assert_eq!(band_of(pct), "IN");
        assert_eq!(band_of(9.99), "BELOW");
        assert_eq!(band_of(30.01), "ABOVE");
        // A point without a mark says why, never a 0 %.
        let mut missing = point("2026-10-16", 0.0);
        missing.nav_adjusted = Err(gap("VALUATION_NAV_MISSING", "005930 no mark"));
        let weeks = weekly_returns(&[point("2026-10-09", 100.0), missing]);
        assert_eq!(
            weeks[1].return_pct.as_ref().unwrap_err().code,
            "VALUATION_NAV_MISSING"
        );
    }

    #[test]
    fn the_largest_lots_share_of_a_positive_total() {
        let (one, three) = winner_shares(&[50.0, -10.0, 30.0, 20.0, 10.0]).expect("shares");
        assert!(
            (one - 50.0).abs() < 1e-9 && (three - 100.0).abs() < 1e-9,
            "{one} {three}"
        );
        assert_eq!(winner_shares(&[]).unwrap_err().code, "NO_CLOSED_LOT");
        assert_eq!(
            winner_shares(&[5.0, -10.0]).unwrap_err().code,
            "TOTAL_NOT_POSITIVE"
        );
    }

    /// R 2, 1, −1, −1: win rate 50 %, mean 0.25 R, payoff 1.5, expectancy 0.25 R.
    #[test]
    fn r_stats_of_closed_lots() {
        let stats = r_stats(&[2.0, 1.0, -1.0, -1.0], 3);
        assert_eq!((stats.n, stats.n_without_r), (4, 3));
        assert_eq!(stats.win_rate_pct, Ok(50.0));
        assert_eq!(stats.mean_r, Ok(0.25));
        assert_eq!(stats.payoff_ratio, Ok(1.5));
        assert_eq!(stats.expectancy_r, Ok(0.25));
        assert_eq!(r_stats(&[1.0], 0).payoff_ratio.unwrap_err().code, "NO_LOSS");
        assert_eq!(r_stats(&[], 2).mean_r.unwrap_err().code, "NO_R");
        assert_eq!(r_stats(&[], 0).mean_r.unwrap_err().code, "NO_CLOSED_LOT");
    }

    fn mover(
        id: &str,
        change_pct: f64,
        stage: stock_analysis::capture::Stage,
        seen: bool,
        cause: Option<(&str, &str)>,
    ) -> stock_analysis::capture::CaptureRow {
        stock_analysis::capture::CaptureRow {
            market: "KR".into(),
            session: 20_374,
            instrument_id: id.into(),
            runner_instrument: Some(format!("KRX:{id}")),
            prev_close: 1_000.0,
            close: 1_000.0 * (1.0 + change_pct / 100.0),
            change_pct,
            threshold_pct: stock_analysis::capture::KR_THRESHOLD_PCT,
            bar_source: "krx_openapi".into(),
            bar_revision: 1,
            first_ranked_at_ns: None,
            first_rank_list: None,
            stage,
            candidate_id: None,
            candidate_at_ns: None,
            watch_at_ns: None,
            entry_at_ns: None,
            entry_intent: None,
            held_lot: None,
            held_since_ns: None,
            cause_code: cause.map(|(_, code)| code.to_owned()),
            cause_detail: None,
            cause_source: cause.map(|(source, _)| source.to_owned()),
            setup_verdict: None,
            nearest_setup: None,
            nearest_timing: None,
            nearest_distance_atr: None,
            nearest_missed: None,
            runner_seen: seen,
            runtime_status: "x: OK".into(),
            capture_rule: stock_analysis::capture::CAPTURE_RULE.into(),
            computed_at_ns: 1,
        }
    }

    /// Five movers: one held (caught), one entered (caught), one watched and refused, one with no
    /// candidate outside the universe, one on a day the runner did not run (out of the denominator).
    /// Caught 2/4 = 50 %, watch-or-better 3/4, candidate-or-better 3/4; the misses' causes counted.
    #[test]
    fn the_capture_rates_count_held_and_entered_as_caught_over_the_seen_movers() {
        use stock_analysis::capture::Stage;
        let rows = vec![
            mover("000001", 29.9, Stage::Held, true, None),
            mover("000002", 22.0, Stage::Entry, true, None),
            mover(
                "000003",
                18.0,
                Stage::Watch,
                true,
                Some(("NO_TRADE", "SAFETY_DENY")),
            ),
            mover(
                "000004",
                16.0,
                Stage::None,
                true,
                Some(("RUNNER_OBSERVATION", "OUTSIDE_UNIVERSE:BELOW_MARKET_CAP")),
            ),
            mover(
                "000005",
                15.5,
                Stage::None,
                false,
                Some(("RUNNER_NOT_RUNNING", "")),
            ),
        ];
        let mut counts = CaptureCounts::default();
        counts.add(&rows);
        assert_eq!((counts.sessions, counts.movers, counts.seen), (1, 5, 4));
        assert_eq!(counts.at_least, [3, 3, 2]);
        let value = counts.to_value();
        assert_eq!(value["caught_pct"], json!(50.0));
        assert_eq!(value["watch_pct"], json!(75.0));
        assert_eq!(value["not_seen"], json!(1));
        assert_eq!(value["top_causes"].as_array().map(Vec::len), Some(2));
        assert!(crate::surface_http::blank::reasonless_nulls(&value).is_empty());
        // No mover the runner saw: every rate is blank with its reason, never 0 %.
        let mut none = CaptureCounts::default();
        none.add(&rows[4..]);
        let value = none.to_value();
        assert_eq!(value["caught_pct"], Value::Null);
        assert_eq!(value["caught_pct_blank_reason"]["cause"], "NO_SEEN_MOVER");
        assert!(crate::surface_http::blank::reasonless_nulls(&value).is_empty());
    }

    /// The block over the analysis lake: no capture session = CAPTURE_NOT_PRODUCED; a session the
    /// producer committed (its own `commit`) is read back per week, over the window, and as the
    /// newest session's movers (largest change first, each blank with its reason).
    #[test]
    fn the_capture_block_reads_the_producers_sessions() {
        use stock_analysis::capture::{CaptureRun, Stage, commit};
        let root = std::env::temp_dir().join(format!("measure-capture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let today = date("2025-10-14");
        let empty = capture_block(&root, "KR", today);
        assert_eq!(empty["blank_reason"]["cause"], "CAPTURE_NOT_PRODUCED");
        assert!(crate::surface_http::blank::reasonless_nulls(&empty).is_empty());

        let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
        let session = i32::try_from((today - date("1970-01-01")).num_days()).expect("days");
        let run = CaptureRun {
            rows: vec![
                mover(
                    "000003",
                    18.0,
                    Stage::Watch,
                    true,
                    Some(("NO_TRADE", "SAFETY_DENY")),
                ),
                mover("000001", 29.9, Stage::Held, true, None),
            ]
            .into_iter()
            .map(|mut row| {
                row.session = session;
                row
            })
            .collect(),
            ..CaptureRun::default()
        };
        commit(&lake, "KR", session, &run).expect("the producer's commit");
        let block = capture_block(&root, "KR", today);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(block["blank_reason"], Value::Null);
        assert_eq!(block["weekly"][0]["week"], json!(iso_week(today)));
        assert_eq!(block["cumulative"]["caught_pct"], json!(50.0));
        assert_eq!(block["latest"]["session"], json!("2025-10-14"));
        assert_eq!(block["latest"]["rows"][0]["instrument_id"], "000001");
        assert_eq!(block["latest"]["rows"][0]["stage"], "HELD");
        assert_eq!(block["threshold_pct"], json!(15.0));
        assert!(crate::surface_http::blank::reasonless_nulls(&block).is_empty());
    }

    /// The interval axes read the link's numbers (f at scale 6, the raw 52-week nearness) and
    /// say a row the card could not read by the producer's cause, never as a bucket.
    #[test]
    fn the_interval_axes_cut_the_links_numbers() {
        let labels = |rows: &[(&str, i64, u32)]| -> BTreeMap<String, (i64, u32)> {
            rows.iter()
                .map(|(label, raw, scale)| ((*label).to_owned(), (*raw, *scale)))
                .collect()
        };
        let stamped = labels(&[
            ("score_f_sector_hot_count", 700_000, 6),
            ("score_raw_high52w_nearness", 1_020_000, 6),
            ("score_f_zone_hold_at_e", 400_000, 6),
        ]);
        assert_eq!(
            interval_of(&stamped, "sector_heat").as_deref(),
            Some("F_67_100")
        );
        assert_eq!(
            interval_of(&stamped, "high52w").as_deref(),
            Some("NEW_HIGH")
        );
        assert_eq!(
            interval_of(&stamped, "zone_hold").as_deref(),
            Some("F_25_50")
        );
        let other = labels(&[
            ("score_f_sector_hot_count", 100_000, 6),
            ("score_raw_high52w_nearness", 900_000, 6),
            ("score_state_zone_hold_at_e__NO_BAND_AT_E", 1, 0),
            ("score_f_zone_hold_at_e", 0, 6),
        ]);
        assert_eq!(
            interval_of(&other, "sector_heat").as_deref(),
            Some("F_0_33")
        );
        assert_eq!(interval_of(&other, "high52w").as_deref(), Some("WITHIN_15"));
        assert_eq!(
            interval_of(&other, "zone_hold").as_deref(),
            Some("NO_BAND_AT_E")
        );
        let missing = labels(&[
            ("score_missing_sector_hot_count__NO_PRODUCER", 1, 0),
            ("score_missing_high52w_nearness__WARMUP", 120, 0),
        ]);
        assert_eq!(
            interval_of(&missing, "sector_heat").as_deref(),
            Some("MISSING_NO_PRODUCER")
        );
        assert_eq!(
            interval_of(&missing, "high52w").as_deref(),
            Some("MISSING_WARMUP")
        );
        assert_eq!(interval_of(&missing, "zone_hold"), None);
    }

    #[test]
    fn the_link_axes_and_the_lot_join() {
        let labels: BTreeMap<String, (i64, u32)> = [
            ("score_grade_a".to_owned(), (1, 0)),
            ("score_playbook_pb_pull".to_owned(), (1, 0)),
            ("qty".to_owned(), (11, 0)),
        ]
        .into_iter()
        .collect();
        assert_eq!(axis_of(&labels, "score_grade_").as_deref(), Some("A"));
        assert_eq!(
            axis_of(&labels, "score_playbook_").as_deref(),
            Some("PB_PULL")
        );
        assert_eq!(axis_of(&labels, "score_regime_"), None);
        assert_eq!(
            capital_id_of("lot:000815:S04@1.0.0:D1_SETUP_B2_FLIP_RETEST_T4:DAYS:1@17").as_deref(),
            Some("capital:000815:S04@1.0.0:D1_SETUP_B2_FLIP_RETEST_T4:DAYS:1@17")
        );
        assert_eq!(
            decided_at("capital:x@1791870577088642200"),
            Some(1_791_870_577_088_642_200)
        );
        assert_eq!(depth_ratio_pct(30, 1_000), Some(3.0));
        assert_eq!(depth_ratio_pct(30, 0), None);
    }
}
