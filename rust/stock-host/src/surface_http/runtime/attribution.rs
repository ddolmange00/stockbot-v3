//! `ui.runtime_review_attribution.v1` —
//! `GET /api/v1/runtime/review/attribution?market=KR|US|ALL&period=TODAY|WEEK|MONTH|ALL`
//! (`plan/UI.md` §18.1): the review split by market × strategy package × scan
//! detector / entry path, with the entry funnel, the refusals' forward
//! outcomes, performance after costs, management quality and the
//! sample-gated verdicts of [`kernel::VERDICT_TABLE`]. Read on request.
//!
//! The reader fills the [`kernel`]'s inputs from what the runner persisted,
//! read-only and through the owners' types (`plan/UI.md` §16 reading rules):
//!
//! | input | source |
//! |---|---|
//! | a lot, its fills, its realized P&L net of fees | the execution kernel's `LotLedger` replayed from `execution_lot_events` ([`super::review`]'s ledger — the runtime's own rebuild) |
//! | a fill's price · instant | the lot event's price · execd `fills.occurred_at_ns` of the broker fill (else the decision instant the intent id names, said so) |
//! | a sell's management cause | the runner's exit intent id `pm:<lot>:<cause>:<decision_at_ns>` (`composition::manage` `Decision::id`) |
//! | sleeve · initial and last stop · 1R · per-share risk | the lot's `position_state` (`PositionState`) |
//! | sessions the runner saw the lot holding | the `position_state` sidecar (`composition::manage::ManageMemory`) |
//! | the lot's candidate | the pin's `entry_decision_id` = `entry:<candidate_id>@<decision_at_ns>` (`composition::scan`) |
//! | funnel | `candidate_record` (`CandidateRecordWire`): scenario attached, entry state reached `TRIGGERED`, a lot pinned to it, the terminal reason |
//! | refusals | `no_trade_record` + `no_trade_outcome` (`no_trade_forward_d1.v1`, gross of fees) |
//! | completed daily bars · calendar | the deployment's daily history (`ShadowConfig::daily_history_reader` → the runner's `LakeDailyBackfill` into a bar store) |
//! | a setup candidate's entry path | its structural scope `D1_SETUP_<SETUP>_<Tn>` read through `DiscoveryRule::pair_of_scope` (STR-31, `chart::setups::pair_of`): path `SETUP`, code = the pair (`A2_BOX_BREAKOUT_T2`) |
//! | the S04 detector of a candidate | **not recorded by the runner** — recomputed with the runner's own `derive::lane_breakout` on the completed bars through the detection day; kept only when the recomputed detection's instant is the candidate's discovery instant, otherwise `UNKNOWN` with the reason (`gaps.detector_record`) |

pub mod kernel;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateId;
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_strategy::registry::policy::D1_BREAKOUT_SCOPE;

use self::kernel::{CandidateInput, EntryPath, Leg, NoTradeInput, Period, TradeInput};
use super::read::{self, Defect, Position};
use super::review::{self, LotView};
use super::{Answer, NANOS_PER_MICRO, Refused, named, open_all, sql_refused};
use crate::composition::BarStore;
use crate::composition::derive::{BREAKOUT_WARMUP, lane_breakout};
use crate::composition::manage::ManageMemory;
use crate::shadow_config::ShadowConfig;
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// `ui.runtime_review_attribution.v1`.
pub const RUNTIME_REVIEW_ATTRIBUTION: &str = "ui.runtime_review_attribution.v1";

/// Periods a request may ask for.
pub const PERIODS: [&str; 4] = ["TODAY", "WEEK", "MONTH", "ALL"];
/// Candidates one request reads per deployment (newest first).
pub const CANDIDATE_CAP: usize = 20_000;
/// Completed daily bars kept per instrument (≈ 2.4 years of sessions): the
/// 52-week detector needs 252 sessions before a detection day.
pub const D1_DEPTH: usize = 600;
/// How long a market's loaded bars serve requests before the lake is read again.
const BAR_TTL: Duration = Duration::from_secs(300);

// ── bars ────────────────────────────────────────────────────────────────────

/// One market's completed daily bars and its calendar, or why there are none.
#[derive(Clone, Default)]
pub struct MarketBars {
    pub bars: BTreeMap<String, Vec<Bar>>,
    pub calendar: Option<Arc<dyn MarketCalendar + Send + Sync>>,
    pub blank_reason: Option<String>,
}

