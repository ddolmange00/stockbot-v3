//! The late-article mark of a news item (② news v1 — 정민님 2026-10-13 "어그로성·뒤늦은 기사", lead 46
//! approved the rule [`NEWS_LATE_RULE`]): whether the instrument's price reaction came before the
//! article. The desk shows the mark and its numbers as they are; news decides nothing (no entry,
//! no weight) and nothing here says good or bad. Disclosures (DART · 8-K) carry no mark.
//!
//! * **Sessions read.** The article's publish session — an article published at or after the
//!   regular close, or on a day without a session, belongs to the next session — and the
//!   [`LAG_SESSIONS`] sessions before it (lead 46: a late article mostly covers yesterday's move).
//! * **A session's move.** Each completed lake `M1` close knowable now against the prior
//!   session's daily close, in %. The session reacted when its largest |move| reaches
//!   [`REACTION_ATR`] × the daily ATR14 (Wilder, the daily bars before the session) in % of that
//!   close; its reaction instant is the end of the first minute whose |move| reached
//!   [`REACTION_SHARE`] of the largest.
//! * **The mark.** Of the reacting sessions the earliest: `LATE_ARTICLE` when the article was
//!   published at or after its reaction instant, else `AHEAD_OF_REACTION`, with `lag_sessions`
//!   (0 = the publish session), the gap in minutes (published − reaction), the session's largest
//!   move and ATR. None reacting is `NO_REACTION` with every session's numbers.
//!
//! The daily bars are the lane's view after its last price-basis cut (the minutes are raw prices,
//! so no session is compared across a cut). The two thresholds and the lag are unapproved
//! defaults ([U]).

use std::collections::BTreeSet;

use chrono::Timelike;
use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::screen::pyf::{Ohlcv, wilder_atr};
use stock_domain::market::MarketId;

use super::{
    BARS_DATASET, DayPartitions, Tf, assemble_daily, chart_basis, intraday_listing, label_of,
    lake_root, market_id, market_key, scan,
};
use crate::surface_http::analysis::{Instrument, InstrumentReads};
use crate::surface_http::blank;

/// Rule version of the mark (lead 46 2026-10-13).
pub(crate) const NEWS_LATE_RULE: &str = "news-late.2026-10-13.1";
/// A session reacted when its largest |move| reaches this many daily ATR14 [U].
pub(crate) const REACTION_ATR: f64 = 1.0;
/// The reaction instant: the first minute whose |move| reached this share of the largest [U].
pub(crate) const REACTION_SHARE: f64 = 0.5;
/// Sessions before the publish session also read [U].
pub(crate) const LAG_SESSIONS: usize = 2;
/// The daily ATR's period.
const ATR_PERIOD: usize = 14;
const MINUTE_NS: i64 = 60_000_000_000;

/// One session the mark reads: its date, its lag (0 = the publish session), the prior session's
/// daily close, the daily ATR14 in % of it, and its minutes `(end ns, close)` in time order —
/// each, or why the session cannot be compared.
pub(crate) struct Session {
    pub(crate) date: String,
    pub(crate) lag: usize,
    pub(crate) prior_close: Result<f64, Value>,
    pub(crate) atr_pct: Result<f64, Value>,
    pub(crate) minutes: Result<Vec<(i64, f64)>, Value>,
}

