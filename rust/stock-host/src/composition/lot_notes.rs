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
//! build before this one — is noted in the first commit with the cause of the sell that closed it
//! (`ManagedLot::closing_exit`: its exit ticket's, 2026-10-28 item 7 — 000080's 10-23 protective
//! stop was noted without one), `CLOSED_BEFORE_LOT_NOTES` only for a lot with no exit ticket. A closed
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
//! composes its 총평가금액 — `crate::execution::UsComposedTotal`, the one sum the desk's live total
//! is too: Σ 평가금액 + 주문가능현금 + 미체결 매수 금액 + 미정산 현금 (execd's, zero once the
//! session's batch has run, below) — the basis named in the row's `source` ([`us_day_basis`]). A
//! missing figure is no row — stated when the reason changes (`BROKER_TOTAL_NOT_STATED`), never a
//! zero or a partial sum.
//!
//! **A KIS 모의 US session's row waits for KIS's overnight batch** (2026-10-28): before it the
//! broker's 주문가능현금 still withholds what the session's cancelled and expired buys held, by an
//! amount it does not state (05:00 KST 10-28: $626 more than their open quantity × limit), and
//! after it the order rows still state an expired `DAY` buy's open quantity — the 10-27 row read
//! at 05:00 KST was $626 low. The batch runs in KST on weekday mornings (07:28–07:36 observed) and
//! settles the session before it — on Saturday nothing (정민님 2026-11-04: the 10-30 row read
//! 07:50 KST Saturday had 주문가능현금 30,018.19, the curve dipped 7.4 % and came back 6.8 % on
//! 11-02 while the contest page showed the account calm; Monday's 07:28 batch made it 36,980.09).
//! So the row is the first complete read at or after **07:45 KST of the next KST weekday**
//! following the close ([`us_settle_floor_ns`] — Friday's on Monday, read on New York's Sunday:
//! the runner gives a read of a day with no session to the last completed session), taken only
//! once execd holds no working order of the account and the 주문가능현금 read at or after that
//! floor has stood unchanged across two answers at least [`US_SETTLE_STEADY_NS`] apart. Its
//! figures are then the broker's settled ones (execd's 미정산 현금 is zero past the floor). Until
//! then the session has no row — the desk shows the broker's balance now plus the day's flows
//! 주문가능현금 does not count yet, marked provisional (`surface_http::runtime::pnl`). The schema
//! has no provisional row, and a written row is never replaced.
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

/// The KST time of day from which a KIS 모의 US session's row may be read (module doc): after
/// KIS's overnight batch (observed 07:28–07:36 KST on 2026-10-28), with a margin.
pub const US_SETTLE_KST_HM: (u32, u32) = (7, 45);

/// How long a KIS 모의 US account's 주문가능현금 must stand unchanged, between two answers read at
/// or after [`us_settle_floor_ns`], before the session's row is taken (module doc).
pub const US_SETTLE_STEADY_NS: i64 = 5 * 60 * 1_000_000_000;

/// The first [`US_SETTLE_KST_HM`] of a KST weekday (Monday to Friday) at or after the regular
/// close `close_ns`: the earliest instant a KIS 모의 US session's row may be read at — after the
/// batch that settles it (module doc). KIS runs that batch on weekday mornings only: a Friday's
/// session is settled Monday (2026-10-31 Saturday: 주문가능현금 30,018.19 from the close through
/// the morning, 11-02 Monday 07:28 KST 36,980.09). `None` past chrono's range.
pub fn us_settle_floor_ns(close_ns: i64) -> Option<i64> {
    use chrono::Datelike;
    let kst = chrono::FixedOffset::east_opt(9 * 3_600)?;
    let close = chrono::DateTime::from_timestamp_nanos(close_ns).with_timezone(&kst);
    let (hour, minute) = US_SETTLE_KST_HM;
    let time = chrono::NaiveTime::from_hms_opt(hour, minute, 0)?;
    let on = |date: chrono::NaiveDate| {
        date.and_time(time)
            .and_local_timezone(kst)
            .single()?
            .timestamp_nanos_opt()
    };
    let mut date = close.date_naive();
    if on(date)? < close_ns {
        date = date.succ_opt()?;
    }
    while matches!(date.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
        date = date.succ_opt()?;
    }
    on(date)
}

