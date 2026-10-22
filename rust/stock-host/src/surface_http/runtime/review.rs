//! Portfolio and review read models (`plan/UI.md` §18, `source.kind =
//! "RUNTIME"`): an order account's capital, sessions and attribution for
//! 자동매매 · 포트폴리오, and the closed trades, decision outcomes, sealed
//! decision runs and trial registry for 자동매매 · 복기·검증. Both are read on
//! request, one market at a time.
//!
//! | model | route |
//! |---|---|
//! | `ui.runtime_portfolio.v1` | `/api/v1/runtime/portfolio?market=KR\|US` |
//! | `ui.runtime_review.v1` | `/api/v1/runtime/review?market=KR\|US` |
//!
//! What is read is what the runner and execd persisted, through the owners'
//! own types: a lot's realized P&L is the execution kernel's `LotLedger`
//! replayed from `execution_lot_events` exactly as the runtime rebuilds it
//! ([`crate::execution::books`]), a sealed run's books are the tape kernel's
//! `TerminalAccounting`. A holding's
//! price and unrealized P&L are the runner's own display valuation
//! (generation 10, [`super::display`]); the closed-lot aggregates (win rate,
//! average and median R, profit factor) and the sealed curve's drawdown are
//! the execution kernel's `performance` functions over the replayed ledger —
//! the same numbers anyone replaying the ledger gets. What is still missing
//! is a `gaps[]` entry with the zone it belongs to. The arithmetic this module
//! does itself is bookkeeping over those facts — sums of one account's own
//! amounts at one scale, and a share of the account's book at cost in basis
//! points.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Fixed;
use stock_execution::performance::{self, Amount, ClosedLot};
use stock_position::PositionState;
use stock_runtime::tape::{CapitalOpening, TerminalAccounting};

use super::display::{self, Display};
use super::read::{self, Defect, InstrumentMap, Position};
use super::{
    Answer, NANOS_PER_MICRO, Opened, Refused, account_json, at_ns, at_value, check_market,
    local_date, market_word, named, no_trade_row, not_ready, open_all, position_row, sql_refused,
};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;

/// `ui.runtime_portfolio.v1`.
pub const RUNTIME_PORTFOLIO: &str = "ui.runtime_portfolio.v1";
/// `ui.runtime_review.v1`.
pub const RUNTIME_REVIEW: &str = "ui.runtime_review.v1";

/// Decision runs (one per account session) a model carries, newest first.
pub const SESSION_CAP: usize = 250;
/// Session-close NAV points the portfolio's P2 carries, the newest ones.
pub const NAV_CAP: usize = 1_000;
/// Closed trades the review carries, newest first.
pub const CLOSED_CAP: usize = 200;
/// Instruments the attribution table carries.
pub const ATTRIBUTION_CAP: usize = 200;
/// Registered trials the review carries, newest first.
pub const TRIAL_CAP: usize = 100;
/// Labelled no-trade outcomes the review lists, newest first.
pub const OUTCOME_RECENT: usize = 50;

/// Where each zone's missing producer is stated (`plan/UI.md` §18): `zone`
/// is the §5.2 cell the line is drawn in.
fn gap(zone: &str, field: &str, reason: &str) -> Value {
    json!({"zone": zone, "field": field, "reason": reason})
}

/// Why a legacy desk item has no runner producer (the `reason` of its gap;
/// the desk names the item itself).
fn legacy(route: &str) -> String {
    format!("legacy `{route}` 는 Python 장부 기준 산출이라 Rust 러너 원천과 섞지 않음")
}

/// `(zone, field, reason)`: the reason says why, never what (the field is
/// what, and the desk words it). The P2 equity curve's gap stands only while
/// the account has no session-close NAV point (`nav_history`).
fn portfolio_gaps(nav_points: bool) -> Vec<Value> {
    let curve = (!nav_points).then_some((
        "P2",
        "equity_curve",
        "세션 마감 NAV 점 없음 — 곡선은 세션 봉인 장부(원가·실현 기준)",
    ));
    let fixed = [
        (
            "P3",
            "sleeve_targets",
            "러너 배포 설정(shadow_config.v1)에 목표 비중 항목 없음",
        ),
        ("P3", "sector_allocation", "러너에 종목 → 섹터 귀속 없음"),
        ("P3", "top_up_allocation", "입금·충전 배분 계획 생산자 없음"),
        (
            "P6",
            "tax_split",
            "러너 체결 기록의 fee 는 수수료·세금 한 값",
        ),
    ];
    let legacy_items = [
        ("P2", "benchmark_race", "/api/portfolio"),
        ("P5", "sleeve_discipline", "/api/regime_plan"),
        ("P5", "placement_rationale", "/api/regime_plan"),
        ("P5", "build_plan_status", "/api/regime_plan"),
        ("P5", "market_scope", "/api/regime_plan"),
        ("P5", "transition_triggers", "/api/regime_plan"),
        ("P5", "pre_event_positioning", "/api/regime_plan"),
    ];
    curve
        .into_iter()
        .chain(fixed)
        .map(|(zone, field, reason)| gap(zone, field, reason))
        .chain(
            legacy_items
                .into_iter()
                .map(|(zone, field, route)| gap(zone, field, &legacy(route))),
        )
        .collect()
}

fn review_gaps() -> Vec<Value> {
    let fixed = [
        (
            "R2",
            "fill_calibration",
            "IMP-80 §8 live-dry 관측 생산자 없음",
        ),
        (
            "R2",
            "shadow_divergence",
            "IMP-80 §12 차이 원장이 러너 DB 에 게시되지 않음",
        ),
        (
            "R2",
            "tag_edge",
            "러너 후보 태그 edge 는 분석 lake tag_edge_stats(stock-analysis tag-edge)에 있고 발굴 › 검색식 탭이 읽는다 — 복기 화면 카드(두 층 표)는 아직 없음(MEA-5)",
        ),
    ];
    let legacy_items = [
        ("R1", "eod_review", "/api/eod_review"),
        ("R1", "weekly_review", "/api/weekly_review"),
        (
            "R2",
            "candidate_grade_forward",
            "/api/candidate_grade_forward",
        ),
        ("R2", "direction_grade", "/api/direction_grade"),
        ("R2", "event_window_cohort", "/api/event_window_cohort"),
        ("R2", "setup_tables", "/api/shadow_perf"),
        ("R2", "llm_comparison", "/api/cohort"),
        ("R2", "deterministic_baseline", "/api/cohort"),
        ("R2", "adoption_hit_series", "/api/shadow"),
        ("R2", "external_signal_scorecard", "signal_scorecard"),
        (
            "R2",
            "holding_narrative_coverage",
            "/api/position_narrative",
        ),
        ("R3", "improvement", "/api/improvement"),
        ("R3", "strategy_proposals", "/api/strategy_proposals"),
        ("R4", "live_session_audit", "/api/live_session_audit"),
    ];
    fixed
        .into_iter()
        .map(|(zone, field, reason)| gap(zone, field, reason))
        .chain(
            legacy_items
                .into_iter()
                .map(|(zone, field, route)| gap(zone, field, &legacy(route))),
        )
        .collect()
}

/// Per instrument: closed lots, open lots, realized P&L, fees.
type Tally = (usize, usize, Sum, Sum);
/// `(trial_spec_hash, execution_spec_hash, trial_id, holdout_id,
/// label_generator_version, label_price_basis, recorded_at_ns, spec_json)`.
type TrialSql = (
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    i64,
    String,
);

// ── amounts ─────────────────────────────────────────────────────────────────

/// `raw` at `scale` as a decimal string (the i128 twin of [`read::decimal`]).
pub fn decimal128(raw: i128, scale: u8) -> String {
    let scale = usize::from(scale.min(18));
    let digits = raw.unsigned_abs().to_string();
    if scale == 0 {
        return format!("{}{digits}", if raw < 0 { "-" } else { "" });
    }
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
    } else {
        digits
    };
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{}{whole}.{fraction}", if raw < 0 { "-" } else { "" })
}

/// A sum of amounts that may carry different scales: kept at the largest.
#[derive(Clone, Copy, Debug, Default)]
struct Sum {
    raw: i128,
    scale: u8,
}

impl Sum {
    fn of(raw: i64, scale: u8) -> Sum {
        Sum {
            raw: i128::from(raw),
            scale,
        }
    }

    fn at(self, scale: u8) -> i128 {
        self.raw * 10_i128.pow(u32::from(scale.saturating_sub(self.scale)))
    }

    fn add(self, other: Sum) -> Sum {
        let scale = self.scale.max(other.scale);
        Sum {
            raw: self.at(scale) + other.at(scale),
            scale,
        }
    }

    fn fixed(value: Fixed) -> Sum {
        Sum::of(value.raw(), value.scale())
    }

    fn text(self) -> String {
        decimal128(self.raw, self.scale)
    }

    fn same(self, other: Sum) -> bool {
        let scale = self.scale.max(other.scale);
        self.at(scale) == other.at(scale)
    }
}

/// `part / whole` in basis points, floored; `None` when `whole` is not positive.
fn share_bp(part: Sum, whole: Sum) -> Value {
    let scale = part.scale.max(whole.scale);
    let (p, w) = (part.at(scale), whole.at(scale));
    if w <= 0 {
        return Value::Null;
    }
    i64::try_from(p * 10_000 / w).map_or(Value::Null, Value::from)
}

/// Why a [`share_bp`] of `whole` is blank (SB-52): the whole is not positive, so no share is
/// taken (a ratio past `i64` is the other, unreachable, case).
fn share_blank(whole: &str) -> Value {
    blank::not_applicable(format!("{whole} 합계가 0 이하 — 비중을 계산하지 않음"))
}

// ── the account's home ──────────────────────────────────────────────────────

/// The market's account and the deployment holding it.
pub(super) struct Home<'o> {
    pub(super) runtime: &'o Connection,
    pub(super) execution: Option<&'o Connection>,
    pub(super) account: read::Account,
}

fn accounts_of(conn: &Connection, market: &str) -> rusqlite::Result<Vec<read::Account>> {
    let mut stmt = conn.prepare(
        "SELECT account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw, deployed_raw, \
         open_fee_basis_raw, accrued_fee_raw, realized_pnl_raw, revision FROM execution_accounts \
         WHERE market = ?1 ORDER BY account_id",
    )?;
    let rows = stmt.query_map([market], |r| {
        Ok(read::Account {
            account_id: r.get(0)?,
            market: r.get(1)?,
            currency: r.get(2)?,
            scale: r.get(3)?,
            opening: r.get(4)?,
            cash: r.get(5)?,
            reserved: r.get(6)?,
            deployed: r.get(7)?,
            open_fee_basis: r.get(8)?,
            accrued_fee: r.get(9)?,
            realized_pnl: r.get(10)?,
            revision: r.get(11)?,
        })
    })?;
    rows.collect()
}

