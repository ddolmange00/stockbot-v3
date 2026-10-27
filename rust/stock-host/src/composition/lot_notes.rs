//! The lots' notes and the accounts' session rows the runner states (FIX-1025 B4/B10, runtime
//! generation 29, `stock-domain/migrations/day_records.sql`): what management said of a lot — an
//! entry's grounds, an exit's reason, a stop raise's (`lot_note`, from [`ManageBatch::notes`]) —
//! and each broker account at its market's session close as the broker reported it
//! (`account_day`), both into the tick's own commit (`TickCommit::day`).
//!
//! **A lot's notes** travel with the tick that made them: a refused commit takes them with its
//! decisions (the runner re-decides from the file). The store keeps an `ENTRY` or `EXIT` once a
//! lot and any note once a slot, so a restarted runner that states one again changes nothing.
//!
//! **Closed lots** (B10): every lot the boot finds closed without an `EXIT` note — closed by a
//! build before this one — is noted so (`CLOSED_BEFORE_LOT_NOTES`), in the first commit. A closed
//! lot whose `EXIT` note an earlier commit put on record is dropped at its market's next session
//! close: its `position_state` row goes in that tick's commit (`DayRecords::pruned`, the store
//! deleting only a closed row with its `EXIT` note) and the runtime forgets it
//! ([`ManageRuntime::forget_closed`]) once that commit is in.
//!
//! **An account's session row** is the session's first complete broker read after its market's
//! regular close (KR 15:30 KST, US 16:00 ET — the calendar's session end): every answer it is
//! built from received at or after the close, of the session's own date. That read stays — a later
//! one never replaces it (10-26 KR: by 20:51 the broker had zeroed the day's 금일제비용, 0 against
//! 13,306 paid), and a read before the close or of another date never sets it. The broker's
//! figures only (AGENTS §2): KR the broker's 총평가금액 (`tot_evlu_amt`) with the day's fees; US,
//! whose paper answer states no dollar total, the broker's own dollar pieces added as the desk
//! composes its 총평가금액 (Σ 평가금액 + 주문가능현금 + 미체결 매수 금액), the basis named in the
//! row's `source` ([`us_day_basis`]). A missing figure is no row — stated when the reason changes
//! (`BROKER_TOTAL_NOT_STATED`), never a zero or a partial sum.
//!
//! Nothing here decides, and no decision reads it.

use std::collections::BTreeMap;

use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::sqlite::day_records::{AccountDay, LotNote};

use super::manage::{LotNoteDraft, ManageRuntime, NoteKind};
use crate::execution::{BrokerBalanceFacts, BrokerCashObservation};

/// The rule of a backfilled `EXIT` note: a lot closed by a build that wrote no lot notes.
pub(super) const CLOSED_BEFORE_LOT_NOTES: &str = "CLOSED_BEFORE_LOT_NOTES";

/// The record of a broker answer that cannot make the account's session row — no total, or (US)
/// a piece of the composed total missing ([`NoteBook::account_day`]).
pub(super) const BROKER_TOTAL_NOT_STATED: &str = "BROKER_TOTAL_NOT_STATED";

/// What the runner knows of its notes and session rows (module doc).
#[derive(Debug, Default)]
pub(super) struct NoteBook {
    /// Closed lots whose `EXIT` note is on record: dropped at their market's next session close.
    exit_noted: BTreeMap<String, MarketId>,
    /// The boot's `EXIT` notes of lots closed before notes, until a commit takes them.
    boot_exits: Vec<LotNoteDraft>,
    /// Each account's session row as last committed, by `(account, session)`.
    days: BTreeMap<(String, String), AccountDay>,
    /// Why an account has no session row, as last stated, by account.
    day_gaps: BTreeMap<String, String>,
}

