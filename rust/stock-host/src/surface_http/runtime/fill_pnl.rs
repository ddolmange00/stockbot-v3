//! What the runner's own ledger states of each fill the account answer carries (정민님
//! 2026-10-27: "체결 기록이 매도했으면 얼마 수익인지 아니면 손실인지 금액이랑 손익률 퍼센트"):
//! a SELL fill's realized P&L and its rate, and — where the ledger restated a fill — the price
//! and fee it now holds beside execd's original. Read once per poll, beside the fills
//! (`super::read_deployment`); nothing here is computed but from the ledger's own figures.
//!
//! | cell | source | arithmetic here |
//! |---|---|---|
//! | `realized` | `runtime.sqlite` `execution_lot_events` replayed by the ledger's own rebuild one event at a time (`execution::realized_by_fill`), the fill matched by execd's `fills.broker_fill_id` | what the sell added to the realized P&L (`reduce_lot`: proceeds − the cost basis removed − the entry fee released with the shares − the exit fee) plus what later `LOT_FEE` restatements of that sell's fee moved it; at the lots' money scale |
//! | `realized_basis` | the same replay: the decrease of `Σ cost_basis + entry_fee_basis` over the instrument's lots when the sell applied | none |
//! | `realized_pct` | `realized` and `realized_basis` | `realized ÷ realized_basis × 100`, two places, half away from zero |
//! | `outcome` | `realized` and `realized_basis` | [`SaleOutcome::of`] under the market's [`breakeven_band_bp`] |
//! | `outcome_band_pct` | [`breakeven_band_bp`] of the answer's market | the band in percent, two places |
//! | `price`, `fee` | execd's `fills` row, unless `runtime.sqlite` `execution_restatements` restated the fill: the latest `FILL_PRICE` row's price, execd's fee plus every `LOT_FEE` row's change for the fill | `fee + Σ (after − before)` |
//! | `restated` | those rows: execd's original price and fee, what changed, the latest row's `source` and instants | none |
//!
//! The rate is of what the closed shares cost as the ledger carried them — their cost basis and
//! the entry fee still on them — so a sell at its own entry price after fees reads below zero.
//! A BUY realizes nothing (`NOT_APPLICABLE`). A sell the ledger cannot answer — no broker fill
//! id, no lot event for it (not yet applied, or a fill execd holds unattributed), the replay
//! refused, the runtime file unread — is blank with why, never 0.
//!
//! A sell's `outcome` (익절 · 본절 · 손절) is what the sale came to, never why it was sent: a
//! protective stop the runner raised to the average or above sells at 본절 or 익절, not 손절. A
//! sell without a realized figure has no outcome, with the same reason — never 손절 by default.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_strategy::playbook::pm::round_trip_cost_bps;

use super::{at_ns, portfolio::decimal128, read};
use crate::surface_http::blank;

const LOTS: &str = "runtime.sqlite execution_lot_events";
const RESTATEMENTS: &str = "runtime.sqlite execution_restatements";

/// The fill-slippage margin of the break-even band, bp of the closed cost: what a stop sell at the
/// average or at the runner's true break-even (the average plus the round trip,
/// `composition::manage::judge::lot` `true_breakeven_line`) can fill away from its line.
pub const SALE_SLIPPAGE_BP: u32 = 20;

/// The break-even band (본절 폭) of `market`, bp of what the sold shares cost: the market's round
/// trip ([`round_trip_cost_bps`] — KR 30 · US 60, the table the runner's true break-even stands on)
/// plus [`SALE_SLIPPAGE_BP`] — KR 50 · US 80. Net of fees, a sale at the average reads about
/// −round trip and a sale at the true break-even about 0: both lie inside, while a TP1 sits well
/// above it (정민님 2026-11-03: "tp1근처면 익절 평단 근처면 본절").
pub const fn breakeven_band_bp(market: MarketId) -> u32 {
    round_trip_cost_bps(market) + SALE_SLIPPAGE_BP
}

/// What a sale came to (정민님 2026-11-03: "판매했는데 평단보다 위면 익절이지 지금은 본절도 손절로
/// 뜬다 매도 내역에서. tp1근처면 익절 평단 근처면 본절 이렇게 가야지"): its realized P&L net of fees
/// and taxes against the cost of the shares it closed (their cost basis with the entry fee still on
/// them), outside or inside ± the market's [`breakeven_band_bp`]. The desk shows it as a sell's
/// main word; the order's purpose (protective stop, TP1 line, trail) stays its mechanism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaleOutcome {
    /// 익절 — realized above `+band × cost`.
    TakeProfit,
    /// 본절 — realized within `± band × cost`, both edges included.
    Breakeven,
    /// 손절 — realized below `−band × cost`.
    StopLoss,
}