/// The market's default account and the deployment holding it, or why there
/// is none ([`home_for`] without `account=`).
pub(super) fn home<'o>(
    opened: &'o Opened,
    market: &str,
) -> Result<Result<Home<'o>, String>, Refused> {
    home_for(opened, market, None)
}

/// What `account`'s stored facts say it trades through — the rule of
/// `RuntimeRead::venue` (U6), over the same evidence: the `execution_mode`
/// of the account's own orders among the deployment's newest
/// [`read::ROW_CAP`] orders, then the runtime heartbeat's mode only when
/// the deployment holds no other account of the market; a paper account the
/// deployment's `shadow_config.v1` declares (`paper`) is `PAPER` by that
/// declaration until its orders say otherwise, and is not counted against the
/// heartbeat's attribution (`siblings` = the market's undeclared accounts).
/// Mixed or contradicting modes, or none, are `UNKNOWN` — never a guess from
/// the account's name.
fn venue_of(
    runtime: &Connection,
    execution: Option<&Connection>,
    account: &read::Account,
    siblings: usize,
    paper: Option<&read::PaperDecl>,
) -> Result<&'static str, Refused> {
    let mut modes: BTreeSet<String> = BTreeSet::new();
    if let Some(conn) = execution {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT DISTINCT execution_mode FROM (SELECT account_id, execution_mode FROM orders \
                 ORDER BY updated_at_ns DESC, order_id LIMIT {}) WHERE account_id = ?1",
                read::ROW_CAP
            ))
            .map_err(sql_refused)?;
        let rows = stmt
            .query_map([&account.account_id], |r| r.get::<_, String>(0))
            .map_err(sql_refused)?;
        for mode in rows {
            modes.insert(mode.map_err(sql_refused)?);
        }
    }
    let heartbeat = read::heartbeat(runtime).map_err(sql_refused)?;
    if paper.is_some_and(|decl| decl.market.as_deref().is_some_and(|m| m != account.market)) {
        return Ok("UNKNOWN");
    }
    let attributable = heartbeat
        .as_ref()
        .filter(|_| siblings == 1 && paper.is_none())
        .map(|h| h.execution_mode.as_str());
    let mut ordered = modes.iter();
    Ok(match (ordered.next(), ordered.next(), attributable) {
        (Some(_), Some(_), _) => "UNKNOWN",
        (Some(order), None, Some(beat)) if order != beat => "UNKNOWN",
        (Some(order), None, _) if paper.is_some() && order != "PAPER" => "UNKNOWN",
        (Some(order), None, _) => super::venue_kind(order),
        (None, _, _) if paper.is_some() => super::venue_kind("PAPER"),
        (None, _, Some(beat)) => super::venue_kind(beat),
        (None, _, None) => "UNKNOWN",
    })
}

/// Every account of `market` across the deployments, each with the deployment holding it and
/// what its stored facts say it trades through ([`venue_of`] — the rule [`home_for`] picks the
/// default account by): the setup board's accounts (`ui.setup_performance.v1`, paper · live
/// apart).
pub(super) fn homes<'o>(
    opened: &'o Opened,
    market: &str,
) -> Result<Vec<(Home<'o>, &'static str)>, Refused> {
    let mut out = Vec::new();
    for (_, runtime, execution) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let accounts = accounts_of(conn, market).map_err(sql_refused)?;
        let siblings = accounts
            .iter()
            .filter(|a| opened.instruments.paper_decl(&a.account_id).is_none())
            .count();
        for account in accounts {
            let kind = venue_of(
                conn,
                execution.as_ref(),
                &account,
                siblings,
                opened.instruments.paper_decl(&account.account_id),
            )?;
            out.push((
                Home {
                    runtime: conn,
                    execution: execution.as_ref(),
                    account,
                },
                kind,
            ));
        }
    }
    Ok(out)
}