impl NoteBook {
    /// The boot's book: every lot `manage` holds closed is noted closed before notes (the store
    /// skips one whose `EXIT` is on record), and is dropped at the next close once that is in.
    pub(super) fn seed(manage: &ManageRuntime, boot_ns: i64) -> Self {
        let mut book = NoteBook::default();
        for lot in manage
            .lots()
            .filter(|lot| lot.state().phase().is_terminal())
        {
            let pin = lot.state().pin();
            book.boot_exits.push(LotNoteDraft {
                position_id: lot.position_id().to_owned(),
                lot_id: lot.lot_id().as_str().to_owned(),
                account_id: lot.account().account_id().to_owned(),
                market: lot.account().market(),
                instrument_id: lot.state().instrument_id().as_str().to_owned(),
                strategy: format!(
                    "{}@{}",
                    pin.management_owner_strategy(),
                    pin.package_version()
                ),
                kind: NoteKind::Exit,
                // The lot's engine clock when it was last decided — at or after its close.
                at_ns: if lot.state().clock_ns() > 0 {
                    lot.state().clock_ns()
                } else {
                    boot_ns
                },
                rule: CLOSED_BEFORE_LOT_NOTES.to_owned(),
                text: "청산 — 보유분 기록을 남기기 전에 닫혀 청산 사유가 없음".to_owned(),
                values: serde_json::Map::new(),
            });
        }
        book
    }

    /// The notes the next commit states: the boot's, then the tick's.
    pub(super) fn notes(&self, tick: &[LotNoteDraft]) -> Vec<LotNote> {
        self.boot_exits.iter().chain(tick).map(lot_note).collect()
    }

    /// The closed lots of `closing` markets whose `EXIT` an earlier commit put on record.
    pub(super) fn prunable(&self, closing: &[MarketId]) -> Vec<String> {
        self.exit_noted
            .iter()
            .filter(|(_, market)| closing.contains(market))
            .map(|(position, _)| position.clone())
            .collect()
    }

    /// The commit that stated `notes`, `days` and `pruned` went in; `forgotten` the lots the
    /// runtime dropped.
    pub(super) fn committed(
        &mut self,
        tick: &[LotNoteDraft],
        days: &[AccountDay],
        forgotten: &[String],
    ) {
        for note in self.boot_exits.drain(..).chain(tick.iter().cloned()) {
            if note.kind == NoteKind::Exit {
                self.exit_noted.insert(note.position_id, note.market);
            }
        }
        for position in forgotten {
            self.exit_noted.remove(position);
        }
        for day in days {
            self.days
                .insert((day.account_id.clone(), day.session.clone()), day.clone());
        }
    }

    /// The session row of `cash`'s account for `session` (`YYYY-MM-DD`, the balance answer's own
    /// date), whose regular close is `close_ns`: the session's **first complete read after the
    /// close** (module doc). `Ok(None)` when a row of the session is already committed, or a read
    /// it is built from is from before the close; `Err` with why when the broker's answer cannot
    /// make a complete row (stated when it changes — `note` is whether it did).
    pub(super) fn account_day(
        &mut self,
        cash: &BrokerCashObservation,
        session: &str,
        close_ns: i64,
    ) -> Result<Option<AccountDay>, (bool, String)> {
        let account = cash.account_id.clone();
        // The first complete read after the close is the session's: a later one never replaces
        // it (10-26 KR: the 20:51 read stated 금일제비용 0 against 13,306 paid that session).
        if self
            .days
            .contains_key(&(account.clone(), session.to_owned()))
        {
            return Ok(None);
        }
        let Some(balance) = cash.balance.as_ref() else {
            return Ok(None);
        };
        // A balance answer from before the close is not the session's figures yet.
        if balance.as_of_ns < close_ns {
            return Ok(None);
        }
        let row = match balance.total_eval {
            Some(total) => stated_day(cash, balance, session, total, close_ns),
            None if cash.market == MarketId::Us => {
                composed_us_day(cash, balance, session, close_ns)
            }
            None => Err(format!(
                "{account} {session}: the broker's balance answer ({}) states no total \
                 (총평가금액) — no session row",
                balance.source_tr
            )),
        };
        match row {
            Ok(Some(row)) => {
                self.day_gaps.remove(&account);
                Ok(Some(row))
            }
            Ok(None) => Ok(None),
            Err(why) => {
                let fresh = self.day_gaps.get(&account) != Some(&why);
                self.day_gaps.insert(account, why.clone());
                Err((fresh, why))
            }
        }
    }
}