impl SaleOutcome {
    /// The wire code.
    pub const fn code(self) -> &'static str {
        match self {
            SaleOutcome::TakeProfit => "TAKE_PROFIT",
            SaleOutcome::Breakeven => "BREAKEVEN",
            SaleOutcome::StopLoss => "STOP_LOSS",
        }
    }

    /// `realized` against `basis` (one scale) under a band of `band_bp`. A basis ≤ 0 — no cost the
    /// ledger carried — has a band of 0: the sign decides. The products saturate, which lies far
    /// beyond any money a ledger holds.
    pub fn of(realized: i128, basis: i128, band_bp: u32) -> SaleOutcome {
        let edge = basis.max(0).saturating_mul(i128::from(band_bp));
        let scaled = realized.saturating_mul(10_000);
        if scaled > edge {
            SaleOutcome::TakeProfit
        } else if scaled < -edge {
            SaleOutcome::StopLoss
        } else {
            SaleOutcome::Breakeven
        }
    }
}

/// What one sell added, from the ledger's replay ([`crate::execution::realized_by_fill`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Realized {
    sell: bool,
    /// Realized P&L, including later restatements of the sell's fee.
    amount: i128,
    basis: i128,
    scale: u8,
}

/// The restatements of one fill.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Restated {
    /// The latest `FILL_PRICE` row's price `(raw, scale)`.
    price: Option<(i64, u8)>,
    /// `Σ (after − before)` of the fill's `LOT_FEE` rows, at the widest of their scales.
    fee_delta: Option<(i128, u8)>,
    /// The latest row's.
    source: String,
    observed_at_ns: i64,
    applied_at_ns: i64,
}

/// One poll's ledger figures for the fills it read, keyed by `(account, broker fill id)`.
#[derive(Clone, Debug, Default)]
pub struct FillLedger {
    /// Why `runtime.sqlite` was not read; every sell's reason.
    unread: Option<String>,
    realized: BTreeMap<(String, String), Realized>,
    /// `(account, instrument)` → why its replay failed.
    refused: BTreeMap<(String, String), String>,
    restated: BTreeMap<(String, String), Restated>,
    /// `account` → why its restatements did not read.
    restated_refused: BTreeMap<String, String>,
}

impl FillLedger {
    /// No ledger: `why` the runtime file was not read.
    pub fn unread(why: impl Into<String>) -> FillLedger {
        FillLedger {
            unread: Some(why.into()),
            ..FillLedger::default()
        }
    }

    /// Reads the ledger's figures for `fills`, the first `per_account` of each account (the
    /// fills an account answer carries): one restatement query per account and one replay per
    /// `(account, instrument)` with a SELL among them.
    pub fn read(runtime: &Connection, fills: &[read::Fill], per_account: usize) -> FillLedger {
        let mut out = FillLedger::default();
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        let mut wanted: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
        let mut accounts: BTreeSet<&str> = BTreeSet::new();
        for fill in fills {
            let count = seen.entry(fill.account_id.as_str()).or_default();
            if *count >= per_account {
                continue;
            }
            *count += 1;
            accounts.insert(fill.account_id.as_str());
            if fill.side == "SELL"
                && let Some(id) = &fill.broker_fill_id
            {
                wanted
                    .entry((fill.account_id.clone(), fill.instrument_id.clone()))
                    .or_default()
                    .insert(id.clone());
            }
        }
        for account in accounts {
            match restatements(runtime, account) {
                Ok(rows) => {
                    for (fill, restated) in rows {
                        out.restated.insert((account.to_string(), fill), restated);
                    }
                }
                Err(error) => {
                    out.restated_refused
                        .insert(account.to_string(), error.to_string());
                }
            }
        }
        for ((account, instrument), ids) in wanted {
            let replay = InstrumentId::new(instrument.clone())
                .map_err(|error| error.to_string())
                .and_then(|id| {
                    crate::execution::realized_by_fill(runtime, &account, &id)
                        .map_err(|error| error.to_string())
                });
            match replay {
                Ok(rows) => {
                    for row in rows.into_iter().filter(|row| ids.contains(&row.fill_id)) {
                        out.realized.insert(
                            (account.clone(), row.fill_id),
                            Realized {
                                sell: row.sell,
                                amount: row.realized + row.restated,
                                basis: row.basis,
                                scale: row.scale,
                            },
                        );
                    }
                }
                Err(reason) => {
                    out.refused.insert((account, instrument), reason);
                }
            }
        }
        out
    }