/// The account a model shows and the deployment holding it, or why there is
/// none — the default-account rule of the account models
/// (`RuntimeRead::select_account`): `named` (the request's `account=`) is
/// that account of `market` (blank `422`, unknown `404`); without it the
/// market's paper account — the first `paper` account the deployment declares
/// for the market that a deployment holds (정민님 2026-10-21, no Shadow
/// account) — else the market's only account that is not a declared live one;
/// several undeclared accounts leave the choice to `account=`, with the reason.
pub(super) fn home_for<'o>(
    opened: &'o Opened,
    market: &str,
    named: Option<&str>,
) -> Result<Result<Home<'o>, String>, Refused> {
    let mut found: Vec<(Home<'o>, usize)> = Vec::new();
    for (_, runtime, execution) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let accounts = accounts_of(conn, market).map_err(sql_refused)?;
        let siblings = accounts
            .iter()
            .filter(|a| opened.instruments.paper_decl(&a.account_id).is_none())
            .count();
        for account in accounts {
            found.push((
                Home {
                    runtime: conn,
                    execution: execution.as_ref(),
                    account,
                },
                siblings,
            ));
        }
    }
    if let Some(id) = named {
        // The `account=` rule of the account models (`named_read`): a blank
        // name is out of contract (`422`), an account no deployment holds is
        // nothing by that id (`404`).
        if id.is_empty() {
            return Err(Refused::Invalid(
                "INVALID_ACCOUNT",
                "account 는 비어 있지 않은 계좌 ID".into(),
            ));
        }
        return match found
            .into_iter()
            .find(|(home, _)| home.account.account_id == id)
        {
            Some((home, _)) => Ok(Ok(home)),
            None => {
                let mut reasons = vec![format!("{} 계좌 {id} 없음", market_word(market))];
                reasons.extend(not_ready(&opened.files));
                Err(Refused::NotFound(reasons.join("; ")))
            }
        };
    }
    let mut kinds = Vec::with_capacity(found.len());
    for (home, siblings) in &found {
        kinds.push(venue_of(
            home.runtime,
            home.execution,
            &home.account,
            *siblings,
            opened.instruments.paper_decl(&home.account.account_id),
        )?);
    }
    let listed = |rows: &[(usize, &'static str)]| {
        rows.iter()
            .map(|(index, kind)| format!("{}({kind})", found[*index].0.account.account_id))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let all: Vec<(usize, &'static str)> = kinds.iter().copied().enumerate().collect();
    let paper = opened.instruments.paper.iter().find_map(|decl| {
        found
            .iter()
            .position(|(home, _)| home.account.account_id == decl.account_id)
    });
    if let Some(index) = paper {
        return Ok(Ok(found.swap_remove(index).0));
    }
    let undeclared: Vec<(usize, &'static str)> = all
        .iter()
        .copied()
        .filter(|(index, _)| {
            !opened
                .instruments
                .is_live(&found[*index].0.account.account_id)
        })
        .collect();
    let pick = match undeclared.as_slice() {
        [(index, _)] => *index,
        [] if all.is_empty() => {
            return Ok(Err(not_ready(&opened.files).unwrap_or_else(|| {
                format!("{} 모의 계좌가 열린 러너 배포 없음", market_word(market))
            })));
        }
        [] => {
            return Ok(Err(format!(
                "{} 모의 계좌 없음 — 이 시장 계좌는 실거래 {} 뿐, account= 로 지정",
                market_word(market),
                listed(&all)
            )));
        }
        _ => {
            return Ok(Err(format!(
                "{} 모의 계좌를 정할 수 없음 — 배포 설정에 모의 선언 없음, 계좌 {}; account= 로 지정",
                market_word(market),
                listed(&all)
            )));
        }
    };
    Ok(Ok(found.swap_remove(pick).0))
}

pub(super) fn defects_json(defects: &[Defect]) -> Value {
    Value::Array(
        defects
            .iter()
            .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
            .collect(),
    )
}

// ── position states ─────────────────────────────────────────────────────────

/// Every `position_state` row of one account, through `PositionState`.
pub(super) fn positions_of(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<Vec<Position>> {
    let mut stmt = conn.prepare(
        "SELECT position_id, account_id, instrument_id, lot_id, applied_cursor, row_version, updated_at_ns, state_json, sidecar_json \
         FROM position_state WHERE account_id = ?1 ORDER BY updated_at_ns DESC, position_id",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            position_id,
            account_id,
            instrument_id,
            lot_id,
            cursor,
            version,
            updated,
            state,
            sidecar,
        ) = row?;
        let parsed = serde_json::from_str::<PositionState>(&state)
            .map_err(|error| format!("PositionState 로 읽을 수 없음 — {error}"))
            .and_then(|parsed| {
                let raw: Value = serde_json::from_str(&state).map_err(|e| e.to_string())?;
                let sidecar: Value =
                    serde_json::from_str(&sidecar).map_err(|e| format!("sidecar_json — {e}"))?;
                Ok((parsed, raw, sidecar))
            });
        match parsed {
            Ok((state, state_raw, sidecar)) => out.push(Position {
                position_id,
                account_id,
                instrument_id,
                lot_id,
                applied_cursor: cursor,
                row_version: version,
                updated_at_ns: updated,
                state,
                state_raw,
                sidecar,
            }),
            Err(reason) => defects.push(Defect {
                table: "position_state",
                key: position_id,
                reason,
            }),
        }
    }
    Ok(out)
}

// ── the lot ledger ──────────────────────────────────────────────────────────

/// One fill applied to a lot.
pub(super) struct LotFill {
    pub(super) fill_id: String,
    pub(super) side: &'static str,
    pub(super) qty: Fixed,
    pub(super) fee: Fixed,
    /// The intent the share was carried by (the runner's order key).
    pub(super) intent_id: String,
    /// The allocator's signed slippage, when a reference price was given.
    pub(super) slippage: Option<Fixed>,
}

/// One lot of the account's replayed `LotLedger`.
pub(super) struct LotView {
    pub(super) instrument_id: String,
    pub(super) lot_id: String,
    pub(super) closed: bool,
    pub(super) realized: Fixed,
    pub(super) accrued_fee: Fixed,
    pub(super) book: Option<&'static str>,
    pub(super) intervention: &'static str,
    pub(super) strategy: String,
    pub(super) package_version: String,
    scenario_id: String,
    scenario_revision: u32,
    pub(super) entry_decision_id: String,
    pub(super) fills: Vec<LotFill>,
}

/// Every lot of `account_id`, replayed per instrument from
/// `execution_lot_events` by the runtime's own ledger rebuild. An instrument
/// whose events do not replay is a defect; its lots are absent, and the
/// ledger is then not whole (`Err` in the second slot names them).
pub(super) fn ledger(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<(Vec<LotView>, Vec<String>)> {
    let instruments: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT instrument_id FROM execution_lot_events WHERE account_id = ?1 ORDER BY instrument_id",
        )?;
        stmt.query_map([account_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut lots = Vec::new();
    let mut failed = Vec::new();
    for instrument in instruments {
        let books = InstrumentId::new(instrument.clone())
            .map_err(|error| error.to_string())
            .and_then(|id| {
                crate::execution::books(conn, account_id, &id).map_err(|error| error.to_string())
            });
        let books = match books {
            Ok(books) => books,
            Err(reason) => {
                defects.push(Defect {
                    table: "execution_lot_events",
                    key: format!("{account_id}/{instrument}"),
                    reason: format!("LotLedger 로 다시 세울 수 없음 — {reason}"),
                });
                failed.push(instrument);
                continue;
            }
        };
        for (book, ledger) in &books {
            for lot in ledger.lots() {
                let pin = lot.management_owner();
                lots.push(LotView {
                    instrument_id: instrument.clone(),
                    lot_id: lot.lot_id().as_str().to_string(),
                    closed: lot.is_closed(),
                    realized: lot.realized_pnl(),
                    accrued_fee: lot.accrued_fee(),
                    book: Some(*book),
                    intervention: lot.intervention_status().code(),
                    strategy: pin.management_owner_strategy().to_string(),
                    package_version: pin.package_version().to_string(),
                    scenario_id: pin.scenario_id().to_string(),
                    scenario_revision: pin.originating_scenario_revision(),
                    entry_decision_id: pin.entry_decision_id().to_string(),
                    fills: lot
                        .actions()
                        .iter()
                        .map(|a| LotFill {
                            fill_id: a.fill_id().as_str().to_string(),
                            side: a.side().code(),
                            qty: a.allocated_qty(),
                            fee: a.allocated_fee(),
                            intent_id: a.intent_id().as_str().to_string(),
                            slippage: a.allocated_slippage(),
                        })
                        .collect(),
                });
            }
        }
    }
    Ok((lots, failed))
}

/// `fill_id → price` of the account's lot events.
pub(super) fn fill_prices(
    conn: &Connection,
    account_id: &str,
) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT fill_id, price_raw, price_scale FROM execution_lot_events WHERE account_id = ?1",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((r.get::<_, String>(0)?, read::decimal(r.get(1)?, r.get(2)?)))
    })?;
    rows.collect()
}

/// broker `fill_id → occurred_at_ns` of the account's execd fills (a lot event names the broker fill).
pub(super) fn fill_times(
    conn: &Connection,
    account_id: &str,
) -> rusqlite::Result<BTreeMap<String, i64>> {
    let mut stmt = conn.prepare(
        "SELECT broker_fill_id, occurred_at_ns FROM fills WHERE account_id = ?1 AND broker_fill_id IS NOT NULL",
    )?;
    let rows = stmt.query_map([account_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// What a lot fill's instant is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillInstant {
    /// A named broker fill: execd `fills.occurred_at_ns`, when execd took the broker's fill
    /// notice.
    Notice,
    /// An unnamed step (`unnamed:<order>:<cumulative>`): when execd observed the broker's order
    /// row that counted the shares — the row carries the order's time (`ord_tmd`), no fill time
    /// ([`crate::execution::unnamed_step_instants`]).
    Observed,
}

impl FillInstant {
    /// The wire code.
    pub fn code(self) -> &'static str {
        match self {
            Self::Notice => "FILL_NOTICE",
            Self::Observed => "OBSERVED_AT",
        }
    }
}

/// `fill_id → (instant, what it is)` of every fill of the account's lot journal that has one:
/// execd's named fills ([`fill_times`], when execd's database was read) and the unnamed steps,
/// replayed from the runtime's own execution events
/// ([`crate::execution::unnamed_step_instants`]). A replay that fails is a defect; its steps
/// keep no instant.
pub(super) fn fill_instants(
    runtime: &Connection,
    exec: Option<&Connection>,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<BTreeMap<String, (i64, FillInstant)>> {
    let mut out: BTreeMap<String, (i64, FillInstant)> = match exec {
        Some(exec) => fill_times(exec, account_id)?
            .into_iter()
            .map(|(id, at)| (id, (at, FillInstant::Notice)))
            .collect(),
        None => BTreeMap::new(),
    };
    match crate::execution::unnamed_step_instants(runtime, account_id) {
        Ok(steps) => {
            for (id, at) in steps {
                out.entry(id).or_insert((at, FillInstant::Observed));
            }
        }
        Err(error) => defects.push(Defect {
            table: "execution_events",
            key: format!("{account_id}/unnamed"),
            reason: format!("미지정 체결(unnamed) 단계의 확인 시각을 다시 세우지 못함 — {error}"),
        }),
    }
    Ok(out)
}

// ── decision runs ───────────────────────────────────────────────────────────

/// The session a run id names (`run:<account>:<YYYY-MM-DD>`, the runner's
/// `composition::runner::run_id`), or `None`.
fn run_session(run_id: &str) -> Option<String> {
    let (_, date) = run_id.rsplit_once(':')?;
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// The account's decision runs and their seals, newest first.
/// One sealed session's book at cost: `(sealed_at_ns, run_id, raw, scale)`.
type CurvePoint = (i64, String, i128, u8);

fn sessions(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<(Vec<Value>, usize, Vec<CurvePoint>)> {
    let total: i64 = conn.query_row(
        "SELECT count(*) FROM decision_run WHERE account_id = ?1",
        [account_id],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(&format!(
        "SELECT r.run_id, r.replay_mode, r.release_identity, r.opened_at_ns, s.sealed_at_ns, s.causal_hash, s.accounting_hash, \
         s.opening_json, s.terminal_json, \
         (SELECT count(*) FROM decision_tape_link l WHERE l.run_id = r.run_id), \
         (SELECT kind FROM decision_tape_link l WHERE l.run_id = r.run_id \
            ORDER BY engine_delivery_seq DESC, priority_class DESC, source_seq DESC, stable_id DESC LIMIT 1) \
         FROM decision_run r LEFT JOIN decision_tape_seal s ON s.run_id = r.run_id \
         WHERE r.account_id = ?1 ORDER BY r.opened_at_ns DESC, r.run_id DESC LIMIT {SESSION_CAP}"
    ))?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, i64>(9)?,
            r.get::<_, Option<String>>(10)?,
        ))
    })?;
    let mut out = Vec::new();
    let mut curve = Vec::new();
    for row in rows {
        let (
            run_id,
            mode,
            release,
            opened,
            sealed,
            causal,
            accounting,
            opening,
            terminal,
            links,
            last,
        ) = row?;
        let session = run_session(&run_id);
        let books = match (&opening, &terminal) {
            (Some(opening), Some(terminal)) => {
                let parsed = serde_json::from_str::<CapitalOpening>(opening)
                    .map_err(|e| format!("opening_json — {e}"))
                    .and_then(|o| {
                        serde_json::from_str::<TerminalAccounting>(terminal)
                            .map(|t| (o, t))
                            .map_err(|e| format!("terminal_json — {e}"))
                    });
                match parsed {
                    Ok((o, t)) => {
                        let at = |raw: i128| decimal128(raw, t.scale());
                        let book =
                            t.cash() + t.reserved() + t.deployed() + t.unsettled() + t.fees();
                        if let Some(at) = sealed {
                            curve.push((at, run_id.clone(), book, t.scale()));
                        }
                        json!({
                            "opening": {
                                "opening_cash": decimal128(o.opening_cash(), o.scale()),
                                "external_inflows": decimal128(o.external_inflows(), o.scale()),
                                "external_outflows": decimal128(o.external_outflows(), o.scale()),
                            },
                            "terminal": {
                                "cash": at(t.cash()),
                                "reserved": at(t.reserved()),
                                "deployed": at(t.deployed()),
                                "unsettled": at(t.unsettled()),
                                "fees_adjustment": at(t.fees()),
                                "realized_pnl_adjustment": at(t.realized_pnl()),
                            },
                            "realized_pnl": at(-t.realized_pnl()),
                            "book_at_cost": at(book),
                        })
                    }
                    Err(reason) => {
                        defects.push(Defect {
                            table: "decision_tape_seal",
                            key: run_id.clone(),
                            reason,
                        });
                        Value::Null
                    }
                }
            }
            _ => Value::Null,
        };
        let blank = if sealed.is_none() {
            Some("봉인 전 — 세션이 끝나고 보유·작업 주문이 없을 때 러너가 봉인")
        } else if books.is_null() {
            Some("봉인 장부를 읽지 못함 — row_defects")
        } else {
            None
        };
        out.push(json!({
            "run_id": run_id,
            "session": session,
            "replay_mode": mode,
            "release_identity": release,
            "opened_at": at_ns(opened),
            "sealed_at": at_value(sealed),
            "causal_hash": causal,
            "accounting_hash": accounting,
            "link_count": links,
            "last_kind": last,
            "books": books,
            "blank_reason": blank,
        }));
    }
    curve.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok((out, usize::try_from(total).unwrap_or(0), curve))
}

/// `drawdown{basis, points, max_drawdown, max_drawdown_bp, peak_run_id,
/// peak_sealed_at, trough_run_id, trough_sealed_at, rule, blank_reason}` of
/// the sealed sessions' book at cost, oldest first
/// (`stock_execution::performance::max_drawdown`).
fn drawdown_json(curve: &[CurvePoint]) -> Value {
    let empty = |reason: String| {
        json!({
            "basis": "SEALED_BOOK_AT_COST", "points": curve.len(), "max_drawdown": null,
            "max_drawdown_bp": null, "peak_run_id": null, "peak_sealed_at": null,
            "trough_run_id": null, "trough_sealed_at": null,
            "rule": performance::PERFORMANCE_RULE_ID, "blank_reason": reason,
        })
    };
    let money: Option<Vec<stock_domain::numeric::Money>> = curve
        .iter()
        .map(|(_, _, raw, scale)| {
            i64::try_from(*raw)
                .ok()
                .and_then(|raw| stock_domain::numeric::Money::new(raw, *scale).ok())
        })
        .collect();
    let Some(money) = money else {
        return empty("봉인 장부 금액이 정수 범위를 넘음".to_string());
    };
    match performance::max_drawdown(&money) {
        Ok(None) => empty("봉인 세션 없음 — 표본 0 은 낙폭을 내지 않음".to_string()),
        Ok(Some(d)) => json!({
            "basis": "SEALED_BOOK_AT_COST",
            "points": d.points,
            "max_drawdown": amount(d.max_drawdown),
            "max_drawdown_bp": d.max_drawdown_bp,
            "peak_run_id": curve[d.peak_index].1,
            "peak_sealed_at": at_ns(curve[d.peak_index].0),
            "trough_run_id": curve[d.trough_index].1,
            "trough_sealed_at": at_ns(curve[d.trough_index].0),
            "rule": performance::PERFORMANCE_RULE_ID,
            "blank_reason": (curve.len() >= SESSION_CAP).then(|| {
                format!("최근 {SESSION_CAP} 세션 안의 봉인 세션만")
            }),
        }),
        Err(error) => empty(format!("낙폭 계산 실패 — {error}")),
    }
}

/// A decimal string as money (`"-12.3400"` → raw −123400 at scale 4): exact,
/// or `None` for anything else.
fn money_of(text: &str) -> Option<stock_domain::numeric::Money> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = u8::try_from(fraction.len()).ok()?;
    let raw: i64 = format!("{whole}{fraction}").parse().ok()?;
    stock_domain::numeric::Money::new(if negative { -raw } else { raw }, scale).ok()
}

/// One drawdown of the NAV history: `basis`, over `sessions` (oldest first)
/// and their `values` — `Err(reason)` when the series cannot be measured.
fn nav_drawdown_json(
    basis: &str,
    sessions: &[String],
    values: Result<Vec<stock_domain::numeric::Money>, String>,
) -> Value {
    let empty = |reason: String| {
        json!({
            "basis": basis, "points": sessions.len(), "max_drawdown": null,
            "max_drawdown_bp": null, "peak_session": null, "trough_session": null,
            "rule": performance::PERFORMANCE_RULE_ID, "blank_reason": reason,
        })
    };
    let values = match values {
        Ok(values) => values,
        Err(reason) => return empty(reason),
    };
    match performance::max_drawdown(&values) {
        Ok(None) => empty("세션 마감 NAV 점 없음 — 표본 0 은 낙폭을 내지 않음".to_string()),
        Ok(Some(d)) => json!({
            "basis": basis,
            "points": d.points,
            "max_drawdown": amount(d.max_drawdown),
            "max_drawdown_bp": d.max_drawdown_bp,
            "peak_session": sessions[d.peak_index],
            "trough_session": sessions[d.trough_index],
            "rule": performance::PERFORMANCE_RULE_ID,
            "blank_reason": null,
        }),
        Err(error) => empty(format!("낙폭 계산 실패 — {error}")),
    }
}

/// P2's `nav_history` (`runtime_nav_point`, generation 20 — `nav_history.rs`):
/// the account's session-close points, oldest first (the newest
/// [`NAV_CAP`]), the drawdown of the flow-adjusted book at cost and, when
/// every point was valued, of the flow-adjusted valuation NAV. A session the
/// runner did not see between its close and the next open has no point: not
/// recorded, its book not unknown — `sealed` sessions' books are in
/// `sessions`. Also whether any point exists.
fn nav_history_block(
    conn: &Connection,
    account_id: &str,
    sealed: u64,
) -> rusqlite::Result<(Value, bool)> {
    let total: i64 = conn.query_row(
        "SELECT count(*) FROM runtime_nav_point WHERE account_id = ?1",
        params![account_id],
        |r| r.get(0),
    )?;
    let mut statement = conn.prepare(
        "SELECT session_date, closed_at_ns, recorded_at_ns, scale, book_at_cost_raw, flow_raw, \
         cumulative_flow_raw, flow_adjusted_raw, flow_basis, valuation_nav, valuation_reason \
         FROM runtime_nav_point WHERE account_id = ?1 ORDER BY session_date DESC LIMIT ?2",
    )?;
    let cap = i64::try_from(NAV_CAP).unwrap_or(i64::MAX);
    #[allow(clippy::type_complexity)]
    let mut rows: Vec<(
        String,
        i64,
        i64,
        u8,
        i64,
        i64,
        i64,
        i64,
        String,
        Option<String>,
        Option<String>,
    )> = statement
        .query_map(params![account_id, cap], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    rows.reverse();
    let text = |raw: i64, scale: u8| decimal128(i128::from(raw), scale);
    let points: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "session_date": row.0,
                "closed_at": at_ns(row.1),
                "recorded_at": at_ns(row.2),
                "book_at_cost": text(row.4, row.3),
                "flow": text(row.5, row.3),
                "cumulative_flow": text(row.6, row.3),
                "flow_adjusted": text(row.7, row.3),
                "flow_basis": row.8,
                "valuation_nav": row.9,
                "valuation_blank_reason": row.10,
                // The table's CHECK pairs them: a NAV or its reason, never neither.
                "valuation_nav_blank_reason": row.10,
            })
        })
        .collect();
    let sessions: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
    let book = rows
        .iter()
        .map(|row| {
            stock_domain::numeric::Money::new(row.7, row.3)
                .map_err(|error| format!("장부 금액을 읽지 못함 — {error}"))
        })
        .collect::<Result<Vec<_>, _>>();
    let valued = rows
        .iter()
        .map(|row| {
            let nav = row.9.as_deref().ok_or_else(|| {
                format!(
                    "{} 의 평가 NAV 없음 — {}",
                    row.0,
                    row.10.as_deref().unwrap_or("사유 없음")
                )
            })?;
            let nav = money_of(nav).ok_or_else(|| format!("{} 의 평가 NAV 를 읽지 못함", row.0))?;
            let flows = stock_domain::numeric::Money::new(row.6, row.3)
                .map_err(|error| format!("{} 의 누적 입출금을 읽지 못함 — {error}", row.0))?;
            let scale = nav.scale().max(flows.scale());
            let at = |m: stock_domain::numeric::Money| {
                i64::try_from(i128::from(m.raw()) * 10_i128.pow(u32::from(scale - m.scale()))).ok()
            };
            let adjusted = at(nav)
                .zip(at(flows))
                .and_then(|(nav, flows)| nav.checked_sub(flows))
                .ok_or_else(|| format!("{} 의 평가 NAV 가 정수 범위를 넘음", row.0))?;
            stock_domain::numeric::Money::new(adjusted, scale)
                .map_err(|error| format!("{} 의 평가 NAV 를 읽지 못함 — {error}", row.0))
        })
        .collect::<Result<Vec<_>, _>>();
    let has_points = !rows.is_empty();
    Ok((
        json!({
            "basis": "SESSION_CLOSE",
            "rule": crate::composition::nav_history::NAV_POINT_RULE_ID,
            "points": points,
            "total_count": total,
            "truncated": usize::try_from(total).unwrap_or(usize::MAX) > NAV_CAP,
            "drawdown": nav_drawdown_json("FLOW_ADJUSTED_BOOK_AT_COST", &sessions, book),
            "valuation_drawdown": nav_drawdown_json("FLOW_ADJUSTED_VALUATION_NAV", &sessions, valued),
            "not_recorded_rule": "세션 마감부터 다음 개장 사이에 러너가 돌지 않은 세션은 점이 없다 — 기록되지 않은 것이지 장부가 없다는 뜻이 아니다(그 세션의 봉인 장부는 sessions 에 있다)",
            "blank_reason": (!has_points).then(|| format!(
                "세션 마감 NAV 점 없음 — 러너가 세션 마감부터 다음 개장 사이에 돌 때 기록한다(봉인 세션 {sealed}개의 장부는 sessions 에 있다)"
            )),
        }),
        has_points,
    ))
}

