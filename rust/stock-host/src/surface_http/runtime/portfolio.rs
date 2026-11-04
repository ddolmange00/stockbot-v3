//! The portfolio read model (`plan/UI.md` §18, `source.kind = "RUNTIME"`): an order account's
//! capital and holdings for 자동매매 · 포트폴리오, read on request, one market at a time
//! (`ui.runtime_portfolio.v1`, `/api/v1/runtime/portfolio?market=KR|US`), and the account
//! helpers the other runner models share (the account's home, its positions, the replayed
//! ledger, the fills' prices and instants).
//!
//! What is read is what the runner and execd persisted, through the owners' own types: a lot's
//! realized P&L is the execution kernel's `LotLedger` replayed from `execution_lot_events`
//! exactly as the runtime rebuilds it ([`crate::execution::books`]). A holding's price and
//! unrealized P&L are the runner's own display valuation (generation 10, [`super::display`]),
//! beside the broker's own row of the account's balance answer. The arithmetic this module does
//! itself is bookkeeping over those facts — sums of one account's own amounts at one scale, and
//! a share of the account's book at cost in basis points. The session curve and the per-name
//! attribution (measurement only) are gone (FIX-1025 E8).

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Fixed;
use stock_position::PositionState;

use super::display::{self, same_symbol};
use super::read::{self, Defect, Position};
use super::{
    Answer, Opened, Refused, account_json, at_ns, check_market, market_word, not_ready, open_all,
    position_row, sql_refused,
};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;

/// `ui.runtime_portfolio.v1`.
pub const RUNTIME_PORTFOLIO: &str = "ui.runtime_portfolio.v1";

/// The route a slow [`portfolio_reading`] names in the serve log's `SLOW_PARTS` line
/// (`blocking::Parts`; the portfolio and the portfolio-risk answers both compute it).
const TRACE_ROUTE: &str = "portfolio.read";

/// How many holdings each mark source marked (`valuation.mark.source`; `NONE` = no mark) — a
/// slow read's note: which sources the marks came from (a `D1_CLOSE` is a lake daily read).
fn mark_sources(holdings: &[Value]) -> Value {
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    for row in holdings {
        let source = row["valuation"]["mark"]["source"]
            .as_str()
            .unwrap_or("NONE")
            .to_string();
        *counts.entry(source).or_default() += 1;
    }
    json!(counts)
}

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
    /// The deployment's state directory.
    pub(super) state_dir: &'o std::path::Path,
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
    for (state_dir, runtime, execution) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let accounts = accounts_of(conn, market).map_err(sql_refused)?;
        let siblings = accounts
            .iter()
            .filter(|a| opened.instruments.paper_decl(&a.account_id).is_none())
            .count();
        for account in accounts {
            found.push((
                Home {
                    state_dir,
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
    /// The fee the lot carries for the fill now: the allocation's as booked plus every
    /// `LOT_FEE` restatement's change of it (`after − before`, the lot's own rows) — the fee
    /// the replayed ledger's cash and realized P&L hold ([`lot_fee_changes`]).
    pub(super) fee: Fixed,
}

/// `(lot_id, fill_id) →` the summed change of `account_id`'s `LOT_FEE` restatement rows
/// (`after − before`, at their scale) — the broker's day-fee shares the runner wrote and
/// `stockctl paper restate-fill`'s fee-table fees (owner 2026-10-28: US-PAPER-1 PAX 10-26
/// $72,593.3362 → $7.3155 held in the ledger, while the booked allocation still said the
/// former). Empty for a file without the table (before generation 29).
fn lot_fee_changes(
    conn: &Connection,
    account_id: &str,
) -> rusqlite::Result<BTreeMap<(String, String), Fixed>> {
    let mut out = BTreeMap::new();
    let exists: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='execution_restatements'",
        [],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(out);
    }
    let mut stmt = conn.prepare(
        "SELECT lot_id, fill_id, SUM(after_raw - before_raw), scale FROM execution_restatements \
         WHERE account_id = ?1 AND kind = 'LOT_FEE' AND fill_id IS NOT NULL \
         GROUP BY lot_id, fill_id, scale",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, u8>(3)?,
        ))
    })?;
    for row in rows {
        let (lot, fill, change, scale) = row?;
        let change = Fixed::new(change, scale).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?;
        out.insert((lot, fill), change);
    }
    Ok(out)
}