/// `late` (+ `late_blank_reason`) on every `NEWS` item of the instrument page's news section
/// (`data.news.items[]`, the request-time route — `analysis.rs` `overview_route`).
pub(crate) fn stamp_section(
    reads: &InstrumentReads,
    inst: &Instrument,
    now_ns: i64,
    data: &mut Value,
) {
    let Some(items) = data
        .get_mut("news")
        .and_then(|news| news.get_mut("items"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    if !items.iter().any(|item| item["type"] == "NEWS") {
        return;
    }
    let lanes = Lanes::read(reads, inst);
    for item in items.iter_mut().filter(|item| item["type"] == "NEWS") {
        let (late, why) = match (&lanes, published_ns(item)) {
            (Err(why), _) => (Value::Null, why.clone()),
            (Ok(_), Err(why)) => (Value::Null, why),
            (Ok(lanes), Ok(at)) => match lanes.sessions(reads, inst, at, now_ns) {
                Ok(sessions) => (mark(at, &sessions), Value::Null),
                Err(why) => (Value::Null, why),
            },
        };
        if let Value::Object(map) = item {
            map.insert("late".into(), late);
            map.insert("late_blank_reason".into(), why);
        }
    }
}

/// The article's publish instant (`at`, RFC 3339), or why there is none.
fn published_ns(item: &Value) -> Result<i64, Value> {
    match item.get("at").and_then(Value::as_str) {
        Some(text) => chrono::DateTime::parse_from_rfc3339(text)
            .ok()
            .and_then(|at| at.timestamp_nanos_opt())
            .ok_or_else(|| {
                blank::unjudgeable(
                    format!("게시 시각 {text} 을 시각으로 읽지 못함 — 표지를 셈하지 않음"),
                    "기사 행 at",
                    "형식 오류",
                )
            }),
        None => Err(blank::unjudgeable(
            "게시 시각 없음 — 늦은 기사 표지를 셈하지 않음",
            "기사 행 at",
            "값 없음",
        )),
    }
}

/// What the mark reads of one instrument: its daily bars after the last price-basis cut and its
/// minute lake's days.
struct Lanes {
    market: MarketId,
    /// `(day, bar)`, oldest first.
    daily: Vec<(String, Ohlcv)>,
    /// The minute lake's days with their partitions (newest first, as listed).
    minutes: Vec<DayPartitions>,
}

impl Lanes {
    fn read(reads: &InstrumentReads, inst: &Instrument) -> Result<Lanes, Value> {
        let lake = lake_root(reads.root());
        let market = market_key(inst.market);
        let listing = scan(&lake, market).map_err(|error| {
            blank::error(
                "lake 일봉 파티션을 읽지 못함 — 전일 종가·ATR 없음",
                "lake bars D1",
                &error.to_string(),
                None,
            )
        })?;
        let lane = assemble_daily(reads, &lake, market, &inst.symbol, &listing);
        let mut all = lane.all;
        let (basis, _) = chart_basis(
            &lake,
            market,
            &inst.symbol,
            &mut all,
            &lane.bar_sources,
            &lane.months,
            false,
        );
        let from = basis.overlay_from().map_or(0, |cut| {
            all.iter()
                .position(|bar| bar.day.as_str() >= cut.as_str())
                .unwrap_or(all.len())
        });
        let daily = all[from..]
            .iter()
            .map(|bar| {
                let price = |raw: i64| raw as f64 / 10f64.powi(i32::from(bar.row.scale));
                (
                    bar.day.clone(),
                    Ohlcv {
                        open: price(bar.row.open),
                        high: price(bar.row.high),
                        low: price(bar.row.low),
                        close: price(bar.row.close),
                        volume: bar.row.volume as f64,
                    },
                )
            })
            .collect();
        let minutes = match intraday_listing(&lake, BARS_DATASET, market, Tf::M1) {
            Ok(listing) => listing,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                return Err(blank::error(
                    "lake 분봉 폴더를 읽지 못함 — 반응 시각 없음",
                    "lake bars M1",
                    &error.to_string(),
                    None,
                ));
            }
        };
        Ok(Lanes {
            market: market_id(market),
            daily,
            minutes,
        })
    }

    /// The sessions the mark reads for an article published at `published_ns`, oldest first.
    fn sessions(
        &self,
        reads: &InstrumentReads,
        inst: &Instrument,
        published_ns: i64,
        now_ns: i64,
    ) -> Result<Vec<Session>, Value> {
        // Trading days: the daily lane's and the minute lake's (a session in progress has
        // minutes before its daily bar).
        let days: Vec<String> = self
            .daily
            .iter()
            .map(|(day, _)| day.clone())
            .chain(self.minutes.iter().map(|(day, _)| label_of(day).to_owned()))
            .collect::<BTreeSet<String>>()
            .into_iter()
            .collect();
        if days.is_empty() {
            return Err(blank::not_ready(
                "이 종목의 일봉·분봉이 lake 에 없음 — 반응을 셀 세션 없음",
                Some(0),
                Some(1),
                "세션",
            ));
        }
        let local = local_datetime(published_ns, market_tz(self.market));
        let date = local.date_naive().format("%Y-%m-%d").to_string();
        let (close_h, close_m) = match self.market {
            MarketId::Kr => (15, 30),
            MarketId::Us => (16, 0),
        };
        let after_close = (local.hour(), local.minute()) >= (close_h, close_m);
        // The publish session: the first trading day after the article (its own day when it came
        // before the close); `days.len()` = not in the lake yet.
        let publish = days
            .iter()
            .position(|day| *day > date || (*day == date && !after_close))
            .unwrap_or(days.len());
        let mut out = Vec::new();
        for lag in (0..=LAG_SESSIONS).rev() {
            let Some(index) = publish.checked_sub(lag).filter(|index| *index < days.len()) else {
                continue;
            };
            out.push(self.session(reads, inst, &days[index], lag, now_ns));
        }
        Ok(out)
    }

    fn session(
        &self,
        reads: &InstrumentReads,
        inst: &Instrument,
        date: &str,
        lag: usize,
        now_ns: i64,
    ) -> Session {
        let before: Vec<Ohlcv> = self
            .daily
            .iter()
            .filter(|(day, _)| day.as_str() < date)
            .map(|(_, bar)| *bar)
            .collect();
        let prior_close = before
            .last()
            .map(|bar| bar.close)
            .filter(|close| close.is_finite() && *close > 0.0)
            .ok_or_else(|| {
                blank::not_applicable(
                    "가격 기준 단절 뒤(또는 lake) 첫 세션 — 비교할 전일 종가 없음",
                )
            });
        let atr_pct = match (&prior_close, wilder_atr(&before, ATR_PERIOD)) {
            (Ok(close), Some(atr)) => Ok(atr / close * 100.0),
            (Err(why), _) => Err(why.clone()),
            (Ok(_), None) => Err(blank::not_ready(
                format!("일봉 ATR{ATR_PERIOD} 준비 안 됨 — 세션 앞 일봉 부족"),
                Some(u64::try_from(before.len()).unwrap_or(u64::MAX)),
                Some(u64::try_from(ATR_PERIOD + 1).unwrap_or(u64::MAX)),
                "봉",
            )),
        };
        Session {
            date: date.to_owned(),
            lag,
            prior_close,
            atr_pct,
            minutes: self.minutes_of(reads, inst, date, now_ns),
        }
    }

    /// The session's completed minutes knowable at `now_ns`, `(end ns, close)`, oldest first —
    /// each minute's highest revision.
    fn minutes_of(
        &self,
        reads: &InstrumentReads,
        inst: &Instrument,
        date: &str,
        now_ns: i64,
    ) -> Result<Vec<(i64, f64)>, Value> {
        let Some((_, parts)) = self.minutes.iter().find(|(day, _)| label_of(day) == date) else {
            return Err(blank::not_ready(
                "이 세션의 분봉이 lake 에 없음",
                Some(0),
                Some(1),
                "분봉 파티션",
            ));
        };
        let lake = lake_root(reads.root());
        let mut rows: Vec<(i64, u32, f64)> = Vec::new();
        for (partition, generation) in parts {
            let month = reads
                .intraday()
                .get_or_load(&lake, BARS_DATASET, partition, *generation, &inst.symbol)
                .map_err(|why| {
                    blank::error(
                        format!("{date} 분봉 파티션을 읽지 못함"),
                        "lake bars M1",
                        &why,
                        None,
                    )
                })?;
            let Some(month) = month else {
                continue;
            };
            for row in month.of(&inst.symbol) {
                if row.available_ns <= now_ns {
                    let close = row.close as f64 / 10f64.powi(i32::from(row.scale));
                    rows.push((row.ts_ns, row.revision, close));
                }
            }
        }
        // The highest revision of each minute, in time order.
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        rows.dedup_by_key(|row| row.0);
        let minutes: Vec<(i64, f64)> = rows
            .into_iter()
            .filter(|(_, _, close)| close.is_finite() && *close > 0.0)
            .map(|(ts, _, close)| (ts.saturating_add(MINUTE_NS), close))
            .collect();
        if minutes.is_empty() {
            return Err(blank::not_ready(
                "이 세션에 지금 읽을 수 있는 이 종목의 분봉 없음",
                Some(0),
                Some(1),
                "분",
            ));
        }
        Ok(minutes)
    }
}

/// A session's largest |move| from the prior close (%) and its reaction instant, or why none.
fn session_move(session: &Session) -> Result<(f64, i64), Value> {
    let prior = session.prior_close.clone()?;
    let minutes = session.minutes.clone()?;
    let Some(&(first_end, _)) = minutes.first() else {
        return Err(blank::not_ready(
            "이 세션의 분봉 없음",
            Some(0),
            Some(1),
            "분",
        ));
    };
    let moves: Vec<(i64, f64)> = minutes
        .iter()
        .map(|(end, close)| (*end, (close / prior - 1.0).abs() * 100.0))
        .collect();
    let largest = moves.iter().map(|(_, m)| *m).fold(0.0_f64, f64::max);
    let reaction = moves
        .iter()
        .find(|(_, m)| *m >= REACTION_SHARE * largest)
        .map_or(first_end, |(end, _)| *end);
    Ok((largest, reaction))
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn at_text(ns: i64) -> Value {
    crate::legacy_import::py::rfc3339_micros(ns.div_euclid(1_000))
        .map_or(Value::Null, Value::String)
}

/// The mark of an article published at `published_ns` over `sessions` (oldest first) — module
/// doc.
pub(crate) fn mark(published_ns: i64, sessions: &[Session]) -> Value {
    let mut rows = Vec::new();
    let mut first: Option<(usize, i64, f64, f64)> = None;
    for session in sessions {
        let read = session_move(session);
        let reacted = match (&read, &session.atr_pct) {
            (Ok((largest, _)), Ok(atr)) => *largest >= REACTION_ATR * atr,
            _ => false,
        };
        if reacted
            && first.is_none()
            && let (Ok((largest, at)), Ok(atr)) = (&read, &session.atr_pct)
        {
            first = Some((session.lag, *at, *largest, *atr));
        }
        let (largest, largest_why) = match &read {
            Ok((largest, _)) => (json!(round2(*largest)), Value::Null),
            Err(why) => (Value::Null, why.clone()),
        };
        let (atr, atr_why) = match &session.atr_pct {
            Ok(atr) => (json!(round2(*atr)), Value::Null),
            Err(why) => (Value::Null, why.clone()),
        };
        let mut row = json!({
            "date": session.date,
            "lag": session.lag,
            "max_move_pct": largest,
            "max_move_pct_blank_reason": largest_why,
            "atr_pct": atr,
            "atr_pct_blank_reason": atr_why,
            "reacted": reacted,
        });
        if read.is_ok() && !reacted && session.atr_pct.is_err() {
            row["reacted_note"] = json!("ATR 없이는 반응 문턱을 셈하지 못해 반응으로 보지 않음");
        }
        rows.push(row);
        // Sessions are oldest first: the earliest reacting one stays.
    }
    let Some((lag, reaction_at, largest, atr)) = first else {
        let none = blank::not_applicable(format!(
            "반응 세션 없음 — 읽은 세션의 최대 움직임이 모두 일봉 ATR {REACTION_ATR}배 미만이거나 비교할 수 없음"
        ));
        return json!({
            "rule": NEWS_LATE_RULE,
            "mark": "NO_REACTION",
            "lag_sessions": null, "lag_sessions_blank_reason": none,
            "session": null, "session_blank_reason": none,
            "reaction_at": null, "reaction_at_blank_reason": none,
            "gap_min": null, "gap_min_blank_reason": none,
            "max_move_pct": null, "max_move_pct_blank_reason": none,
            "atr_pct": null, "atr_pct_blank_reason": none,
            "sessions": rows,
        });
    };
    let session = sessions
        .iter()
        .find(|session| session.lag == lag)
        .map(|session| session.date.clone());
    let mut late = json!({
        "rule": NEWS_LATE_RULE,
        "mark": if published_ns >= reaction_at { "LATE_ARTICLE" } else { "AHEAD_OF_REACTION" },
        "lag_sessions": lag,
        "session": session,
        "reaction_at": at_text(reaction_at),
        "gap_min": (published_ns - reaction_at).div_euclid(MINUTE_NS),
        "max_move_pct": round2(largest),
        "atr_pct": round2(atr),
        "sessions": rows,
    });
    blank::reason_nulls(&mut late, |_| {
        blank::unjudgeable(
            "반응 시각을 RFC 3339 로 쓸 수 없음",
            "lake bars M1 ts_ns",
            "범위 밖",
        )
    });
    late
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_NS: i64 = 86_400_000_000_000;

    fn session(date: &str, lag: usize, prior: f64, atr: f64, closes: &[(i64, f64)]) -> Session {
        Session {
            date: date.to_owned(),
            lag,
            prior_close: Ok(prior),
            atr_pct: Ok(atr),
            minutes: Ok(closes.to_vec()),
        }
    }

    /// Yesterday's 8 % move (ATR 3 %) is before an article published today: LATE_ARTICLE on
    /// lag 1; today's own move does not matter, the earliest reaction wins.
    #[test]
    fn a_move_before_the_article_marks_it_late_with_its_lag() {
        let t0 = 1_760_000_000_000_000_000;
        let sessions = [
            session(
                "2026-10-10",
                2,
                100.0,
                3.0,
                &[(t0, 100.5), (t0 + MINUTE_NS, 101.0)],
            ),
            session(
                "2026-10-12",
                1,
                100.0,
                3.0,
                &[(t0 + DAY_NS, 102.0), (t0 + DAY_NS + MINUTE_NS, 108.0)],
            ),
            session("2026-10-13", 0, 108.0, 3.0, &[(t0 + 2 * DAY_NS, 109.0)]),
        ];
        let published = t0 + 2 * DAY_NS + 30 * MINUTE_NS;
        let late = mark(published, &sessions);
        assert_eq!(late["mark"], "LATE_ARTICLE", "{late}");
        assert_eq!(late["lag_sessions"], 1);
        assert_eq!(late["session"], "2026-10-12");
        assert_eq!(late["max_move_pct"], 8.0);
        // 50 % of 8 % = 4 %: the 108 minute (the 102 minute moved 2 %).
        assert_eq!(
            late["gap_min"],
            (published - (t0 + DAY_NS + MINUTE_NS)) / MINUTE_NS
        );
        assert_eq!(late["sessions"].as_array().unwrap().len(), 3);
        assert!(blank::reasonless_nulls(&late).is_empty(), "{late}");
    }

    /// An article ahead of the only reaction; a quiet tape is NO_REACTION with its numbers; a
    /// session without minutes says why.
    #[test]
    fn ahead_quiet_and_unreadable_sessions_say_so() {
        let t0 = 1_760_000_000_000_000_000;
        let reacting = [session(
            "2026-10-13",
            0,
            100.0,
            2.0,
            &[(t0, 100.2), (t0 + MINUTE_NS, 103.0)],
        )];
        let late = mark(t0 - 10 * MINUTE_NS, &reacting);
        assert_eq!(late["mark"], "AHEAD_OF_REACTION", "{late}");
        assert!(late["gap_min"].as_i64().unwrap() < 0);
        let quiet = [session("2026-10-13", 0, 100.0, 2.0, &[(t0, 100.5)])];
        let late = mark(t0, &quiet);
        assert_eq!(late["mark"], "NO_REACTION");
        assert_eq!(late["sessions"][0]["max_move_pct"], 0.5);
        assert!(blank::reasonless_nulls(&late).is_empty(), "{late}");
        let empty = [Session {
            date: "2026-10-13".into(),
            lag: 0,
            prior_close: Ok(100.0),
            atr_pct: Ok(2.0),
            minutes: Err(blank::not_ready("분봉 없음", Some(0), Some(1), "분")),
        }];
        let late = mark(t0, &empty);
        assert_eq!(late["mark"], "NO_REACTION");
        assert_eq!(
            late["sessions"][0]["max_move_pct_blank_reason"]["code"],
            "NOT_READY"
        );
        assert!(blank::reasonless_nulls(&late).is_empty(), "{late}");
    }
}
