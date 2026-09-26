//! Portfolio and review read models (`plan/UI.md` §17, `source.kind =
//! "RUNTIME"`): the Shadow book's capital, sessions and attribution for
//! 자동매매 · 포트폴리오, and the closed trades, decision outcomes, three-arm
//! Shadow results, sealed decision runs and trial registry for 자동매매 ·
//! 복기·검증. Both are read on request, one market at a time.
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
//! `TerminalAccounting`, an arm result is `ShadowTradeResult`. Nothing here
//! prices a holding, computes an R multiple, a win rate or a verdict: those
//! are `gaps[]` with the zone they belong to. The arithmetic this module does
//! is bookkeeping over those facts — sums of one account's own amounts at one
//! scale, and a share of the account's book at cost in basis points.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Fixed;
use stock_execution::shadow::ShadowTradeResult;
use stock_position::PositionState;
use stock_runtime::tape::{CapitalOpening, TerminalAccounting};

use super::read::{self, Defect, InstrumentMap, Position};
use super::{
    Answer, NANOS_PER_MICRO, Opened, Refused, account_json, at_ns, at_value, check_market,
    local_date, market_word, named, no_trade_row, not_ready, open_all, position_row, sql_refused,
};
use crate::surface_http::briefing::NameIndex;

/// `ui.runtime_portfolio.v1`.
pub const RUNTIME_PORTFOLIO: &str = "ui.runtime_portfolio.v1";
/// `ui.runtime_review.v1`.
pub const RUNTIME_REVIEW: &str = "ui.runtime_review.v1";

/// Decision runs (one per account session) a model carries, newest first.
pub const SESSION_CAP: usize = 250;
/// Closed trades the review carries, newest first.
pub const CLOSED_CAP: usize = 200;
/// Instruments the attribution table carries.
pub const ATTRIBUTION_CAP: usize = 200;
/// Intents whose three arm results the review carries, newest first.
pub const SHADOW_INTENTS: usize = 50;
/// Registered trials the review carries, newest first.
pub const TRIAL_CAP: usize = 100;
/// Labelled no-trade outcomes the review lists, newest first.
pub const OUTCOME_RECENT: usize = 50;

/// Where each zone's missing producer is stated (`plan/UI.md` §17): `zone`
/// is the §5.2 cell the line is drawn in.
fn gap(zone: &str, field: &str, reason: &str) -> Value {
    json!({"zone": zone, "field": field, "reason": reason})
}

const LEGACY_BOOK: &str =
    "legacy Python 장부 기준 산출이라 Rust Shadow 러너 원천과 섞지 않음 — Rust 러너에 생산자 없음";