    /// Puts the ledger's cells on `row`, `fill`'s row as `super::fill_row` built it: `price`
    /// and `fee` the ledger's where it restated them, `restated`, `realized`, `realized_pct`,
    /// `realized_basis`, `outcome` and `outcome_band_pct` under `market`'s band, and the reason
    /// beside each blank.
    pub fn put(&self, row: &mut Value, fill: &read::Fill, market: &str) {
        let Value::Object(map) = row else {
            return;
        };
        let key = fill
            .broker_fill_id
            .as_ref()
            .map(|id| (fill.account_id.clone(), id.clone()));
        // Restated price and fee.
        let restated = key.as_ref().and_then(|key| self.restated.get(key));
        match restated {
            Some(restated) => {
                let mut changed = Vec::new();
                if let Some((raw, scale)) = restated.price {
                    map.insert("price".into(), json!(read::decimal(raw, i64::from(scale))));
                    changed.push("체결가");
                }
                if let Some(fee) = restated
                    .fee_delta
                    .and_then(|(delta, scale)| add_decimal(&fill.fee, delta, scale))
                {
                    map.insert("fee".into(), json!(fee));
                    changed.push("수수료");
                }
                map.insert(
                    "restated".into(),
                    json!({
                        "price": fill.price,
                        "fee": fill.fee,
                        "reason": format!("증권사 기록으로 {} 정정", changed.join(" · ")),
                        "source": restated.source,
                        "observed_at": at_ns(restated.observed_at_ns),
                        "applied_at": at_ns(restated.applied_at_ns),
                    }),
                );
            }
            None => {
                map.insert("restated".into(), Value::Null);
                let why = match self.restated_refused.get(&fill.account_id) {
                    Some(error) => blank::error(
                        "러너 원장의 정정 기록을 읽지 못함 — 집행 장부의 체결가 · 수수료 그대로",
                        RESTATEMENTS,
                        error,
                        None,
                    ),
                    None if self.unread.is_some() => blank::unjudgeable(
                        "러너 원장을 읽지 못해 정정 여부를 확인하지 못함 — 집행 장부의 체결가 · 수수료 그대로",
                        RESTATEMENTS,
                        "읽지 못함",
                    ),
                    None => {
                        blank::not_applicable("정정 기록 없음 — 집행 장부의 체결가 · 수수료 그대로")
                    }
                };
                map.insert("restated_blank_reason".into(), why);
            }
        }
        // Realized P&L, and what the sale came to under the market's band.
        let realized = self.realized_of(fill, key.as_ref());
        let band = MarketId::from_code(market).map(breakeven_band_bp);
        match realized {
            Ok(realized) => {
                match band {
                    Ok(band) => {
                        let outcome = SaleOutcome::of(realized.amount, realized.basis, band);
                        map.insert("outcome".into(), json!(outcome.code()));
                        map.insert(
                            "outcome_band_pct".into(),
                            json!(decimal128(i128::from(band), 2)),
                        );
                    }
                    Err(_) => {
                        let why = blank::unjudgeable(
                            format!(
                                "시장 {market} 의 본절 폭이 없음 — 익절 · 본절 · 손절을 가르지 못함"
                            ),
                            "stock-strategy playbook::pm round_trip_cost_bps",
                            "시장 코드가 KR · US 가 아님",
                        );
                        for cell in ["outcome", "outcome_band_pct"] {
                            map.insert(cell.into(), Value::Null);
                            map.insert(format!("{cell}_blank_reason"), why.clone());
                        }
                    }
                }
                map.insert(
                    "realized".into(),
                    json!(decimal128(realized.amount, realized.scale)),
                );
                map.insert(
                    "realized_basis".into(),
                    json!(decimal128(realized.basis, realized.scale)),
                );
                match pct(realized.amount, realized.basis) {
                    Some(rate) => {
                        map.insert("realized_pct".into(), json!(rate));
                    }
                    None => {
                        map.insert("realized_pct".into(), Value::Null);
                        map.insert(
                            "realized_pct_blank_reason".into(),
                            blank::unjudgeable(
                                "닫은 주식의 원가가 0 — 손익률을 낼 수 없음",
                                LOTS,
                                "원가 0",
                            ),
                        );
                    }
                }
            }
            Err(why) => {
                // No realized figure, no outcome — with the same reason, never 손절 by default.
                for cell in [
                    "realized",
                    "realized_pct",
                    "realized_basis",
                    "outcome",
                    "outcome_band_pct",
                ] {
                    map.insert(cell.into(), Value::Null);
                    map.insert(format!("{cell}_blank_reason"), why.clone());
                }
            }
        }
    }