/// The row of an answer that states the account's total (KR `tot_evlu_amt`): the broker's figures
/// as stated. `Ok(None)` while the cash answer (주문가능현금) is from before the close.
fn stated_day(
    cash: &BrokerCashObservation,
    balance: &BrokerBalanceFacts,
    session: &str,
    total: Money,
    close_ns: i64,
) -> Result<Option<AccountDay>, String> {
    let account = &cash.account_id;
    let Some(deposit) = cash.deposit else {
        return Err(format!(
            "{account} {session}: the broker's answer states no deposit (예수금) — no session row"
        ));
    };
    // The KIS 잔고 answer states the day's fees (금일제비용 `thdt_tlex_amt`) in the block its
    // total comes from: a read of it without them is not the session's complete figures, and the
    // first complete read is the one that stays.
    if balance.source_tr == stock_broker_kis::tr::TR_INQUIRE_BALANCE && balance.fees_today.is_none()
    {
        return Err(format!(
            "{account} {session}: the broker's balance answer ({}) states no 금일제비용 \
             (thdt_tlex_amt) — no session row until a read states it",
            balance.source_tr
        ));
    }
    if cash.orderable_cash.is_some() && cash.as_of_ns.is_none_or(|at| at < close_ns) {
        return Ok(None);
    }
    if deposit.scale() != total.scale()
        || cash
            .orderable_cash
            .is_some_and(|orderable| orderable.scale() != total.scale())
        || balance
            .fees_today
            .is_some_and(|fees| fees.scale() != total.scale())
    {
        return Err(format!(
            "{account} {session}: the broker's figures are not at one money scale — no session row"
        ));
    }
    Ok(Some(AccountDay {
        session: session.to_owned(),
        account_id: account.clone(),
        market: cash.market.code().to_owned(),
        currency: currency(cash.market).to_owned(),
        scale: total.scale(),
        total_eval_raw: total.raw(),
        cash_raw: deposit.raw(),
        orderable_raw: cash.orderable_cash.map(|orderable| orderable.raw()),
        // The balance answer states no realized P&L, no tax apart from the day's fees
        // (금일제비용 counts both) and no NAV of its own: absent, never 0.
        realized_pnl_raw: None,
        fees_raw: balance.fees_today.map(|fees| fees.raw()),
        tax_raw: None,
        nav_raw: None,
        source: balance.source_tr.clone(),
        as_of_ns: balance.as_of_ns,
    }))
}

/// The basis a composed US row states as its `source` ([`composed_us_day`]): which answers'
/// figures were added and what its cash is. At most 128 characters (`account_day.source`).
fn us_day_basis(balance_tr: &str, cash_tr: &str) -> String {
    format!(
        "US 합산 — 총평가 = {balance_tr} Σ평가금액 + {cash_tr} 주문가능현금 + {} 미체결매수 · 현금 = \
         주문가능현금 + 미체결매수 (모의 해외는 달러 총평가 없음)",
        stock_broker_kis::tr::TR_US_INQUIRE_CCNL
    )
}