/// `fee` moved by `change` at the wider of the two scales; `fee` as it is when the sum leaves
/// the contract (none does: a restatement's scale is the lot's money scale).
fn restated_fee(fee: Fixed, change: Option<&Fixed>) -> Fixed {
    let Some(change) = change else {
        return fee;
    };
    let scale = fee.scale().max(change.scale());
    match (fee.normalize_to(scale), change.normalize_to(scale)) {
        (Ok(fee_at), Ok(change_at)) => fee_at
            .raw()
            .checked_add(change_at.raw())
            .and_then(|raw| Fixed::new(raw, scale).ok())
            .unwrap_or(fee),
        _ => fee,
    }
}

/// One lot of the account's replayed `LotLedger`.
pub(super) struct LotView {
    pub(super) instrument_id: String,
    pub(super) lot_id: String,
    pub(super) realized: Fixed,
    pub(super) accrued_fee: Fixed,
    pub(super) book: Option<&'static str>,
    pub(super) intervention: &'static str,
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
    let fee_changes = lot_fee_changes(conn, account_id)?;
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
                lots.push(LotView {
                    instrument_id: instrument.clone(),
                    lot_id: lot.lot_id().as_str().to_string(),
                    realized: lot.realized_pnl(),
                    accrued_fee: lot.accrued_fee(),
                    book: Some(*book),
                    intervention: lot.intervention_status().code(),
                    fills: lot
                        .actions()
                        .iter()
                        .map(|a| LotFill {
                            fill_id: a.fill_id().as_str().to_string(),
                            side: a.side().code(),
                            qty: a.allocated_qty(),
                            fee: restated_fee(
                                a.allocated_fee(),
                                fee_changes.get(&(
                                    lot.lot_id().as_str().to_string(),
                                    a.fill_id().as_str().to_string(),
                                )),
                            ),
                        })
                        .collect(),
                });
            }
        }
    }
    Ok((lots, failed))
}

/// `fill_id → price` of the account's lot events: the price the ledger replays the fill at —
/// a `FILL_PRICE` restatement's, the latest, where one corrected it (generation 30), else the
/// one received.
pub(super) fn fill_prices(
    conn: &Connection,
    account_id: &str,
) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT e.fill_id, COALESCE((SELECT r.after_raw FROM execution_restatements r \
           WHERE r.account_id = e.account_id AND r.kind = 'FILL_PRICE' AND r.fill_id = e.fill_id \
           ORDER BY r.restatement_seq DESC LIMIT 1), e.price_raw), e.price_scale \
         FROM execution_lot_events e WHERE e.account_id = ?1",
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

// ── ui.runtime_portfolio.v1 ────────────────────────────────────────────────

/// `ui.runtime_portfolio.v1` (자동매매 · 포트폴리오, one market) of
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
    portfolio_reading(config, names, market, account, now_us, None)
}