fn amount(value: Amount) -> String {
    decimal128(value.raw, value.scale)
}

/// One cohort's closed-lot aggregates
/// (`stock_execution::performance::aggregate`); `no_r` is why a cohort carries
/// no R at all (`None` for SWING, the one cohort `STRATEGY.md` §11 measures in
/// net R).
fn cohort_json(cohort: &str, lots: &[ClosedLot], no_r: Option<&'static str>) -> Value {
    let blank = |closed: usize, reason: String| {
        json!({
            "cohort": cohort, "closed": closed, "wins": null, "losses": null, "breakeven": null,
            "win_rate_bp": null, "gross_profit": null, "gross_loss": null, "net": null,
            "profit_factor_bp": null, "r": null, "r_blank_reason": null, "evidence_label": null,
            "blank_reason": reason,
        })
    };
    match performance::aggregate(lots) {
        Ok(None) => blank(0, "닫힌 로트 없음 — 표본 0 은 집계하지 않음".to_string()),
        Ok(Some(a)) => {
            let r_reason = if no_r.is_some() {
                no_r
            } else if a.r.is_none() {
                Some("1R 이 기록된 닫힌 로트 없음 — 러너 관리 상태(position_state)에 1R 이 있음")
            } else {
                None
            };
            json!({
                "cohort": cohort,
                "closed": a.closed,
                "wins": a.wins,
                "losses": a.losses,
                "breakeven": a.breakeven,
                "win_rate_bp": a.win_rate_bp,
                "gross_profit": amount(a.gross_profit),
                "gross_loss": amount(a.gross_loss),
                "net": amount(a.net),
                "profit_factor_bp": a.profit_factor_bp,
                "profit_factor_blank_reason": a.profit_factor_bp.is_none().then_some("손실 로트 없음 — PF 정의되지 않음"),
                "profit_factor_bp_blank_reason": a.profit_factor_bp.is_none().then(|| blank::not_applicable("손실 로트 없음 — PF 정의되지 않음")),
                "r": a.r.map(|r| json!({
                    "n": r.n, "excluded": r.excluded, "mean_bp": r.mean_bp,
                    "median_bp": r.median_bp, "min_bp": r.min_bp, "max_bp": r.max_bp,
                })),
                "r_blank_reason": r_reason,
                "evidence_label": a.evidence_label,
                "blank_reason": null,
            })
        }
        Err(error) => blank(lots.len(), format!("집계 계산 실패 — {error}")),
    }
}