/// The US row: KIS 모의 해외 states no dollar total (its `VTRP6504R` totals block is KRW-scale
/// and mixes currencies, so it is not read), so the row adds the broker's own dollar pieces as the
/// desk's US 총평가금액 does (`broker_book::us_total_eval`, 622ede041) — Σ 평가금액 of the
/// balance answer's holding rows (`VTTS3012R`), 주문가능현금 (`VTTS3007R`; the account is funded
/// as orderable USD, its USD deposit 0) and the cash today's working buys hold (execd's
/// `unfilled_buy_amount`, `VTTS3035R`). Its cash is the last two. Every piece or no row: a
/// missing one is the reason, never a partial total; a piece read before the close, or a fill
/// since the balance answer, waits (`Ok(None)`). `as_of_ns` is the latest of the three answers;
/// the basis is the row's `source` ([`us_day_basis`]).
fn composed_us_day(
    cash: &BrokerCashObservation,
    balance: &BrokerBalanceFacts,
    session: &str,
    close_ns: i64,
) -> Result<Option<AccountDay>, String> {
    let account = &cash.account_id;
    let none = |what: &str| {
        format!("{account} {session}: no US total — {what}; no session row (never a partial sum)")
    };
    let Some(orderable) = cash.orderable_cash else {
        return Err(none(&format!(
            "the broker's answer ({}) states no 주문가능현금",
            cash.source_tr
        )));
    };
    let Some(unfilled) = balance.unfilled_buy_amount else {
        return Err(none(&format!(
            "execd states no 미체결 매수 금액 ({} not read today, or an open buy row has no \
             readable price)",
            stock_broker_kis::tr::TR_US_INQUIRE_CCNL
        )));
    };
    let Some(cash_at) = cash.as_of_ns else {
        return Err(none("the 주문가능현금 answer has no instant"));
    };
    let Some(orders_at) = balance.orders_read.as_ref().map(|read| read.as_of_ns) else {
        return Err(none(&format!(
            "no today's-orders read ({}) beside the 미체결 매수 금액",
            stock_broker_kis::tr::TR_US_INQUIRE_CCNL
        )));
    };
    // Every piece is the session's only once read after its close; a fill received at or after
    // the balance answer may be missing from its rows.
    if cash_at < close_ns || orders_at < close_ns || !balance.active_after.is_empty() {
        return Ok(None);
    }
    let scale = orderable.scale();
    if unfilled.scale() != scale || balance.fees_today.is_some_and(|fees| fees.scale() != scale) {
        return Err(none("the broker's figures are not at one money scale"));
    }
    if balance
        .held_instruments
        .and_then(|held| usize::try_from(held).ok())
        != Some(balance.holdings.len())
    {
        return Err(none(&format!(
            "the balance answer ({}) does not state every holding row's quantity",
            balance.source_tr
        )));
    }
    let mut held = 0_i64;
    for row in &balance.holdings {
        let value = row
            .eval_amount
            .as_deref()
            .and_then(stock_broker_kis::value::KisDecimal::parse)
            .and_then(|value| value.units_at(scale))
            .ok_or_else(|| {
                none(&format!(
                    "the balance answer ({}) states no exact 평가금액 of {}",
                    balance.source_tr, row.symbol
                ))
            })?;
        held = held
            .checked_add(value)
            .ok_or_else(|| none("Σ 평가금액 overflows"))?;
    }
    let cash_raw = orderable
        .raw()
        .checked_add(unfilled.raw())
        .ok_or_else(|| none("the cash overflows"))?;
    let total = held
        .checked_add(cash_raw)
        .ok_or_else(|| none("the total overflows"))?;
    Ok(Some(AccountDay {
        session: session.to_owned(),
        account_id: account.clone(),
        market: cash.market.code().to_owned(),
        currency: currency(cash.market).to_owned(),
        scale,
        total_eval_raw: total,
        cash_raw,
        orderable_raw: Some(orderable.raw()),
        // KIS 모의 해외 states no fee, realized P&L, tax or NAV figure: absent, never 0.
        realized_pnl_raw: None,
        fees_raw: balance.fees_today.map(|fees| fees.raw()),
        tax_raw: None,
        nav_raw: None,
        source: us_day_basis(&balance.source_tr, &cash.source_tr),
        as_of_ns: balance.as_of_ns.max(cash_at).max(orders_at),
    }))
}

/// The account currency of `market`.
fn currency(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    }
}