fn portfolio_gaps() -> Vec<Value> {
    vec![
        gap(
            "P1",
            "valuation",
            "평가액 · 수익률 · 노출 % — 종목 현재가·평가 손익 생산자 없음(원가 기준 장부만)",
        ),
        gap("P1", "combined", "국장·미장 합산 — 환율 생산자 없음"),
        gap(
            "P2",
            "equity_curve",
            "평가 NAV 곡선 · MDD — 평가 생산자 없음. 아래는 세션 봉인 장부(원가·실현 기준)",
        ),
        gap(
            "P2",
            "benchmark_race",
            &format!(
                "벤치마크 레이스(브리핑에서 이동) — legacy `/api/portfolio` benchmark_race 는 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "P3",
            "sleeve_targets",
            "목표 비중(공격·코어·현금) — 러너 배포 설정(shadow_config.v1)에 목표 비중 항목 없음",
        ),
        gap(
            "P3",
            "sector_allocation",
            "섹터 배분 — 러너에 종목 → 섹터 귀속 없음",
        ),
        gap(
            "P3",
            "top_up_allocation",
            "충전 배분 — 입금·충전 배분 계획 생산자 없음",
        ),
        gap("P4", "unrealized_pnl", "보유 손익 — 평가 손익 생산자 없음"),
        gap(
            "P4",
            "thesis_state",
            "논지 상태 — 보유 시나리오의 현재 판정 조회 모델 없음(시나리오 id 는 행에 있음)",
        ),
        gap(
            "P5",
            "sleeve_discipline",
            &format!(
                "슬리브 규율(지평·손절폭·손익비) — legacy `/api/regime_plan` 은 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "P5",
            "placement_rationale",
            &format!("세부 배치 근거 — {LEGACY_BOOK}"),
        ),
        gap(
            "P5",
            "build_plan_status",
            &format!("구축 계획 상태(VALID) — {LEGACY_BOOK}"),
        ),
        gap("P5", "market_scope", &format!("시장 범위 — {LEGACY_BOOK}")),
        gap(
            "P5",
            "transition_triggers",
            &format!("전이 트리거 — {LEGACY_BOOK}"),
        ),
        gap(
            "P5",
            "pre_event_positioning",
            &format!("지표 선행 포지셔닝(D-1) — {LEGACY_BOOK}"),
        ),
        gap(
            "P6",
            "tax_split",
            "세금 분리 — 러너 체결 기록의 fee 는 수수료·세금 한 값",
        ),
    ]
}

fn review_gaps() -> Vec<Value> {
    vec![
        gap(
            "R1",
            "eod_review",
            &format!("EOD 복기·자기 비판·요청 — legacy `/api/eod_review` 는 {LEGACY_BOOK}"),
        ),
        gap(
            "R1",
            "weekly_review",
            &format!(
                "주간 복기(손실 4분류·규칙 준수율·조치) — legacy `/api/weekly_review` 는 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "R2",
            "r_multiple",
            "청산 R 배수 — 생산자 없음(행의 1R 과 실현 손익은 러너 사실)",
        ),
        gap(
            "R2",
            "sleeve_performance",
            "슬리브·전략 성과(승률·평균 R·PF·MDD) — 생산자 없음",
        ),
        gap(
            "R2",
            "no_trade_outcome_labels",
            "미진입 사후 결과 라벨 — 러너에 no_trade_outcome 을 쓰는 곳 없음(표는 있음 · 라벨 전 건수만 셈)",
        ),
        gap(
            "R2",
            "candidate_grade_forward",
            &format!(
                "후보 등급 사후 적중(국장·미장) — legacy `/api/candidate_grade_forward` 는 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "R2",
            "direction_grade",
            &format!("방향 등급 — legacy `/api/direction_grade` 는 {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "tag_edge",
            &format!("태그 edge(FDR) · 태그 lift 상위 8 — legacy `/api/tag_edge` 는 {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "event_window_cohort",
            &format!("이벤트 창 코호트 — legacy `/api/event_window_cohort` 는 {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "setup_tables",
            &format!(
                "셋업·등급·상황·레짐×방향·LLM arm 표 — legacy `/api/shadow_perf` 는 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "R2",
            "llm_comparison",
            &format!("LLM 비교군(미장 LLM 증분가치) — legacy `/api/cohort` 는 {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "deterministic_baseline",
            &format!("비교군 DETERMINISTIC_BASELINE — {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "adoption_hit_series",
            &format!("채택 적중률 시계열 — {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "external_signal_scorecard",
            &format!("외부 컨텍스트 신호 적중 점수판(브리핑에서 이동) — {LEGACY_BOOK}"),
        ),
        gap(
            "R2",
            "holding_narrative_coverage",
            &format!(
                "보유 서술 커버리지(품질) — legacy `/api/position_narrative` 는 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "R2",
            "fill_calibration",
            "체결 모델 보정(IMP-80 §8 — Brier·신뢰도 구간·무체결률) — live-dry 관측 생산자 없음",
        ),
        gap(
            "R2",
            "shadow_divergence",
            "Python↔Rust 결정 차이 원장(IMP-80 §12) — 러너 DB 에 게시되지 않음",
        ),
        gap(
            "R3",
            "improvement",
            &format!(
                "개선 실행(유의 태그·승격/미승격·이력) — legacy `/api/improvement` 는 {LEGACY_BOOK}"
            ),
        ),
        gap(
            "R3",
            "strategy_proposals",
            &format!("대기 전략 제안 — legacy `/api/strategy_proposals` 는 {LEGACY_BOOK}"),
        ),
        gap(
            "R4",
            "live_session_audit",
            &format!(
                "legacy 세션 감사 — legacy `/api/live_session_audit` 는 {LEGACY_BOOK}. Rust 러너의 세션 감사는 봉인된 결정 기록"
            ),
        ),
    ]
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

// ── the account's home ──────────────────────────────────────────────────────

/// The market's account and the deployment holding it.
struct Home<'o> {
    runtime: &'o Connection,
    execution: Option<&'o Connection>,
    account: read::Account,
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

/// The one deployment holding `market`'s account, or why there is none.
fn home<'o>(opened: &'o Opened, market: &str) -> Result<Result<Home<'o>, String>, Refused> {
    let mut found: Vec<Home<'o>> = Vec::new();
    for (_, runtime, execution) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        for account in accounts_of(conn, market).map_err(sql_refused)? {
            found.push(Home {
                runtime: conn,
                execution: execution.as_ref(),
                account,
            });
        }
    }
    if found.len() > 1 {
        let ids: Vec<&str> = found
            .iter()
            .map(|h| h.account.account_id.as_str())
            .collect();
        return Ok(Err(format!(
            "{} 시장 계좌가 두 배포에 있음 — {}",
            market_word(market),
            ids.join(", ")
        )));
    }
    Ok(found.pop().ok_or_else(|| {
        not_ready(&opened.files)
            .unwrap_or_else(|| format!("{} Shadow 계좌가 열린 러너 배포 없음", market_word(market)))
    }))
}

fn defects_json(defects: &[Defect]) -> Value {
    Value::Array(
        defects
            .iter()
            .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
            .collect(),
    )
}

// ── position states ─────────────────────────────────────────────────────────

/// Every `position_state` row of one account, through `PositionState`.
fn positions_of(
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
struct LotFill {
    fill_id: String,
    side: &'static str,
    qty: Fixed,
    fee: Fixed,
}

/// One lot of the account's replayed `LotLedger`.
struct LotView {
    instrument_id: String,
    lot_id: String,
    closed: bool,
    realized: Fixed,
    accrued_fee: Fixed,
    book: Option<&'static str>,
    intervention: &'static str,
    strategy: String,
    package_version: String,
    scenario_id: String,
    scenario_revision: u32,
    entry_decision_id: String,
    fills: Vec<LotFill>,
}

/// Every lot of `account_id`, replayed per instrument from
/// `execution_lot_events` by the runtime's own ledger rebuild. An instrument
/// whose events do not replay is a defect; its lots are absent, and the
/// ledger is then not whole (`Err` in the second slot names them).
fn ledger(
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
                        })
                        .collect(),
                });
            }
        }
    }
    Ok((lots, failed))
}

/// `fill_id → price` of the account's lot events.
fn fill_prices(conn: &Connection, account_id: &str) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT fill_id, price_raw, price_scale FROM execution_lot_events WHERE account_id = ?1",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((r.get::<_, String>(0)?, read::decimal(r.get(1)?, r.get(2)?)))
    })?;
    rows.collect()
}

/// broker `fill_id → occurred_at_ns` of the account's execd fills (a lot event names the broker fill).
fn fill_times(conn: &Connection, account_id: &str) -> rusqlite::Result<BTreeMap<String, i64>> {
    let mut stmt = conn.prepare(
        "SELECT broker_fill_id, occurred_at_ns FROM fills WHERE account_id = ?1 AND broker_fill_id IS NOT NULL",
    )?;
    let rows = stmt.query_map([account_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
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
fn sessions(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<(Vec<Value>, usize)> {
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
    Ok((out, usize::try_from(total).unwrap_or(0)))
}

fn sessions_block(
    conn: &Connection,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> Result<Value, Refused> {
    let (rows, total) = sessions(conn, account_id, defects).map_err(sql_refused)?;
    let sealed = rows.iter().filter(|r| !r["sealed_at"].is_null()).count();
    Ok(json!({
        "rows": rows,
        "total_count": total,
        "truncated": total > SESSION_CAP,
        "sealed_in_rows": sealed,
    }))
}

// ── ui.runtime_portfolio.v1 ────────────────────────────────────────────────

/// `ui.runtime_portfolio.v1` (자동매매 · 포트폴리오 P1–P6, one market).
pub fn portfolio(config: &super::RuntimeConfig, names: &NameIndex, market: Option<&str>) -> Answer {
    let market = check_market(market)?;
    let opened = open_all(config);
    let found = home(&opened, market)?;
    let mut defects = Vec::new();
    let home = match found {
        Ok(home) => home,
        Err(reason) => {
            return Ok((
                json!({
                    "market": market, "account": null, "account_blank_reason": reason,
                    "allocation": null, "holdings": null, "sessions": null, "attribution": null,
                    "gaps": portfolio_gaps(), "row_defects": [],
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
        json!({"key": key, "amount": amount.text(), "share_bp": share_bp(amount, book)})
    })
    .collect();
    let by_sleeve: Vec<Value> = sleeves
        .iter()
        .map(|(sleeve, (count, cost))| {
            json!({"sleeve": sleeve, "positions": count, "cost_basis": cost.text(), "share_bp": share_bp(*cost, sleeve_total)})
        })
        .collect();
    let allocation = json!({
        "book_at_cost": book.text(),
        "components": components,
        "by_sleeve": by_sleeve,
        "sleeve_cost_total": sleeve_total.text(),
        "sleeves_match_deployed": sleeve_total.same(deployed),
    });
    let holdings: Vec<Value> = positions
        .iter()
        .map(|p| {
            let mut row = position_row(p, &opened.instruments, names);
            if let Value::Object(map) = &mut row {
                map.insert(
                    "share_bp".into(),
                    share_bp(Sum::fixed(p.state.cost_basis()), book),
                );
            }
            row
        })
        .collect();

    // P2: the sealed sessions.
    let sessions = sessions_block(&tx, &account.account_id, &mut defects)?;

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
            "sessions": sessions,
            "attribution": attribution,
            "gaps": portfolio_gaps(),
            "row_defects": defects_json(&defects),
            "blank_reason": null,
        }),
        opened.files,
    ))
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
    let mut rows: Vec<(&str, (usize, usize, Sum, Sum))> = by.into_iter().collect();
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

/// `ui.runtime_review.v1` (자동매매 · 복기·검증 R1–R4, one market).
pub fn review(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    now_us: i64,
) -> Answer {
    let market = check_market(market)?;
    let opened = open_all(config);
    let mut defects = Vec::new();
    let outcomes = outcomes_json(&opened, market, names, now_us, &mut defects)?;
    let found = home(&opened, market)?;
    let home = match found {
        Ok(home) => home,
        Err(reason) => {
            return Ok((
                json!({
                    "market": market, "account_id": null, "currency": null,
                    "closed_trades": null, "closed_trades_total_count": null,
                    "outcomes": outcomes, "shadow_results": null, "shadow_results_blank_reason": reason,
                    "sessions": null, "trials": null,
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
    let (times, times_reason) = match home.execution {
        Some(exec) => (
            fill_times(exec, &account.account_id).map_err(sql_refused)?,
            None,
        ),
        None => (
            BTreeMap::new(),
            Some(format!(
                "{} 를 읽지 못해 체결 시각 없음",
                read::EXECUTION_DB
            )),
        ),
    };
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

    let sessions = sessions_block(&tx, &account.account_id, &mut defects)?;
    let trials = trials_json(&tx, &account.account_id, &mut defects).map_err(sql_refused)?;
    tx.finish().map_err(sql_refused)?;

    let (shadow, shadow_reason) = match home.execution {
        Some(exec) => (
            shadow_json(
                exec,
                &account.account_id,
                &opened.instruments,
                names,
                &mut defects,
            )
            .map_err(sql_refused)?,
            None,
        ),
        None => (
            Value::Null,
            Some(format!("{} 를 읽지 못함", read::EXECUTION_DB)),
        ),
    };

    Ok((
        json!({
            "market": market,
            "account_id": account.account_id,
            "currency": account.currency,
            "closed_trades": closed,
            "closed_trades_total_count": closed_total,
            "outcomes": outcomes,
            "shadow_results": shadow,
            "shadow_results_blank_reason": shadow_reason,
            "sessions": sessions,
            "trials": trials,
            "gaps": review_gaps(),
            "row_defects": defects_json(&defects),
            "blank_reason": null,
        }),
        opened.files,
    ))
}

#[allow(clippy::too_many_arguments)]
fn closed_trade(
    lot: &LotView,
    account: &read::Account,
    states: &BTreeMap<String, Position>,
    prices: &BTreeMap<String, String>,
    times: &BTreeMap<String, i64>,
    times_reason: Option<&str>,
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> (Option<i64>, Value) {
    let position_id = format!("{}:{}", account.account_id, lot.lot_id);
    let symbol = instruments.symbol(&lot.instrument_id);
    let (name, name_reason) = named(names, instruments.market(&lot.instrument_id), symbol);
    let fill_at: Vec<Option<i64>> = lot
        .fills
        .iter()
        .map(|f| times.get(&f.fill_id).copied())
        .collect();
    let opened_at = fill_at.iter().flatten().min().copied();
    let closed_at = fill_at.iter().flatten().max().copied();
    let fills: Vec<Value> = lot
        .fills
        .iter()
        .zip(&fill_at)
        .map(|(f, at)| {
            json!({
                "fill_id": f.fill_id, "side": f.side,
                "qty": read::fixed(f.qty), "price": prices.get(&f.fill_id), "fee": read::fixed(f.fee),
                "at": at_value(*at),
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
    Ok(json!({
        "window_days": read::NO_TRADE_WINDOW_NS / (24 * 3_600 * 1_000_000_000),
        "from_date": dates.first(),
        "to_date": dates.last(),
        "records": records.len(),
        "labeled": labeled,
        "unlabeled": records.len() - labeled,
        "by_reason": by_reason,
        "recent": recent.iter().take(OUTCOME_RECENT).map(|r| no_trade_row(r, &opened.instruments, names)).collect::<Vec<_>>(),
    }))
}

/// The newest `SHADOW_INTENTS` intents of the account with their three arms
/// (`execution_shadow_results`, read through `ShadowTradeResult`).
fn shadow_json(
    conn: &Connection,
    account_id: &str,
    instruments: &InstrumentMap,
    names: &NameIndex,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<Value> {
    let tx = conn.unchecked_transaction()?;
    let total: i64 = tx.query_row(
        "SELECT count(DISTINCT s.intent_id) FROM execution_shadow_results s \
         JOIN execution_intents i ON i.intent_id = s.intent_id WHERE i.account_id = ?1",
        [account_id],
        |r| r.get(0),
    )?;
    let intents: Vec<(
        String,
        String,
        i64,
        Option<String>,
        Option<String>,
        String,
        String,
    )> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT s.intent_id, i.instrument_id, max(s.simulated_at_ns), \
             (SELECT o.side FROM orders o WHERE o.intent_id = s.intent_id ORDER BY o.order_id LIMIT 1), \
             (SELECT w.mode FROM execution_would_submits w WHERE w.intent_id = s.intent_id), \
             max(s.market_path_hash), max(s.payload_hash) \
             FROM execution_shadow_results s JOIN execution_intents i ON i.intent_id = s.intent_id \
             WHERE i.account_id = ?1 GROUP BY s.intent_id, i.instrument_id \
             ORDER BY max(s.simulated_at_ns) DESC, s.intent_id LIMIT {SHADOW_INTENTS}"
        ))?;
        stmt.query_map([account_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut rows = Vec::new();
    for (intent_id, instrument, simulated, side, mode, path_hash, payload_hash) in intents {
        let mut stmt = tx.prepare(
            "SELECT arm, headline, result_json FROM execution_shadow_results WHERE intent_id = ?1 \
             ORDER BY CASE arm WHEN 'IDEAL' THEN 0 WHEN 'REALISTIC' THEN 1 ELSE 2 END",
        )?;
        let arms: Vec<(String, i64, String)> = stmt
            .query_map(params![intent_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut decision: Option<String> = None;
        let mut out = Vec::new();
        for (arm, headline, body) in arms {
            match serde_json::from_str::<ShadowTradeResult>(&body) {
                Ok(result) => {
                    decision.get_or_insert_with(|| result.decision_id().to_string());
                    out.push(json!({
                        "arm": result.arm().code(),
                        "headline": headline == 1,
                        "fill_model_version": result.fill_model_version(),
                        "cost_model_version": result.cost_model_version(),
                        "filled_qty": read::fixed(result.filled_qty()),
                        "avg_fill": result.avg_fill().map(read::fixed),
                        "fees": read::fixed(result.fees()),
                        "pnl": read::fixed(result.pnl()),
                        "mfe": read::fixed(result.mfe()),
                        "mae": read::fixed(result.mae()),
                        "precision_tier": result.precision_tier().code(),
                        "evidence_refs": result.evidence_refs(),
                    }));
                }
                Err(error) => defects.push(Defect {
                    table: "execution_shadow_results",
                    key: format!("{intent_id}/{arm}"),
                    reason: format!("ShadowTradeResult 로 읽을 수 없음 — {error}"),
                }),
            }
        }
        let symbol = instruments.symbol(&instrument);
        let (name, reason) = named(names, instruments.market(&instrument), symbol);
        rows.push(json!({
            "intent_id": intent_id,
            "decision_id": decision,
            "instrument_id": instrument,
            "symbol": symbol,
            "name": name,
            "side": side,
            "mode": mode,
            "simulated_at": at_ns(simulated),
            "market_path_hash": path_hash,
            "payload_hash": payload_hash,
            "arms": out,
            "blank_reason": reason,
        }));
    }
    tx.finish()?;
    let total = usize::try_from(total).unwrap_or(0);
    Ok(json!({"rows": rows, "total_count": total, "truncated": total > SHADOW_INTENTS}))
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
    let trials: Vec<(
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        i64,
        String,
    )> = stmt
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
        rows.push(json!({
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
        }));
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
}
