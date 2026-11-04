//! `ui.market_session.v1` — both markets' session at request time, from the
//! exchange calendars the runner boots on (`plan/UI.md` §14, the T4 session
//! chip).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/market-session` | `ui.market_session.v1`, computed on request |
//!
//! The calendar is the deployment's boot table (`--shadow-config` →
//! `boot.json` → [`ShadowConfig::market_calendar`]): the KR open days with
//! their dated special hours (the exported `kr_session_hours`, e.g. a CSAT
//! day's KRX-cited 10:00 open) and the NYSE rule (or the operator's US table),
//! read through the same cache the outlook reads the deployment with. Nothing
//! is written, no file other than the deployment is read, and no clock other
//! than the request's is consulted.
//!
//! Per market:
//!
//! * `state` — the calendar's [`SessionState`] code at the request
//!   (`PRE_OPEN`, `OPEN_AUCTION`, `REGULAR`, `CLOSE_AUCTION`, `AFTER_HOURS`,
//!   `CLOSED`; `HALTED` is an exchange event no calendar produces).
//! * `day` — `TRADING_DAY`, `WEEKEND`, `HOLIDAY` (closed by the table; the
//!   table carries no holiday names, and none is invented) or
//!   `AD_HOC_CLOSURE` (the kernel's measured closure list), `day_reason` the
//!   sentence.
//! * `phases[]` — the market-local day's windows (`state`, `from`, `until`,
//!   RFC 3339 UTC; zero-length windows omitted) and `session_complete`, when
//!   the day trades.
//! * `special` — when the day's hours differ from the standard table: the
//!   changed boundaries (`HH:MM` market-local, standard → stated) and one
//!   sentence. The table states hours, not why — the note names no occasion.
//!   `provisional` is `true` when the boot calendar marks the day's hours
//!   provisional (`calendar.kr.provisional_days` — `[U]`, the pattern of
//!   cited days, no exchange announcement yet), and the note says so.
//! * `next` — the first later boundary whose state differs from `state`
//!   (this day or the next trading day, at most [`NEXT_SEARCH_DAYS`] ahead);
//!   `null` + `blank_reason` when the calendar does not know a day on the way.
//!
//! A market the calendar cannot answer for (no deployment, an unreadable one,
//! a market the deployment does not trade, a date outside the table) is
//! `NOT_READY` with the reason; it is never shown as closed.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use chrono::{Datelike, Days, NaiveDate, TimeZone, Weekday};
use serde_json::{Value, json};
use stock_data::calendar::trading_days::KR_AD_HOC_CLOSURES;
use stock_data::calendar::{
    LocalMinute, MarketCalendar, SessionHours, SessionState, US_AD_HOC_CLOSURES, local_datetime,
    market_tz,
};
use stock_domain::market::MarketId;

use super::analysis::read_model;
use super::blank;
use super::envelope::SourceFile;
use super::runtime::{RuntimeConfig, SOURCE_KIND};
use super::server::AppState;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `ui.market_session.v1`.
pub const MARKET_SESSION: &str = "ui.market_session.v1";
/// Days searched ahead for the next transition (the longest KR closure run —
/// a long Chuseok/Seollal weekend — is well inside two weeks).
pub const NEXT_SEARCH_DAYS: u64 = 14;

const NANOS_PER_MICRO: i64 = 1_000;

/// The calendar a market is answered from, or why there is none.
pub type MarketInput<'a> = (MarketId, Result<&'a dyn MarketCalendar, String>);

/// The days of a market's calendar whose dated hours are provisional.
pub type ProvisionalDays<'a> = (MarketId, &'a BTreeSet<NaiveDate>);

// ── the route ────────────────────────────────────────────────────────────────

async fn market_session_route(
    State(state): State<AppState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        SOURCE_KIND,
        MARKET_SESSION,
        |store, _, now_us| {
            Ok(read(
                store.runtime_config(),
                now_us.saturating_mul(NANOS_PER_MICRO),
            ))
        },
    )
    .await
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/market-session", get(market_session_route))
}

// ── the read ─────────────────────────────────────────────────────────────────