/// Whether `cash` is a KIS 모의 US account's answer — the account whose session row waits for
/// KIS's overnight batch (module doc).
fn kis_paper_us(cash: &BrokerCashObservation) -> bool {
    cash.market == MarketId::Us && cash.venue == stock_execution::BrokerVenue::KisPaper.code()
}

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
    /// Each KIS 모의 US account's 주문가능현금 as read at or after its session's settle floor, and
    /// the earliest answer that stated it since it last moved: `(session, figure, as_of_ns)`, by
    /// account (module doc).
    steady: BTreeMap<String, (String, Option<Money>, i64)>,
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
            // 2026-10-28 (item 7): the closing sell's cause, from the lot's own exit ticket.
            let (rule, text, values) = match lot.closing_exit() {
                Some((intent, code)) => {
                    let text = super::manage::rule_ko(&code)
                        .map_or_else(|| "보유 관리 규칙에 따른 청산".to_owned(), str::to_owned);
                    let mut values = serde_json::Map::new();
                    values.insert("intent".into(), serde_json::Value::from(intent));
                    (code, text, values)
                }
                None => (
                    CLOSED_BEFORE_LOT_NOTES.to_owned(),
                    "청산 — 보유분 기록을 남기기 전에 닫혀 청산 사유가 없음".to_owned(),
                    serde_json::Map::new(),
                ),
            };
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
                rule,
                text,
                values,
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

    /// Whether `account`'s row of `session` is committed: nothing more to read for it.
    pub(super) fn recorded(&self, account: &str, session: &str) -> bool {
        self.days
            .contains_key(&(account.to_owned(), session.to_owned()))
    }

    /// The session row of `cash`'s account for `session` (`YYYY-MM-DD`, the balance answer's own
    /// date), whose regular close is `close_ns`: the session's **first complete read after the
    /// close** (module doc) — for a KIS 모의 US account the first after KIS's overnight batch,
    /// once `working` (asked only then: whether execd holds any order of the account working)
    /// says none and its 주문가능현금 stood still ([`NoteBook::us_settled`]). `Ok(None)` when a row
    /// of the session is already committed, or a read it is built from is from before the close
    /// (US: before the settle floor), or the US account has not settled; `Err` with why when the
    /// broker's answer cannot make a complete row (stated when it changes — `note` is whether it
    /// did).
    pub(super) fn account_day(
        &mut self,
        cash: &BrokerCashObservation,
        session: &str,
        close_ns: i64,
        working: impl FnOnce() -> bool,
    ) -> Result<Option<AccountDay>, (bool, String)> {
        let account = cash.account_id.clone();
        // The first complete read after the close is the session's: a later one never replaces
        // it (10-26 KR: the 20:51 read stated 금일제비용 0 against 13,306 paid that session).
        if self.recorded(&account, session) {
            return Ok(None);
        }
        let Some(balance) = cash.balance.as_ref() else {
            return Ok(None);
        };
        // A balance answer from before the close is not the session's figures yet.
        if balance.as_of_ns < close_ns {
            return Ok(None);
        }
        // A KIS 모의 US session's figures are its only after KIS's overnight batch (module doc):
        // every piece read at or after the settle floor, the cash standing still, nothing working.
        let floor = match kis_paper_us(cash).then(|| us_settle_floor_ns(close_ns)) {
            None => Ok(close_ns),
            Some(None) => Err(format!(
                "{account} {session}: no KST settle instant follows the close — no session row"
            )),
            // No 주문가능현금 is no wait: the row's pieces say which one is missing.
            Some(Some(floor)) if cash.orderable_cash.is_none() => Ok(floor),
            Some(Some(floor)) => {
                if !(self.us_settled(cash, session, floor)
                    && balance.as_of_ns >= floor
                    && !working())
                {
                    return Ok(None);
                }
                Ok(floor)
            }
        };
        let row = floor.and_then(|floor| match balance.total_eval {
            Some(total) => stated_day(cash, balance, session, total, floor),
            None if cash.market == MarketId::Us => composed_us_day(cash, balance, session, floor),
            None => Err(format!(
                "{account} {session}: the broker's balance answer ({}) states no total \
                 (총평가금액) — no session row",
                balance.source_tr
            )),
        });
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

    /// Whether a KIS 모의 US account's 주문가능현금 has stood still since KIS's batch (module doc):
    /// `cash`'s answer, read at or after `floor`, states the same figure as the earliest answer
    /// read at or after `floor` since it last moved, at least [`US_SETTLE_STEADY_NS`] before it.
    /// Each call is one look: a figure that moved, an answer of another session, or an earlier
    /// answer than the one held starts the wait again. No figure is never still.
    fn us_settled(&mut self, cash: &BrokerCashObservation, session: &str, floor: i64) -> bool {
        let Some(at) = cash.as_of_ns.filter(|at| *at >= floor) else {
            return false;
        };
        let figure = cash.orderable_cash;
        let held = self
            .steady
            .entry(cash.account_id.clone())
            .or_insert_with(|| (session.to_owned(), figure, at));
        if held.0 != session || held.1 != figure || at < held.2 {
            *held = (session.to_owned(), figure, at);
        }
        figure.is_some() && at.saturating_sub(held.2) >= US_SETTLE_STEADY_NS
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
        "US 합산 — 총평가 = {balance_tr} Σ평가금액 + {cash_tr} 주문가능현금 + {} 미체결매수 + 미정산 \
         현금 · 현금 = 뒤 셋 · KIS 정산 일괄 뒤 읽기(금요일분 = 월요일)",
        stock_broker_kis::tr::TR_US_INQUIRE_CCNL
    )
}