/// Where the reader gets completed daily bars. The production source is the
/// deployment's lake ([`LakeBars`]); a test hands its own.
pub trait BarSource {
    /// The completed `D1` bars of `instruments` of `market`, as of `now_ns`.
    fn load(&self, market: MarketId, instruments: &BTreeSet<String>, now_ns: i64) -> MarketBars;
}

/// The deployment's daily history (`--shadow-config`), cached per market for
/// [`BAR_TTL`] while the instrument set and the local date are the same.
pub struct LakeBars<'c> {
    pub config: &'c super::RuntimeConfig,
}

type Cached = (BTreeSet<String>, NaiveDate, Instant, Arc<MarketBars>);
static CACHE: Mutex<BTreeMap<&'static str, Cached>> = Mutex::new(BTreeMap::new());

impl BarSource for LakeBars<'_> {
    fn load(&self, market: MarketId, instruments: &BTreeSet<String>, now_ns: i64) -> MarketBars {
        if instruments.is_empty() {
            return MarketBars::default();
        }
        let today = local_datetime(now_ns, market_tz(market)).date_naive();
        if let Some((held, date, at, bars)) = CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(market.code())
            && held.is_superset(instruments)
            && *date == today
            && at.elapsed() < BAR_TTL
        {
            return (**bars).clone();
        }
        let loaded = match lake_bars(self.config, market, instruments, now_ns, today) {
            Ok(bars) => bars,
            Err(reason) => MarketBars {
                blank_reason: Some(reason),
                ..MarketBars::default()
            },
        };
        if loaded.blank_reason.is_none() {
            CACHE.lock().unwrap_or_else(PoisonError::into_inner).insert(
                market.code(),
                (
                    instruments.clone(),
                    today,
                    Instant::now(),
                    Arc::new(loaded.clone()),
                ),
            );
        }
        loaded
    }
}

fn lake_bars(
    config: &super::RuntimeConfig,
    market: MarketId,
    instruments: &BTreeSet<String>,
    now_ns: i64,
    today: NaiveDate,
) -> Result<MarketBars, String> {
    let Some(path) = config.shadow_configs.first() else {
        return Err(
            "배포 설정(--shadow-config) 미지정 — 일봉 이력·거래일 달력을 읽을 곳이 없음".into(),
        );
    };
    let bytes = std::fs::read(path).map_err(|error| format!("배포 설정 읽기 실패 — {error}"))?;
    let shadow = ShadowConfig::load(path, &stock_runtime::config::digest(&bytes))
        .map_err(|error| format!("배포 설정 거부 — {error}"))?;
    let reader = |to| {
        shadow
            .daily_history_reader(market, instruments.clone(), to)
            .map_err(|error| error.to_string())
    };
    let Some(first) = reader(today)? else {
        return Err(format!(
            "배포가 {} 일봉 이력을 읽지 않음(daily_history 없음)",
            market.code()
        ));
    };
    let calendar = Arc::clone(&first.calendar);
    let store = || -> Result<BarStore, String> {
        let store = BarStore::from_capabilities(&stock_strategy::registry::capability::builtin())
            .with_calendar(Arc::clone(&calendar))?;
        let depth = store.capacity(Timeframe::D1).unwrap_or(0).max(D1_DEPTH);
        store.with_capacity(Timeframe::D1, depth)
    };
    let mut bars = store()?;
    if let Err(error) = first.backfill.backfill(&mut bars, now_ns) {
        // The month of today may have no committed generation yet: read
        // through the month before, as the request-time scenario does.
        let before = today
            .with_day(1)
            .unwrap_or(today)
            .pred_opt()
            .ok_or_else(|| error.to_string())?;
        let retry = reader(before)?.ok_or_else(|| error.to_string())?;
        bars = store()?;
        retry
            .backfill
            .backfill(&mut bars, now_ns)
            .map_err(|second| format!("{error}; 지난달까지로 다시 읽어도 실패 — {second}"))?;
    }
    let mut out = BTreeMap::new();
    for instrument in instruments {
        let n = bars.completed_len(instrument, Timeframe::D1);
        if n > 0
            && let Ok(held) = bars.bars(instrument, Timeframe::D1, n)
        {
            out.insert(instrument.clone(), held.to_vec());
        }
    }
    Ok(MarketBars {
        bars: out,
        calendar: Some(calendar),
        blank_reason: None,
    })
}

// ── the request ─────────────────────────────────────────────────────────────