/// [`portfolio_for`] with the desk's lake reads (`reads`: the daily closes a mark falls back to,
/// [`super::display::Book`]).
pub fn portfolio_reading(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    let market = check_market(market)?;
    // Where a slow recomputation's time went (`blocking::Parts`: observation only — 2026-10-29
    // the KR and US answers took 15.1 s and 15.2 s at 22:19 with no part named). Declared first,
    // so it is dropped — and writes its line — last.
    let mut parts = crate::surface_http::blocking::Parts::new(TRACE_ROUTE, market.to_string());
    let opened = open_all(config);
    parts.mark("open");
    let found = home_for(&opened, market, account)?;
    parts.mark("home");
    let mut defects = Vec::new();
    let home = match found {
        Ok(home) => home,
        Err(reason) => {
            return Ok((
                json!({
                    "market": market, "account": null, "account_blank_reason": reason,
                    "allocation": null, "holdings": null,
                    "valuation": null, "risk_budget": null,
                    "capital": null, "capital_blank_reason": reason,
                    "row_defects": [],
                    "blank_reason": reason,
                }),
                opened.files,
            ));
        }
    };
    let account = &home.account;
    parts.note("account", json!(account.account_id));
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
    parts.mark("positions");
    parts.note("positions", json!(positions.len()));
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
    // The broker's holding rows the answer shows are a held symbol's mark too (`BROKER_ROW`,
    // 2026-10-28): the same block, read once, so the table and `broker_holdings` agree.
    let (broker_holdings, broker_as_of_ns) = broker_holdings_json(config, &account.account_id);
    let broker_rows = mark_rows(&broker_holdings, broker_as_of_ns, market);
    // The answer's broker book (the `capital` and `pnl` blocks): one read, whose rows are the marks.
    let broker_read = broker_read_of(
        config,
        &home,
        &tx,
        opened.instruments.paper_decl(&account.account_id),
        names,
        now_us,
    );
    parts.mark("broker");
    let marks = super::display::Book::new(
        config,
        &opened.instruments,
        reads,
        now_us.saturating_mul(super::NANOS_PER_MICRO),
    )
    .with_broker_rows(broker_read.marks.clone().or(broker_rows));
    let shown = marks.display();
    parts.mark("book");
    // T1.7: the lots' capital-action notes, read once for the answer — the rows past the kept
    // reach (DESK-1101-RUN P0-9: a query per lot walked every hold row of the lot).
    let rebases = super::evidence::RebaseNotes::read(&tx).map_err(|error| error.to_string());
    parts.mark("rebase");
    if let Ok(read) = &rebases {
        parts.note("rebase_read", read.trace());
    }
    // OVERHAUL-1103 O-27: whether each lot's package judges its X close break in this market — the
    // runner's verified active set (members and held versions), read once a process while its
    // pointer holds.
    let active = crate::surface_http::scenario::active_set(
        config,
        now_us.saturating_mul(super::NANOS_PER_MICRO),
    );
    parts.mark("active_set");
    let holdings: Vec<Value> = positions
        .iter()
        .map(|p| {
            let mut row = position_row(p, &opened.instruments, names);
            if let Value::Object(map) = &mut row {
                insert_close_break(map, p, market, &active);
            }
            parts.mark("rows");
            // The lot's mark first (the book keeps it: `decorate_position` reads the same one),
            // so the mark sources' reads are timed apart from the lot's ledger figures.
            let _ = marks.mark_of(&p.instrument_id);
            parts.mark("marks");
            display::decorate_position(&mut row, shown);
            parts.mark("values");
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
                parts.mark("thesis");
                // T1.7: a capital action moved the person's take-profit line or dropped a memory.
                super::evidence::insert_rebase_notes(map, &rebases, &p.position_id);
                // §15 / E11: why the stop went where it is — the lot's newest raise note.
                let notes = stock_domain::sqlite::day_records::lot_notes(&tx, &p.lot_id)
                    .map_err(|error| error.to_string());
                super::evidence::insert_last_raise(map, notes);
                parts.mark("notes");
            }
            row
        })
        .collect();
    parts.note("mark_sources", mark_sources(&holdings));
    let mut holdings = holdings;
    attach_broker_rows(&mut holdings, &broker_holdings);
    let risk_budget = super::truth::risk_budget_json(account, &positions);
    let capital = capital_of(&home, &tx, &broker_read.block, now_us);

    tx.finish().map_err(sql_refused)?;
    parts.mark("capital");

    // 정민님 2026-10-28: the account's P&L in one block (`account_pnl`), and each lot's row of it.
    let now_ns = now_us.saturating_mul(super::NANOS_PER_MICRO);
    let session = super::account_pnl::session_today(config, market, now_ns);
    parts.mark("session");
    let realized = super::account_pnl::ledger_realized(
        home.runtime,
        home.execution,
        home.state_dir,
        account,
        session.clone(),
        now_ns,
    );
    parts.mark("realized");
    parts.note("replayed", json!(realized.replayed.len()));
    let pnl = super::account_pnl::block(&super::account_pnl::Inputs {
        account,
        broker_book: &broker_read.block,
        broker_why: None,
        balance: broker_read.balance.as_ref(),
        shown,
        realized: Ok(&realized),
        session,
        now_ns,
    });
    super::account_pnl::attach_rows(&mut holdings, &pnl);
    parts.mark("pnl");
    parts.note("mark_reads", marks.source_reads());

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
            "pnl": pnl,
            "capital": capital,
            "capital_blank_reason": null,
            "row_defects": defects_json(&defects),
            "blank_reason": null,
        }),
        opened.files,
    ))
}