/// `ui.market_session.v1` `data` and `source.files` at `now_ns`, from the
/// deployment's boot calendars.
pub fn read(config: &RuntimeConfig, now_ns: i64) -> (Value, Vec<SourceFile>) {
    let path = config
        .shadow_configs
        .first()
        .map(|path| path.display().to_string());
    match super::outlook::shadow(config) {
        Ok((shadow, _)) => {
            let calendars: Vec<(MarketId, Option<Arc<dyn MarketCalendar + Send + Sync>>)> =
                [MarketId::Kr, MarketId::Us]
                    .into_iter()
                    .map(|market| (market, shadow.market_calendar(market)))
                    .collect();
            let inputs: Vec<MarketInput<'_>> = calendars
                .iter()
                .map(|(market, calendar)| {
                    let calendar = calendar
                        .as_deref()
                        .map(|calendar| calendar as &dyn MarketCalendar)
                        .ok_or_else(|| {
                            format!(
                                "배포 설정이 {} 시장을 거래하지 않음 — 그 시장의 거래소 달력 없음",
                                market.code()
                            )
                        });
                    (*market, calendar)
                })
                .collect();
            let provisional: Vec<ProvisionalDays<'_>> = [MarketId::Kr, MarketId::Us]
                .into_iter()
                .map(|market| (market, shadow.provisional_session_days(market)))
                .collect();
            let file = SourceFile {
                name: "shadow_config",
                path: path.unwrap_or_default(),
                mtime: None,
                status: SourceStatus::Ok,
                blank_reason: None,
            };
            (data_marked(&inputs, &provisional, now_ns), vec![file])
        }
        Err(reason) => {
            let status = if path.is_some() {
                SourceStatus::Unreadable
            } else {
                SourceStatus::Missing
            };
            let inputs: Vec<MarketInput<'_>> = [MarketId::Kr, MarketId::Us]
                .into_iter()
                .map(|market| (market, Err(reason.clone())))
                .collect();
            let file = SourceFile {
                name: "shadow_config",
                path: path.unwrap_or_else(|| "--shadow-config".to_string()),
                mtime: None,
                status,
                blank_reason: Some(reason),
            };
            (data(&inputs, now_ns), vec![file])
        }
    }
}