pub(super) fn markets_of(market: Option<&str>) -> Result<(&'static str, Vec<MarketId>), Refused> {
    match market {
        Some("KR") => Ok(("KR", vec![MarketId::Kr])),
        Some("US") => Ok(("US", vec![MarketId::Us])),
        Some("ALL") => Ok(("ALL", vec![MarketId::Kr, MarketId::Us])),
        _ => Err(Refused::Invalid(
            "INVALID_MARKET",
            "market 은 KR · US · ALL".into(),
        )),
    }
}

pub(super) fn period_of(period: Option<&str>) -> Result<&'static str, Refused> {
    let code = period.unwrap_or("ALL");
    PERIODS.into_iter().find(|p| *p == code).ok_or_else(|| {
        Refused::Invalid(
            "INVALID_PERIOD",
            "period 는 TODAY · WEEK · MONTH · ALL".into(),
        )
    })
}

pub(super) fn window(code: &'static str, markets: &[MarketId], now_ns: i64) -> Period {
    let mut from = BTreeMap::new();
    let mut to = BTreeMap::new();
    for market in markets {
        let today = local_datetime(now_ns, market_tz(*market)).date_naive();
        let back = match code {
            "TODAY" => Some(0),
            "WEEK" => Some(6),
            "MONTH" => Some(29),
            _ => None,
        };
        from.insert(
            market.code(),
            back.and_then(|d| today.checked_sub_days(Days::new(d))),
        );
        to.insert(market.code(), today);
    }
    Period { code, from, to }
}

/// The earliest UTC instant the window can include (a day of slack for zones).
pub(super) fn window_start_ns(period: &Period) -> i64 {
    period
        .from
        .values()
        .map(|d| {
            d.and_then(|d| d.pred_opt())
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map_or(0, |t| t.and_utc().timestamp_nanos_opt().unwrap_or(0))
        })
        .min()
        .unwrap_or(0)
}

/// `pm:<lot>:<cause>:<decision_at_ns>` → `(cause, decision_at_ns)` when the id
/// is the runner's exit id for `lot`.
pub fn exit_cause(intent_id: &str, lot: &str) -> Option<(String, i64)> {
    let rest = intent_id.strip_prefix("pm:")?;
    let (rest, at) = rest.rsplit_once(':')?;
    let (owner, cause) = rest.rsplit_once(':')?;
    if owner != lot || cause.is_empty() {
        return None;
    }
    Some((cause.to_string(), at.parse().ok()?))
}

/// `entry:<candidate_id>@<decision_at_ns>` → `(candidate_id, decision_at_ns)`.
pub fn entry_decision(id: &str) -> Option<(String, i64)> {
    let rest = id.strip_prefix("entry:")?;
    let (candidate, at) = rest.rsplit_once('@')?;
    Some((candidate.to_string(), at.parse().ok()?))
}