fn sessions_block(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> Result<Value, Refused> {
    let (rows, total, curve) = sessions(conn, account_id, defects).map_err(sql_refused)?;
    let sealed = rows.iter().filter(|r| !r["sealed_at"].is_null()).count();
    Ok(json!({
        "rows": rows,
        "total_count": total,
        "truncated": total > SESSION_CAP,
        "sealed_in_rows": sealed,
        "drawdown": drawdown_json(&curve),
    }))
}

// ── ui.runtime_portfolio.v1 ────────────────────────────────────────────────

/// `ui.runtime_portfolio.v1` (자동매매 · 포트폴리오 P1–P6, one market) of
/// the market's default account ([`home_for`]).
pub fn portfolio(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    now_us: i64,
) -> Answer {
    portfolio_for(config, names, market, None, now_us)
}

/// [`portfolio`] of the account `account=` names (`None` = the default).
pub fn portfolio_for(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
) -> Answer {
    let market = check_market(market)?;
    let opened = open_all(config);
    let found = home_for(&opened, market, account)?;
    let mut defects = Vec::new();
    let home = match found {
        Ok(home) => home,
        Err(reason) => {
            return Ok((
                json!({
                    "market": market, "account": null, "account_blank_reason": reason,
                    "allocation": null, "holdings": null, "sessions": null, "attribution": null,
                    "valuation": null, "risk_budget": null,
                    "gaps": portfolio_gaps(false), "row_defects": [],
                    "blank_reason": reason,
                }),
                opened.files,
            ));
        }
    };
    let account = &home.account;
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;
    let book = Sum::of(account.cash, scale_of(account))
        .add(Sum::of(account.reserved, scale_of(account)))
        .add(Sum::of(account.deployed, scale_of(account)))
        .add(Sum::of(account.open_fee_basis, scale_of(account)));

    // P3 · P4: the open position states.
    let positions: Vec<Position> = positions_of(&tx, &account.account_id, &mut defects)
        .map_err(sql_refused)?
        .into_iter()
        .filter(|p| !p.state.phase().is_terminal())
        .collect();
    let mut sleeves: BTreeMap<&'static str, (usize, Sum)> = [
        ("SWING", (0, Sum::default())),
        ("ACCUMULATE", (0, Sum::default())),
    ]
    .into_iter()
    .collect();
    for p in &positions {
        let entry = sleeves.entry(p.state.sleeve().code()).or_default();
        entry.0 += 1;
        entry.1 = entry.1.add(Sum::fixed(p.state.cost_basis()));
    }
    let sleeve_total = sleeves
        .values()
        .fold(Sum::default(), |acc, (_, s)| acc.add(*s));
    let deployed = Sum::of(account.deployed, scale_of(account));
    let components: Vec<Value> = [
        ("CASH", account.cash),
        ("RESERVED", account.reserved),
        ("DEPLOYED", account.deployed),
        ("OPEN_FEE_BASIS", account.open_fee_basis),
    ]
    .into_iter()
    .map(|(key, raw)| {
        let amount = Sum::of(raw, scale_of(account));
        let mut row =
            json!({"key": key, "amount": amount.text(), "share_bp": share_bp(amount, book)});
        blank::reason_nulls(&mut row, |_| {
            share_blank("계좌 장부(현금+예약+투입+미결 수수료)")
        });
        row
    })
    .collect();
    let by_sleeve: Vec<Value> = sleeves
        .iter()
        .map(|(sleeve, (count, cost))| {
            let mut row = json!({"sleeve": sleeve, "positions": count, "cost_basis": cost.text(), "share_bp": share_bp(*cost, sleeve_total)});
            blank::reason_nulls(&mut row, |_| share_blank("보유 로트 원가"));
            row
        })
        .collect();
    let allocation = json!({
        "book_at_cost": book.text(),
        "components": components,
        "by_sleeve": by_sleeve,
        "sleeve_cost_total": sleeve_total.text(),
        "sleeves_match_deployed": sleeve_total.same(deployed),
    });
    let shown = read::display_facts(&tx, &mut defects).map_err(sql_refused)?;
    let shown = Display::from_display(&shown, now_us.saturating_mul(NANOS_PER_MICRO));
    // One graph read per run for every holding's tree (`read::TapeGraphs`, FIX-1021 B1).
    let mut trees = read::TapeGraphs::new(&tx);
    let holdings: Vec<Value> = positions
        .iter()
        .map(|p| {
            let mut row = position_row(p, &opened.instruments, names);
            display::decorate_position(&mut row, shown);
            if let Value::Object(map) = &mut row {
                let share = share_bp(Sum::fixed(p.state.cost_basis()), book);
                if share.is_null() {
                    map.insert(
                        "share_bp_blank_reason".into(),
                        share_blank("계좌 장부(현금+예약+투입+미결 수수료)"),
                    );
                }
                map.insert("share_bp".into(), share);
                map.insert(
                    "thesis".into(),
                    super::truth::thesis_json(p, |id| super::candidate_record(&tx, id)),
                );
                // §15: why the stop went where it is — the lot's latest playbook raise.
                let anchor = read::TreeAnchor::Entry {
                    entry_decision_id: p.state.pin().entry_decision_id(),
                    account_id: &p.account_id,
                };
                // T1.7: a capital action moved the person's take-profit line or dropped a memory.
                super::evidence::insert_rebase_notes(map, &tx, &p.position_id);
                match trees.tree(anchor) {
                    Ok((tree, cut)) => super::evidence::insert_last_raise(map, &tree, cut),
                    Err(error) => {
                        map.insert("last_raise".into(), Value::Null);
                        map.insert(
                            "last_raise_blank_reason".into(),
                            blank::error(
                                "로트의 결정 트리를 읽지 못함 — 손절 상향 사유를 읽지 못함",
                                "runtime.sqlite decision_tape_link",
                                &error.to_string(),
                                None,
                            ),
                        );
                    }
                }
            }
            row
        })
        .collect();
    drop(trees);
    let broker_holdings = broker_holdings_json(config, &account.account_id);
    let mut holdings = holdings;
    attach_broker_rows(&mut holdings, &broker_holdings);
    let risk_budget = super::truth::risk_budget_json(
        account,
        &positions,
        shown.capital_base(&account.account_id),
    );

    // P2: the sealed sessions, and the session-close NAV history.
    let sessions = sessions_block(&tx, &account.account_id, &mut defects)?;
    let sealed = sessions["sealed_in_rows"].as_u64().unwrap_or(0);
    let (nav_history, nav_points) =
        nav_history_block(&tx, &account.account_id, sealed).map_err(sql_refused)?;

    // P6: realized P&L and fees per instrument from the replayed ledger.
    let (lots, failed) = ledger(&tx, &account.account_id, &mut defects).map_err(sql_refused)?;
    let attribution = attribution_json(&lots, &failed, account, &opened.instruments, names);
    tx.finish().map_err(sql_refused)?;

    Ok((
        json!({
            "market": market,
            "account": account_json(account),
            "account_blank_reason": null,
            "allocation": allocation,
            "holdings": holdings,
            "broker_holdings": broker_holdings,
            "risk_budget": risk_budget,
            "valuation": shown.account(&account.account_id),
            "sessions": sessions,
            "nav_history": nav_history,
            "attribution": attribution,
            "gaps": portfolio_gaps(nav_points),
            "row_defects": defects_json(&defects),
            "blank_reason": null,
        }),
        opened.files,
    ))
}

/// `broker_holdings{status, account_id, source_tr, as_of, rows, blank_reason}`: the holding rows
/// of the account's own broker balance answer as execd last published them
/// (`paper_venue_status.json` `venues[].broker_cash.balance.holdings`, each figure the broker's
/// decimal text — 평단 · 현재가 · 매입금액 · 평가금액 · 평가손익 · 수익률). Nothing is computed:
/// the desk shows the account's own figures beside the runner's lots.
fn broker_holdings_json(config: &super::RuntimeConfig, account_id: &str) -> Value {
    use super::paper::{StatusFile, read_status_file};
    let blank = |status: &str, why: String| {
        json!({"status": status, "account_id": account_id, "source_tr": null, "as_of": null,
               "rows": [], "blank_reason": why})
    };
    let mut unread = Vec::new();
    for dir in &config.state_dirs {
        let path =
            crate::deploy::execd_state_dir(dir).join(crate::shadow_config::PAPER_STATUS_FILE);
        let items =
            match read_status_file(&path, crate::shadow_config::PAPER_STATUS_SCHEMA, "venues") {
                StatusFile::Loaded { items, .. } => items,
                StatusFile::Missing => continue,
                StatusFile::Unreadable(why) => {
                    unread.push(format!("{} — {why}", path.display()));
                    continue;
                }
            };
        let Some(venue) = items
            .iter()
            .find(|item| item.get("account_id").and_then(Value::as_str) == Some(account_id))
        else {
            continue;
        };
        let cash = venue.get("broker_cash").filter(|cash| cash.is_object());
        let Some(balance) = cash
            .and_then(|cash| cash.get("balance"))
            .filter(|b| b.is_object())
        else {
            return blank(
                "NOT_FRESH",
                "증권사 잔고 응답이 허용 시간 안에 없음 — execd 가 최근 잔고를 받지 못함"
                    .to_string(),
            );
        };
        let Some(rows) = balance.get("holdings").and_then(Value::as_array) else {
            // The frame omits an empty list: none held, or an execd built before the rows.
            let held = balance.get("held_instruments").and_then(Value::as_u64);
            return if held == Some(0) {
                json!({"status": "READY", "account_id": account_id,
                       "source_tr": balance.get("source_tr"),
                       "as_of": balance.get("as_of_ns").and_then(Value::as_i64).map(at_ns),
                       "rows": [], "blank_reason": null})
            } else {
                blank(
                    "NOT_REPORTED",
                    "execd 가 종목별 잔고 행을 보내지 않음 — 종목별 행을 싣기 전 빌드".to_string(),
                )
            };
        };
        return json!({
            "status": "READY",
            "account_id": account_id,
            "source_tr": balance.get("source_tr"),
            "as_of": balance.get("as_of_ns").and_then(Value::as_i64).map(at_ns),
            "rows": rows,
            "blank_reason": null,
        });
    }
    if unread.is_empty() {
        blank(
            "NOT_DECLARED",
            "execd 상태 파일에 이 계좌 없음 — 모의 계좌가 아니거나 execd 미기동".to_string(),
        )
    } else {
        blank(
            "UNREADABLE",
            format!("execd 상태 파일을 읽지 못함 — {}", unread.join("; ")),
        )
    }
}

/// A broker symbol and a desk symbol name the same instrument: KIS spells a US class share
/// `BRK/B`, the masters `BRK.B`.
fn same_symbol(broker: &str, desk: &str) -> bool {
    broker
        .replace('/', ".")
        .eq_ignore_ascii_case(&desk.replace('/', "."))
}

/// Each holding row gains `broker` — its instrument's row of the broker's balance
/// ([`broker_holdings_json`]) with `lots_of_symbol` (how many of the account's lots hold that
/// instrument: the broker states one row per instrument) — or `broker: null` with why.
fn attach_broker_rows(holdings: &mut [Value], broker: &Value) {
    let rows = broker["rows"].as_array().cloned().unwrap_or_default();
    let symbols: Vec<String> = holdings
        .iter()
        .map(|h| h["symbol"].as_str().unwrap_or_default().to_string())
        .collect();
    for (row, symbol) in holdings.iter_mut().zip(&symbols) {
        let Value::Object(map) = row else {
            continue;
        };
        let lots = symbols.iter().filter(|s| same_symbol(s, symbol)).count();
        let found = rows
            .iter()
            .find(|r| r["symbol"].as_str().is_some_and(|s| same_symbol(s, symbol)));
        match (found, broker["blank_reason"].as_str()) {
            (Some(found), _) => {
                let mut block = found.clone();
                block["lots_of_symbol"] = json!(lots);
                block["as_of"] = broker["as_of"].clone();
                map.insert("broker".into(), block);
                map.insert("broker_blank_reason".into(), Value::Null);
            }
            (None, why) => {
                map.insert("broker".into(), Value::Null);
                map.insert(
                    "broker_blank_reason".into(),
                    json!(why.map_or_else(
                        || {
                            "증권사 잔고에 이 종목 행 없음 — 아직 체결 전이거나 잔고 반영 전"
                                .to_string()
                        },
                        str::to_string,
                    )),
                );
            }
        }
    }
}

fn scale_of(account: &read::Account) -> u8 {
    u8::try_from(account.scale).unwrap_or(0)
}

