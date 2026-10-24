//! Account truths the runner-source models used to state as producer gaps
//! (`docs/research/2026-10-08-stage1-readiness.md` §4.4): the risk budget in
//! use, today's realized P&L, and the management (PM/thesis) state of an open
//! position — each read from the ledgers the runtime itself keeps, never a
//! figure the surface invents.
//!
//! | figure | source | arithmetic here |
//! |---|---|---|
//! | `risk_budget` | `position_state` (`PositionState::initial_risk_1r` — the frozen 1R, `total_committed_risk`, `planned_risk`) and `execution_accounts` (cash, reserved, deployed) | sums of one account's amounts; shares in basis points of the planner's capital base, floored |
//! | `today_realized` | `execution_lot_events` replayed by the runtime's own ledger rebuild, one event at a time (`execution::realized_by_fill`), and execd's `fills.occurred_at_ns` | the sum of the realized P&L each of today's SELL fills added |
//! | `thesis` | `position_state.sidecar_json` read as the runner's `ManageMemory`, and the originating candidate's record | none — projection |
//!
//! Capital is per market and per account: every figure is in its account's
//! currency at its account's scale, and nothing here converts a currency.
//!
//! **Risk budget.** `plan/LIVE.md` LIVE-10 fixes open risk on the frozen
//! entry R ("open-risk 집계 현재 스톱 기준 → 진입 동결 R 통일"), so `used` is
//! `Σ initial_risk_1r` over the account's open positions. Beside it, labelled
//! and never summed into it, the kernel's committed risk (filled risk at the
//! stop in force plus the live entry and ladder legs' worst case) and the risk
//! at the stop in force. The denominator is the planner's
//! `AccountSnapshot::capital_base` as the runner published it (lead 46
//! 2026-10-13, `runtime_valuation` ACCOUNT `capital_base`): `cash + reserved +
//! Σ holdings`, each holding at its market value — the newest trade in the
//! regular session, the official close outside it — and a holding never
//! priced at cost, named (`capital_base_at_cost`). Without a publication the
//! figure is the ledger's `cash + reserved + deployed` at cost, said so
//! (`capital_base_basis` `CASH_RESERVED_DEPLOYED_AT_COST` and a reason). The
//! risk shares are of the figure shown. The
//! `STRATEGY.md` §6 heat line (6 % of account capital) is a display-only
//! warning line since STR-22: carried as a reference, never judged here.
//!
//! **Today's realized P&L.** A lot's realized P&L is what `reduce_lot` booked:
//! proceeds less the removed cost, the released share of the entry fee and the
//! exit fee — net of fees, with the KR sell tax inside the venue's one `fee`
//! value (the `tax_split` gap). A SELL fill counts for the market-local date
//! execd recorded it on; a fill execd holds that the runtime's ledger has not
//! applied yet is counted as `unapplied`, never guessed.

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Fixed;
use stock_strategy::lifecycle::CandidateRecordWire;

use super::read::{self, Position, fixed};
use super::{at_ns, at_value, local_date};
use crate::composition::manage::ManageMemory;
use crate::composition::plan::RISK_BUDGETS;
use crate::surface_http::blank;

/// `STRATEGY.md` §6 포트 총 오픈 리스크(heat) 경고선: 6 % of account capital,
/// a display line (STR-22 removed the block).
pub const HEAT_WARNING_BP: i64 = 600;

/// How far back the poll looks for today's SELL fills before the exact
/// market-local date check (two days covers any market's local midnight).
const TODAY_LOOKBACK_NS: i64 = 2 * 24 * 3_600 * 1_000_000_000;

/// An exact amount at a scale (amounts of different scales are summed at the
/// widest).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Amt {
    raw: i128,
    scale: u8,
}

impl Amt {
    fn of(raw: i64, scale: u8) -> Amt {
        Amt {
            raw: i128::from(raw),
            scale,
        }
    }

    fn fixed(value: Fixed) -> Amt {
        Amt::of(value.raw(), value.scale())
    }