/// The forward outcome kind a `no_trade_forward_d1.v1` label names
/// (`outcome=<KIND>` of its `source_ref`).
fn outcome_kind(label: &Value) -> String {
    label
        .get("source_ref")
        .and_then(Value::as_str)
        .and_then(|s| {
            s.split_whitespace()
                .find_map(|w| w.strip_prefix("outcome="))
        })
        .unwrap_or("UNKNOWN")
        .to_string()
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

fn gaps() -> Vec<Value> {
    vec![
        gap(
            "detector_record",
            "러너가 후보에 검출기(52주 신고가·박스)를 기록하지 않음 — 발견 시각까지의 완료 일봉으로 러너와 같은 검출 함수를 다시 돌려 귀속(일봉이 정정됐으면 달라질 수 있음)",
        ),
        gap(
            "intraday_path",
            "보유·청산 뒤 경로는 완료 일봉 기준 — 진입·청산일 봉 전체가 들어가 최대 유리·불리 이동은 상한 추정(분봉 경로 생산자 없음)",
        ),
        gap("tax_split", "체결 기록의 fee 는 수수료·세금 한 값"),
        gap(
            "accumulate_returns",
            "적립 자본 수익 지표(시간가중 수익률·목표비중 달성률) 생산자 없음 — 적립은 R 판정에서 빠짐",
        ),
        gap(
            "no_trade_fees",
            "미진입 사후 결과는 수수료 전(no_trade_forward_d1.v1)",
        ),
    ]
}

/// One account's ledger read into kernel inputs.
pub(super) struct MarketRead {
    pub(super) trades: Vec<TradeInput>,
    /// Each candidate with its discovery instant when its S04 detector is recomputed.
    pub(super) candidates: Vec<(CandidateInput, Option<i64>)>,
    /// Each refusal with its candidate id.
    pub(super) no_trades: Vec<(NoTradeInput, String)>,
    pub(super) account: Value,
}

fn fixed_of(conn: &Connection, account_id: &str) -> rusqlite::Result<BTreeMap<String, Fixed>> {
    let mut stmt = conn.prepare(
        "SELECT fill_id, price_raw, price_scale FROM execution_lot_events WHERE account_id = ?1",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (id, raw, scale) = row?;
        if let Ok(price) = Fixed::new(raw, u8::try_from(scale).unwrap_or(u8::MAX)) {
            out.insert(id, price);
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn trade_of(
    lot: &LotView,
    market: MarketId,
    account: &read::Account,
    states: &BTreeMap<String, Position>,
    prices: &BTreeMap<String, Fixed>,
    times: &BTreeMap<String, i64>,
    instruments: &read::InstrumentMap,
    names: &NameIndex,
) -> TradeInput {
    let position_id = format!("{}:{}", account.account_id, lot.lot_id);
    let state = states.get(&position_id);
    let memory = state.and_then(|p| serde_json::from_value::<ManageMemory>(p.sidecar.clone()).ok());
    let entry = entry_decision(&lot.entry_decision_id);
    let candidate_id = entry.as_ref().map(|(c, _)| c.clone()).or_else(|| {
        memory
            .as_ref()
            .map(|m| m.candidate_id().as_str().to_string())
    });
    let mut decision_times = false;
    let mut buys = Vec::new();
    let mut sells = Vec::new();
    let mut slippage: Option<Fixed> = None;
    let mut slippage_whole = true;
    for fill in &lot.fills {
        let sell = fill.side == "SELL";
        let cause = sell
            .then(|| exit_cause(&fill.intent_id, &lot.lot_id))
            .flatten();
        let at = times.get(&fill.fill_id).copied().or_else(|| {
            decision_times = true;
            if sell {
                cause.as_ref().map(|(_, at)| *at)
            } else {
                entry.as_ref().map(|(_, at)| *at)
            }
        });
        match (fill.slippage, slippage) {
            (Some(s), None) => slippage = Some(s),
            (Some(s), Some(held)) => {
                slippage = Fixed::new(
                    held.raw()
                        .saturating_add(s.normalize_to(held.scale()).map_or(0, Fixed::raw)),
                    held.scale(),
                )
                .ok();
            }
            (None, _) => slippage_whole = false,
        }
        let leg = Leg {
            fill_id: fill.fill_id.clone(),
            intent_id: fill.intent_id.clone(),
            qty: fill.qty,
            price: prices.get(&fill.fill_id).copied(),
            fee: fill.fee,
            at_ns: at,
            cause: cause.map(|(c, _)| c),
        };
        if sell {
            sells.push(leg);
        } else {
            buys.push(leg);
        }
    }
    let symbol = instruments.symbol(&lot.instrument_id);
    let (name, name_reason) = named(names, instruments.market(&lot.instrument_id), symbol);
    let mut display = json!({"symbol": symbol, "name": name, "name_blank_reason": name_reason});
    // A blank symbol: the deployment's instrument map has no venue symbol for the lot.
    blank::reason_nulls(&mut display, |key: &str| match key {
        "symbol" => super::name_blank(name_reason.as_deref()),
        _ => super::column_blank(key, "리뷰 귀속 거래 종목 표시"),
    });
    let ps = state.map(|p| &p.state);
    TradeInput {
        position_id,
        market,
        instrument_id: lot.instrument_id.clone(),
        display,
        strategy_id: lot.strategy.clone(),
        package_version: lot.package_version.clone(),
        candidate_id,
        path: EntryPath::unknown("후보를 찾지 못함"),
        sleeve: ps.map(|s| s.sleeve().code().to_string()),
        currency: account.currency.clone(),
        closed: lot.closed,
        buys,
        sells,
        realized: lot.realized,
        fees: lot.accrued_fee,
        slippage: slippage.filter(|_| slippage_whole),
        initial_stop: ps.and_then(|s| s.initial_stop()),
        last_stop: ps.and_then(|s| s.stop()),
        initial_risk_1r: ps.map(|s| s.initial_risk_1r()),
        per_share_risk: ps.and_then(|s| s.per_share_risk()),
        runner_sessions: memory.as_ref().map(ManageMemory::sessions_seen),
        decision_times,
        notes: Vec::new(),
    }
}

fn read_market(
    opened: &super::Opened,
    market: MarketId,
    names: &NameIndex,
    since_ns: i64,
    defects: &mut Vec<Defect>,
) -> Result<MarketRead, Refused> {
    let code = market.code();
    let found = review::home(opened, code)?;
    match found {
        Ok(home) => read_account(opened, &home, market, names, since_ns, defects),
        Err(reason) => Ok(MarketRead {
            trades: Vec::new(),
            candidates: Vec::new(),
            no_trades: Vec::new(),
            account: json!({"market": code, "account_id": null, "currency": null, "blank_reason": reason}),
        }),
    }
}

/// One account's ledger, candidates and refusals of `market` read into kernel inputs: the
/// market's default account for this model ([`read_market`]), every account of the market for
/// the setup board ([`super::setup_performance`]). Candidates and refusals are the deployment's
/// (the runner's records carry no account): the ones a lot of this account came from and those of
/// the window.
pub(super) fn read_account(
    opened: &super::Opened,
    home: &review::Home<'_>,
    market: MarketId,
    names: &NameIndex,
    since_ns: i64,
    defects: &mut Vec<Defect>,
) -> Result<MarketRead, Refused> {
    let code = market.code();
    let account = &home.account;
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;
    let (lots, _) = review::ledger(&tx, &account.account_id, defects).map_err(sql_refused)?;
    let prices = fixed_of(&tx, &account.account_id).map_err(sql_refused)?;
    let (times, times_reason) = match home.execution {
        Some(exec) => (
            review::fill_times(exec, &account.account_id).map_err(sql_refused)?,
            None,
        ),
        None => (
            BTreeMap::new(),
            Some(format!(
                "{} 를 읽지 못해 체결 시각 대신 결정 시각",
                read::EXECUTION_DB
            )),
        ),
    };
    let states: BTreeMap<String, Position> =
        review::positions_of(&tx, &account.account_id, defects)
            .map_err(sql_refused)?
            .into_iter()
            .map(|p| (p.position_id.clone(), p))
            .collect();
    let mut trades: Vec<TradeInput> = lots
        .iter()
        .map(|lot| {
            trade_of(
                lot,
                market,
                account,
                &states,
                &prices,
                &times,
                &opened.instruments,
                names,
            )
        })
        .collect();
    if let Some(reason) = &times_reason {
        for t in &mut trades {
            t.notes.push(reason.clone());
        }
    }
    let filled: BTreeSet<String> = trades
        .iter()
        .filter_map(|t| t.candidate_id.clone())
        .collect();

    // Candidates of the market: those of the window and those a lot came from.
    let rows = read::candidate_rows(
        &tx,
        &format!(
            "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
             WHERE created_at_ns >= ?1 OR candidate_id IN (SELECT value FROM json_each(?2)) \
             ORDER BY created_at_ns DESC LIMIT {CANDIDATE_CAP}"
        ),
        &[
            &since_ns,
            &serde_json::to_string(&filled).unwrap_or_else(|_| "[]".into()),
        ],
        defects,
    )
    .map_err(sql_refused)?;
    let candidates: Vec<(CandidateInput, Option<i64>)> = rows
        .into_iter()
        .filter(|c| opened.instruments.market(&c.instrument_id) == Some(code))
        .map(|c| {
            let record = &c.record;
            let id = record.id.as_str().to_string();
            let triggered = matches!(
                record.entry,
                Some(EntryState::Triggered | EntryState::OrderPending | EntryState::Active)
            );
            let detects = record.id.structural_scope() == D1_BREAKOUT_SCOPE;
            // A setup candidate's path is its pair (STR-31: the scope names it).
            let setup = crate::surface_http::analysis::chart::setups::pair_of(&c);
            let path = if let Some((setup, timing)) = setup {
                EntryPath {
                    kind: "SETUP",
                    code: format!("{setup}_{}", timing.short()),
                    basis: "STRUCTURAL_SCOPE",
                    blank_reason: None,
                }
            } else if detects {
                EntryPath::unknown("검출기 재계산 전")
            } else {
                EntryPath {
                    kind: "DISCOVERY_AXIS",
                    code: record.discovery_axis.code().to_string(),
                    basis: "CANDIDATE_RECORD",
                    blank_reason: None,
                }
            };
            (
                CandidateInput {
                    candidate_id: id.clone(),
                    market,
                    strategy_id: record.id.strategy_id().to_string(),
                    path,
                    created_at_ns: record.created.decision_at_ns(),
                    scenario_ready: record.ready_at_ns.is_some(),
                    triggered,
                    filled: filled.contains(&id),
                    closed_reason: record.terminal.map(|t| t.reason.code().to_string()),
                },
                detects.then(|| record.created.occurred_at_ns()),
            )
        })
        .collect();
    let refusals =
        read::no_trades_between(&tx, since_ns, i64::MAX, defects).map_err(sql_refused)?;
    tx.finish().map_err(sql_refused)?;
    let no_trades = refusals
        .into_iter()
        .filter(|r| opened.instruments.market(&r.instrument_id) == Some(code))
        .map(|r| {
            let strategy = CandidateId::parse(&r.candidate_id)
                .map(|id| id.strategy_id().to_string())
                .unwrap_or_default();
            (
                NoTradeInput {
                    market,
                    strategy_id: strategy,
                    path: EntryPath::unknown("후보를 찾지 못함"),
                    decided_at_ns: r.decided_at_ns,
                    reasons: r.reasons.clone(),
                    outcome: r.outcome.as_ref().and_then(|(_, label)| {
                        label
                            .get("r_multiple_bp")
                            .and_then(Value::as_i64)
                            .map(|bp| (bp, outcome_kind(label)))
                    }),
                },
                r.candidate_id,
            )
        })
        .collect();
    Ok(MarketRead {
        trades,
        candidates,
        no_trades,
        account: json!({"market": code, "account_id": account.account_id, "currency": account.currency, "blank_reason": null}),
    })
}

/// The detector a candidate was discovered by: the runner's own breakout
/// derivation over the completed bars through the detection day.
fn detector_path(
    market: MarketId,
    occurred_at_ns: i64,
    lane: Option<&Vec<Bar>>,
    calendar: Option<&Arc<dyn MarketCalendar + Send + Sync>>,
    bars_reason: Option<&str>,
) -> EntryPath {
    let (Some(lane), Some(calendar)) = (lane, calendar) else {
        return EntryPath::unknown(bars_reason.map_or_else(
            || "이 종목의 완료 일봉 없음".to_string(),
            |r| format!("일봉을 읽지 못함 — {r}"),
        ));
    };
    let tz = market_tz(market);
    let day = local_datetime(occurred_at_ns, tz).date_naive();
    let upto: Vec<Bar> = lane
        .iter()
        .filter(|b| local_datetime(b.ts_ns(), tz).date_naive() <= day)
        .copied()
        .collect();
    if upto.len() < BREAKOUT_WARMUP {
        return EntryPath::unknown(format!(
            "발견일({day})까지 완료 일봉 {}개 — 검출 함수가 판정하려면 {BREAKOUT_WARMUP}개",
            upto.len()
        ));
    }
    match lane_breakout(&upto, calendar.as_ref()) {
        Ok(found) => match found.live {
            Some(live) if live.detected_at_ns == occurred_at_ns => EntryPath {
                kind: "DETECTOR",
                code: live.detector.code().to_string(),
                basis: "RECOMPUTED_D1",
                blank_reason: None,
            },
            Some(_) => EntryPath::unknown(
                "다시 돌린 검출의 시각이 후보 발견 시각과 다름(일봉 정정 가능성)",
            ),
            None => EntryPath::unknown("발견일 일봉으로 다시 돌린 검출이 없음(일봉 정정 가능성)"),
        },
        Err(error) => EntryPath::unknown(format!("검출 함수 거부 — {error}")),
    }
}

/// `ui.runtime_review_attribution.v1` from the lake.
pub fn attribution(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    period: Option<&str>,
    now_us: i64,
) -> Answer {
    attribution_with(config, names, market, period, now_us, &LakeBars { config })
}

/// [`attribution`] with the bars from `source`.
pub fn attribution_with(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    period: Option<&str>,
    now_us: i64,
    source: &dyn BarSource,
) -> Answer {
    let (scope, markets) = markets_of(market)?;
    let period_code = period_of(period)?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let period = window(period_code, &markets, now_ns);
    let since_ns = window_start_ns(&period);
    let opened = open_all(config);
    let mut defects = Vec::new();

    let mut trades = Vec::new();
    let mut candidates: Vec<(CandidateInput, Option<i64>)> = Vec::new();
    let mut refusals: Vec<(NoTradeInput, String)> = Vec::new();
    let mut accounts = Vec::new();
    for m in &markets {
        let read = read_market(&opened, *m, names, since_ns, &mut defects)?;
        trades.extend(read.trades);
        candidates.extend(read.candidates);
        refusals.extend(read.no_trades);
        accounts.push(read.account);
    }

    let Resolved {
        bars,
        bar_rows,
        candidates,
        refusals,
    } = resolve(&markets, source, now_ns, &mut trades, candidates, refusals);

    let built = kernel::build(
        &markets,
        scope == "ALL",
        &period,
        &trades,
        &candidates,
        &refusals,
        &bars,
    );
    let no_account = accounts.iter().all(|a| a["account_id"].is_null());
    let blank = no_account.then(|| {
        accounts
            .iter()
            .filter_map(|a| a["blank_reason"].as_str())
            .collect::<Vec<_>>()
            .join("; ")
    });
    let files: Vec<SourceFile> = opened.files;
    let mut data = json!({
        "market": scope,
        "period": {
            "code": period_code,
            "dates": markets.iter().map(|m| window_row(&period, *m)).collect::<Vec<_>>(),
            "basis": PERIOD_BASIS,
        },
        "rules": {
            "attribution": kernel::ATTRIBUTION_RULE,
            "verdict": kernel::VERDICT_RULE,
            "post_exit_sessions": kernel::POST_EXIT_SESSIONS,
            "path_basis": kernel::PATH_BASIS,
            "r_basis": R_BASIS,
            "gates": kernel::VERDICT_TABLE.iter().map(|r| json!({"code": r.code, "sample": r.sample, "required": r.required, "threshold_bp": r.threshold_bp})).collect::<Vec<_>>(),
        },
        "accounts": accounts,
        "totals": built.totals,
        "groups": built.groups,
        "combined": built.combined,
        "trades": built.trades,
        "trades_total_count": built.trades_total,
        "trades_truncated": built.trades_total > kernel::TRADE_CAP,
        "bars": bar_rows,
        "gaps": gaps(),
        "row_defects": review::defects_json(&defects),
        "blank_reason": blank,
    });
    reason_head(&mut data, scope);
    Ok((data, files))
}

/// `period.basis`: which date of a row the window holds.
pub(super) const PERIOD_BASIS: &str =
    "시장 현지 날짜 — 거래는 청산일, 후보는 발견일, 미진입은 결정일";
/// `rules.r_basis`: what a net R is.
pub(super) const R_BASIS: &str =
    "순 R = 실현 손익(수수료·세금 차감) ÷ 진입 때 고정한 1R · 경로 R = 가격 차 ÷ 주당 위험";

/// What [`resolve`] establishes for the roll-ups.
pub(super) struct Resolved {
    /// The completed daily bars of the closed lots' and the S04 candidates' instruments.
    pub(super) bars: kernel::Bars,
    /// `bars[]`: per market, how many instruments were wanted and read.
    pub(super) bar_rows: Vec<Value>,
    /// The candidates with their entry path.
    pub(super) candidates: Vec<CandidateInput>,
    /// The refusals with their candidate's entry path.
    pub(super) refusals: Vec<NoTradeInput>,
}

/// The bars the roll-ups read (the closed lots' instruments and the S04 candidates', from
/// `source`) and every entry path: the detector of each S04 candidate recomputed on those bars,
/// then each lot's and refusal's path = its candidate's.
pub(super) fn resolve(
    markets: &[MarketId],
    source: &dyn BarSource,
    now_ns: i64,
    trades: &mut [TradeInput],
    mut candidates: Vec<(CandidateInput, Option<i64>)>,
    refusals: Vec<(NoTradeInput, String)>,
) -> Resolved {
    // Bars: the closed lots' instruments and the S04 candidates'.
    let mut wanted: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    for (m, i) in kernel::instruments_of(trades) {
        wanted.entry(m).or_default().insert(i);
    }
    for (c, occurred) in &candidates {
        if occurred.is_some()
            && let Ok(id) = CandidateId::parse(&c.candidate_id)
        {
            wanted
                .entry(c.market.code())
                .or_default()
                .insert(id.instrument_id().to_string());
        }
    }
    let mut bars: kernel::Bars = BTreeMap::new();
    let mut bar_rows = Vec::new();
    let mut loaded: BTreeMap<&'static str, MarketBars> = BTreeMap::new();
    for m in markets {
        let set = wanted.remove(m.code()).unwrap_or_default();
        let got = source.load(*m, &set, now_ns);
        let with = set.iter().filter(|i| got.bars.contains_key(*i)).count();
        let status = if set.is_empty() {
            "NOT_NEEDED"
        } else if got.blank_reason.is_some() {
            "UNREADABLE"
        } else if with < set.len() {
            "PARTIAL"
        } else {
            "OK"
        };
        bar_rows.push(json!({
            "market": m.code(),
            "status": status,
            "instruments": set.len(),
            "with_bars": with,
            "missing": set.iter().filter(|i| !got.bars.contains_key(*i)).take(20).collect::<Vec<_>>(),
            "blank_reason": got.blank_reason,
        }));
        for (instrument, lane) in &got.bars {
            bars.insert((m.code(), instrument.clone()), lane.clone());
        }
        loaded.insert(m.code(), got);
    }

    // Paths: the detector of each S04 candidate, then lots and refusals by candidate.
    for (c, occurred) in &mut candidates {
        if let Some(at) = occurred {
            let got = loaded.get(c.market.code());
            let instrument = CandidateId::parse(&c.candidate_id)
                .map(|id| id.instrument_id().to_string())
                .unwrap_or_default();
            c.path = detector_path(
                c.market,
                *at,
                got.and_then(|g| g.bars.get(&instrument)),
                got.and_then(|g| g.calendar.as_ref()),
                got.and_then(|g| g.blank_reason.as_deref()),
            );
        }
    }
    let paths: BTreeMap<&str, &EntryPath> = candidates
        .iter()
        .map(|(c, _)| (c.candidate_id.as_str(), &c.path))
        .collect();
    for t in trades.iter_mut() {
        if let Some(path) = t.candidate_id.as_deref().and_then(|id| paths.get(id)) {
            t.path = (*path).clone();
        }
    }
    let refusals: Vec<NoTradeInput> = refusals
        .into_iter()
        .map(|(mut r, id)| {
            if let Some(path) = paths.get(id.as_str()) {
                r.path = (*path).clone();
            }
            r
        })
        .collect();
    let candidates: Vec<CandidateInput> = candidates.into_iter().map(|(c, _)| c).collect();
    Resolved {
        bars,
        bar_rows,
        candidates,
        refusals,
    }
}

/// One market's reporting window (`period.dates[]`), its blank cell reasoned: the period
/// `ALL` has no first date ([`window`]).
pub(super) fn window_row(period: &Period, market: MarketId) -> Value {
    let mut row = json!({
        "market": market.code(),
        "from": period.from.get(market.code()).copied().flatten().map(|d| d.to_string()),
        "to": period.to.get(market.code()).map(ToString::to_string),
    });
    blank::reason_nulls(&mut row, |key: &str| match key {
        "from" if period.code == "ALL" => {
            blank::not_applicable("전체 기간(ALL) — 시작일 없이 처음부터")
        }
        _ => super::column_blank(key, "ui.runtime_review_attribution.v1 period.dates"),
    });
    row
}

/// Why a cell of the model's head is blank: `combined` is the across-market roll-up only
/// `market=ALL` asks for ([`kernel::build`]).
fn reason_head(data: &mut Value, scope: &str) {
    blank::reason_nulls(data, |key: &str| match key {
        "combined" => blank::not_applicable(format!(
            "시장 하나({scope}) 조회 — 시장 합산 묶음(combined)은 market=ALL 에서만"
        )),
        _ => super::column_blank(key, RUNTIME_REVIEW_ATTRIBUTION),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runner_ids_are_read_back_exactly() {
        assert_eq!(
            exit_cause(
                "pm:lot-kr-1:PROTECTIVE_STOP:1700000000000000000",
                "lot-kr-1"
            ),
            Some(("PROTECTIVE_STOP".into(), 1_700_000_000_000_000_000))
        );
        assert_eq!(exit_cause("pm:lot-kr-2:TIME_STOP:1", "lot-kr-1"), None);
        assert_eq!(exit_cause("i-out-1", "lot-kr-1"), None);
        assert_eq!(
            entry_decision("entry:KR:005930:S04@1.0.0:D1_BREAKOUT:DAYS:1@1700"),
            Some(("KR:005930:S04@1.0.0:D1_BREAKOUT:DAYS:1".into(), 1_700))
        );
        assert_eq!(
            outcome_kind(
                &json!({"source_ref": "no_trade_forward_d1.v1 outcome=LOSS fill=2026-09-01"})
            ),
            "LOSS"
        );
    }

    #[test]
    fn requests_name_their_vocabulary() {
        assert!(markets_of(Some("ALL")).is_ok());
        assert!(markets_of(Some("JP")).is_err());
        assert_eq!(period_of(None).ok(), Some("ALL"));
        assert!(period_of(Some("YEAR")).is_err());
    }
}