/// The account's broker book read now (`broker_book::block_in_marked` — a US total between the
/// close and its close row provisional): the answer's one read for its `capital` and `pnl` blocks
/// and its marks.
/// `x_close_break` (OVERHAUL-1103 O-27, 정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"):
/// `true` = the lot's package judges the close-confirmed break of its `X` in `market`; `false` = it
/// does not (a US lot of S03S 1.10.0 · S09 1.11.0 · S12 1.7.0 · S04R 1.9.0 — its `x` is the legs'
/// floor only, its way out the hard stop), with the sentence the desk shows; `null` with why when
/// the package is not read. The lot's setup is its candidate's pair (the package's discovery rule),
/// as the runner reads it. A person's invalidation line is judged whatever the package says.
fn insert_close_break(
    map: &mut serde_json::Map<String, Value>,
    position: &Position,
    market: &str,
    active: &Result<
        (
            std::sync::Arc<stock_strategy::registry::store::ActiveSet>,
            String,
        ),
        String,
    >,
) {
    let hash = position.state.pin().package_hash();
    let candidate = serde_json::from_value::<crate::composition::manage::ManageMemory>(
        position.sidecar.clone(),
    )
    .map(|memory| memory.candidate_id().clone())
    .map_err(|error| format!("러너 관리 기록(sidecar)을 읽지 못함 — {error}"));
    let judged = match (active, candidate) {
        (Ok((set, _)), Ok(candidate)) => set
            .loaded()
            .find(|member| member.package_id == hash)
            .map(|member| {
                member
                    .verified
                    .compiled
                    .frozen
                    .ir
                    .judges_close_break_for(market, candidate.structural_scope())
            })
            .ok_or_else(|| "러너 배포에 이 로트의 패키지가 없음".to_owned()),
        (Err(why), _) => Err(format!("러너 패키지를 읽지 못함 — {why}")),
        (_, Err(why)) => Err(why),
    };
    match judged {
        Ok(judged) => {
            map.insert("x_close_break".into(), Value::Bool(judged));
            if !judged {
                map.insert(
                    "x_close_break_note".into(),
                    Value::from("무효선 없음 — 손절선만(미장)"),
                );
            }
        }
        Err(why) => {
            map.insert("x_close_break".into(), Value::Null);
            map.insert(
                "x_close_break_blank_reason".into(),
                blank::unjudgeable(why, "runtime.sqlite package_record", "값 없음"),
            );
        }
    }
}

fn broker_read_of(
    config: &super::RuntimeConfig,
    home: &Home<'_>,
    tx: &Connection,
    decl: Option<&read::PaperDecl>,
    names: &NameIndex,
    now_us: i64,
) -> super::broker_book::BookRead {
    let account = &home.account;
    let market = account.market.as_str();
    let now_ns = now_us.saturating_mul(super::NANOS_PER_MICRO);
    let unsettled = (market == "US")
        .then(|| {
            super::broker_book::UnsettledUsClose::of_runtime(
                config,
                tx,
                &account.account_id,
                now_ns,
            )
        })
        .flatten();
    super::broker_book::block_in_marked(
        home.state_dir,
        decl,
        now_ns,
        market,
        &account.account_id,
        &account.currency,
        names,
        unsettled,
    )
}