/// The store's row of a note.
fn lot_note(draft: &LotNoteDraft) -> LotNote {
    LotNote {
        lot_id: draft.lot_id.clone(),
        account_id: draft.account_id.clone(),
        market: draft.market.code().to_owned(),
        symbol: draft.instrument_id.clone(),
        strategy: draft.strategy.clone(),
        kind: draft.kind.code().to_owned(),
        at_ns: draft.at_ns,
        rule: draft.rule.clone(),
        text: draft.text.clone(),
        values_json: serde_json::Value::Object(draft.values.clone()).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(position: &str, kind: NoteKind, market: MarketId) -> LotNoteDraft {
        LotNoteDraft {
            position_id: position.to_owned(),
            lot_id: position.to_owned(),
            account_id: "KR-PAPER-1".to_owned(),
            market,
            instrument_id: "KR:005930".to_owned(),
            strategy: "S04@1.9.0".to_owned(),
            kind,
            at_ns: 1,
            rule: "PROTECTIVE_STOP".to_owned(),
            text: "청산 — 손절".to_owned(),
            values: serde_json::Map::new(),
        }
    }

    /// An EXIT note on record makes its lot prunable at its own market's next close, not before
    /// the commit and not at another market's; a forgotten lot is not offered again.
    #[test]
    fn a_lot_is_pruned_at_its_markets_close_after_its_exit_note_is_in() {
        let mut book = NoteBook::default();
        let tick = [
            draft("A", NoteKind::Exit, MarketId::Kr),
            draft("B", NoteKind::StopRaise, MarketId::Kr),
            draft("C", NoteKind::Exit, MarketId::Us),
        ];
        let kr = [MarketId::Kr];
        assert!(book.prunable(&kr).is_empty(), "nothing committed yet");
        assert_eq!(book.notes(&tick).len(), 3);
        book.committed(&tick, &[], &[]);
        assert_eq!(book.prunable(&kr), ["A"]);
        book.committed(&[], &[], &["A".to_owned()]);
        assert!(book.prunable(&kr).is_empty());
        assert_eq!(book.prunable(&[MarketId::Us]), ["C"]);
    }

    /// The session's regular close in these tests (wall ns).
    const CLOSE: i64 = 1_800_000_000_000_000_000;
    const MINUTE: i64 = 60_000_000_000;
    const SESSION: &str = "2026-10-26";

    fn money(raw: i64, scale: u8) -> Money {
        Money::new(raw, scale).expect("money")
    }

    /// A KIS 모의 KR read at `at_ns` (cash and balance answers both then) stating `fees` as the
    /// day's 금일제비용.
    fn kr_read(at_ns: i64, fees: Option<i64>) -> BrokerCashObservation {
        BrokerCashObservation {
            account_id: "KR-PAPER-1".to_owned(),
            market: MarketId::Kr,
            venue: "KIS_PAPER".to_owned(),
            orderable_cash: Some(money(42_000_000, 0)),
            deposit: Some(money(50_000_000, 0)),
            as_of_ns: Some(at_ns),
            observed_at_ns: at_ns,
            valid_until_ns: at_ns + MINUTE,
            source_tr: stock_broker_kis::tr::TR_INQUIRE_PSBL_ORDER.to_owned(),
            quality: stock_domain::quality::Quality::Healthy,
            reason: None,
            balance: Some(BrokerBalanceFacts {
                source_tr: stock_broker_kis::tr::TR_INQUIRE_BALANCE.to_owned(),
                as_of_ns: at_ns,
                held_instruments: Some(0),
                total_eval: Some(money(100_000_000, 0)),
                fees_today: fees.map(|fees| money(fees, 0)),
                buy_amount_today: None,
                sell_amount_today: None,
                unfilled_buy_amount: None,
                account_totals: BTreeMap::new(),
                holdings: Vec::new(),
                active_after: Vec::new(),
                orders_read: None,
            }),
            reads: None,
            daily_new_risk_sent: None,
        }
    }

    fn us_row(symbol: &str, eval: Option<&str>) -> crate::execution::BrokerHoldingFacts {
        crate::execution::BrokerHoldingFacts {
            symbol: symbol.to_owned(),
            instrument_id: Some(format!("US:{symbol}")),
            qty: Some(67),
            orderable_qty: Some(67),
            avg_price: None,
            price: None,
            purchase_amount: None,
            eval_amount: eval.map(str::to_owned),
            pnl: None,
            pnl_rate_pct: None,
        }
    }

    /// A KIS 모의 해외 read at `at_ns`: no dollar total; two holding rows (평가금액 3,094.73 and
    /// 1,000), 주문가능현금 412.50, working buys holding 100.00.
    fn us_read(at_ns: i64) -> BrokerCashObservation {
        BrokerCashObservation {
            account_id: "US-PAPER-1".to_owned(),
            market: MarketId::Us,
            venue: "KIS_PAPER".to_owned(),
            orderable_cash: Some(money(41_250, 2)),
            deposit: Some(money(0, 2)),
            as_of_ns: Some(at_ns),
            observed_at_ns: at_ns,
            valid_until_ns: at_ns + MINUTE,
            source_tr: stock_broker_kis::tr::TR_US_INQUIRE_PSAMOUNT.to_owned(),
            quality: stock_domain::quality::Quality::Healthy,
            reason: None,
            balance: Some(BrokerBalanceFacts {
                source_tr: stock_broker_kis::tr::TR_US_INQUIRE_BALANCE.to_owned(),
                as_of_ns: at_ns,
                held_instruments: Some(2),
                total_eval: None,
                fees_today: None,
                buy_amount_today: None,
                sell_amount_today: None,
                unfilled_buy_amount: Some(money(10_000, 2)),
                account_totals: BTreeMap::new(),
                holdings: vec![us_row("MNST", Some("3094.73")), us_row("ET", Some("1000"))],
                active_after: Vec::new(),
                orders_read: Some(crate::execution::BrokerOrdersRead {
                    as_of_ns: at_ns,
                    filled: Vec::new(),
                }),
            }),
            reads: None,
            daily_new_risk_sent: None,
        }
    }

    fn balance_mut(read: &mut BrokerCashObservation) -> &mut BrokerBalanceFacts {
        read.balance.as_mut().expect("balance")
    }

    /// The US row is the broker's dollar pieces added — Σ 평가금액 + 주문가능현금 + 미체결 매수
    /// 금액 — with its cash the last two, the basis naming the three answers in `source`, the
    /// figures the paper answer does not state absent (never 0), and its instant the latest piece.
    #[test]
    fn a_us_day_is_the_brokers_dollar_pieces_added_with_its_basis_stated() {
        let mut book = NoteBook::default();
        let mut read = us_read(CLOSE + MINUTE);
        balance_mut(&mut read).orders_read = Some(crate::execution::BrokerOrdersRead {
            as_of_ns: CLOSE + 2 * MINUTE,
            filled: Vec::new(),
        });
        let row = book
            .account_day(&read, SESSION, CLOSE)
            .expect("a complete read")
            .expect("the session's row");
        assert_eq!(
            (row.market.as_str(), row.currency.as_str(), row.scale),
            ("US", "USD", 2)
        );
        assert_eq!(row.total_eval_raw, 309_473 + 100_000 + 41_250 + 10_000);
        assert_eq!(row.cash_raw, 41_250 + 10_000);
        assert_eq!(row.orderable_raw, Some(41_250));
        assert_eq!(
            (row.realized_pnl_raw, row.fees_raw, row.tax_raw, row.nav_raw),
            (None, None, None, None)
        );
        assert_eq!(
            row.source,
            "US 합산 — 총평가 = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + VTTS3035R 미체결매수 · \
             현금 = 주문가능현금 + 미체결매수 (모의 해외는 달러 총평가 없음)"
        );
        assert!(
            row.source.chars().count() <= 128,
            "account_day.source holds at most 128 characters"
        );
        assert_eq!(row.as_of_ns, CLOSE + 2 * MINUTE);
    }

    /// A US read missing a piece — 주문가능현금, 미체결 매수 금액, a row's 평가금액, a row's
    /// quantity, the orders read — makes no row, never a partial total: the reason names the piece
    /// and is stated once until it changes.
    #[test]
    fn a_us_day_with_a_missing_piece_has_no_row_and_states_why() {
        type Strip = fn(&mut BrokerCashObservation);
        let at = CLOSE + MINUTE;
        let cases: [(&str, Strip); 5] = [
            ("주문가능현금", |read| read.orderable_cash = None),
            ("미체결 매수 금액", |read| {
                balance_mut(read).unfilled_buy_amount = None;
            }),
            ("평가금액 of ET", |read| {
                balance_mut(read).holdings[1].eval_amount = None;
            }),
            ("every holding row's quantity", |read| {
                balance_mut(read).held_instruments = None;
            }),
            ("today's-orders read", |read| {
                balance_mut(read).orders_read = None;
            }),
        ];
        for (piece, strip) in cases {
            let mut book = NoteBook::default();
            let mut read = us_read(at);
            strip(&mut read);
            let (fresh, why) = book
                .account_day(&read, SESSION, CLOSE)
                .expect_err("no row without every piece");
            assert!(fresh, "{piece}: stated the first time");
            assert!(why.contains(piece), "{piece}: {why}");
            assert!(why.contains("never a partial sum"), "{why}");
            let (fresh, _) = book
                .account_day(&read, SESSION, CLOSE)
                .expect_err("still no row");
            assert!(!fresh, "{piece}: the same reason is not stated again");
            // The whole read makes the row once the piece is there.
            assert!(matches!(
                book.account_day(&us_read(at), SESSION, CLOSE),
                Ok(Some(_))
            ));
        }
    }

    /// The first complete read after the close is the session's: a later read the same evening
    /// (10-26 KR 20:51 — the broker had zeroed 금일제비용, 0 against 13,306 paid) does not replace
    /// it, nor a later read of a figure that moved; a KIS 잔고 read that states no 금일제비용 is
    /// not complete.
    #[test]
    fn the_first_read_after_the_close_stays_and_a_later_zero_fee_read_does_not_replace_it() {
        let mut book = NoteBook::default();
        let (fresh, why) = book
            .account_day(&kr_read(CLOSE + MINUTE / 2, None), SESSION, CLOSE)
            .expect_err("a read without the day's fees is not complete");
        assert!(fresh && why.contains("금일제비용"), "{why}");
        let first = book
            .account_day(&kr_read(CLOSE + MINUTE, Some(13_306)), SESSION, CLOSE)
            .expect("complete")
            .expect("the session's row");
        assert_eq!(
            (first.fees_raw, first.total_eval_raw, first.cash_raw),
            (Some(13_306), 100_000_000, 50_000_000)
        );
        assert_eq!(first.as_of_ns, CLOSE + MINUTE);
        book.committed(&[], std::slice::from_ref(&first), &[]);
        let evening = kr_read(CLOSE + 321 * MINUTE, Some(0));
        assert_eq!(book.account_day(&evening, SESSION, CLOSE), Ok(None));
        // The next session's read is its own row, not this one's.
        assert!(matches!(
            book.account_day(&evening, "2026-10-27", CLOSE),
            Ok(Some(_))
        ));
    }

    /// A read before the close sets no row — the balance answer's, or (the row's pieces) the cash
    /// answer's or the US orders read's — and the first read after it is the one that does.
    #[test]
    fn a_read_before_the_close_does_not_set_the_day() {
        let mut book = NoteBook::default();
        assert_eq!(
            book.account_day(&kr_read(CLOSE - MINUTE, Some(9_000)), SESSION, CLOSE),
            Ok(None)
        );
        let mut cash_before = kr_read(CLOSE + MINUTE, Some(13_306));
        cash_before.as_of_ns = Some(CLOSE - MINUTE);
        assert_eq!(book.account_day(&cash_before, SESSION, CLOSE), Ok(None));
        let row = book
            .account_day(&kr_read(CLOSE + 2 * MINUTE, Some(13_306)), SESSION, CLOSE)
            .expect("complete")
            .expect("the first read after the close");
        assert_eq!(row.as_of_ns, CLOSE + 2 * MINUTE);

        let mut book = NoteBook::default();
        assert_eq!(
            book.account_day(&us_read(CLOSE - MINUTE), SESSION, CLOSE),
            Ok(None)
        );
        let mut orders_before = us_read(CLOSE + MINUTE);
        balance_mut(&mut orders_before).orders_read = Some(crate::execution::BrokerOrdersRead {
            as_of_ns: CLOSE - MINUTE,
            filled: Vec::new(),
        });
        assert_eq!(book.account_day(&orders_before, SESSION, CLOSE), Ok(None));
        let mut fill_since = us_read(CLOSE + MINUTE);
        balance_mut(&mut fill_since).active_after = vec!["US:MNST".to_owned()];
        assert_eq!(book.account_day(&fill_since, SESSION, CLOSE), Ok(None));
        assert!(matches!(
            book.account_day(&us_read(CLOSE + MINUTE), SESSION, CLOSE),
            Ok(Some(_))
        ));
    }
}