    fn at(self, scale: u8) -> Option<i128> {
        self.raw
            .checked_mul(10_i128.checked_pow(u32::from(scale.checked_sub(self.scale)?))?)
    }

    fn add(self, other: Amt) -> Option<Amt> {
        let scale = self.scale.max(other.scale);
        Some(Amt {
            raw: self.at(scale)?.checked_add(other.at(scale)?)?,
            scale,
        })
    }

    fn text(self) -> String {
        super::portfolio::decimal128(self.raw, self.scale)
    }

    /// A decimal string as the runner writes one (`valuation::decimal`):
    /// optional sign, digits, an optional fraction.
    fn parse(text: &str) -> Option<Amt> {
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
        let raw: i128 = format!("{whole}{fraction}").parse().ok()?;
        Some(Amt {
            raw: if negative { -raw } else { raw },
            scale: u8::try_from(fraction.len()).ok()?,
        })
    }
}

/// `part / whole` in basis points, floored; `null` when `whole` is not
/// positive.
fn bp(part: Amt, whole: Amt) -> Value {
    let scale = part.scale.max(whole.scale);
    let (Some(p), Some(w)) = (part.at(scale), whole.at(scale)) else {
        return Value::Null;
    };
    if w <= 0 {
        return Value::Null;
    }
    p.checked_mul(10_000)
        .map(|n| n.div_euclid(w))
        .and_then(|v| i64::try_from(v).ok())
        .map_or(Value::Null, Value::from)
}

fn account_scale(account: &read::Account) -> u8 {
    u8::try_from(account.scale).unwrap_or(0)
}

/// The ledger's `cash + reserved + deployed` at cost: the capital base shown
/// when the runner published none.
fn capital_base(account: &read::Account) -> Option<Amt> {
    let scale = account_scale(account);
    Amt::of(account.cash, scale)
        .add(Amt::of(account.reserved, scale))?
        .add(Amt::of(account.deployed, scale))
}

// ── risk budget ─────────────────────────────────────────────────────────────