/// The account's `capital` block ([`super::capital`], 정민님 2026-10-28): the answer's broker book
/// (`book`, [`broker_read_of`]), the account's live reservations and runtime heartbeat from `tx`,
/// and the runner's plan reservation from the deployment's status file.
fn capital_of(home: &Home<'_>, tx: &Connection, book: &Value, now_us: i64) -> Value {
    let account = &home.account;
    let now_ns = now_us.saturating_mul(super::NANOS_PER_MICRO);
    let read_error = |what: &str, error: rusqlite::Error| {
        blank::error(
            format!("{what}을 읽지 못함"),
            "runtime.sqlite",
            &error.to_string(),
            None,
        )
    };
    let working = super::capital::reservation_rows(tx, &account.account_id)
        .map_err(|error| read_error("러너 예약", error))
        .and_then(|rows| super::capital::working_of(&rows, &account.account_id));
    let plan = match read::heartbeat(tx) {
        Ok(beat) => super::capital::plan_read(
            home.state_dir,
            &account.account_id,
            scale_of(account),
            beat.as_ref(),
            now_ns,
        ),
        Err(error) => Err(read_error("러너 heartbeat", error)),
    };
    super::capital::block(&super::capital::Inputs {
        currency: &account.currency,
        broker_book: book,
        broker_why: None,
        working,
        read_at: at_ns(now_ns),
        plan,
    })
}

/// The `broker_holdings` block's rows (`block`, answered at `as_of_ns`) as the held symbols' mark
/// source in `market` ([`display::BROKER_ROW`]) — only when the block is `READY`.
fn mark_rows(block: &Value, as_of_ns: Option<i64>, market: &str) -> Option<display::BrokerRows> {
    as_of_ns
        .filter(|_| block["status"] == "READY")
        .zip(block["rows"].as_array())
        .map(|(at, rows)| display::BrokerRows::new(market, at, rows))
}

/// The broker holding rows of `account_id` ([`broker_holdings_json`]) as the held symbols' mark
/// source in `market`, for an answer that shows no broker block of its own (the position detail).
pub(super) fn broker_mark_rows(
    config: &super::RuntimeConfig,
    account_id: &str,
    market: &str,
) -> Option<display::BrokerRows> {
    let (block, as_of_ns) = broker_holdings_json(config, account_id);
    mark_rows(&block, as_of_ns, market)
}