    /// The sell's realized figures, or why there are none.
    fn realized_of(
        &self,
        fill: &read::Fill,
        key: Option<&(String, String)>,
    ) -> Result<&Realized, Value> {
        if fill.side != "SELL" {
            return Err(blank::not_applicable(
                "매수 체결 — 실현손익은 매도 체결에만 있음",
            ));
        }
        if let Some(why) = &self.unread {
            return Err(blank::unjudgeable(
                format!("러너 원장을 읽지 못해 실현손익을 계산하지 못함 — {why}"),
                LOTS,
                "읽지 못함",
            ));
        }
        let Some(key) = key else {
            return Err(blank::unjudgeable(
                "증권사 체결 번호가 없는 체결 — 러너 로트 원장의 체결과 잇지 못함",
                "execution.sqlite fills broker_fill_id",
                "값 없음",
            ));
        };
        if let Some(error) = self
            .refused
            .get(&(fill.account_id.clone(), fill.instrument_id.clone()))
        {
            return Err(blank::error(
                format!(
                    "{} 의 로트 원장을 다시 세우지 못함 — 실현손익 계산 불가",
                    fill.instrument_id
                ),
                LOTS,
                error,
                None,
            ));
        }
        match self.realized.get(key) {
            Some(realized) if realized.sell => Ok(realized),
            Some(_) => Err(blank::unjudgeable(
                "러너 로트 원장은 이 체결을 매도로 반영하지 않음 — 실현손익 없음",
                LOTS,
                "매도 아님",
            )),
            None if fill.attribution != "ORDER_ID" => Err(blank::unjudgeable(
                "주문에 귀속되지 않은 체결 — 러너 로트 원장에 반영되지 않아 실현손익 없음",
                "execution.sqlite fills attribution",
                &fill.attribution,
            )),
            None => Err(blank::unjudgeable(
                "러너 로트 원장에 아직 반영되지 않은 체결 — 실현손익 계산 전",
                LOTS,
                "행 없음",
            )),
        }
    }
}

/// `realized ÷ basis × 100` at two places, half away from zero; `None` for a basis ≤ 0.
pub(super) fn pct(realized: i128, basis: i128) -> Option<String> {
    if basis <= 0 {
        return None;
    }
    let scaled = realized.checked_abs()?.checked_mul(20_000)?;
    let hundredths = (scaled / basis).checked_add(1)? / 2;
    Some(decimal128(
        if realized < 0 {
            -hundredths
        } else {
            hundredths
        },
        2,
    ))
}

/// `text` (a decimal execd wrote) plus `delta` at `scale`, at the wider of the two scales;
/// `None` when `text` is not a plain decimal.
fn add_decimal(text: &str, delta: i128, scale: u8) -> Option<String> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, text),
    };
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let own = u8::try_from(fraction.len()).ok()?;
    let raw: i128 = format!("{whole}{fraction}").parse().ok()?;
    let raw = if negative { -raw } else { raw };
    let wide = own.max(scale);
    let at = |raw: i128, from: u8| raw.checked_mul(10_i128.checked_pow(u32::from(wide - from))?);
    Some(decimal128(
        at(raw, own)?.checked_add(at(delta, scale)?)?,
        wide,
    ))
}