/// The US row: KIS 모의 해외 states no dollar total (its `VTRP6504R` totals block is KRW-scale
/// and mixes currencies, so it is not read), so the row is the broker's own dollar pieces added —
/// `crate::execution::UsComposedTotal`, the sum the desk's live total makes too: Σ 평가금액 of the
/// balance answer's holding rows (`VTTS3012R`), 주문가능현금 (`VTTS3007R`; the account is funded
/// as orderable USD, its USD deposit 0), the cash working buys hold (execd's
/// `unfilled_buy_amount`) and execd's `unsettled_cash` (zero once the session's batch has run —
/// the row is read after it, [`us_settle_floor_ns`]). Its cash is the last three, its
/// 주문가능현금 the broker's. Every piece or no row: a missing one is the reason, never a partial
/// total; a piece read before `close_ns` (a KIS 모의 account's settle floor), or a fill since the
/// balance answer, waits (`Ok(None)`). `as_of_ns` is the latest of the three answers; the basis
/// is the row's `source` ([`us_day_basis`]).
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
    // The one composition the desk's live total makes too.
    let composed =
        crate::execution::UsComposedTotal::of(cash.orderable_cash, balance).map_err(|gaps| {
            use crate::execution::UsTotalGap;
            none(&match gaps.first() {
                Some(UsTotalGap::Orderable) | None => format!(
                    "the broker's answer ({}) states no 주문가능현금",
                    cash.source_tr
                ),
                Some(UsTotalGap::Hold) => format!(
                    "execd states no 미체결 매수 금액 ({} not read today, or an open buy row has \
                     no readable price)",
                    stock_broker_kis::tr::TR_US_INQUIRE_CCNL
                ),
                Some(UsTotalGap::Unsettled) => "execd states no 미정산 현금 — the session's \
                     settlement is not established (an unsettled session with flows and no \
                     opening 주문가능현금 on record, or an unreadable order row)"
                    .to_owned(),
                Some(UsTotalGap::HeldCount) => format!(
                    "the balance answer ({}) does not state every holding row's quantity",
                    balance.source_tr
                ),
                Some(UsTotalGap::EvalAmount(symbol)) => format!(
                    "the balance answer ({}) states no exact 평가금액 of {symbol}",
                    balance.source_tr
                ),
                Some(UsTotalGap::Scale) => {
                    "the broker's figures are not at one money scale".to_owned()
                }
                Some(UsTotalGap::Overflow) => "the total overflows".to_owned(),
            })
        })?;
    let scale = composed.scale;
    if balance.fees_today.is_some_and(|fees| fees.scale() != scale) {
        return Err(none("the broker's figures are not at one money scale"));
    }
    let (total, cash_raw) = (composed.total_raw, composed.cash_raw);
    Ok(Some(AccountDay {
        session: session.to_owned(),
        account_id: account.clone(),
        market: cash.market.code().to_owned(),
        currency: currency(cash.market).to_owned(),
        scale,
        total_eval_raw: total,
        cash_raw,
        orderable_raw: Some(composed.orderable_raw),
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
                unsettled_cash: None,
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
                unsettled_cash: Some(money(0, 2)),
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

    /// Nothing of the account works at execd.
    fn idle() -> bool {
        false
    }

    /// A KR row is the close's: execd's orders are never asked about.
    fn not_asked() -> bool {
        panic!("a KR session row asks nothing of execd's orders")
    }

    /// The settle floor of [`CLOSE`] (07:45 KST after it).
    fn floor() -> i64 {
        us_settle_floor_ns(CLOSE).expect("a floor")
    }

    /// The first instant a US read stands settled after a read at the floor.
    fn settled() -> i64 {
        floor() + US_SETTLE_STEADY_NS
    }

    /// A book that has seen the US account's 주문가능현금 read at the settle floor — the start of
    /// its steady window — and made no row of it.
    fn us_book() -> NoteBook {
        let mut book = NoteBook::default();
        assert_eq!(
            book.account_day(&us_read(floor()), SESSION, CLOSE, idle),
            Ok(None),
            "the floor's own read starts the wait"
        );
        book
    }

    /// The US row is the broker's dollar pieces added — Σ 평가금액 + 주문가능현금 + 미체결 매수
    /// 금액 — with its cash the last two, the basis naming the three answers in `source`, the
    /// figures the paper answer does not state absent (never 0), and its instant the latest piece.
    #[test]
    fn a_us_day_is_the_brokers_dollar_pieces_added_with_its_basis_stated() {
        let mut book = us_book();
        let mut read = us_read(settled());
        balance_mut(&mut read).orders_read = Some(crate::execution::BrokerOrdersRead {
            as_of_ns: settled() + MINUTE,
            filled: Vec::new(),
        });
        let row = book
            .account_day(&read, SESSION, CLOSE, idle)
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
            "US 합산 — 총평가 = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + VTTS3035R 미체결매수 + \
             미정산 현금 · 현금 = 뒤 셋 · KIS 정산 일괄 뒤 읽기(금요일분 = 월요일)"
        );
        assert!(
            row.source.chars().count() <= 128,
            "account_day.source holds at most 128 characters"
        );
        assert_eq!(row.as_of_ns, settled() + MINUTE);
    }

    /// 정민님 2026-11-04 (US-PAPER-1 10-30): KIS settles a Friday in Monday's batch. Read 07:50 KST
    /// Saturday the 주문가능현금 was 30,018.19 (the live row 91,211.65); Monday 07:28 KST it was
    /// 36,980.09. So the Saturday read makes no row, and the row is Monday's settled read — New
    /// York's Sunday — of Friday's holdings (61,193.46) + 36,980.09 = 98,173.55, its 미정산 현금
    /// zero past the floor.
    #[test]
    fn a_friday_session_is_read_after_mondays_batch() {
        let close = chrono::DateTime::parse_from_rfc3339("2026-10-30T20:00:00Z")
            .expect("10-30 16:00 EDT")
            .timestamp_nanos_opt()
            .expect("in range");
        let instant = |text: &str| {
            chrono::DateTime::parse_from_rfc3339(text)
                .expect("an instant")
                .timestamp_nanos_opt()
                .expect("in range")
        };
        let read = |at_ns: i64, orderable: i64| {
            let mut read = us_read(at_ns);
            read.orderable_cash = Some(money(orderable, 4));
            read.deposit = Some(money(0, 4));
            let balance = balance_mut(&mut read);
            balance.unfilled_buy_amount = Some(money(0, 4));
            balance.unsettled_cash = Some(money(0, 4));
            balance.held_instruments = Some(1);
            balance.holdings = vec![us_row("MMSI", Some("61193.4600"))];
            read
        };
        let mut book = NoteBook::default();
        for saturday in [
            "2026-10-30T22:50:15Z",
            "2026-10-30T22:56:00Z",
            "2026-10-31T05:00:00Z",
        ] {
            assert_eq!(
                book.account_day(
                    &read(instant(saturday), 300_181_900),
                    "2026-10-30",
                    close,
                    idle
                ),
                Ok(None),
                "{saturday}: no batch has settled Friday"
            );
        }
        // Monday 07:45 KST starts the still-cash wait; five minutes later the row.
        assert_eq!(
            book.account_day(
                &read(instant("2026-11-01T22:45:00Z"), 369_800_900),
                "2026-10-30",
                close,
                idle
            ),
            Ok(None)
        );
        let row = book
            .account_day(
                &read(instant("2026-11-01T22:50:00Z"), 369_800_900),
                "2026-10-30",
                close,
                idle,
            )
            .expect("a complete read")
            .expect("Friday's row");
        assert_eq!(row.session, "2026-10-30");
        assert_eq!(row.total_eval_raw, 981_735_500, "98,173.55");
        assert_eq!(row.cash_raw, 369_800_900, "36,980.09");
        assert_eq!(row.orderable_raw, Some(369_800_900));
    }

    /// A US read missing a piece — 주문가능현금, 미체결 매수 금액, a row's 평가금액, a row's
    /// quantity, the orders read, the 미정산 현금 (an unsettled session whose settlement execd
    /// cannot establish) — makes no row, never a partial total: the reason names the piece and is
    /// stated once until it changes.
    #[test]
    fn a_us_day_with_a_missing_piece_has_no_row_and_states_why() {
        type Strip = fn(&mut BrokerCashObservation);
        let at = settled();
        let cases: [(&str, Strip); 6] = [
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
            ("미정산 현금", |read| {
                balance_mut(read).unsettled_cash = None;
            }),
        ];
        for (piece, strip) in cases {
            let mut book = us_book();
            let mut read = us_read(at);
            strip(&mut read);
            let (fresh, why) = book
                .account_day(&read, SESSION, CLOSE, idle)
                .expect_err("no row without every piece");
            assert!(fresh, "{piece}: stated the first time");
            assert!(why.contains(piece), "{piece}: {why}");
            assert!(why.contains("never a partial sum"), "{why}");
            let (fresh, _) = book
                .account_day(&read, SESSION, CLOSE, idle)
                .expect_err("still no row");
            assert!(!fresh, "{piece}: the same reason is not stated again");
            // The whole read makes the row once the piece is there.
            assert!(matches!(
                book.account_day(&us_read(at), SESSION, CLOSE, idle),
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
            .account_day(
                &kr_read(CLOSE + MINUTE / 2, None),
                SESSION,
                CLOSE,
                not_asked,
            )
            .expect_err("a read without the day's fees is not complete");
        assert!(fresh && why.contains("금일제비용"), "{why}");
        let first = book
            .account_day(
                &kr_read(CLOSE + MINUTE, Some(13_306)),
                SESSION,
                CLOSE,
                not_asked,
            )
            .expect("complete")
            .expect("the session's row");
        assert_eq!(
            (first.fees_raw, first.total_eval_raw, first.cash_raw),
            (Some(13_306), 100_000_000, 50_000_000)
        );
        assert_eq!(first.as_of_ns, CLOSE + MINUTE);
        book.committed(&[], std::slice::from_ref(&first), &[]);
        assert!(book.recorded("KR-PAPER-1", SESSION));
        let evening = kr_read(CLOSE + 321 * MINUTE, Some(0));
        assert_eq!(
            book.account_day(&evening, SESSION, CLOSE, not_asked),
            Ok(None)
        );
        // The next session's read is its own row, not this one's.
        assert!(matches!(
            book.account_day(&evening, "2026-10-27", CLOSE, not_asked),
            Ok(Some(_))
        ));
    }

    /// A read before the close sets no row — the balance answer's, or (the row's pieces) the cash
    /// answer's or the US orders read's (US: before the settle floor) — and the first read after
    /// it is the one that does.
    #[test]
    fn a_read_before_the_close_does_not_set_the_day() {
        let mut book = NoteBook::default();
        assert_eq!(
            book.account_day(
                &kr_read(CLOSE - MINUTE, Some(9_000)),
                SESSION,
                CLOSE,
                not_asked
            ),
            Ok(None)
        );
        let mut cash_before = kr_read(CLOSE + MINUTE, Some(13_306));
        cash_before.as_of_ns = Some(CLOSE - MINUTE);
        assert_eq!(
            book.account_day(&cash_before, SESSION, CLOSE, not_asked),
            Ok(None)
        );
        let row = book
            .account_day(
                &kr_read(CLOSE + 2 * MINUTE, Some(13_306)),
                SESSION,
                CLOSE,
                not_asked,
            )
            .expect("complete")
            .expect("the first read after the close");
        assert_eq!(row.as_of_ns, CLOSE + 2 * MINUTE);

        let mut book = NoteBook::default();
        assert_eq!(
            book.account_day(&us_read(CLOSE - MINUTE), SESSION, CLOSE, idle),
            Ok(None)
        );
        let mut book = us_book();
        let mut orders_before = us_read(settled());
        balance_mut(&mut orders_before).orders_read = Some(crate::execution::BrokerOrdersRead {
            as_of_ns: floor() - MINUTE,
            filled: Vec::new(),
        });
        assert_eq!(
            book.account_day(&orders_before, SESSION, CLOSE, idle),
            Ok(None)
        );
        let mut balance_before = us_read(settled());
        balance_mut(&mut balance_before).as_of_ns = floor() - MINUTE;
        assert_eq!(
            book.account_day(&balance_before, SESSION, CLOSE, idle),
            Ok(None)
        );
        let mut fill_since = us_read(settled());
        balance_mut(&mut fill_since).active_after = vec!["US:MNST".to_owned()];
        assert_eq!(
            book.account_day(&fill_since, SESSION, CLOSE, idle),
            Ok(None)
        );
        assert!(matches!(
            book.account_day(&us_read(settled()), SESSION, CLOSE, idle),
            Ok(Some(_))
        ));
    }

    /// The settle floor is the first 07:45 KST at or after the close: the US close of 2026-10-27
    /// (16:00 EDT = 05:00 KST 10-28) settles from 07:45 KST that morning; a close after 07:45 KST
    /// (an instant past it) from the next morning's.
    #[test]
    fn the_us_settle_floor_is_the_first_0745_kst_after_the_close() {
        let utc = |d: u32, h: u32, m: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 10, d)
                .and_then(|date| date.and_hms_opt(h, m, 0))
                .map(|at| at.and_utc().timestamp_nanos_opt().expect("in range"))
                .expect("a date")
        };
        // 2026-10-27 20:00 UTC = 05:00 KST 10-28 → 22:45 UTC = 07:45 KST 10-28.
        assert_eq!(us_settle_floor_ns(utc(27, 20, 0)), Some(utc(27, 22, 45)));
        // Exactly 07:45 KST is its own floor; a minute later waits for the next morning.
        assert_eq!(us_settle_floor_ns(utc(27, 22, 45)), Some(utc(27, 22, 45)));
        assert_eq!(us_settle_floor_ns(utc(27, 22, 46)), Some(utc(28, 22, 45)));
        // A Friday's close (05:00 KST Saturday) settles in Monday's batch: 07:45 KST Monday.
        assert_eq!(
            us_settle_floor_ns(utc(30, 20, 0)),
            Some(utc(30, 22, 45) + 2 * 86_400 * 1_000_000_000)
        );
    }

    /// 2026-10-28 US-PAPER-1: the 10-27 row was read at 05:00:15 KST, before KIS's overnight batch
    /// (주문가능현금 7,900.63 + IBM's open buy 2,435.90 + Σ 평가금액 → 97,655.19, $626 low). Now
    /// no read before 07:45 KST makes the row; from there the 주문가능현금 must stand still five
    /// minutes and execd hold nothing working — a moved figure starts the wait again. The row is
    /// the settled pieces: Σ 평가금액 87,329.56 + 주문가능현금 10,962.63 + no buy held (IBM sealed by
    /// execd) = 98,292.19.
    #[test]
    fn a_kis_paper_us_row_waits_for_the_batch_a_still_cash_and_no_working_order() {
        let at = |kst_h: i64, kst_m: i64, s: i64| {
            // CLOSE is 17:00 KST; the floor 07:45 KST the next morning.
            floor() + ((kst_h - 7) * 60 + kst_m - 45) * MINUTE + s * 1_000_000_000
        };
        let read = |at_ns: i64, orderable: i64, unfilled: i64| {
            let mut read = us_read(at_ns);
            read.orderable_cash = Some(money(orderable, 4));
            read.deposit = Some(money(0, 4));
            let balance = balance_mut(&mut read);
            balance.unfilled_buy_amount = Some(money(unfilled, 4));
            balance.unsettled_cash = Some(money(0, 4));
            balance.held_instruments = Some(1);
            balance.holdings = vec![us_row("IBM", Some("87329.5600"))];
            read
        };
        let mut book = NoteBook::default();
        // Before the batch (05:00 KST): no row, whatever the figures.
        assert_eq!(
            book.account_day(
                &read(at(5, 0, 15), 79_006_300, 24_359_000),
                SESSION,
                CLOSE,
                idle
            ),
            Ok(None)
        );
        // After the batch but before the floor: still none.
        assert_eq!(
            book.account_day(&read(at(7, 36, 8), 109_626_300, 0), SESSION, CLOSE, idle),
            Ok(None)
        );
        // From the floor the cash must stand still five minutes.
        assert_eq!(
            book.account_day(&read(at(7, 45, 0), 109_626_200, 0), SESSION, CLOSE, idle),
            Ok(None)
        );
        // It moved: the wait starts again from 07:46.
        assert_eq!(
            book.account_day(&read(at(7, 46, 0), 109_626_300, 0), SESSION, CLOSE, idle),
            Ok(None)
        );
        assert_eq!(
            book.account_day(&read(at(7, 50, 59), 109_626_300, 0), SESSION, CLOSE, idle),
            Ok(None),
            "four minutes 59 seconds still"
        );
        // Still five minutes, but execd holds an order of the account working.
        assert_eq!(
            book.account_day(&read(at(7, 51, 0), 109_626_300, 0), SESSION, CLOSE, || true),
            Ok(None)
        );
        let row = book
            .account_day(&read(at(7, 51, 30), 109_626_300, 0), SESSION, CLOSE, idle)
            .expect("complete")
            .expect("settled");
        assert_eq!(row.scale, 4);
        assert_eq!(row.total_eval_raw, 982_921_900, "98,292.19");
        assert_eq!(row.cash_raw, 109_626_300);
        assert_eq!(row.orderable_raw, Some(109_626_300));
        assert_eq!(row.as_of_ns, at(7, 51, 30));
    }
}