fn attribution_json(
    lots: &[LotView],
    failed: &[String],
    account: &read::Account,
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> Value {
    let mut by: BTreeMap<&str, (usize, usize, Sum, Sum)> = BTreeMap::new();
    let mut total = Sum::default();
    for lot in lots {
        let entry = by.entry(lot.instrument_id.as_str()).or_default();
        if lot.closed {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
        entry.2 = entry.2.add(Sum::fixed(lot.realized));
        entry.3 = entry.3.add(Sum::fixed(lot.accrued_fee));
        total = total.add(Sum::fixed(lot.realized));
    }
    let mut rows: Vec<(&str, Tally)> = by.into_iter().collect();
    rows.sort_by(|a, b| {
        let scale = a.1.2.scale.max(b.1.2.scale);
        b.1.2
            .at(scale)
            .cmp(&a.1.2.at(scale))
            .then_with(|| a.0.cmp(b.0))
    });
    let count = rows.len();
    let rows: Vec<Value> = rows
        .into_iter()
        .take(ATTRIBUTION_CAP)
        .map(|(instrument, (closed, open, realized, fees))| {
            let symbol = instruments.symbol(instrument);
            let (name, reason) = named(names, instruments.market(instrument), symbol);
            json!({
                "instrument_id": instrument, "symbol": symbol, "name": name,
                "closed_lots": closed, "open_lots": open,
                "realized_pnl": realized.text(), "fees": fees.text(),
                "blank_reason": reason,
            })
        })
        .collect();
    let account_realized = Sum::of(account.realized_pnl, scale_of(account));
    let (reconciled, reason) = if failed.is_empty() {
        (Value::Bool(total.same(account_realized)), None)
    } else {
        (
            Value::Null,
            Some(format!(
                "원장을 다시 세우지 못한 종목이 있어 대조하지 않음 — {}",
                failed.join(", ")
            )),
        )
    };
    json!({
        "by_instrument": rows,
        "instrument_count": count,
        "truncated": count > ATTRIBUTION_CAP,
        "ledger_realized_total": total.text(),
        "account_realized_pnl": account_realized.text(),
        "reconciled": reconciled,
        "reconciled_blank_reason": reason,
        "accrued_fee": Sum::of(account.accrued_fee, scale_of(account)).text(),
        "open_fee_basis": Sum::of(account.open_fee_basis, scale_of(account)).text(),
    })
}

// ── ui.runtime_review.v1 ───────────────────────────────────────────────────

/// `ui.runtime_review.v1` (자동매매 · 복기·검증 R1–R4, one market) of the
/// market's default account ([`home_for`]).
pub fn review(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    now_us: i64,
) -> Answer {
    review_for(config, names, market, None, now_us)
}

/// [`review`] of the account `account=` names (`None` = the default).
pub fn review_for(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
) -> Answer {
    let market = check_market(market)?;
    let opened = open_all(config);
    let mut defects = Vec::new();
    let outcomes = outcomes_json(&opened, market, names, now_us, &mut defects)?;
    let entry_arms = entry_arms_json(&opened, market, names, now_us, &mut defects)?;
    let found = home_for(&opened, market, account)?;
    let home = match found {
        Ok(home) => home,
        Err(reason) => {
            return Ok((
                json!({
                    "market": market, "account_id": null, "currency": null,
                    "closed_trades": null, "closed_trades_total_count": null,
                    "outcomes": outcomes, "entry_arms": entry_arms,
                    "sessions": null, "trials": null, "performance": null,
                    "gaps": review_gaps(), "row_defects": defects_json(&defects),
                    "blank_reason": reason,
                }),
                opened.files,
            ));
        }
    };
    let account = &home.account;
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;

    // Closed trades: the closed lots of the replayed ledger.
    let (lots, _) = ledger(&tx, &account.account_id, &mut defects).map_err(sql_refused)?;
    let prices = fill_prices(&tx, &account.account_id).map_err(sql_refused)?;
    let times = fill_instants(&tx, home.execution, &account.account_id, &mut defects)
        .map_err(sql_refused)?;
    let times_reason = home
        .execution
        .is_none()
        .then(|| format!("{} 를 읽지 못해 체결 통보 시각 없음", read::EXECUTION_DB));
    let states: BTreeMap<String, Position> = positions_of(&tx, &account.account_id, &mut defects)
        .map_err(sql_refused)?
        .into_iter()
        .map(|p| (p.position_id.clone(), p))
        .collect();
    let mut closed: Vec<(Option<i64>, Value)> = lots
        .iter()
        .filter(|lot| lot.closed)
        .map(|lot| {
            closed_trade(
                lot,
                account,
                &states,
                &prices,
                &times,
                times_reason.as_deref(),
                &opened.instruments,
                names,
            )
        })
        .collect();
    closed.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1["lot_id"].as_str().cmp(&b.1["lot_id"].as_str()))
    });
    let closed_total = closed.len();
    let closed: Vec<Value> = closed
        .into_iter()
        .take(CLOSED_CAP)
        .map(|(_, v)| v)
        .collect();
    let performance = performance_json(&lots, &states, account);

    let sessions = sessions_block(&tx, &account.account_id, &mut defects)?;
    let trials = trials_json(&tx, &account.account_id, &mut defects).map_err(sql_refused)?;
    tx.finish().map_err(sql_refused)?;

    Ok((
        json!({
            "market": market,
            "account_id": account.account_id,
            "currency": account.currency,
            "closed_trades": closed,
            "closed_trades_total_count": closed_total,
            "outcomes": outcomes,
            "entry_arms": entry_arms,
            "sessions": sessions,
            "trials": trials,
            "performance": performance,
            "gaps": review_gaps(),
            "row_defects": defects_json(&defects),
            "blank_reason": null,
        }),
        opened.files,
    ))
}

/// `performance{rule, currency, cohorts[], all}` — the closed lots' aggregates
/// per sleeve (the sleeve and 1R of each are its `position_state` row's; a lot
/// without one is its own `UNKNOWN` cohort, R excluded).
fn performance_json(
    lots: &[LotView],
    states: &BTreeMap<String, Position>,
    account: &read::Account,
) -> Value {
    let mut cohorts: BTreeMap<&'static str, Vec<ClosedLot>> = BTreeMap::new();
    let mut all = Vec::new();
    for lot in lots.iter().filter(|lot| lot.closed) {
        let state = states
            .get(&format!("{}:{}", account.account_id, lot.lot_id))
            .map(|p| &p.state);
        let sleeve = state.map_or("UNKNOWN", |s| s.sleeve().code());
        let risk = state
            .filter(|s| s.sleeve().code() == "SWING")
            .map(|s| s.initial_risk_1r());
        cohorts.entry(sleeve).or_default().push(ClosedLot {
            realized_pnl: lot.realized,
            initial_risk_1r: risk,
        });
        all.push(ClosedLot {
            realized_pnl: lot.realized,
            initial_risk_1r: None,
        });
    }
    let mut rows = vec![
        cohort_json(
            "SWING",
            cohorts.get("SWING").map_or(&[][..], Vec::as_slice),
            None,
        ),
        cohort_json(
            "ACCUMULATE",
            cohorts.get("ACCUMULATE").map_or(&[][..], Vec::as_slice),
            Some("ACCUMULATE 는 R 을 쓰지 않음(STRATEGY §11 — 자본 수익 지표로 따로 잰다)"),
        ),
    ];
    if let Some(unknown) = cohorts.get("UNKNOWN") {
        rows.push(cohort_json(
            "UNKNOWN",
            unknown,
            Some("슬리브를 모르는 로트(러너 관리 상태 없음)는 1R 도 없어 R 에 넣지 않음"),
        ));
    }
    json!({
        "rule": performance::PERFORMANCE_RULE_ID,
        "currency": account.currency,
        "basis": "CLOSED_LOTS_NET_OF_FEES",
        "cohorts": rows,
        "all": cohort_json(
            "ALL",
            &all,
            Some("전체 코호트는 슬리브를 섞으므로 R 을 싣지 않음 — R 은 SWING 코호트"),
        ),
    })
}

/// A closed lot's realized R multiple in basis points of its 1R, floored, when
/// its SWING `position_state` states a positive 1R.
fn lot_r_bp(realized: Fixed, state: Option<&PositionState>) -> Option<i64> {
    let state = state.filter(|s| s.sleeve().code() == "SWING")?;
    performance::aggregate(&[ClosedLot {
        realized_pnl: realized,
        initial_risk_1r: Some(state.initial_risk_1r()),
    }])
    .ok()
    .flatten()
    .and_then(|a| a.r)
    .map(|r| r.mean_bp)
}