/// `risk_budget{…}` of `account` over its open `positions` (any phase but a
/// terminal one; other accounts' rows are ignored).
///
/// `published` is the runner's capital base of the account
/// (`Display::capital_base`): the planner's own figure, at market value.
pub fn risk_budget_json<'p>(
    account: &read::Account,
    positions: impl IntoIterator<Item = &'p Position>,
    published: Option<&Value>,
) -> Value {
    let scale = account_scale(account);
    let zero = Amt::of(0, scale);
    let (mut frozen, mut committed, mut at_stop) = (zero, zero, zero);
    let mut rows = Vec::new();
    let mut without_1r = Vec::new();
    let mut refused = Vec::new();
    let mut overflow = false;
    for p in positions {
        if p.account_id != account.account_id || p.state.phase().is_terminal() {
            continue;
        }
        let state = &p.state;
        let r = state.initial_risk_1r();
        let committed_p = state.total_committed_risk();
        let at_stop_p = state.planned_risk();
        if r.raw() <= 0 {
            without_1r.push(p.position_id.clone());
        } else {
            match frozen.add(Amt::fixed(r)) {
                Some(sum) => frozen = sum,
                None => overflow = true,
            }
        }
        match (&committed_p, &at_stop_p) {
            (Ok(c), Ok(s)) => match (committed.add(Amt::fixed(*c)), at_stop.add(Amt::fixed(*s))) {
                (Some(c), Some(s)) => (committed, at_stop) = (c, s),
                _ => overflow = true,
            },
            _ => refused.push(p.position_id.clone()),
        }
        rows.push(json!({
            "position_id": p.position_id,
            "instrument_id": p.instrument_id,
            "frozen_1r": (r.raw() > 0).then(|| fixed(r)),
            "committed_risk": committed_p.as_ref().ok().map(|m| fixed(*m)),
            "at_stop_risk": at_stop_p.as_ref().ok().map(|m| fixed(*m)),
            "blank_reason": if r.raw() <= 0 {
                Some("이 포지션에는 동결 1R 이 없음(0 이하) — 사용 예산에 넣지 않음".to_string())
            } else {
                committed_p.as_ref().err().or(at_stop_p.as_ref().err()).map(|e| format!("위험 계산을 커널이 거부함 — {e}"))
            },
        }));
    }
    let runner_base = published.and_then(|doc| {
        let value = Amt::parse(doc.get("value")?.as_str()?)?;
        let at_cost: Vec<String> = doc
            .get("at_cost")
            .and_then(Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Some((value, at_cost))
    });
    let (base, basis, at_cost) = match &runner_base {
        Some((value, at_cost)) => (
            Some(*value),
            "CASH_RESERVED_HOLDINGS_AT_MARK",
            Some(at_cost),
        ),
        None => (
            capital_base(account),
            "CASH_RESERVED_DEPLOYED_AT_COST",
            None,
        ),
    };
    let mut reasons = Vec::new();
    match at_cost {
        None => reasons.push(
            "러너가 평가액 기준 자본을 게시하지 않음 — 원장 원가 기준(현금+예약+투입)으로 표시"
                .to_string(),
        ),
        Some(names) if !names.is_empty() => reasons.push(format!(
            "가격을 받은 적 없는 보유 {}개는 원가로 셈 — {}",
            names.len(),
            names.join(", ")
        )),
        Some(_) => {}
    }
    if !without_1r.is_empty() {
        reasons.push(format!(
            "동결 1R 없는 포지션 {}개는 합계에서 뺌",
            without_1r.len()
        ));
    }
    if !refused.is_empty() {
        reasons.push(format!(
            "커널이 위험 계산을 거부한 포지션 {}개 — 약정·손절 기준 위험 합계를 싣지 않음",
            refused.len()
        ));
    }
    if overflow {
        reasons.push("금액 합계가 정수 범위를 넘음".to_string());
    }
    if base.is_none_or(|b| b.raw <= 0) {
        reasons.push("자본 기준이 0 이하라 비율을 낼 수 없음".to_string());
    }
    let positions = rows.len();
    if positions == 0 {
        reasons.push("열린 포지션 없음 — 사용 중인 위험 0".to_string());
    }
    let sums_ok = refused.is_empty() && !overflow;
    let ratio = |part: Amt| base.map_or(Value::Null, |b| bp(part, b));
    // The account-level reference is the flat policy's rate (`RISK_BUDGETS`): an account's
    // budget has no package, so no pair, to read a setup-type rate on (`plan::risk_rate_ppm`
    // needs both). A package on `SETUP_TYPE_RISK_TIERS_V1` sizes each entry on its pair's type —
    // `per_name_1r_policies` names both policies, and an entry's actual 1R is its frozen 1R
    // (`by_position[].frozen_1r`).
    let (per_name_id, per_name_bp) = RISK_BUDGETS[0];
    json!({
        "currency": account.currency,
        "basis": "FROZEN_INITIAL_1R",
        "positions": positions,
        "positions_without_1r": without_1r.len(),
        "used": (!overflow).then(|| frozen.text()),
        "used_bp": if overflow { Value::Null } else { ratio(frozen) },
        "committed_risk": sums_ok.then(|| committed.text()),
        "committed_risk_bp": if sums_ok { ratio(committed) } else { Value::Null },
        "at_stop_risk": sums_ok.then(|| at_stop.text()),
        "at_stop_risk_bp": if sums_ok { ratio(at_stop) } else { Value::Null },
        "capital_base": base.map(Amt::text),
        "capital_base_basis": basis,
        "capital_base_at_cost": at_cost,
        "reference": {
            "per_name_1r_bp": per_name_bp,
            "per_name_1r_rule": per_name_id,
            "per_name_1r_basis": "FLAT_POLICY_RATE",
            "per_name_1r_policies": crate::surface_http::symbol_plan::known_risk_policies(),
            "heat_warning_bp": HEAT_WARNING_BP,
            "heat_warning_use": "DISPLAY_ONLY",
            "source": "STRATEGY.md §6 종목당 1R 0.5%(평평한 1R 정책의 비율 — 셋업 유형별 1R 정책 패키지는 진입마다 셋업 유형의 기준과 등급으로 정하고 그 실제는 포지션별 동결 1R) · 포트 총 오픈 리스크 경고선 6%(차단 없음, STR-22)",
        },
        "by_position": rows,
        "blank_reason": super::join(&reasons),
    })
}

// ── today's realized P&L ────────────────────────────────────────────────────

/// `today_realized{…}` of every account of a deployment, by account id — read
/// once per poll from the runtime's ledger and execd's fills.
pub fn today_realized(
    runtime: &Connection,
    execution: Option<&Connection>,
    execution_reason: Option<&str>,
    accounts: &[read::Account],
    now_ns: i64,
) -> BTreeMap<String, Value> {
    accounts
        .iter()
        .map(|account| {
            let value = today_of(runtime, execution, execution_reason, account, now_ns);
            (account.account_id.clone(), value)
        })
        .collect()
}

fn today_of(
    runtime: &Connection,
    execution: Option<&Connection>,
    execution_reason: Option<&str>,
    account: &read::Account,
    now_ns: i64,
) -> Value {
    let date = local_date(&account.market, now_ns);
    let blank = |reason: String| {
        json!({
            "date": date, "currency": account.currency, "amount": null, "sells": null,
            "unapplied": null, "basis": "LOT_LEDGER_REDUCE_NET_OF_FEES",
            "fee_basis": "FEE_INCLUDES_TAX", "blank_reason": reason,
        })
    };
    let Some(date_text) = date.clone() else {
        return blank(format!(
            "시장 {} 의 현지 날짜를 정할 수 없음",
            account.market
        ));
    };
    let Some(exec) = execution else {
        return blank(format!(
            "{} — 체결 시각을 몰라 오늘 몫을 가를 수 없음",
            execution_reason.unwrap_or("execution.sqlite 을 읽지 못함")
        ));
    };
    // Today's SELL fills execd recorded for the account, by instrument.
    let sells: Result<Vec<(Option<String>, String)>, rusqlite::Error> = (|| {
        let mut stmt = exec.prepare(
            "SELECT broker_fill_id, instrument_id, occurred_at_ns FROM fills \
             WHERE account_id = ?1 AND side = 'SELL' AND occurred_at_ns >= ?2 \
             ORDER BY occurred_at_ns, fill_id",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![account.account_id, now_ns.saturating_sub(TODAY_LOOKBACK_NS)],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (fill, instrument, at) = row?;
            if local_date(&account.market, at).as_deref() == Some(date_text.as_str()) {
                out.push((fill, instrument));
            }
        }
        Ok(out)
    })();
    let sells = match sells {
        Ok(sells) => sells,
        Err(error) => return blank(format!("execution.sqlite fills 읽기 실패 — {error}")),
    };
    let mut by_instrument: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
    for (fill, instrument) in sells {
        by_instrument.entry(instrument).or_default().push(fill);
    }
    let mut total = Amt::of(0, account_scale(account));
    let (mut applied, mut unapplied) = (0_usize, 0_usize);
    for (instrument, fills) in by_instrument {
        let replay = InstrumentId::new(instrument.clone())
            .map_err(|error| error.to_string())
            .and_then(|id| {
                crate::execution::realized_by_fill(runtime, &account.account_id, &id)
                    .map_err(|error| error.to_string())
            });
        let events = match replay {
            Ok(events) => events,
            Err(reason) => {
                return blank(format!(
                    "{instrument} 의 로트 원장을 다시 세울 수 없음 — {reason}"
                ));
            }
        };
        let deltas: BTreeMap<&str, Amt> = events
            .iter()
            .map(|e| {
                (
                    e.fill_id.as_str(),
                    Amt {
                        raw: e.realized,
                        scale: e.scale,
                    },
                )
            })
            .collect();
        for fill in fills {
            match fill.as_deref().and_then(|f| deltas.get(f)) {
                Some(delta) => {
                    applied += 1;
                    match total.add(*delta) {
                        Some(sum) => total = sum,
                        None => return blank("금액 합계가 정수 범위를 넘음".to_string()),
                    }
                }
                None => unapplied += 1,
            }
        }
    }
    json!({
        "date": date_text,
        "currency": account.currency,
        "amount": total.text(),
        "sells": applied,
        "unapplied": unapplied,
        "basis": "LOT_LEDGER_REDUCE_NET_OF_FEES",
        "fee_basis": "FEE_INCLUDES_TAX",
        "blank_reason": (unapplied > 0).then(|| format!(
            "execd 가 기록한 오늘 매도 체결 {unapplied}건이 아직 러너 로트 원장에 반영되지 않아 합계에서 빠짐"
        )),
    })
}

// ── PM / thesis state ───────────────────────────────────────────────────────

/// Why a blank of the runner's management memory (`ManageMemory`, the `position_state` sidecar)
/// is blank, from what the record means (SB-52): the lot's thesis block ([`thesis_json`]) and the
/// raw record the position row publishes (`sidecar`) give the same sentence. `held` = the lot
/// holds shares.
pub(crate) fn memory_blank(key: &str, held: bool) -> Value {
    let sidecar = "runtime.sqlite position_state sidecar_json";
    match key {
        "bars_held" => blank::not_ready(
            "보유 세션 관측 전 — 진입 뒤 첫 세션을 아직 세지 않음",
            Some(0),
            Some(1),
            "세션",
        ),
        "entry_date" | "high_water" if !held => {
            blank::not_applicable("체결 전 — 진입 거래일·진입 뒤 고점 기록 없음")
        }
        "entry_date" => blank::unjudgeable(
            "진입 시각의 거래일을 시장 달력에서 찾지 못함",
            "시장 달력(세션 일정)",
            "날짜 없음",
        ),
        "high_water" => {
            blank::not_ready("진입 체결 뒤 읽은 봉 없음 — 고점 기록 전", None, None, "")
        }
        "atr_at_entry" => blank::not_applicable("러너가 진입 때 일봉 ATR 을 얼리지 않음"),
        "target_at_entry" => {
            blank::not_applicable("러너가 진입 때 목표가를 얼리지 않음 — 목표 없는 시나리오")
        }
        "entry_structure_lo" => {
            blank::not_applicable("이 로트는 진입 때 구조 무효선 X 를 얼리지 않음")
        }
        "risk_anchor" => blank::not_applicable("불타기 전 — 관리 R 을 다시 잡은 손절 없음"),
        "x_confirm" => blank::not_applicable(
            "X 종가 확인 기록 없음 — 첫 종가 판정 전이거나 X 종가 확인(SWING_PM_V3)을 쓰지 않는 로트",
        ),
        "x_not_ready" => blank::not_applicable("판정 시각에 읽을 체결가가 없었던 미장 거래일 없음"),
        "x_exit" => blank::not_applicable("EXIT_BY_AVG 결정 없음"),
        "ladder_horizon" => blank::not_applicable(
            "사다리 Horizon 없음 — 사다리 없는 로트이거나 Horizon 을 얼리는 SWING_PM_V3 스타터 로트가 아님",
        ),
        "rearm_off" => blank::not_applicable(
            "재무장 종료 기록 없음 — 사다리 없는 로트이거나 재무장이 아직 끝나지 않음",
        ),
        "ca_suspect_since" => blank::not_applicable("반영 안 된 기업행동 의심 없음"),
        // The raw record's own cells (`composition::manage`, where each is set).
        "first_fill_ns" => {
            blank::not_applicable("진입 주문이 아직 체결되지 않음 — 첫 체결 시각 없음")
        }
        "last_session" => {
            blank::not_applicable("보유 중 관측한 세션 없음 — 진입 뒤 세션을 아직 세지 않음")
        }
        "last_bar_end_ns" => blank::not_applicable("체결 뒤 관리가 판정한 봉 없음"),
        "last_mutation_link" => {
            blank::not_applicable("로트에 체결을 적용한 변경 기록(PositionMutation 링크) 없음")
        }
        "last_hold" => blank::not_applicable("지금 걸린 보류 없음 — 보류가 끝나면 기록을 지움"),
        "backoff" => blank::not_applicable("보호 재발행 대기(backoff) 중 아님"),
        other => blank::unjudgeable(
            format!("러너 관리 기록에 {other} 값이 없음"),
            sidecar,
            "값 없음",
        ),
    }
}

/// `thesis{…}` of an open position: what the runner's management memory
/// (`ManageMemory`, the `position_state` sidecar) and the originating
/// candidate's record say now. `candidate` is the record found for the
/// memory's candidate id (`Err` = why it could not be read, `None` = not in
/// what was read). The phase, stops, kill and protection deadline are on the
/// position row itself.
pub fn thesis_json(
    position: &Position,
    candidate: impl FnOnce(&str) -> Option<Result<CandidateRecordWire, String>>,
) -> Value {
    let memory = match serde_json::from_value::<ManageMemory>(position.sidecar.clone()) {
        Ok(memory) => memory,
        Err(error) => {
            return json!({
                "memory": null,
                "scenario": null,
                "basis": "MANAGE_MEMORY",
                "blank_reason": format!("러너 관리 기록(sidecar)을 ManageMemory 로 읽을 수 없음 — {error}"),
            });
        }
    };
    let price = |p: Option<Fixed>| p.map(fixed);
    let sidecar = "runtime.sqlite position_state sidecar_json";
    let held = position.state.qty().raw() > 0;
    let x_confirm = memory.x_confirm().map(|x| {
        let mut confirm = json!({
            "date": x.date.format("%Y-%m-%d").to_string(),
            "closes_before": x.closes_before,
            "broken": x.broken,
            "price": price(x.price),
            "actual_close": price(x.actual_close),
        });
        blank::reason_nulls(&mut confirm, |key| match key {
            "price" => blank::not_applicable(
                "읽은 체결가 칸이 생기기 전에 쓴 판정 기록 — 판정이 읽은 체결가 없음",
            ),
            "actual_close" => blank::not_ready(
                "판정한 날의 일봉이 아직 완료되지 않음 — 실제 종가 대조 전",
                None,
                None,
                "",
            ),
            other => blank::unjudgeable(
                format!("X 종가 확인 기록에 {other} 값이 없음"),
                sidecar,
                "값 없음",
            ),
        });
        confirm
    });
    let focus: Vec<Value> = memory
        .focus()
        .iter()
        .map(|f| {
            let mut mark =
                json!({"kind": f.kind.code(), "level": fixed(f.level), "since": at_ns(f.since_ns)});
            blank::reason_nulls(&mut mark, |_| {
                blank::unjudgeable(
                    "집중관찰 진입 시각(ns)을 RFC 3339 로 쓸 수 없음",
                    sidecar,
                    "범위 밖",
                )
            });
            mark
        })
        .collect();
    let mut memory_json = json!({
        "stage": memory.stage().code(),
        "starter": memory.is_starter(),
        "sessions_seen": memory.sessions_seen(),
        "bars_held": memory.bars_held(),
        "entry_date": memory.entry_date().map(|d| d.format("%Y-%m-%d").to_string()),
        "high_water": price(memory.high_water()),
        "atr_at_entry": price(memory.atr_at_entry()),
        "target_at_entry": price(memory.target_at_entry()),
        "entry_structure_lo": price(memory.entry_structure_lo()),
        "below_streak": memory.below_streak(),
        "risk_anchor": price(memory.risk_anchor()),
        "focus": focus,
        "x_confirm": x_confirm,
        "x_not_ready": memory.x_not_ready().map(|d| d.format("%Y-%m-%d").to_string()),
        "x_exit": memory.x_exit().map(|c| c.code()),
        "ladder_wait_sessions": memory.ladder_wait_sessions(),
        // §4-1 재무장: the legs' sent days and cancelled ends, the Horizon they live
        // before, and why re-arming is over (the sidecar's own codes).
        "ladder_legs": memory
            .ladder_legs()
            .into_iter()
            .map(|(intent, sent, ended)| {
                let mut leg = json!({
                    "intent_id": intent,
                    "sent_on": sent.format("%Y-%m-%d").to_string(),
                    "ended_at": at_value(ended),
                });
                blank::reason_nulls(&mut leg, |_| match ended {
                    None => blank::not_applicable(
                        "이 leg 주문이 취소로 끝난 기록 없음 — 대기 중이거나 체결됨",
                    ),
                    Some(_) => blank::unjudgeable(
                        "leg 주문이 끝난 시각(ns)을 RFC 3339 로 쓸 수 없음",
                        sidecar,
                        "범위 밖",
                    ),
                });
                leg
            })
            .collect::<Vec<_>>(),
        "ladder_horizon": at_value(memory.ladder_horizon_ns()),
        "rearm_off": memory.rearm_off(),
        // LIVE-12: a refused capital action, and the suspicion of one not taken.
        "ca_refused": memory.ca_refused(),
        "ca_suspect_since": at_value(memory.ca_suspect_since_ns()),
        "working_exits": memory.working_exits(),
        "contradicted": memory.contradicted(),
    });
    // SB-52: why each blank of the runner's record is blank, from what the record means.
    blank::reason_nulls(&mut memory_json, |key| memory_blank(key, held));
    let candidate_id = memory.candidate_id().as_str().to_string();
    let pinned = position.state.pin().originating_scenario_revision();
    let scenario = match candidate(&candidate_id) {
        Some(Ok(record)) => {
            let current = record.scenario.as_ref().map(|s| s.revision());
            let ended = record.terminal.is_some();
            let mut scenario = json!({
                "candidate_id": candidate_id,
                "state": record.state.code(),
                "entry_state": record.entry.map(|e| e.code()),
                "terminal_reason": record.terminal.map(|t| t.reason.code()),
                "ended_at": at_value(record.terminal.map(|t| t.at_ns)),
                "scenario_revision": current,
                "pinned_revision": pinned,
                "blank_reason": null,
            });
            blank::reason_nulls(&mut scenario, |key| match key {
                "entry_state" => blank::not_applicable("후보 기록에 진입 상태 없음"),
                "terminal_reason" | "ended_at" if !ended => {
                    blank::not_applicable("후보가 종결되지 않음")
                }
                "ended_at" => blank::unjudgeable(
                    "후보 종결 시각(ns)을 RFC 3339 로 쓸 수 없음",
                    "runtime.sqlite candidate_record",
                    "범위 밖",
                ),
                "scenario_revision" => blank::not_applicable("후보 기록에 시나리오 없음"),
                other => blank::unjudgeable(
                    format!("후보 기록에 {other} 값이 없음"),
                    "runtime.sqlite candidate_record",
                    "값 없음",
                ),
            });
            scenario
        }
        found => json!({
            "candidate_id": candidate_id,
            "state": null, "entry_state": null, "terminal_reason": null, "ended_at": null,
            "scenario_revision": null,
            "pinned_revision": pinned,
            "blank_reason": match found {
                Some(Err(reason)) => reason,
                _ => "이 포지션을 연 후보 기록이 읽은 범위에 없음".to_string(),
            },
        }),
    };
    json!({
        "memory": memory_json,
        "scenario": scenario,
        "basis": "MANAGE_MEMORY",
        "blank_reason": null,
    })
}