/// `broker_holdings{status, account_id, source_tr, as_of, rows, blank_reason}`: the holding rows
/// of the account's own broker balance answer as execd last published them
/// (`paper_venue_status.json` `venues[].broker_cash.balance.holdings`, each figure the broker's
/// decimal text — 평단 · 현재가 · 매입금액 · 평가금액 · 평가손익 · 수익률). Nothing is computed:
/// the desk shows the account's own figures beside the runner's lots. Beside it, the answer's
/// instant (`as_of_ns`) of a `READY` block — the instant of its rows' 현재가
/// (`display::BROKER_ROW`).
fn broker_holdings_json(config: &super::RuntimeConfig, account_id: &str) -> (Value, Option<i64>) {
    use super::paper::{StatusFile, read_status_file};
    let blank = |status: &str, why: String| {
        (
            json!({"status": status, "account_id": account_id, "source_tr": null, "as_of": null,
                   "rows": [], "blank_reason": why}),
            None,
        )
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
                "증권사 잔고 응답이 허용 시간 안에 없음 — 집행기가 최근 잔고를 받지 못함"
                    .to_string(),
            );
        };
        let as_of_ns = balance.get("as_of_ns").and_then(Value::as_i64);
        let Some(rows) = balance.get("holdings").and_then(Value::as_array) else {
            // The frame omits an empty list: none held — or an answer whose count and rows
            // disagree, named as such with the count and the answer (never a guessed cause).
            let held = balance.get("held_instruments").and_then(Value::as_u64);
            let source = balance
                .get("source_tr")
                .and_then(Value::as_str)
                .unwrap_or("?");
            return match held {
                Some(0) => (
                    json!({"status": "READY", "account_id": account_id,
                           "source_tr": balance.get("source_tr"),
                           "as_of": as_of_ns.map(at_ns),
                           "rows": [], "blank_reason": null}),
                    as_of_ns,
                ),
                Some(count) => blank(
                    "NOT_REPORTED",
                    format!(
                        "증권사 응답({source})은 이 계좌 시장의 보유 {count}종목을 세었으나 \
                         집행기가 종목별 잔고 행을 보내지 않음"
                    ),
                ),
                None => blank(
                    "NOT_REPORTED",
                    format!(
                        "증권사 응답({source})의 보유 수량을 셀 수 없음(음수·범위 밖 수량) — \
                         종목별 잔고 행 없음"
                    ),
                ),
            };
        };
        return (
            json!({
                "status": "READY",
                "account_id": account_id,
                "source_tr": balance.get("source_tr"),
                "as_of": as_of_ns.map(at_ns),
                "rows": rows,
                "blank_reason": null,
            }),
            as_of_ns,
        );
    }
    if unread.is_empty() {
        blank(
            "NOT_DECLARED",
            "집행기 상태 기록에 이 계좌 없음 — 모의 계좌가 아니거나 집행기 미기동".to_string(),
        )
    } else {
        blank(
            "UNREADABLE",
            format!("집행기 상태 기록을 읽지 못함 — {}", unread.join("; ")),
        )
    }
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
    // Each lot's whole shares (`qty` is the book's decimal text), `None` when unread.
    let lot_qty: Vec<Option<i64>> = holdings
        .iter()
        .map(|h| match &h["qty"] {
            Value::String(text) => text.parse::<i64>().ok(),
            other => other.as_i64(),
        })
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
                // LIVE-3 (safety audit H1): shares the broker holds above the lots' own — the
                // owner's (MANUAL_EXTERNAL), never a lot's book; `null` when a figure is unread.
                block["external_qty"] = found["qty"]
                    .as_i64()
                    .zip(lots_qty_of(&lot_qty, &symbols, symbol))
                    .map(|(broker, own)| broker - own)
                    .filter(|surplus| *surplus > 0)
                    .map_or(Value::Null, |surplus| json!(surplus));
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

/// The summed shares of every lot of `symbol`, `None` when one is unread.
fn lots_qty_of(lot_qty: &[Option<i64>], symbols: &[String], symbol: &str) -> Option<i64> {
    symbols
        .iter()
        .zip(lot_qty)
        .filter(|(s, _)| same_symbol(s, symbol))
        .try_fold(0_i64, |total, (_, qty)| total.checked_add((*qty)?))
}

fn scale_of(account: &read::Account) -> u8 {
    u8::try_from(account.scale).unwrap_or(0)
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

        assert!(
            holdings[0]["broker"]["external_qty"].is_null(),
            "a lot's shares unread"
        );

        // LIVE-3 (safety audit H1): the owner holds 100 ATOM by hand and the system's lot 10 —
        // the broker's 110 names 100 as not the lot's.
        let broker = json!({"status": "READY", "as_of": "2026-10-25T13:30:00Z", "blank_reason": null,
            "rows": [{"symbol": "ATOM", "qty": 110, "avg_price": "40.10"}]});
        let mut atom = vec![json!({"symbol": "ATOM", "qty": "10"})];
        attach_broker_rows(&mut atom, &broker);
        assert_eq!(atom[0]["broker"]["external_qty"], 100);
        let mut whole = vec![json!({"symbol": "ATOM", "qty": "110"})];
        attach_broker_rows(&mut whole, &broker);
        assert!(whole[0]["broker"]["external_qty"].is_null());

        let unread = json!({"rows": [], "blank_reason": "집행기가 종목별 잔고 행을 보내지 않음"});
        let mut lots = vec![json!({"symbol": "MPC"})];
        attach_broker_rows(&mut lots, &unread);
        assert!(lots[0]["broker"].is_null());
        assert_eq!(
            lots[0]["broker_blank_reason"],
            "집행기가 종목별 잔고 행을 보내지 않음"
        );
    }
}