#[allow(clippy::too_many_arguments)]
fn closed_trade(
    lot: &LotView,
    account: &read::Account,
    states: &BTreeMap<String, Position>,
    prices: &BTreeMap<String, String>,
    times: &BTreeMap<String, (i64, FillInstant)>,
    times_reason: Option<&str>,
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> (Option<i64>, Value) {
    let position_id = format!("{}:{}", account.account_id, lot.lot_id);
    let symbol = instruments.symbol(&lot.instrument_id);
    let (name, name_reason) = named(names, instruments.market(&lot.instrument_id), symbol);
    let fill_at: Vec<Option<(i64, FillInstant)>> = lot
        .fills
        .iter()
        .map(|f| times.get(&f.fill_id).copied())
        .collect();
    let opened_at = fill_at.iter().flatten().map(|(at, _)| *at).min();
    let closed_at = fill_at.iter().flatten().map(|(at, _)| *at).max();
    let fills: Vec<Value> = lot
        .fills
        .iter()
        .zip(&fill_at)
        .map(|(f, at)| {
            json!({
                "fill_id": f.fill_id, "side": f.side,
                "qty": read::fixed(f.qty), "price": prices.get(&f.fill_id), "fee": read::fixed(f.fee),
                "at": at_value(at.map(|(at, _)| at)),
                "at_source": at.map(|(_, source)| source.code()),
            })
        })
        .collect();
    let state = states.get(&position_id).map(|p| &p.state);
    let mut reasons: Vec<String> = Vec::new();
    if let Some(reason) = name_reason {
        reasons.push(reason);
    }
    if state.is_none() {
        reasons.push(
            "러너 관리 상태(position_state) 없음 — 슬리브·최초 손절·1R 은 그 행에만 있음".into(),
        );
    }
    if let Some(reason) = times_reason {
        reasons.push(reason.to_string());
    }
    (
        closed_at,
        json!({
            "position_id": position_id,
            "lot_id": lot.lot_id,
            "instrument_id": lot.instrument_id,
            "symbol": symbol,
            "name": name,
            "strategy": lot.strategy,
            "package_version": lot.package_version,
            "scenario_id": lot.scenario_id,
            "scenario_revision": lot.scenario_revision,
            "entry_decision_id": lot.entry_decision_id,
            "economic_book": lot.book,
            "intervention": lot.intervention,
            "sleeve": state.map(|s| s.sleeve().code()),
            "initial_stop": state.and_then(|s| s.initial_stop()).map(read::fixed),
            "initial_risk_1r": state.map(|s| read::fixed(s.initial_risk_1r())),
            "r_multiple_bp": lot_r_bp(lot.realized, state),
            "opened_at": at_value(opened_at),
            "closed_at": at_value(closed_at),
            "fills": fills,
            "realized_pnl": read::fixed(lot.realized),
            "accrued_fee": read::fixed(lot.accrued_fee),
            "currency": account.currency,
            "blank_reason": (!reasons.is_empty()).then(|| reasons.join("; ")),
        }),
    )
}

/// No-trade forward outcomes of `market` over the no-trade window: labelled
/// and not-yet-labelled counts per reason, and the newest labelled rows.
fn outcomes_json(
    opened: &Opened,
    market: &str,
    names: &NameIndex,
    now_us: i64,
    defects: &mut Vec<Defect>,
) -> Result<Value, Refused> {
    if !opened.instruments.configured() {
        return Ok(Value::Null);
    }
    let window = now_us
        .saturating_mul(NANOS_PER_MICRO)
        .saturating_sub(read::NO_TRADE_WINDOW_NS);
    let mut records = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        if let Some(conn) = runtime {
            for record in
                read::no_trades_between(conn, window, i64::MAX, defects).map_err(sql_refused)?
            {
                if opened.instruments.market(&record.instrument_id) == Some(market) {
                    records.push(record);
                }
            }
        }
    }
    let by_reason: Vec<Value> = super::NO_TRADE_REASONS
        .iter()
        .map(|reason| {
            let of: Vec<_> = records
                .iter()
                .filter(|r| r.reasons.iter().any(|x| x == reason))
                .collect();
            let labeled = of.iter().filter(|r| r.outcome.is_some()).count();
            json!({"reason": reason, "labeled": labeled, "unlabeled": of.len() - labeled})
        })
        .collect();
    let labeled = records.iter().filter(|r| r.outcome.is_some()).count();
    let dates: BTreeSet<String> = records
        .iter()
        .filter_map(|r| local_date(market, r.decided_at_ns))
        .collect();
    let mut recent: Vec<_> = records.iter().filter(|r| r.outcome.is_some()).collect();
    recent.sort_by(|a, b| {
        b.decided_at_ns
            .cmp(&a.decided_at_ns)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });
    let no_dates = dates.is_empty().then(|| {
        blank::not_applicable(format!(
            "창(최근 {}일) 안에 이 시장의 미진입 기록 없음 — 기간 없음",
            read::NO_TRADE_WINDOW_NS / (24 * 3_600 * 1_000_000_000)
        ))
    });
    Ok(json!({
        "window_days": read::NO_TRADE_WINDOW_NS / (24 * 3_600 * 1_000_000_000),
        "from_date": dates.first(),
        "from_date_blank_reason": no_dates,
        "to_date": dates.last(),
        "to_date_blank_reason": no_dates,
        "records": records.len(),
        "labeled": labeled,
        "unlabeled": records.len() - labeled,
        "by_reason": by_reason,
        "recent": recent.iter().take(OUTCOME_RECENT).map(|r| no_trade_row(r, &opened.instruments, names)).collect::<Vec<_>>(),
    }))
}

/// Why each blank cell of one counterfactual arm of `entry_arms.recent[]` is blank, from the
/// arm's document (`composition::counterfactual`, the row writer): an arm that never entered
/// carries 0 R and no holding window; an entered arm has R only once CLOSED and only with a
/// 1R budget, and excursions only with a first fill and a stop.
fn reason_arm(out: &mut Value, doc: &Value) {
    let status = doc
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("상태 없음")
        .to_string();
    let entered = status != "NOT_ENTERED";
    let simulated = doc.get("entry_date").is_some_and(|date| !date.is_null());
    let budget = doc.get("budget_1r").is_some_and(|budget| !budget.is_null());
    let window = [
        "entry_date",
        "last_date",
        "sessions",
        "mfe_r_bp",
        "mae_r_bp",
    ];
    blank::reason_nulls(out, |key| match key {
        _ if !entered && (window.contains(&key) || key.starts_with("r_")) => {
            blank::not_applicable("진입 없음(NOT_ENTERED) — 0R, 보유 구간·극값 없음")
        }
        "entry_date" | "last_date" | "sessions" | "mfe_r_bp" | "mae_r_bp" if !simulated => {
            blank::unjudgeable(
                format!("{status} 갈래에 체결 시뮬레이션 결과가 없음"),
                "runtime.sqlite counterfactual_arm arm_json",
                "결과 없음",
            )
        }
        "mfe_r_bp" | "mae_r_bp" => blank::unjudgeable(
            "첫 체결가 또는 손절가가 없어 R 단위 극값을 내지 못함",
            "counterfactual_arm 첫 체결·손절",
            "값 없음",
        ),
        "r_net_bp" | "r_gross_bp" if status != "CLOSED" => {
            blank::not_applicable(format!("{status} — 다 팔고 끝난(CLOSED) 갈래만 R 이 있음"))
        }
        "r_net_bp" | "r_gross_bp" if !budget => blank::unjudgeable(
            "1R 예산(budget_1r)이 없어 R 로 나누지 못함",
            "counterfactual_arm budget_1r",
            "예산 없음",
        ),
        _ => blank::unjudgeable(
            format!("반사실 갈래 기록에 {key} 값이 없음"),
            "runtime.sqlite counterfactual_arm arm_json",
            "값 없음",
        ),
    });
}

/// Why the counterfactual summary's blank cells (`composition::counterfactual::summarize`) are
/// blank: a market total is not split by strategy or discovery axis; a pair's hit rate and its
/// Wilson interval need an effective sample of 10 (`stock_data::edge::stats::SampleStatus`);
/// an arm's R total needs a settled row (CLOSED, or NOT_ENTERED at 0 R — CENSORED rows are left
/// out).
fn reason_arm_summary(summary: &mut Value) {
    for (list, total) in [("totals", true), ("groups", false)] {
        let Some(Value::Array(groups)) = summary.get_mut(list) else {
            continue;
        };
        for group in groups.iter_mut() {
            if total {
                blank::reason_nulls(group, |key| match key {
                    "strategy_id" | "discovery_axis" => {
                        blank::not_applicable("시장 합계 — 전략·발견 축으로 나누지 않음")
                    }
                    _ => blank::unjudgeable(
                        format!("반사실 요약 합계에 {key} 값이 없음"),
                        "반사실 갈래 요약",
                        "값 없음",
                    ),
                });
            }
            if let Some(Value::Array(arms)) = group.get_mut("arms") {
                for arm in arms.iter_mut() {
                    blank::reason_nulls(arm, |_| {
                        blank::not_applicable(
                            "결론 난 갈래 없음 — 닫힘(CLOSED)·미진입(NOT_ENTERED) 기록이 없어 R 합계 없음(검열 갈래는 빼고 셈)",
                        )
                    });
                }
            }
            let Some(Value::Array(comparisons)) = group.get_mut("comparisons") else {
                continue;
            };
            for comparison in comparisons.iter_mut() {
                let Some(rate) = comparison.get_mut("rate") else {
                    continue;
                };
                let n_eff = rate["n_eff"].as_f64().unwrap_or(0.0);
                let estimated = rate["status"] != "NO_ESTIMATE";
                blank::reason_nulls(rate, |_| {
                    if estimated {
                        blank::unjudgeable(
                            "비율 추정 상태가 NO_ESTIMATE 가 아닌데 값이 없음",
                            "반사실 갈래 비교 rate",
                            "값 없음",
                        )
                    } else {
                        blank::not_ready(
                            format!(
                                "유효 표본 {n_eff:.1}/10 — 10 미만이면 비율·신뢰구간을 내지 않음"
                            ),
                            None,
                            Some(10),
                            "유효 표본",
                        )
                    }
                });
            }
        }
    }
}

/// How far back the entry-arm summary reads (by the candidates' discovery).
pub const ENTRY_ARMS_WINDOW_NS: i64 = 365 * 24 * 3_600 * 1_000_000_000;
/// Candidates the entry-arm block lists, newest first.
pub const ENTRY_ARMS_RECENT: usize = 50;

