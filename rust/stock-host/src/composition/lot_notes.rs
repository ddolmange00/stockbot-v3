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
//! **An account's session row** is the broker's balance answer of the session's date once the
//! session has closed — at the close, from the latest answer, and again when a later answer of
//! the same date says otherwise. The broker's figures only (AGENTS §2): no total, no row — stated
//! once a session (`BROKER_TOTAL_NOT_STATED`), never a zero.
//!
//! Nothing here decides, and no decision reads it.

use std::collections::BTreeMap;

use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::{AccountDay, LotNote};

use super::manage::{LotNoteDraft, ManageRuntime, NoteKind};
use crate::execution::BrokerCashObservation;

/// The rule of a backfilled `EXIT` note: a lot closed by a build that wrote no lot notes.
pub(super) const CLOSED_BEFORE_LOT_NOTES: &str = "CLOSED_BEFORE_LOT_NOTES";

/// The record of a broker answer without the account's total ([`NoteBook::account_day`]).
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
    /// date, the session closed): `Ok(None)` when the last committed row says the same, `Err`
    /// with why when the broker's answer cannot make one (stated when it changes — `note` is
    /// whether it did).
    pub(super) fn account_day(
        &mut self,
        cash: &BrokerCashObservation,
        session: &str,
    ) -> Result<Option<AccountDay>, (bool, String)> {
        let account = cash.account_id.clone();
        let gap = |book: &mut NoteBook, why: String| {
            let fresh = book.day_gaps.get(&account) != Some(&why);
            book.day_gaps.insert(account.clone(), why.clone());
            Err((fresh, why))
        };
        let Some(balance) = cash.balance.as_ref() else {
            return Ok(None);
        };
        let Some(total) = balance.total_eval else {
            return gap(
                self,
                format!(
                    "{account} {session}: the broker's balance answer ({}) states no total \
                     (총평가금액) — no session row",
                    balance.source_tr
                ),
            );
        };
        let Some(deposit) = cash.deposit else {
            return gap(
                self,
                format!(
                    "{account} {session}: the broker's answer states no deposit (예수금) — no \
                     session row"
                ),
            );
        };
        if deposit.scale() != total.scale()
            || cash
                .orderable_cash
                .is_some_and(|orderable| orderable.scale() != total.scale())
            || balance
                .fees_today
                .is_some_and(|fees| fees.scale() != total.scale())
        {
            return gap(
                self,
                format!(
                    "{account} {session}: the broker's figures are not at one money scale — no \
                     session row"
                ),
            );
        }
        self.day_gaps.remove(&account);
        let row = AccountDay {
            session: session.to_owned(),
            account_id: account.clone(),
            market: cash.market.code().to_owned(),
            currency: match cash.market {
                MarketId::Kr => "KRW",
                MarketId::Us => "USD",
            }
            .to_owned(),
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
        };
        let said = self.days.get(&(account, session.to_owned()));
        let same = said.is_some_and(|said| {
            AccountDay {
                as_of_ns: row.as_of_ns,
                source: row.source.clone(),
                ..said.clone()
            } == row
        });
        if same || said.is_some_and(|said| said.as_of_ns > row.as_of_ns) {
            return Ok(None);
        }
        Ok(Some(row))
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
}