/// `ui.market_session.v1` `data` for `markets` at `now_ns`, no day provisional.
pub fn data(markets: &[MarketInput<'_>], now_ns: i64) -> Value {
    data_marked(markets, &[], now_ns)
}

/// `ui.market_session.v1` `data` for `markets` at `now_ns`; a day `provisional`
/// names for its market has its special hours shown as provisional.
pub fn data_marked(
    markets: &[MarketInput<'_>],
    provisional: &[ProvisionalDays<'_>],
    now_ns: i64,
) -> Value {
    let views: Vec<Value> = markets
        .iter()
        .map(|(market, calendar)| {
            let marked = provisional
                .iter()
                .find(|(held, _)| held == market)
                .map(|(_, days)| *days);
            market_view(*market, calendar.as_ref().copied(), marked, now_ns)
        })
        .collect();
    let reasons: Vec<(&str, &str)> = views
        .iter()
        .filter(|view| view["status"] != "READY")
        .filter_map(|view| {
            Some((
                view["market"].as_str().unwrap_or("?"),
                view["blank_reason"].as_str()?,
            ))
        })
        .collect();
    // One cause of both (no deployment) is said once.
    let blank_reason = match reasons.as_slice() {
        [] => None,
        [(_, first), rest @ ..]
            if rest.iter().all(|(_, reason)| reason == first) && !rest.is_empty() =>
        {
            Some((*first).to_string())
        }
        _ => Some(
            reasons
                .iter()
                .map(|(market, reason)| format!("{market} {reason}"))
                .collect::<Vec<_>>()
                .join(" · "),
        ),
    };
    json!({
        "markets": views,
        "blank_reason": blank_reason,
    })
}

// ── one market ───────────────────────────────────────────────────────────────

fn market_view(
    market: MarketId,
    calendar: Result<&dyn MarketCalendar, &String>,
    provisional: Option<&BTreeSet<NaiveDate>>,
    now_ns: i64,
) -> Value {
    let tz = market_tz(market);
    let calendar = match calendar {
        Ok(calendar) => calendar,
        Err(reason) => return not_ready(market, None, None, reason.clone()),
    };
    let date = local_datetime(now_ns, tz).date_naive();
    let revision = calendar.revision().to_string();
    let Some(open) = calendar.is_open_day(date) else {
        return not_ready(
            market,
            Some(date),
            Some(&revision),
            format!("거래소 달력({revision}) 표 범위 밖 날짜 {date} — 개장 여부 판정 없음"),
        );
    };
    let state = match calendar.session_state(now_ns) {
        Ok(state) => state,
        Err(error) => {
            return not_ready(
                market,
                Some(date),
                Some(&revision),
                format!("거래소 달력 세션 판정 실패 — {error}"),
            );
        }
    };
    let (day, day_reason) = day_kind(market, date, open, &revision);
    let mut reasons = Vec::new();
    let (phases, complete, special) = if open {
        match calendar.session_hours(date) {
            Ok(hours) => match edges(market, date, &hours) {
                Some(edges) => (
                    phases(&edges),
                    instant(market, date, hours.session_complete).and_then(at_text),
                    special(
                        market,
                        &hours,
                        provisional.is_some_and(|days| days.contains(&date)),
                    ),
                ),
                None => {
                    reasons.push(format!("{date} 장 시각을 UTC 로 옮기지 못함"));
                    (Vec::new(), None, Value::Null)
                }
            },
            Err(error) => {
                reasons.push(format!("{date} 장 시각 판독 실패 — {error}"));
                (Vec::new(), None, Value::Null)
            }
        }
    } else {
        (Vec::new(), None, Value::Null)
    };
    // The day's hours did not read (the reasons so far are only theirs).
    let hours_unread = reasons.first().cloned();
    let next = match next_transition(market, calendar, date, state, now_ns, &revision) {
        Ok((at, next)) => json!({"state": next.code(), "at": at_text(at)}),
        Err(reason) => {
            reasons.push(reason);
            Value::Null
        }
    };
    let next_unread = next.is_null().then(|| reasons.last().cloned()).flatten();
    let mut out = json!({
        "market": market.code(),
        "status": "READY",
        "state": state.code(),
        "session_date": date.to_string(),
        "day": day,
        "day_reason": day_reason,
        "time_zone": tz.name(),
        "phases": phases,
        "session_complete": complete,
        "special": special,
        "next": next,
        "calendar_revision": revision,
        "blank_reason": (!reasons.is_empty()).then(|| reasons.join(" · ")),
    });
    // SB-52: a closed day has no hours, a standard day no special hours.
    blank::reason_nulls(&mut out, |key| match (key, &hours_unread) {
        ("next", _) => blank::unjudgeable(
            next_unread
                .clone()
                .unwrap_or_else(|| "다음 장 전환을 정하지 못함".to_string()),
            "거래소 달력",
            "판정 없음",
        ),
        ("special" | "session_complete", Some(why)) => {
            blank::unjudgeable(why.clone(), "거래소 달력 장 시각", "판독 실패")
        }
        ("special", None) if open => {
            blank::not_applicable("표준 장시간 — 달력이 특별 장시간을 지정하지 않음")
        }
        ("special" | "session_complete", None) => {
            blank::not_applicable("장이 열리지 않는 날 — 장시간 없음(day_reason 참조)")
        }
        _ => blank::unjudgeable(
            format!("시장 세션 판정에 {key} 값이 없음"),
            "거래소 달력",
            "값 없음",
        ),
    });
    out
}

fn not_ready(
    market: MarketId,
    date: Option<NaiveDate>,
    revision: Option<&str>,
    reason: String,
) -> Value {
    json!({
        "market": market.code(),
        "status": "NOT_READY",
        "state": null,
        "session_date": date.map(|date| date.to_string()),
        "day": null,
        "day_reason": null,
        "time_zone": market_tz(market).name(),
        "phases": [],
        "session_complete": null,
        "special": null,
        "next": null,
        "calendar_revision": revision,
        "blank_reason": reason,
    })
}

/// What kind of day `date` is, and why it does not trade.
fn day_kind(
    market: MarketId,
    date: NaiveDate,
    open: bool,
    revision: &str,
) -> (&'static str, Option<String>) {
    if open {
        return ("TRADING_DAY", None);
    }
    match date.weekday() {
        Weekday::Sat => return ("WEEKEND", Some("주말(토요일) 휴장".to_string())),
        Weekday::Sun => return ("WEEKEND", Some("주말(일요일) 휴장".to_string())),
        _ => {}
    }
    let ad_hoc: &[(i32, u32, u32)] = match market {
        MarketId::Kr => &KR_AD_HOC_CLOSURES,
        MarketId::Us => &US_AD_HOC_CLOSURES,
    };
    if ad_hoc
        .iter()
        .any(|(y, m, d)| (date.year(), date.month(), date.day()) == (*y, *m, *d))
    {
        return (
            "AD_HOC_CLOSURE",
            Some("휴장 — 커널의 개별 휴장일 목록(패키지 달력에 없는 공휴일·휴장)".to_string()),
        );
    }
    (
        "HOLIDAY",
        Some(format!(
            "거래소 휴장일 — 달력({revision})에 개장일로 없음(휴일 이름은 달력에 없음)"
        )),
    )
}

// ── the day's timeline ───────────────────────────────────────────────────────

/// A phase boundary of one day: the instant and the state live from it.
#[derive(Clone, Copy)]
struct Edge {
    at_ns: i64,
    minute: LocalMinute,
    state: SessionState,
}

/// The six phase boundaries of `hours` in order; equal boundaries (the US has
/// no separate auctions) collapse into the last, and a boundary that does not
/// change the state is dropped. `None` when a local time has no instant.
fn edges(market: MarketId, date: NaiveDate, hours: &SessionHours) -> Option<Vec<Edge>> {
    let mut out: Vec<Edge> = Vec::with_capacity(6);
    for minute in [
        hours.pre_open,
        hours.open_auction,
        hours.regular_open,
        hours.close_auction,
        hours.after_hours,
        hours.closed,
    ] {
        let state = hours.state_at(minute);
        if let Some(last) = out.last_mut()
            && last.minute == minute
        {
            last.state = state;
            continue;
        }
        out.push(Edge {
            at_ns: instant(market, date, minute)?,
            minute,
            state,
        });
    }
    out.dedup_by(|later, earlier| later.state == earlier.state);
    Some(out)
}

fn phases(edges: &[Edge]) -> Vec<Value> {
    edges
        .windows(2)
        .filter(|pair| pair[0].state != SessionState::Closed)
        .map(|pair| {
            json!({
                "state": pair[0].state.code(),
                "from": at_text(pair[0].at_ns),
                "until": at_text(pair[1].at_ns),
            })
        })
        .collect()
}

/// The first boundary after `now_ns` whose state is not `current`.
fn next_transition(
    market: MarketId,
    calendar: &dyn MarketCalendar,
    today: NaiveDate,
    current: SessionState,
    now_ns: i64,
    revision: &str,
) -> Result<(i64, SessionState), String> {
    let mut date = today;
    for _ in 0..=NEXT_SEARCH_DAYS {
        match calendar.is_open_day(date) {
            None => {
                return Err(format!(
                    "거래소 달력({revision})에 {date} 가 없음 — 다음 전환 시각을 정하지 못함"
                ));
            }
            Some(false) => {}
            Some(true) => {
                let hours = calendar
                    .session_hours(date)
                    .map_err(|error| format!("{date} 장 시각 판독 실패 — {error}"))?;
                let edges = edges(market, date, &hours)
                    .ok_or_else(|| format!("{date} 장 시각을 UTC 로 옮기지 못함"))?;
                if let Some(edge) = edges
                    .iter()
                    .find(|edge| edge.at_ns > now_ns && edge.state != current)
                {
                    return Ok((edge.at_ns, edge.state));
                }
            }
        }
        date = date
            .checked_add_days(Days::new(1))
            .ok_or_else(|| "날짜 범위 초과 — 다음 전환 시각을 정하지 못함".to_string())?;
    }
    Err(format!(
        "{NEXT_SEARCH_DAYS}일 안에 거래일 없음 — 다음 전환 시각을 정하지 못함"
    ))
}

// ── special hours ────────────────────────────────────────────────────────────

fn named(hours: &SessionHours) -> [(&'static str, LocalMinute); 7] {
    [
        ("pre_open", hours.pre_open),
        ("open_auction", hours.open_auction),
        ("regular_open", hours.regular_open),
        ("close_auction", hours.close_auction),
        ("after_hours", hours.after_hours),
        ("closed", hours.closed),
        ("session_complete", hours.session_complete),
    ]
}

fn hhmm(minute: LocalMinute) -> String {
    format!("{:02}:{:02}", minute.hour(), minute.minute())
}

fn zone_label(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KST",
        MarketId::Us => "ET",
    }
}

/// The screen word of a `state` code (module doc) — a sentence on the desk names the session,
/// never its code (O-29 11-04: the US map read "정규장 밖(AFTER_HOURS)"). A code outside the
/// vocabulary is stated as it came, so a new state shows rather than vanishing.
pub fn state_word(state: &str) -> &str {
    match state {
        "PRE_OPEN" => "장 시작 전",
        "OPEN_AUCTION" => "시가 동시호가",
        "REGULAR" => "정규장",
        "CLOSE_AUCTION" => "종가 동시호가",
        "AFTER_HOURS" => "장 마감 뒤 시간외",
        "CLOSED" => "장 닫힘",
        "HALTED" => "거래 정지",
        other => other,
    }
}

/// The day's hours against the standard full-day table, when they differ;
/// `provisional` when the calendar marks them so (no exchange announcement).
fn special(market: MarketId, hours: &SessionHours, provisional: bool) -> Value {
    let standard = SessionHours::standard(market, false);
    let changes: Vec<(&str, LocalMinute, LocalMinute)> = named(hours)
        .into_iter()
        .zip(named(&standard))
        .filter(|((_, stated), (_, usual))| stated != usual)
        .map(|((name, stated), (_, usual))| (name, usual, stated))
        .collect();
    if changes.is_empty() {
        return Value::Null;
    }
    let word = |name: &str| match name {
        "pre_open" => "장전 시작",
        "open_auction" => "시가 동시호가",
        "regular_open" => "정규장 개장",
        "close_auction" => "종가 동시호가",
        "after_hours" => "시간외 시작",
        "closed" => "시간외 종료",
        _ => "정규장 종료",
    };
    let headline: Vec<&(&str, LocalMinute, LocalMinute)> = changes
        .iter()
        .filter(|(name, _, _)| matches!(*name, "regular_open" | "session_complete"))
        .collect();
    let shown: Vec<&(&str, LocalMinute, LocalMinute)> = if headline.is_empty() {
        changes.iter().collect()
    } else {
        headline
    };
    let head = if provisional {
        format!(
            "잠정 특별 장시간({} · 거래소 미발표, 과거 공표 패턴 [U])",
            zone_label(market)
        )
    } else {
        format!("달력 지정 특별 장시간({})", zone_label(market))
    };
    let note = format!(
        "{head} — {}",
        shown
            .iter()
            .map(|(name, usual, stated)| format!(
                "{} {}(평소 {})",
                word(name),
                hhmm(*stated),
                hhmm(*usual)
            ))
            .collect::<Vec<_>>()
            .join(" · ")
    );
    json!({
        "note": note,
        "provisional": provisional,
        "changes": changes.iter().map(|(name, usual, stated)| json!({
            "boundary": name,
            "standard": hhmm(*usual),
            "stated": hhmm(*stated),
        })).collect::<Vec<_>>(),
    })
}

// ── time ─────────────────────────────────────────────────────────────────────

/// `date` `minute` (market-local wall clock) as UTC ns.
fn instant(market: MarketId, date: NaiveDate, minute: LocalMinute) -> Option<i64> {
    let naive = date.and_hms_opt(u32::from(minute.hour()), u32::from(minute.minute()), 0)?;
    market_tz(market)
        .from_local_datetime(&naive)
        .earliest()?
        .timestamp_nanos_opt()
}

fn at_text(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(NANOS_PER_MICRO))
}