/// `entry_arms` — the U5 counterfactual arms of `market`'s candidates
/// discovered in the last [`ENTRY_ARMS_WINDOW_NS`] (`counterfactual_arm`,
/// `runtime.sqlite` generation 14), summarised by the kernel the runner's
/// rows are defined in (`composition::counterfactual::summarize`), and the
/// newest candidates with their three arms. `null` without a deployment.
fn entry_arms_json(
    opened: &Opened,
    market: &str,
    names: &NameIndex,
    now_us: i64,
    defects: &mut Vec<Defect>,
) -> Result<Value, Refused> {
    use crate::composition::counterfactual::{ArmKind, ArmRecord, summarize};
    if !opened.instruments.configured() {
        return Ok(Value::Null);
    }
    let since = now_us
        .saturating_mul(NANOS_PER_MICRO)
        .saturating_sub(ENTRY_ARMS_WINDOW_NS);
    let mut docs: Vec<(String, String, Value)> = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let mut stmt = conn
            .prepare(
                "SELECT candidate_id, arm, arm_json FROM counterfactual_arm \
                 WHERE market = ?1 AND decided_at_ns >= ?2 ORDER BY decided_at_ns, candidate_id, arm",
            )
            .map_err(sql_refused)?;
        let rows = stmt
            .query_map(params![market, since], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(sql_refused)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sql_refused)?;
        for (candidate, arm, text) in rows {
            match serde_json::from_str::<Value>(&text) {
                Ok(doc) => docs.push((candidate, arm, doc)),
                Err(error) => defects.push(Defect {
                    table: "counterfactual_arm",
                    key: format!("{candidate}/{arm}"),
                    reason: error.to_string(),
                }),
            }
        }
    }
    let mut records = Vec::with_capacity(docs.len());
    let mut by_candidate: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for (candidate, arm, doc) in &docs {
        match ArmRecord::from_doc(doc) {
            Some(record) => records.push(record),
            None => defects.push(Defect {
                table: "counterfactual_arm",
                key: format!("{candidate}/{arm}"),
                reason: "문서에 요약 필드가 없음".to_owned(),
            }),
        }
        by_candidate
            .entry(candidate.clone())
            .or_default()
            .insert(arm.clone(), doc.clone());
    }
    let mut summary = summarize(&records);
    let mut recent: Vec<(i64, &String, &BTreeMap<String, Value>)> = by_candidate
        .iter()
        .map(|(candidate, arms)| {
            let decided = arms
                .values()
                .find_map(|doc| doc.get("decided_at_ns").and_then(Value::as_i64))
                .unwrap_or(0);
            (decided, candidate, arms)
        })
        .collect();
    recent.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let recent: Vec<Value> = recent
        .into_iter()
        .take(ENTRY_ARMS_RECENT)
        .map(|(decided, candidate, arms)| {
            let any = arms.values().next();
            let instrument = any
                .and_then(|doc| doc.get("instrument_id"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let symbol = opened.instruments.symbol(instrument);
            let (name, name_reason) = named(names, Some(market), symbol);
            let arm = |kind: ArmKind| {
                arms.get(kind.code()).map(|doc| {
                    let mut out = json!({
                        "status": doc.get("status"),
                        "reason": doc.get("reason"),
                        "entry_basis": doc.get("entry_basis"),
                        "r_net_bp": doc.get("r_net_bp"),
                        "r_gross_bp": doc.get("r_gross_bp"),
                        "mfe_r_bp": doc.get("mfe_r_bp"),
                        "mae_r_bp": doc.get("mae_r_bp"),
                        "sessions": doc.get("sessions"),
                        "entry_date": doc.get("entry_date"),
                        "last_date": doc.get("last_date"),
                        "package_version": doc.get("package_version"),
                    });
                    reason_arm(&mut out, doc);
                    out
                })
            };
            let mut row = json!({
                "candidate_id": candidate,
                "instrument_id": instrument,
                "symbol": symbol,
                "name": name,
                "strategy_id": any.and_then(|doc| doc.get("strategy_id")),
                "decided_at": at_ns(decided),
                "immediate": arm(ArmKind::Immediate),
                "active_rule": arm(ArmKind::ActiveRule),
                "starter_only": arm(ArmKind::StarterOnly),
                "blank_reason": name_reason,
            });
            let name_why = row["blank_reason"].as_str().map(str::to_string);
            blank::reason_nulls(&mut row, |key| match key {
                "immediate" | "active_rule" | "starter_only" => blank::not_ready(
                    "이 갈래는 아직 결론 나지 않음 — 러너는 결론 낸 갈래만 기록함",
                    None,
                    None,
                    "",
                ),
                "symbol" | "name" => blank::unjudgeable(
                    name_why
                        .clone()
                        .unwrap_or_else(|| "배포 설정 종목 지도에 이 종목이 없음".to_string()),
                    "배포 설정 종목 지도 · 종목 사전",
                    "없음",
                ),
                _ => blank::unjudgeable(
                    format!("반사실 갈래 기록에 {key} 값이 없음"),
                    "runtime.sqlite counterfactual_arm arm_json",
                    "값 없음",
                ),
            });
            row
        })
        .collect();
    reason_arm_summary(&mut summary);
    if let Value::Object(map) = &mut summary {
        map.insert(
            "window_days".into(),
            json!(ENTRY_ARMS_WINDOW_NS / (24 * 3_600 * 1_000_000_000)),
        );
        map.insert("candidates".into(), json!(by_candidate.len()));
        map.insert("recent".into(), Value::Array(recent));
        map.insert(
            "blank_reason".into(),
            if docs.is_empty() {
                json!("기록된 반사실 갈래 없음 — 러너가 결론 낸 후보가 아직 없음(진행 중인 갈래는 기록하지 않음)")
            } else {
                Value::Null
            },
        );
    }
    Ok(summary)
}

/// Trials the runner registered for this account's runs
/// (`trial_id = shadow:run:<account>:<session>:<strategy>@<version>`, the
/// runner's `record_trials`), with their reproducibility capsules.
fn trials_json(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<Value> {
    let prefix = format!("shadow:run:{account_id}:");
    let total: i64 = conn.query_row(
        "SELECT count(*) FROM trial_registry WHERE substr(trial_id, 1, length(?1)) = ?1",
        [&prefix],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(&format!(
        "SELECT trial_spec_hash, execution_spec_hash, trial_id, holdout_id, label_generator_version, label_price_basis, \
         recorded_at_ns, spec_json FROM trial_registry WHERE substr(trial_id, 1, length(?1)) = ?1 \
         ORDER BY recorded_at_ns DESC, trial_id LIMIT {TRIAL_CAP}"
    ))?;
    let trials: Vec<TrialSql> = stmt
        .query_map([&prefix], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut rows = Vec::new();
    for (hash, exec_hash, trial_id, holdout, label_version, basis, recorded, spec) in trials {
        let spec: Value = match serde_json::from_str(&spec) {
            Ok(spec) => spec,
            Err(error) => {
                defects.push(Defect {
                    table: "trial_registry",
                    key: trial_id.clone(),
                    reason: format!("spec_json — {error}"),
                });
                Value::Null
            }
        };
        let field = |key: &str| spec.get(key).cloned().unwrap_or(Value::Null);
        let package = spec.get("strategy_package");
        let mut capsule_stmt = conn.prepare(
            "SELECT replay_mode, release_bundle_id, input_snapshot, decision_tape_hash, terminal_accounting_hash, recorded_at_ns \
             FROM repro_capsules WHERE trial_spec_hash = ?1 ORDER BY replay_mode",
        )?;
        let capsules: Vec<Value> = capsule_stmt
            .query_map([&hash], |r| {
                Ok(json!({
                    "replay_mode": r.get::<_, String>(0)?,
                    "release_bundle_id": r.get::<_, String>(1)?,
                    "input_snapshot": r.get::<_, String>(2)?,
                    "decision_tape_hash": r.get::<_, String>(3)?,
                    "terminal_accounting_hash": r.get::<_, String>(4)?,
                    "recorded_at": at_ns(r.get::<_, i64>(5)?),
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let run_id = trial_id
            .strip_prefix("shadow:")
            .and_then(|rest| rest.rsplit_once(':'))
            .map(|(run, _)| run.to_string());
        let mut row = json!({
            "trial_spec_hash": hash,
            "execution_spec_hash": exec_hash,
            "trial_id": trial_id,
            "run_id": run_id,
            "hypothesis_id": field("hypothesis_id"),
            "strategy_package_id": package.and_then(|p| p.get("strategy_package_id")).cloned().unwrap_or(Value::Null),
            "package_version": package.and_then(|p| p.get("package_version")).cloned().unwrap_or(Value::Null),
            "holdout_id": holdout,
            "label_generator_version": label_version,
            "label_price_basis": basis,
            "variants_tested": field("variants_tested"),
            "execution_model_version": field("execution_model_version"),
            "cost_model_version": field("cost_model_version"),
            "preregistered_change_axis": field("preregistered_change_axis"),
            "recorded_at": at_ns(recorded),
            "capsules": capsules,
        });
        let spec_read = !spec.is_null();
        blank::reason_nulls(&mut row, |key| match key {
            // research.sql: NULL = the trial opened no FINAL_UNTOUCHED window.
            "holdout_id" => blank::not_applicable(
                "이 시험은 최종 보류 구간(FINAL_UNTOUCHED)을 열지 않음 — 보류 id 없음",
            ),
            "run_id" => blank::not_applicable(
                "Shadow 시험 id(shadow:<실행>:<번호>) 형식이 아님 — 실행 id 없음",
            ),
            _ if !spec_read => blank::error(
                "시험 명세(spec_json)를 읽지 못함 — row_defects 참조",
                "runtime.sqlite trial_registry spec_json",
                "JSON 읽기 실패",
                None,
            ),
            _ => blank::unjudgeable(
                format!("시험 명세(spec_json)에 {key} 값이 없음"),
                "runtime.sqlite trial_registry spec_json",
                "값 없음",
            ),
        });
        rows.push(row);
    }
    let total = usize::try_from(total).unwrap_or(0);
    Ok(json!({"rows": rows, "total_count": total, "truncated": total > TRIAL_CAP}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i128_decimals_keep_every_digit() {
        assert_eq!(decimal128(20_000_000, 0), "20000000");
        assert_eq!(decimal128(-1_500_025, 2), "-15000.25");
        assert_eq!(decimal128(5, 3), "0.005");
        assert_eq!(decimal128(-5, 3), "-0.005");
        assert_eq!(decimal128(0, 2), "0.00");
    }

    #[test]
    fn sums_meet_at_the_larger_scale_and_shares_floor() {
        let a = Sum::of(150, 2).add(Sum::of(3, 0));
        assert_eq!(a.text(), "4.50");
        assert!(a.same(Sum::of(4_500, 3)));
        assert_eq!(share_bp(Sum::of(1, 0), Sum::of(3, 0)), json!(3_333));
        assert_eq!(share_bp(Sum::of(1, 0), Sum::of(0, 0)), Value::Null);
    }

    #[test]
    fn a_run_id_names_its_session_or_nothing() {
        assert_eq!(
            run_session("run:KR-ACCT-1:2026-09-28").as_deref(),
            Some("2026-09-28")
        );
        assert_eq!(run_session("run-kr-1"), None);
    }

    /// Each lot gains its instrument's broker row (a US class share spelled either way), with how
    /// many lots share it; a lot the broker has no row for says why, and so does every lot when
    /// the broker rows were not read.
    #[test]
    fn a_lot_carries_its_instruments_broker_row() {
        let broker = json!({"status": "READY", "as_of": "2026-10-22T13:30:00Z", "blank_reason": null,
        "rows": [
            {"symbol": "MPC", "qty": 63, "avg_price": "469.0620", "pnl": "248.09", "pnl_rate_pct": "0.84"},
            {"symbol": "BRK/B", "qty": 2, "avg_price": "480.0000", "pnl": "-1.00", "pnl_rate_pct": "-0.10"}
        ]});
        let mut holdings = vec![
            json!({"symbol": "MPC"}),
            json!({"symbol": "BRK.B"}),
            json!({"symbol": "MPC"}),
            json!({"symbol": "KBR"}),
        ];
        attach_broker_rows(&mut holdings, &broker);
        assert_eq!(holdings[0]["broker"]["avg_price"], "469.0620");
        assert_eq!(holdings[0]["broker"]["lots_of_symbol"], 2);
        assert_eq!(holdings[0]["broker"]["as_of"], "2026-10-22T13:30:00Z");
        assert_eq!(holdings[1]["broker"]["pnl"], "-1.00");
        assert_eq!(holdings[1]["broker"]["lots_of_symbol"], 1);
        assert!(holdings[3]["broker"].is_null());
        assert!(
            holdings[3]["broker_blank_reason"]
                .as_str()
                .unwrap()
                .contains("이 종목 행 없음")
        );

        let unread = json!({"rows": [], "blank_reason": "execd 가 종목별 잔고 행을 보내지 않음"});
        let mut lots = vec![json!({"symbol": "MPC"})];
        attach_broker_rows(&mut lots, &unread);
        assert!(lots[0]["broker"].is_null());
        assert_eq!(
            lots[0]["broker_blank_reason"],
            "execd 가 종목별 잔고 행을 보내지 않음"
        );
    }
}