/// `account`'s `FILL_PRICE` and `LOT_FEE` rows by fill id (none for a file without the table).
fn restatements(
    runtime: &Connection,
    account: &str,
) -> rusqlite::Result<BTreeMap<String, Restated>> {
    let mut out: BTreeMap<String, Restated> = BTreeMap::new();
    let exists: i64 = runtime.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='execution_restatements'",
        [],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(out);
    }
    let mut stmt = runtime.prepare(
        "SELECT fill_id, kind, before_raw, after_raw, scale, observed_at_ns, applied_at_ns, \
                source FROM execution_restatements \
         WHERE account_id = ?1 AND kind IN ('FILL_PRICE', 'LOT_FEE') AND fill_id IS NOT NULL \
         ORDER BY restatement_seq",
    )?;
    let rows = stmt.query_map([account], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, u8>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, String>(7)?,
        ))
    })?;
    for row in rows {
        let (fill, kind, before, after, scale, observed_at_ns, applied_at_ns, source) = row?;
        let entry = out.entry(fill).or_default();
        if kind == "FILL_PRICE" {
            entry.price = Some((after, scale));
        } else {
            let (sum, at) = entry.fee_delta.unwrap_or((0, scale));
            let wide = at.max(scale);
            let widen = |raw: i128, from: u8| raw * 10_i128.pow(u32::from(wide - from));
            entry.fee_delta = Some((
                widen(sum, at) + widen(i128::from(after) - i128::from(before), scale),
                wide,
            ));
        }
        entry.source = source;
        entry.observed_at_ns = observed_at_ns;
        entry.applied_at_ns = applied_at_ns;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_is_of_the_closed_cost_half_away_from_zero() {
        // 370 on 4,020 = 9.2039…%; −285 on 6,030 = −4.7263…%.
        assert_eq!(pct(370, 4_020).as_deref(), Some("9.20"));
        assert_eq!(pct(-285, 6_030).as_deref(), Some("-4.73"));
        // Exactly half a hundredth rounds away from zero: 1 on 2,000 = 0.05 %.
        assert_eq!(pct(1, 2_000).as_deref(), Some("0.05"));
        // Less than half a hundredth is zero, never a signed zero.
        assert_eq!(pct(-1, 40_000).as_deref(), Some("0.00"));
        assert_eq!(pct(5, 0), None);
    }

    /// 정민님 2026-11-03: near TP1 is 익절, near the average 본절 — the band is the market's round
    /// trip plus the slippage margin, both edges 본절, and a raised stop that sold above the band
    /// is 익절 whatever its order's purpose.
    #[test]
    fn a_sale_is_take_profit_breakeven_or_stop_loss_by_the_markets_band() {
        let kr = breakeven_band_bp(MarketId::Kr);
        let us = breakeven_band_bp(MarketId::Us);
        assert_eq!((kr, us), (50, 80), "KR 30 + 20 · US 60 + 20");
        // On a cost of 200,029: ±0.5 % is ±1,000.145.
        assert_eq!(SaleOutcome::of(540, 200_029, kr), SaleOutcome::Breakeven);
        assert_eq!(SaleOutcome::of(1_001, 200_029, kr), SaleOutcome::TakeProfit);
        assert_eq!(SaleOutcome::of(-1_001, 200_029, kr), SaleOutcome::StopLoss);
        // Both edges are 본절: exactly ±0.5 % of 10,000.
        assert_eq!(SaleOutcome::of(50, 10_000, kr), SaleOutcome::Breakeven);
        assert_eq!(SaleOutcome::of(-50, 10_000, kr), SaleOutcome::Breakeven);
        assert_eq!(SaleOutcome::of(51, 10_000, kr), SaleOutcome::TakeProfit);
        assert_eq!(SaleOutcome::of(-51, 10_000, kr), SaleOutcome::StopLoss);
        // A US sale at the raw average nets about −0.6 % (the round trip): 본절 in the US, where
        // the same −0.6 % in KR is 손절.
        assert_eq!(SaleOutcome::of(-60, 10_000, us), SaleOutcome::Breakeven);
        assert_eq!(SaleOutcome::of(-60, 10_000, kr), SaleOutcome::StopLoss);
        // The fixture's exits: −285 on 6,030 (−4.73 %) and +555 (+9.20 %).
        assert_eq!(SaleOutcome::of(-285, 6_030, kr), SaleOutcome::StopLoss);
        assert_eq!(SaleOutcome::of(555, 6_030, kr), SaleOutcome::TakeProfit);
        // No cost on the shares: no band, the sign decides.
        assert_eq!(SaleOutcome::of(1, 0, kr), SaleOutcome::TakeProfit);
        assert_eq!(SaleOutcome::of(0, 0, kr), SaleOutcome::Breakeven);
        assert_eq!(SaleOutcome::of(-1, 0, kr), SaleOutcome::StopLoss);
        assert_eq!(SaleOutcome::TakeProfit.code(), "TAKE_PROFIT");
        assert_eq!(SaleOutcome::Breakeven.code(), "BREAKEVEN");
        assert_eq!(SaleOutcome::StopLoss.code(), "STOP_LOSS");
    }

    #[test]
    fn a_restated_fee_is_execds_plus_the_change() {
        // execd's 72,593.34 restated at the ledger's four places to 7.3155.
        assert_eq!(
            add_decimal("72593.34", 73_155 - 725_933_400, 4).as_deref(),
            Some("7.3155")
        );
        assert_eq!(add_decimal("50", -20, 0).as_deref(), Some("30"));
        assert_eq!(add_decimal("n/a", 1, 0), None);
    }
}
