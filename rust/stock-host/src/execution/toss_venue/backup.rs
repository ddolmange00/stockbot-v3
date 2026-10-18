//! The broker-side backup stops (safety audit 2026-10-14, CRIT-1 and its MED
//! sizing rule): **one** conditional `SINGLE` `MARKET` `SELL` per symbol, sized
//! `min(Σ live lots of the symbol, the broker's quantity)` less what our own
//! `SELL`s already commit, its trigger the highest of the lots' backup triggers
//! (raise-only).
//!
//! Every state is written to execd's ledger ([`BackupLedger`],
//! `execution.sqlite` `toss_backup_stops`) **before** the write it precedes; a
//! ledger write that fails sends nothing. A restart seats the ledger and writes
//! nothing until Toss's `OPEN` conditional list, read after the seat, has been
//! reconciled against it. An answer that was lost — a create, a modify, a
//! cancel, a `404` of either — is never read as "gone": inside a create key's
//! window the same create is asked again; otherwise only the list, received
//! after the write settled, decides — the one standing on the symbol that is
//! exactly the ledger row (our shape for certain, its shares, its trigger) is
//! adopted, none clears the row, several go to an operator (re-audit 5: a lost
//! answer never adopts a conditional by shape alone — the owner's own manual
//! one would then be modified or cancelled). A create is never made while the
//! list shows one of our kind standing on the symbol that the ledger does not
//! know. At the boot's reconcile every conditional of our kind on a symbol with
//! no ledger row and no live lot is stated for an operator
//! ([`BackupOutcome::Foreign`]) and never touched: an order this venue did not
//! place is never modified or cancelled.
//!
//! Before our own `SELL` on a symbol, the conditional is reduced to what the
//! `SELL` leaves (`[U]` a `WATCHING` conditional reserves sellable quantity —
//! taken as yes): the `SELL` waits, never longer than
//! [`BACKUP_SELL_HOLD_NS`], for the next sync to do it — a protective exit is
//! never held behind a backup write that does not answer (AGENTS §2). A waiting
//! `SELL` commits its shares only that long (safety audit 3 HIGH-1): one the
//! chain never sends again stops counting then, and the conditional is sized
//! back to the whole lot; a symbol whose lots the broker's holdings do not show,
//! with nothing of ours selling them, is an operator's
//! ([`BACKUP_STOP_UNCOVERED`]), never a silent zero.
//!
//! A conditional lives until its expiry date ([`BACKUP_STOP_LIFETIME_DAYS`],
//! within the spec's one year), and there is no holding-time limit: a standing
//! one whose expiry is [`BACKUP_STOP_RENEW_WITHIN_DAYS`] away or fewer is
//! restated by a modify with a fresh expiry, its shares and trigger as they
//! were (re-audit 2). Every whole `OPEN` list read after the boot's — at least
//! every [`BACKUP_LIST_REFRESH_NS`] — is held against the `WATCHING` rows: one
//! whose conditional the list does not show, read after its last write
//! settled, may have lapsed outside this venue (fired, expired, cancelled in
//! the app) — or the list lags. It is `UNKNOWN`, and its own read (`GET
//! /api/v1/conditional-orders/{id}`, safety audit 3 MED-2) decides: standing,
//! it is the row's again; ended or `404`, the row is cleared, an operator is
//! told ([`BACKUP_STOP_VANISHED`]) and while the lot is open the next sync
//! places a new one — never beside a conditional of our kind that may stand.
//! A conditional this venue placed is never cleared on a list alone (a lost
//! modify's or cancel's included). The same lists are held against each
//! settled `WATCHING` row for another conditional of our kind on its symbol
//! (MED-2): one whose id this venue superseded, standing exactly as it was, is
//! a duplicate of ours and is cancelled — an operator told
//! ([`BACKUP_STOP_DUPLICATE`]) only when that cancel does not take; one it
//! cannot prove its own (the owner's own stop, or one of ours from before a
//! restart) is a notice that blocks nothing ([`BACKUP_STOP_FOREIGN`]) and is
//! never touched.

use super::*;

/// How often the `OPEN` conditional list is read while every row is
/// `WATCHING` (a health read; a lost answer reads it at once).
pub const BACKUP_LIST_REFRESH_NS: i64 = 60 * 1_000_000_000;
/// How long after a conditional write the list may answer for it.
pub const BACKUP_SETTLE_NS: i64 = 30 * 1_000_000_000;
/// The longest our own `SELL` waits for its symbol's conditional to be reduced.
pub const BACKUP_SELL_HOLD_NS: i64 = 5 * 1_000_000_000;
/// The prefix of an escalation for a conditional of our kind standing on a
/// guarded symbol that the ledger does not know: never created beside.
pub const BACKUP_STOP_ORPHAN: &str = "BACKUP_STOP_ORPHAN";
/// The prefix of an operator notice for a conditional of our kind this venue
/// did not place (re-audit 5): never modified or cancelled.
pub const BACKUP_STOP_FOREIGN: &str = "BACKUP_STOP_FOREIGN";
/// The prefix of an escalation for a symbol whose lots hold shares while the
/// broker's holdings show none of them and no `SELL` of ours works or waits
/// there (safety audit 3 HIGH-1): no backup stop can be sized, whatever stands
/// is kept as it is, and an operator reconciles. Raised only once the
/// mismatch has outlasted [`TossLiveVenueConfig::unknown_escalate_after_ns`]
/// on a holdings answer received after it began — a lot the runtime books a
/// moment before the broker's holdings refresh is not one.
pub const BACKUP_STOP_UNCOVERED: &str = "BACKUP_STOP_UNCOVERED";
/// The prefix of an escalation for a duplicate of ours (safety audit 3 MED-2,
/// lead 2026-10-15): a conditional whose id this venue superseded stands again,
/// exactly as it was, beside the one a `WATCHING` row names, and its cancel was
/// refused, lost or not sent. A duplicate whose cancel takes tells nobody; a
/// conditional of our kind this venue cannot prove its own is a
/// [`BACKUP_STOP_FOREIGN`] notice, never this.
pub const BACKUP_STOP_DUPLICATE: &str = "BACKUP_STOP_DUPLICATE";
/// The prefix of an operator notice for a backup stop replaced across a
/// capital action (8th audit part B): its trigger stood on the price basis
/// before the action, and it was cancelled and placed again on the lots' basis
/// — before the ex-date's session, since the runtime re-bases its lots at the
/// ex-date's market-local midnight. It blocks nothing.
pub const BACKUP_STOP_REBASED: &str = "BACKUP_STOP_REBASED";
/// The prefix of the escalation for a backup stop whose trigger cannot be put
/// on the lots' price basis (8th audit part B): the lots of the symbol state
/// two factors for one action, the re-based trigger is not a price, or the
/// ledger states a share action begun since the backup was placed that no lot
/// of the symbol carries (the runtime did not apply it — its lots' stops are
/// on the old basis). The backup is cancelled and none is placed while it
/// holds: a wrong backup sells the whole position at the next open, none
/// leaves the runtime's own stop to protect the lot.
pub const BACKUP_STOP_REBASE_UNKNOWN: &str = "BACKUP_STOP_REBASE_UNKNOWN";
/// The prefix of an operator notice for an instrument whose ledger of share
/// actions did not read: its backup stop is judged from the lots' own
/// rebases alone. It blocks nothing.
pub const BACKUP_STOP_REBASE_UNCHECKED: &str = "BACKUP_STOP_REBASE_UNCHECKED";
/// How long after this venue first sees a ledger share action begun its lots
/// may still not carry it before a backup stop placed before the action is
/// held off ([`BACKUP_STOP_REBASE_UNKNOWN`]): the runtime re-bases its lots at
/// its next tick once the ledger states the action, and the lots reach the
/// venue at the next protection read (`live_config::LIVE_PROTECTION_READ_NS`,
/// 5 s). An ex-date's action begins at its market-local midnight, hours before
/// any session. `[U]` prior: one minute.
pub const REBASE_APPLY_GRACE_NS: i64 = 60 * 1_000_000_000;
/// The spelling of a capital action the runtime derived from the broker's
/// holding while the ledger stated no factor (`composition::manage`'s
/// `BROKER_QTY_SUFFIX`): `<identity>:BROKER_QTY` — the lot carries the action.
const DERIVED_ACTION_SUFFIX: &str = ":BROKER_QTY";
/// Most superseded conditionals remembered per symbol.
const MAX_SUPERSEDED: usize = 8;

/// How a lot's backup follows its TP1 guard (FLOW-1018 §1-7, lead T2.2 item 4,
/// 2026-10-18): the guarded shares' stop is the higher of the guard's line and
/// the lot's own stop (the lot's stop protects every share,
/// `stock_position` `on_tp1_guard_set`), the rest's is the lot's stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupLines {
    /// One conditional for the whole quantity at the lot's lowest stop — its
    /// structural stop, whatever the guard (lead 2026-10-18: the backup is the
    /// loss limit, the guard is profit protection), the lot down to its
    /// guarded shares included. What the venue places
    /// ([`PLACED_BACKUP_LINES`]).
    Single,
    /// One conditional per line, were Toss to take several on one symbol: the
    /// guarded shares at their stop, the rest at the lot's.
    PerLine,
}

/// The lines the venue places: [`BackupLines::Single`] (lead decision
/// 2026-10-18). "Lowest stop" is within one lot: the structural stop, never
/// the guard's line — the backup is the loss limit, the guard is profit
/// protection; across the lots of a symbol the highest-trigger rule stays
/// (`wanted`), so no lot loses past its own stop. Single fully protects the
/// loss limit.
///
/// [`BackupLines::PerLine`] stays planned, not placed — **measure at ON**: it
/// is placed only once a Toss ON measurement shows more than one conditional
/// order standing per symbol. `[U]` Toss's openapi (1.2.24,
/// `docs/research/2026-10-14-toss-openapi`) states no per-symbol limit either
/// way, and the backup ledger holds one conditional per symbol
/// (`toss_backup_stops` key `(account_id, symbol)`, the orphan / duplicate /
/// adoption rules of this module); placing it needs that key widened to the
/// line (an `execution.sqlite` generation) and those rules per line.
pub const PLACED_BACKUP_LINES: BackupLines = BackupLines::Single;

/// One leg of a lot's backup: `qty` shares whose stop is `stop`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackupLeg {
    /// The shares, at the lot's scale.
    pub qty: Qty,
    /// Their stop, on the lot's price basis (the trigger is
    /// [`TossLiveVenue::backup_trigger`] of it).
    pub stop: Price,
}

/// The legs of `lot`'s backup under `lines`, the highest stop first (T2.2
/// item 4). A lot with no guard — or one whose guard does not state its shares
/// or line at the lot's scales — is one leg at its stop; legs at one stop are
/// one leg. Empty for a lot with no shares.
pub fn backup_legs(lot: &LiveLotProtection, lines: BackupLines) -> Vec<BackupLeg> {
    if lot.qty.raw() <= 0 {
        return Vec::new();
    }
    let structural = BackupLeg {
        qty: lot.qty,
        stop: lot.stop,
    };
    let Some(guard) = lot.tp1_guard.filter(|guard| {
        guard.qty.scale() == lot.qty.scale()
            && guard.line.scale() == lot.stop.scale()
            && guard.qty.raw() > 0
    }) else {
        return vec![structural];
    };
    let guarded = guard.qty.raw().min(lot.qty.raw());
    let guarded_stop = if guard.line.raw() > lot.stop.raw() {
        guard.line
    } else {
        lot.stop
    };
    match lines {
        // The loss limit: the structural stop for every share.
        BackupLines::Single => vec![structural],
        // Both parts at one price: one leg.
        BackupLines::PerLine if guarded_stop == lot.stop => vec![structural],
        // All it holds is guarded: one leg at the guarded shares' stop.
        BackupLines::PerLine if guarded >= lot.qty.raw() => vec![BackupLeg {
            qty: lot.qty,
            stop: guarded_stop,
        }],
        BackupLines::PerLine => {
            let (Ok(guarded_qty), Ok(rest_qty)) = (
                Qty::new(guarded, lot.qty.scale()),
                Qty::new(lot.qty.raw() - guarded, lot.qty.scale()),
            ) else {
                return vec![structural];
            };
            vec![
                BackupLeg {
                    qty: guarded_qty,
                    stop: guarded_stop,
                },
                BackupLeg {
                    qty: rest_qty,
                    stop: lot.stop,
                },
            ]
        }
    }
}

/// The stop the placed backup takes for `lot` ([`PLACED_BACKUP_LINES`]): its
/// one leg's — the lot's structural stop.
fn placed_stop(lot: &LiveLotProtection) -> Price {
    backup_legs(lot, PLACED_BACKUP_LINES)
        .first()
        .map_or(lot.stop, |leg| leg.stop)
}

/// A symbol whose backup stop is held off ([`BACKUP_STOP_REBASE_UNKNOWN`]).
#[derive(Clone, Debug)]
pub(super) struct RebaseBlock {
    /// The ledger action that waits to reach the lots, when that is why: the
    /// block lifts once a lot of the symbol carries it. `None`: judged again at
    /// every sync.
    action: Option<String>,
}

/// What the capital actions of a symbol's lots ask of its standing backup
/// stop (8th audit part B).
enum Rebase {
    /// On the lots' basis: kept as it is.
    Keep,
    /// Not judged this sync — a ledger action inside its grace, or lots that
    /// cannot be sized yet: kept as it is, nothing written for the symbol,
    /// its basis not recorded.
    Defer,
    /// On an older basis: cancelled and placed again at `trigger`, on the
    /// lots' basis.
    Replace { trigger: Price, why: String },
    /// The lots' basis cannot be established for it.
    Block { action: Option<String>, why: String },
}

/// Whether the applied action `action` is the ledger action `identity` —
/// applied from the ledger, or derived from the broker's holding.
fn names(action: &str, identity: &str) -> bool {
    action == identity
        || action
            .strip_suffix(DERIVED_ACTION_SUFFIX)
            .is_some_and(|derived| derived == identity)
}

/// Whether `basis` carries the ledger action `identity` (applied from the
/// ledger, or derived from the broker's holding).
fn carries(basis: &BTreeMap<String, LotRebase>, identity: &str) -> bool {
    basis.keys().any(|action| names(action, identity))
}

/// Whether `lot` itself carries the ledger action `identity` (T2.2 item 1).
fn lot_carries(lot: &LiveLotProtection, identity: &str) -> bool {
    lot.rebases
        .iter()
        .any(|rebase| names(&rebase.action_id, identity))
}

/// The price factors of `basis`, by action.
fn factors(basis: &BTreeMap<String, LotRebase>) -> BTreeMap<String, stock_position::QtyFactor> {
    basis
        .iter()
        .map(|(action, rebase)| (action.clone(), rebase.price_factor))
        .collect()
}

impl BackupState {
    /// The ledger spelling.
    pub const fn code(self) -> &'static str {
        match self {
            BackupState::PendingCreate => "PENDING_CREATE",
            BackupState::Watching => "WATCHING",
            BackupState::PendingModify => "PENDING_MODIFY",
            BackupState::PendingCancel => "PENDING_CANCEL",
            BackupState::Unknown => "UNKNOWN",
        }
    }

    /// The state of a ledger spelling.
    pub fn parse(code: &str) -> Option<BackupState> {
        match code {
            "PENDING_CREATE" => Some(BackupState::PendingCreate),
            "WATCHING" => Some(BackupState::Watching),
            "PENDING_MODIFY" => Some(BackupState::PendingModify),
            "PENDING_CANCEL" => Some(BackupState::PendingCancel),
            "UNKNOWN" => Some(BackupState::Unknown),
            _ => None,
        }
    }
}

/// What one symbol's conditional should be now.
#[derive(Clone, Debug)]
struct Wanted {
    instrument: String,
    /// Shares, at the lots' scale; `<= 0` = none.
    qty: Qty,
    trigger: Price,
    /// A `SELL` of ours waits on this symbol's conditional (a live hold,
    /// [`TossLiveVenue::hold_live`]).
    holds_sell: bool,
    /// The lots' shares, raw at their scale.
    lots: i128,
    /// The broker's shares of the symbol, raw at the lots' scale.
    broker: i128,
    /// What our own `SELL`s that may work at Toss commit, raw at the lots'
    /// scale ([`TossLiveVenue::working_sells`]).
    working: i128,
}

impl Wanted {
    /// Safety audit 3 HIGH-1: the lots hold shares, nothing of ours sells
    /// them — no `SELL` works or waits on the symbol — and still no
    /// conditional can be sized: the broker's holdings show none of them.
    fn uncovered(&self) -> bool {
        self.qty.raw() <= 0 && self.lots > 0 && self.working <= 0 && !self.holds_sell
    }
}

/// A whole TossDec at `scale`, raw; `None` when it does not divide out.
fn units(value: TossDec, scale: u8) -> Option<i128> {
    value.units_at(scale)
}

/// Whether a conditional expiring on `expire_date` (`YYYY-MM-DD`, as sent) is
/// due its renewal at `now_ns`: [`BACKUP_STOP_RENEW_WITHIN_DAYS`] days or fewer
/// left by KST date — or a date that does not parse, restated well-formed.
pub fn renewal_due(expire_date: &str, now_ns: i64) -> bool {
    let today = chrono::NaiveDate::parse_from_str(&kst_date(now_ns), "%Y%m%d");
    let expiry = chrono::NaiveDate::parse_from_str(expire_date, "%Y-%m-%d");
    match (today, expiry) {
        (Ok(today), Ok(expiry)) => (expiry - today).num_days() <= BACKUP_STOP_RENEW_WITHIN_DAYS,
        _ => true,
    }
}

impl TossLiveVenue {
    /// Seats the ledger's rows of this account (a restarted venue): a row a
    /// write left in flight is a lost answer. No conditional write is made
    /// until the `OPEN` list read after this seat has been reconciled.
    pub fn seat_backups(&mut self, rows: Vec<BackupStop>, now_ns: i64) {
        self.backups = rows
            .into_iter()
            .map(|mut row| {
                if row.state != BackupState::Watching {
                    row.state = BackupState::Unknown;
                }
                (row.symbol.clone(), row)
            })
            .collect();
        self.backup_seated_ns = Some(now_ns);
        self.backup_reconciled = false;
    }

    /// Whether the ledger has been seated and reconciled against Toss's list.
    pub const fn backups_reconciled(&self) -> bool {
        self.backup_reconciled
    }

    fn ask_conditionals(&mut self, now_ns: i64) {
        if self
            .conditional_asked_ns
            .is_none_or(|at| now_ns.saturating_sub(at) >= ROW_REFRESH_NS)
        {
            self.io.request_conditional_orders();
            self.conditional_asked_ns = Some(now_ns);
        }
    }

    /// The newest whole `OPEN` conditional list received at or after
    /// `since_ns`.
    fn conditional_list(&self, since_ns: i64) -> Option<Vec<TossConditional>> {
        self.io
            .conditional_orders()
            .filter(|list| list.at_ns >= since_ns)
            .map(|list| list.value)
    }

    /// The conditionals of our kind that stand (or may: an unknown status or
    /// shape counts) on `symbol`.
    fn standing<'a>(list: &'a [TossConditional], symbol: &str) -> Vec<&'a TossConditional> {
        list.iter()
            .filter(|item| {
                item.active && item.ours_shape && item.symbol.eq_ignore_ascii_case(symbol)
            })
            .collect()
    }

    /// Whether `item` is exactly what `row` states (re-audit 5): standing, our
    /// shape for certain, the symbol, the shares and the trigger.
    fn exactly(item: &TossConditional, row: &BackupStop) -> bool {
        item.active
            && item.shape_certain
            && item.symbol.eq_ignore_ascii_case(&row.symbol)
            && item.quantity.to_fixed(row.qty.scale()) == Some(row.qty)
            && item
                .trigger
                .and_then(|trigger| trigger.to_fixed(row.trigger.scale()))
                == Some(row.trigger)
    }

    /// The symbol `instrument` trades under here.
    fn symbol_of_instrument(&self, instrument: &str) -> Option<String> {
        self.symbols
            .get(instrument)
            .map(|symbol| symbol.symbol().to_string())
    }

    /// Whether `hold` still holds its `SELL`'s shares at `now_ns` (safety audit
    /// 3 HIGH-1): younger than [`BACKUP_SELL_HOLD_NS`]. An older one counts no
    /// more — its `SELL` goes at its next send unheld, and one that is never
    /// sent again (the chain settled it without a send: a runner cancel, a
    /// refusal before the send, the resend window closed) commits nothing at
    /// the broker. It is kept until it goes or its intent ends
    /// ([`TossLiveVenue::prune_sell_holds`]): dropped earlier, the next send
    /// would start a fresh wait.
    fn hold_live(hold: &SellHold, now_ns: i64) -> bool {
        now_ns.saturating_sub(hold.since_ns) < BACKUP_SELL_HOLD_NS
    }

    /// What our own `SELL`s commit on `symbol` at `scale` at `now_ns`: what
    /// works at Toss ([`TossLiveVenue::working_sells`]) and what waits on the
    /// conditional ([`TossLiveVenue::held_sells`]).
    fn committed_sells(&self, symbol: &str, scale: u8, now_ns: i64) -> i128 {
        self.working_sells(symbol, scale, now_ns) + self.held_sells(symbol, scale, now_ns)
    }

    /// Every live hold's shares on `symbol` at `scale` — our own `SELL`s
    /// waiting on the conditional ([`TossLiveVenue::backup_holds_sell`]).
    fn held_sells(&self, symbol: &str, scale: u8, now_ns: i64) -> i128 {
        self.sell_holds
            .values()
            .filter(|hold| {
                hold.symbol.eq_ignore_ascii_case(symbol) && Self::hold_live(hold, now_ns)
            })
            .map(|hold| units(TossDec::of_fixed(hold.qty), scale).unwrap_or(0))
            .sum()
    }

    /// What our own `SELL`s that may work at Toss commit on `symbol` at
    /// `scale`: the remaining shares of every working one (its row, or its
    /// whole order before a row; a row whose status this build does not know
    /// counts). An intent whose hold is live has not been sent.
    fn working_sells(&self, symbol: &str, scale: u8, now_ns: i64) -> i128 {
        let mut committed = 0_i128;
        for (intent, live) in &self.orders {
            if live.side != Some(Side::Sell)
                || self
                    .symbol_of_instrument(live.instrument.as_str())
                    .is_none_or(|own| !own.eq_ignore_ascii_case(symbol))
            {
                continue;
            }
            if self
                .sell_holds
                .get(intent)
                .is_some_and(|hold| Self::hold_live(hold, now_ns))
            {
                continue;
            }
            let row = live.order_id.as_ref().and_then(|id| self.rows.get(id));
            match row {
                Some(row) if row.status.is_working() == Some(false) => {}
                Some(row) => {
                    let ordered = units(row.quantity, scale).unwrap_or(0);
                    let filled = units(row.filled_quantity, scale).unwrap_or(0);
                    committed += (ordered - filled).max(0);
                }
                None if live.order_id.is_some() => {
                    committed += live
                        .qty
                        .and_then(|qty| units(TossDec::of_fixed(qty), scale))
                        .unwrap_or(0);
                }
                None => {}
            }
        }
        committed
    }

    /// The broker's quantity of `symbol` at `scale`, from the holdings answer.
    fn broker_quantity(&self, symbol: &str, scale: u8) -> Option<i128> {
        let holdings = self.io.account().holdings?;
        Some(
            holdings
                .value
                .iter()
                .filter(|holding| holding.symbol.eq_ignore_ascii_case(symbol))
                .filter_map(|holding| units(holding.quantity, scale))
                .sum(),
        )
    }

    /// Every symbol's wanted conditional from `lots` (module doc). A symbol
    /// with lots that cannot be summed, priced or bounded (no holdings answer
    /// yet) maps to `None`: its conditional, if one stands, is kept as it is.
    /// A symbol absent from the map has no lot.
    fn wanted(
        &self,
        lots: &[LiveLotProtection],
        outcomes: &mut Vec<BackupOutcome>,
        now_ns: i64,
    ) -> BTreeMap<String, Option<Wanted>> {
        let mut grouped: BTreeMap<String, Vec<&LiveLotProtection>> = BTreeMap::new();
        for lot in lots.iter().filter(|lot| lot.qty.raw() > 0) {
            match self.symbol_of_instrument(lot.instrument.as_str()) {
                Some(symbol) => grouped.entry(symbol).or_default().push(lot),
                None => outcomes.push(BackupOutcome::Failed {
                    symbol: lot.instrument.as_str().to_string(),
                    reason: format!("no symbol declared for lot {}", lot.lot_key),
                }),
            }
        }
        let mut wanted = BTreeMap::new();
        for (symbol, lots) in grouped {
            let scale = lots[0].qty.scale();
            if lots.iter().any(|lot| lot.qty.scale() != scale) {
                outcomes.push(BackupOutcome::Failed {
                    symbol: symbol.clone(),
                    reason: "the lots' shares are at different scales".to_string(),
                });
                wanted.insert(symbol, None);
                continue;
            }
            let total: i128 = lots.iter().map(|lot| i128::from(lot.qty.raw())).sum();
            let mut trigger: Option<Price> = None;
            let mut failed = None;
            for lot in &lots {
                // T2.2 item 4: the stop the placed backup takes — the lot's
                // structural stop, whatever its TP1 guard (the loss limit).
                match self.backup_trigger(placed_stop(lot)) {
                    Ok(price) => {
                        trigger = Some(match trigger {
                            Some(held)
                                if held.scale() == price.scale() && held.raw() >= price.raw() =>
                            {
                                held
                            }
                            _ => price,
                        });
                    }
                    Err(reason) => failed = Some(reason),
                }
            }
            let Some(trigger) = trigger.filter(|_| failed.is_none()) else {
                outcomes.push(BackupOutcome::Failed {
                    symbol: symbol.clone(),
                    reason: failed.unwrap_or_else(|| "no trigger".to_string()),
                });
                wanted.insert(symbol, None);
                continue;
            };
            let Some(broker) = self.broker_quantity(&symbol, scale) else {
                // No holdings answer yet: nothing sized, nothing written.
                wanted.insert(symbol, None);
                continue;
            };
            let working = self.working_sells(&symbol, scale, now_ns);
            let qty = total.min(broker) - working - self.held_sells(&symbol, scale, now_ns);
            let Ok(qty) = i64::try_from(qty.max(0))
                .map_err(|_| ())
                .and_then(|raw| Qty::new(raw, scale).map_err(|_| ()))
            else {
                wanted.insert(symbol, None);
                continue;
            };
            wanted.insert(
                symbol.clone(),
                Some(Wanted {
                    instrument: lots[0].instrument.as_str().to_string(),
                    qty,
                    trigger,
                    holds_sell: self.sell_holds.values().any(|hold| {
                        hold.symbol.eq_ignore_ascii_case(&symbol) && Self::hold_live(hold, now_ns)
                    }),
                    lots: total,
                    broker,
                    working,
                }),
            );
        }
        wanted
    }

    /// Safety audit 3 HIGH-1: a symbol whose wanted conditional is
    /// [`Wanted::uncovered`] is never silent. The first sync that finds it
    /// notes when; once it has outlasted
    /// [`TossLiveVenueConfig::unknown_escalate_after_ns`] on a holdings answer
    /// received after that, an operator is told ([`BACKUP_STOP_UNCOVERED`]).
    /// A symbol that is covered again forgets it.
    fn note_uncovered(&mut self, symbol: &str, want: Option<&Wanted>, now_ns: i64) {
        let Some(want) = want.filter(|want| want.uncovered()) else {
            self.backup_uncovered.remove(symbol);
            return;
        };
        let since = *self
            .backup_uncovered
            .entry(symbol.to_string())
            .or_insert(now_ns);
        let answered_after = self
            .io
            .account()
            .holdings
            .is_some_and(|holdings| holdings.at_ns > since);
        if answered_after && now_ns.saturating_sub(since) > self.config.unknown_escalate_after_ns {
            self.escalate(
                &format!("backup-uncovered:{symbol}"),
                &format!(
                    "{BACKUP_STOP_UNCOVERED}: the lots hold {} of {symbol} (raw) and the broker's \
                     holdings show {} with no SELL of ours working or waiting there - no backup \
                     stop can be sized; whatever stands is kept as it is; an operator reconciles",
                    want.lots, want.broker
                ),
            );
        }
    }

    fn backup_request(
        &self,
        symbol: &str,
        qty: Qty,
        trigger: Price,
        now_ns: i64,
    ) -> TossBackupStop {
        let expire =
            kst_date(now_ns.saturating_add(BACKUP_STOP_LIFETIME_DAYS * 86_400 * 1_000_000_000));
        let expire_date = format!(
            "{}-{}-{}",
            expire.get(0..4).unwrap_or("0000"),
            expire.get(4..6).unwrap_or("00"),
            expire.get(6..8).unwrap_or("00")
        );
        TossBackupStop {
            client_order_id: client_order_id(&format!(
                "backup:{}:{symbol}:{}:{}:{}",
                self.config.account_id,
                trigger.raw(),
                qty.raw(),
                now_ns
            )),
            market: self.config.market,
            symbol: symbol.to_string(),
            quantity: qty,
            trigger,
            expire_date,
            // Finding 7: a risk-reducing SELL - confirmed whatever its amount.
            confirm_high_value: Some(true),
        }
    }

    /// The request a ledger row states (an in-window re-ask of a lost create
    /// is the same body under the same key).
    fn request_of(&self, row: &BackupStop) -> TossBackupStop {
        TossBackupStop {
            client_order_id: row.client_order_id.clone(),
            market: self.config.market,
            symbol: row.symbol.clone(),
            quantity: row.qty,
            trigger: row.trigger,
            expire_date: row.expire_date.clone(),
            confirm_high_value: Some(true),
        }
    }

    /// Finding 7: a backup write Toss refused over its per-order maximum
    /// (₩30억, whatever the flag) is an operator's - one conditional per symbol
    /// is never split; it is tried again every [`BACKUP_RETRY_NS`] and refused
    /// again until the lots change or an operator acts.
    fn note_over_max<T>(&mut self, symbol: &str, answer: &TossSend<T>) {
        if let TossSend::Refused {
            status: 422, code, ..
        } = answer
            && code == TOSS_MAX_ORDER_AMOUNT_CODE
        {
            self.escalate(
                &format!("backup:{symbol}"),
                &format!(
                    "{MAX_ORDER_AMOUNT_EXCEEDED}: Toss refused the backup stop of {symbol} as over \
                     its per-order maximum (₩30억) - one conditional per symbol is never split; an \
                     operator decides"
                ),
            );
        }
    }

    fn ledger_put(&mut self, ledger: &mut dyn BackupLedger, row: BackupStop) -> Result<(), String> {
        let written = ledger.put(&self.config.account_id, &row);
        self.backups.insert(row.symbol.clone(), row);
        written
    }

    fn ledger_remove(&mut self, ledger: &mut dyn BackupLedger, symbol: &str) -> Result<(), String> {
        let written = ledger.remove(&self.config.account_id, symbol);
        self.backups.remove(symbol);
        written
    }

    fn ledger_fault(&mut self, result: Result<(), String>) {
        if let Err(why) = result {
            // The broker's answer is held in memory; the next boot reads the
            // row as it was last written — in flight, so the list decides.
            self.note_fault(
                "backup_ledger",
                &format!("the backup-stop ledger did not take an answer: {why}"),
            );
        }
    }

    /// Keeps the account's backup conditionals (module doc). `ledger` is
    /// execd's `toss_backup_stops`. At most [`MAX_BACKUP_WRITES_PER_SYNC`]
    /// writes per call, a symbol whose conditional holds one of our `SELL`s
    /// first.
    pub fn sync_backup_stops(
        &mut self,
        lots: &[LiveLotProtection],
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
    ) -> Vec<BackupOutcome> {
        self.clock_ns = self.clock_ns.max(now_ns);
        self.last_lots = lots.to_vec();
        // T2.2 item 1: when this process first saw each lot open — before
        // anything else, a venue not yet seated or reconciled included.
        for lot in lots.iter().filter(|lot| lot.qty.raw() > 0) {
            self.lot_seen.entry(lot.lot_key.clone()).or_insert(now_ns);
        }
        let mut outcomes = Vec::new();
        if self.io.order_capable().is_err() {
            return outcomes;
        }
        let Some(seated_ns) = self.backup_seated_ns else {
            return outcomes;
        };
        let unsettled = self
            .backups
            .values()
            .any(|row| row.state != BackupState::Watching);
        let stale = self
            .io
            .conditional_orders()
            .is_none_or(|list| now_ns.saturating_sub(list.at_ns) >= BACKUP_LIST_REFRESH_NS);
        if !self.backup_reconciled || unsettled || stale {
            self.ask_conditionals(now_ns);
        }
        if !self.backup_reconciled {
            let Some(list) = self.conditional_list(seated_ns) else {
                return outcomes;
            };
            self.reconcile_seated(&list, ledger);
            self.backup_reconciled = true;
        }
        let mut writes = self.check_watching(ledger, &mut outcomes, now_ns);
        let wanted = self.wanted(lots, &mut outcomes, now_ns);
        let judged: BTreeSet<String> = self
            .backup_uncovered
            .keys()
            .chain(wanted.keys())
            .cloned()
            .collect();
        for symbol in judged {
            let entry = wanted.get(&symbol);
            self.note_uncovered(&symbol, entry.and_then(Option::as_ref), now_ns);
            // T2.2 item 3: covered again, or no lot left — observed, never on
            // time alone; lots that cannot be sized say nothing of it.
            let covered = match entry {
                None => true,
                Some(None) => false,
                Some(Some(want)) => !want.uncovered(),
            };
            if covered {
                self.resolve(&format!("backup-uncovered:{symbol}"), BACKUP_STOP_UNCOVERED);
            }
        }
        let mut symbols: Vec<String> = self
            .backups
            .keys()
            .chain(wanted.keys())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        symbols.sort_by_key(|symbol| {
            !wanted
                .get(symbol)
                .is_some_and(|want| want.as_ref().is_some_and(|want| want.holds_sell))
        });
        // A block, or a written basis, outlives no lot of its symbol — nor
        // does the block's escalation (T2.2 item 3).
        let unheld: Vec<String> = self
            .rebase_blocked
            .keys()
            .filter(|symbol| !wanted.contains_key(symbol.as_str()))
            .cloned()
            .collect();
        for symbol in unheld {
            self.rebase_blocked.remove(&symbol);
            self.resolve(
                &format!("backup-rebase:{symbol}"),
                BACKUP_STOP_REBASE_UNKNOWN,
            );
        }
        let held_symbols: BTreeSet<String> = self.backups.keys().cloned().collect();
        self.backup_basis
            .retain(|symbol, _| held_symbols.contains(symbol));
        for symbol in symbols {
            if writes >= MAX_BACKUP_WRITES_PER_SYNC {
                break;
            }
            // 8th audit part B: the lots' capital actions put the standing
            // backup on their basis — or hold it off — before anything else is
            // decided for the symbol (a replace is two writes, made together:
            // the window between the cancel and the create is the one call).
            if wanted.contains_key(&symbol) {
                let want = wanted.get(&symbol).cloned().flatten();
                if let Some(made) =
                    self.sync_rebase(&symbol, lots, want.as_ref(), ledger, now_ns, &mut outcomes)
                {
                    writes += made;
                    continue;
                }
            }
            // Lots that could not be sized — or whose shares the broker's
            // holdings do not show while nothing of ours sells them (safety
            // audit 3 HIGH-1, `note_uncovered`): whatever stands is kept as it
            // is — renewed as it is when its expiry nears (re-audit 2).
            let keep_as_is = match wanted.get(&symbol) {
                Some(None) => true,
                Some(Some(want)) => want.uncovered(),
                None => false,
            };
            if keep_as_is {
                let held = self.backups.get(&symbol).cloned();
                let tried_recently = self
                    .backup_tried
                    .get(&symbol)
                    .is_some_and(|at| now_ns.saturating_sub(*at) < BACKUP_RETRY_NS);
                match held {
                    Some(row) if row.state != BackupState::Watching => {
                        if self.settle_unknown(row, ledger, now_ns, &mut outcomes) {
                            writes += 1;
                        }
                    }
                    Some(row) if renewal_due(&row.expire_date, now_ns) && !tried_recently => {
                        let same = Wanted {
                            instrument: row.instrument.clone(),
                            qty: row.qty,
                            trigger: row.trigger,
                            holds_sell: false,
                            lots: i128::from(row.qty.raw()),
                            broker: i128::from(row.qty.raw()),
                            working: 0,
                        };
                        let trigger = row.trigger;
                        writes += 1;
                        self.modify_backup(row, &same, trigger, ledger, now_ns, &mut outcomes);
                    }
                    _ => {}
                }
                continue;
            }
            let want = wanted.get(&symbol).cloned().flatten();
            let held = self.backups.get(&symbol).cloned();
            let urgent = want.as_ref().is_some_and(|want| want.holds_sell);
            let tried_recently = self
                .backup_tried
                .get(&symbol)
                .is_some_and(|at| now_ns.saturating_sub(*at) < BACKUP_RETRY_NS);
            match held {
                Some(row) if row.state != BackupState::Watching => {
                    if self.settle_unknown(row, ledger, now_ns, &mut outcomes) {
                        writes += 1;
                    }
                }
                Some(row) => {
                    let Some(want) = want.filter(|want| want.qty.raw() > 0) else {
                        // No lot left (or every share committed to our sells):
                        // a conditional left behind would sell what the book
                        // no longer has.
                        if tried_recently && !urgent {
                            continue;
                        }
                        writes += 1;
                        self.cancel_backup(row, ledger, now_ns, &mut outcomes);
                        continue;
                    };
                    // Raise-only: never lowered with a stop.
                    let trigger = if row.trigger.scale() == want.trigger.scale()
                        && row.trigger.raw() > want.trigger.raw()
                    {
                        row.trigger
                    } else {
                        want.trigger
                    };
                    if row.qty == want.qty
                        && row.trigger == trigger
                        && !renewal_due(&row.expire_date, now_ns)
                    {
                        continue;
                    }
                    if tried_recently && !urgent {
                        continue;
                    }
                    writes += 1;
                    self.modify_backup(row, &want, trigger, ledger, now_ns, &mut outcomes);
                }
                None => {
                    let Some(want) = want.filter(|want| want.qty.raw() > 0) else {
                        continue;
                    };
                    if tried_recently {
                        continue;
                    }
                    // Never beside one that may stand: a fresh list first.
                    let Some(list) =
                        self.conditional_list(now_ns.saturating_sub(BACKUP_LIST_REFRESH_NS))
                    else {
                        self.ask_conditionals(now_ns);
                        continue;
                    };
                    let standing = Self::standing(&list, &symbol);
                    if !standing.is_empty() {
                        let reason = format!(
                            "{BACKUP_STOP_ORPHAN}: {} conditional SELL order(s) of our kind stand on \
                             {symbol} that the ledger does not know (ids {}) - none is created \
                             beside them; an operator decides",
                            standing.len(),
                            standing
                                .iter()
                                .map(|item| item.conditional_id.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        self.escalate(&format!("backup:{symbol}"), &reason);
                        continue;
                    }
                    // T2.2 item 3: a fresh list shows none of our kind standing
                    // — what an orphan's escalation waited for.
                    self.resolve(&format!("backup:{symbol}"), BACKUP_STOP_ORPHAN);
                    writes += 1;
                    self.create_backup(&symbol, &want, ledger, now_ns, &mut outcomes);
                    // 8th audit part B: the basis its trigger is on.
                    if self.backups.contains_key(&symbol)
                        && let Ok(basis) = self.lots_basis(lots, &symbol)
                    {
                        self.backup_basis.insert(symbol.clone(), factors(&basis));
                    }
                }
            }
        }
        // Safety audit #6 MED-2: a symbol whose take-profit touch order a
        // cancel of ours ended is restored once its row stands at what the
        // lots want — or when nothing is to stand there (no lot left, every
        // share committed or not shown by the broker). Lots that cannot be
        // sized keep it pending: a stop then waits on it, or records it.
        let restored: Vec<String> = self
            .tp_restore
            .keys()
            .filter(|symbol| match wanted.get(symbol.as_str()) {
                None => true,
                Some(None) => false,
                Some(Some(want)) => {
                    want.qty.raw() <= 0
                        || self.backups.get(symbol.as_str()).is_some_and(|row| {
                            row.state == BackupState::Watching && row.qty == want.qty
                        })
                }
            })
            .cloned()
            .collect();
        for symbol in restored {
            self.tp_restore.remove(&symbol);
        }
        outcomes
    }

    /// States the lake ledger's share actions of `instrument` whose boundary
    /// has begun (`share_actions::ShareActionBook::begun`, read by the driver
    /// before every sync), or why they did not read (8th audit part B): a
    /// standing backup stop placed before one that no lot of the symbol
    /// carries is cancelled and escalated ([`BACKUP_STOP_REBASE_UNKNOWN`]). A
    /// ledger that does not read cancels nothing — there is no evidence of an
    /// action — and says so once ([`BACKUP_STOP_REBASE_UNCHECKED`]).
    pub fn note_ledger_actions(
        &mut self,
        instrument: &str,
        actions: Result<Vec<LedgerAction>, String>,
        now_ns: i64,
    ) {
        match &actions {
            Ok(begun) => {
                for action in begun {
                    self.ledger_seen
                        .entry(action.identity.clone())
                        .or_insert(now_ns);
                }
            }
            Err(why) => {
                // One line per instrument, however the error's text moves
                // (T2.2 item 4).
                self.notice(
                    &format!("{BACKUP_STOP_REBASE_UNCHECKED}:{instrument}"),
                    format!(
                        "{BACKUP_STOP_REBASE_UNCHECKED}: the ledger of share actions did not read \
                         for {instrument} ({why}) - its backup stop is judged from the lots' own \
                         rebases alone"
                    ),
                );
            }
        }
        self.ledger_actions.insert(instrument.to_string(), actions);
    }

    /// The capital actions the lots of `symbol` carry, by action — or why
    /// they cannot be read as one basis: two lots stating different factors
    /// for one action.
    fn lots_basis(
        &self,
        lots: &[LiveLotProtection],
        symbol: &str,
    ) -> Result<BTreeMap<String, LotRebase>, String> {
        let mut basis: BTreeMap<String, LotRebase> = BTreeMap::new();
        for lot in lots.iter().filter(|lot| {
            lot.qty.raw() > 0
                && self
                    .symbol_of_instrument(lot.instrument.as_str())
                    .is_some_and(|held| held.eq_ignore_ascii_case(symbol))
        }) {
            for rebase in &lot.rebases {
                match basis.get(&rebase.action_id) {
                    Some(held) if held.price_factor != rebase.price_factor => {
                        return Err(format!(
                            "the lots of {symbol} state two price factors for {} ({}:{} and \
                             {}:{})",
                            rebase.action_id,
                            held.price_factor.num(),
                            held.price_factor.den(),
                            rebase.price_factor.num(),
                            rebase.price_factor.den()
                        ));
                    }
                    Some(_) => {}
                    None => {
                        basis.insert(rebase.action_id.clone(), rebase.clone());
                    }
                }
            }
        }
        Ok(basis)
    }

    /// What `basis` — the capital actions the lots carry now — asks of the
    /// standing backup `row` (8th audit part B):
    ///
    /// * the ledger states a share action begun since `row` was last written
    ///   that no lot carries: the runtime did not apply it, and the lots' stops
    ///   (so any trigger from them) are on the old basis — **block**;
    /// * the basis `row`'s trigger was written on is known (this process wrote
    ///   it): the step since is the product of every new action's price factor
    ///   and every corrected one's `new / old` — the step
    ///   `stock_position::check_invariants` applies to the lot's stop; none —
    ///   **keep**;
    /// * a row seated from the ledger: an action whose ex-date began after the
    ///   row was last written is in the step for certain (the runtime re-bases
    ///   at that midnight, never before); one that began before is ambiguous
    ///   (written before or after the venue learned of it), and the trigger is
    ///   then re-placed from the lots' own stops if it stands above every
    ///   lot's stop (`max_stop`; T2.2 item 5 — at or under them the raise-only
    ///   judgment keeps it) — no escalation: the lots' stops are on their
    ///   basis, so their trigger is right;
    /// * otherwise **replace**: the trigger divided by the step, rounded down
    ///   and onto the tick grid (never above the stop it backs — the reducer
    ///   rounds the stop up), then raise-only against the lots' own trigger on
    ///   the new basis.
    fn judge_rebase(
        &self,
        row: &BackupStop,
        basis: &BTreeMap<String, LotRebase>,
        want: Option<&Wanted>,
        max_stop: Option<Price>,
        now_ns: i64,
    ) -> Rebase {
        if let Some(Ok(actions)) = self.ledger_actions.get(&row.instrument) {
            for action in actions {
                if action.boundary_ns <= now_ns
                    && row.sent_at_ns < action.boundary_ns
                    && !carries(basis, &action.identity)
                {
                    // The runtime re-bases at its next tick once the ledger
                    // states the action, and the lots reach the venue at the
                    // next protection read: a grace from when the venue first
                    // saw it begun, the backup kept as it is meanwhile (no
                    // session trades across an ex-date's midnight).
                    if self.in_apply_grace(&action.identity, now_ns) {
                        return Rebase::Defer;
                    }
                    return Rebase::Block {
                        action: Some(action.identity.clone()),
                        why: format!(
                            "the ledger states the share action {} begun at {} ns, after the \
                             backup stop of {} was placed, and no lot of the symbol carries it {} \
                             s after this venue saw it - the lots' stops are on the old basis",
                            action.identity,
                            action.boundary_ns,
                            row.symbol,
                            REBASE_APPLY_GRACE_NS / 1_000_000_000
                        ),
                    };
                }
            }
        }
        let mut step = stock_position::QtyFactor::ONE;
        let mut ambiguous = false;
        let stepped = match self.backup_basis.get(&row.symbol) {
            Some(written) => basis.iter().try_for_each(|(action, rebase)| {
                step = match written.get(action) {
                    None => step.then(rebase.price_factor)?,
                    Some(before) if *before != rebase.price_factor => {
                        step.then(rebase.price_factor.over(*before)?)?
                    }
                    Some(_) => step,
                };
                Ok::<(), stock_position::PositionError>(())
            }),
            None => basis.values().try_for_each(|rebase| {
                match crate::execution::share_actions::midnight_of(
                    self.config.market,
                    rebase.ex_date,
                ) {
                    Some((_, boundary)) if boundary > row.sent_at_ns => {
                        step = step.then(rebase.price_factor)?;
                    }
                    _ => ambiguous = true,
                }
                Ok::<(), stock_position::PositionError>(())
            }),
        };
        let rebased = stepped
            .and_then(|()| step.price(row.trigger, RoundMode::Down))
            .map_err(|error| error.to_string())
            .and_then(|price| {
                stock_data::tick::round_to_market_tick(self.config.market, price, RoundMode::Down)
                    .map_err(|error| error.to_string())
            });
        let rebased = match rebased {
            Ok(price) if price.raw() > 0 => price,
            Ok(_) => {
                return Rebase::Block {
                    action: None,
                    why: format!(
                        "the backup stop of {}'s trigger re-based by the capital actions is not \
                         a positive price",
                        row.symbol
                    ),
                };
            }
            Err(why) => {
                return Rebase::Block {
                    action: None,
                    why: format!(
                        "the backup stop of {}'s trigger cannot be re-based: {why}",
                        row.symbol
                    ),
                };
            }
        };
        let fresh = want.map(|want| want.trigger);
        let above = |price: Price| {
            fresh.is_none_or(|fresh| fresh.scale() != price.scale() || price.raw() > fresh.raw())
        };
        let actions = basis.keys().cloned().collect::<Vec<_>>().join(", ");
        if ambiguous {
            // Judged against the lots only once they can be sized (a boot
            // before the holdings answer is not a reason to cancel a backup
            // that may be right).
            let Some(fresh) = fresh else {
                return Rebase::Defer;
            };
            // T2.2 item 5: a backup trigger never stands above the stop it
            // backs (`backup_trigger`), so one above every lot's stop is on
            // another basis for certain and is placed again from the lots'
            // stops. One at or under them is left to the raise-only judgment:
            // compared with the lots' own trigger instead, a row the raise kept
            // above it would be lowered and placed again — a cancel/create gap
            // — after every restart.
            let over_stop = max_stop
                .is_none_or(|stop| stop.scale() != rebased.scale() || rebased.raw() > stop.raw());
            if over_stop {
                return Rebase::Replace {
                    trigger: fresh,
                    why: format!(
                        "seated from the ledger, its trigger {} may stand on the basis before \
                         {actions} and is above every lot's stop - placed again from the lots' \
                         stops",
                        TossDec::of_fixed(row.trigger).to_text()
                    ),
                };
            }
        }
        if step == stock_position::QtyFactor::ONE {
            return Rebase::Keep;
        }
        let trigger = match fresh {
            Some(fresh) if !above(rebased) => fresh,
            _ => rebased,
        };
        Rebase::Replace {
            trigger,
            why: format!(
                "its trigger {} stood on the basis before {actions} (price step {}:{}) - re-based \
                 to {}, raise-only against the lots' own on the new basis",
                TossDec::of_fixed(row.trigger).to_text(),
                step.num(),
                step.den(),
                TossDec::of_fixed(rebased).to_text()
            ),
        }
    }

    /// Whether the ledger action `identity` is still inside
    /// [`REBASE_APPLY_GRACE_NS`] of when this venue first saw it begun: the
    /// runtime re-bases at its next tick once the ledger states the action,
    /// and the lots reach the venue at the next protection read.
    fn in_apply_grace(&self, identity: &str, now_ns: i64) -> bool {
        let seen = self.ledger_seen.get(identity).copied().unwrap_or(now_ns);
        now_ns.saturating_sub(seen) <= REBASE_APPLY_GRACE_NS
    }

    /// Whether `lot` is an open lot of `symbol`.
    fn of_symbol(&self, lot: &LiveLotProtection, symbol: &str) -> bool {
        lot.qty.raw() > 0
            && self
                .symbol_of_instrument(lot.instrument.as_str())
                .is_some_and(|held| held.eq_ignore_ascii_case(symbol))
    }

    /// The highest stop the placed backup takes from `symbol`'s lots
    /// ([`placed_stop`]: each lot's structural stop) — what no backup trigger
    /// stands above — or `None` when they state none at one scale.
    fn max_stop(&self, lots: &[LiveLotProtection], symbol: &str) -> Option<Price> {
        let mut highest: Option<Price> = None;
        for lot in lots.iter().filter(|lot| self.of_symbol(lot, symbol)) {
            let stop = placed_stop(lot);
            highest = match highest {
                None => Some(stop),
                Some(held) if held.scale() != stop.scale() => return None,
                Some(held) if stop.raw() > held.raw() => Some(stop),
                Some(held) => Some(held),
            };
        }
        highest
    }

    /// T2.2 item 1 (the 8th audit part B MED, before any placement — none
    /// standing included): the lots' own stops are on the old basis when a lot
    /// of `symbol` this venue saw open before a ledger share action of its
    /// instrument began does not carry it — the runtime re-bases every lot
    /// whose first fill precedes the boundary (`composition::manage`
    /// `corporate_step`), and such a lot existed then. A backup placed from
    /// those stops after a cleared row (`BACKUP_STOP_VANISHED`), after a
    /// return from no shares, or at a first placement deferred past the
    /// boundary would stand on the old basis. Inside the action's
    /// [`REBASE_APPLY_GRACE_NS`]: [`Rebase::Defer`]; past it: [`Rebase::Block`]
    /// on the action (lifted once a lot carries it). `None`: no lot is owed
    /// an action it lacks.
    ///
    /// A lot first seen at or after the boundary is not judged here: it may
    /// have opened since (it never takes the action), or this process may have
    /// started since — the restart gap `judge_rebase` closes only for a row
    /// the ledger seats.
    fn stale_lots(&self, symbol: &str, lots: &[LiveLotProtection], now_ns: i64) -> Option<Rebase> {
        let mut deferred = false;
        for lot in lots.iter().filter(|lot| self.of_symbol(lot, symbol)) {
            let Some(seen) = self.lot_seen.get(&lot.lot_key).copied() else {
                continue;
            };
            let Some(Ok(actions)) = self.ledger_actions.get(lot.instrument.as_str()) else {
                continue;
            };
            for action in actions {
                if action.boundary_ns > now_ns
                    || seen >= action.boundary_ns
                    || lot_carries(lot, &action.identity)
                {
                    continue;
                }
                if self.in_apply_grace(&action.identity, now_ns) {
                    deferred = true;
                    continue;
                }
                return Some(Rebase::Block {
                    action: Some(action.identity.clone()),
                    why: format!(
                        "the ledger states the share action {} begun at {} ns and the lot {} of \
                         {symbol}, open here since {seen} ns - before it - does not carry it {} s \
                         after this venue saw it - its stop is on the old basis",
                        action.identity,
                        action.boundary_ns,
                        lot.lot_key,
                        REBASE_APPLY_GRACE_NS / 1_000_000_000
                    ),
                });
            }
        }
        deferred.then_some(Rebase::Defer)
    }

    /// The capital actions of `symbol` put its standing backup stop on the
    /// lots' basis before anything else is decided for it (8th audit part
    /// B), and hold off any placement from lots whose stops are on the old
    /// basis (T2.2 item 1, [`TossLiveVenue::stale_lots`]): `Some(writes)`
    /// when they decided this sync's step for the symbol — a replace, a
    /// block, or a symbol held off — `None` when the usual judgment goes on
    /// (the backup stands on the lots' basis, or none stands and what is
    /// placed next is placed from the lots' own stops, on their basis).
    fn sync_rebase(
        &mut self,
        symbol: &str,
        lots: &[LiveLotProtection],
        want: Option<&Wanted>,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) -> Option<usize> {
        let basis = match self.lots_basis(lots, symbol) {
            Ok(basis) => basis,
            Err(why) => {
                return Some(self.block_backup(symbol, None, &why, ledger, now_ns, outcomes));
            }
        };
        if let Some(block) = self.rebase_blocked.get(symbol) {
            let lifted = block
                .action
                .as_deref()
                .is_none_or(|identity| carries(&basis, identity));
            if !lifted {
                return Some(self.hold_off(symbol, true, ledger, now_ns, outcomes));
            }
            self.rebase_blocked.remove(symbol);
            // T2.2 item 3: its escalation goes with it — the judgment below
            // raises it again while a cause holds.
            self.resolve(
                &format!("backup-rebase:{symbol}"),
                BACKUP_STOP_REBASE_UNKNOWN,
            );
        }
        let row = self.backups.get(symbol).cloned();
        if row
            .as_ref()
            .is_some_and(|row| row.state != BackupState::Watching)
        {
            return None;
        }
        match self.stale_lots(symbol, lots, now_ns) {
            // Nothing written while the lots' basis is in question.
            Some(Rebase::Defer) => return Some(0),
            Some(Rebase::Block { action, why }) => {
                return Some(self.block_backup(symbol, action, &why, ledger, now_ns, outcomes));
            }
            Some(Rebase::Keep | Rebase::Replace { .. }) | None => {}
        }
        let row = row?;
        let max_stop = self.max_stop(lots, symbol);
        match self.judge_rebase(&row, &basis, want, max_stop, now_ns) {
            Rebase::Keep => {
                self.backup_basis
                    .insert(symbol.to_string(), factors(&basis));
                None
            }
            // Nothing written while its basis is in question.
            Rebase::Defer => Some(0),
            // A replace whose write did not take (its cancel refused, lost or
            // not sent) is asked again at the retry pace, never every sync.
            Rebase::Replace { .. } if self.tried_recently(symbol, now_ns) => Some(0),
            Rebase::Replace { trigger, why } => Some(
                self.replace_backup(row, want, trigger, &basis, &why, ledger, now_ns, outcomes),
            ),
            Rebase::Block { action, why } => {
                Some(self.block_backup(symbol, action, &why, ledger, now_ns, outcomes))
            }
        }
    }

    /// Cancels `row` and places it again at `trigger` and the lots' shares,
    /// on `basis` ([`BACKUP_STOP_REBASED`]) — never a modify: Toss may have
    /// adjusted the conditional on its own, and a modify would restate it
    /// from the wrong side. A cancel that does not take places nothing this
    /// sync; lots that cannot be sized now leave none (a wrong backup is worse
    /// than none, and the next sync places it from the lots). Returns the
    /// writes made.
    #[allow(clippy::too_many_arguments)]
    fn replace_backup(
        &mut self,
        row: BackupStop,
        want: Option<&Wanted>,
        trigger: Price,
        basis: &BTreeMap<String, LotRebase>,
        why: &str,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) -> usize {
        let symbol = row.symbol.clone();
        self.notice(
            &format!("{BACKUP_STOP_REBASED}:{symbol}"),
            format!("{BACKUP_STOP_REBASED}: the backup stop of {symbol} is replaced - {why}"),
        );
        self.cancel_backup(row, ledger, now_ns, outcomes);
        if self.backups.contains_key(&symbol) {
            return 1;
        }
        self.backup_basis.remove(&symbol);
        let Some(want) = want.filter(|want| want.qty.raw() > 0) else {
            return 1;
        };
        let mut rebased = want.clone();
        rebased.trigger = trigger;
        self.create_backup(&symbol, &rebased, ledger, now_ns, outcomes);
        if self.backups.contains_key(&symbol) {
            self.backup_basis.insert(symbol, factors(basis));
        }
        2
    }

    /// Holds `symbol`'s backup stop off ([`BACKUP_STOP_REBASE_UNKNOWN`]): the
    /// standing one is cancelled, an operator told once, and none is placed
    /// while the block holds — until a lot of the symbol carries `action`, or,
    /// without one, until a sync establishes the basis. Returns the writes
    /// made.
    fn block_backup(
        &mut self,
        symbol: &str,
        action: Option<String>,
        why: &str,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) -> usize {
        self.escalate(
            &format!("backup-rebase:{symbol}"),
            &format!(
                "{BACKUP_STOP_REBASE_UNKNOWN}: {why} - the backup stop of {symbol} is cancelled \
                 (or not placed) and none is placed until its trigger can be put on the lots' \
                 basis; the runtime's own stop still protects the lots"
            ),
        );
        // A block stated again (lots that still disagree) asks its cancel
        // again at the retry pace; a new one at once.
        let held = self
            .rebase_blocked
            .insert(symbol.to_string(), RebaseBlock { action })
            .is_some();
        self.backup_basis.remove(symbol);
        self.hold_off(symbol, held, ledger, now_ns, outcomes)
    }

    /// Whether a backup write of `symbol` did not take within the last
    /// [`BACKUP_RETRY_NS`].
    fn tried_recently(&self, symbol: &str, now_ns: i64) -> bool {
        self.backup_tried
            .get(symbol)
            .is_some_and(|at| now_ns.saturating_sub(*at) < BACKUP_RETRY_NS)
    }

    /// What a held-off symbol's backup row asks at each sync of the block
    /// (T2.2 item 6): one standing is cancelled — again, at most every
    /// [`BACKUP_RETRY_NS`] when `paced`, if an earlier cancel was refused,
    /// lost or not sent — and one whose answer was lost is settled from the
    /// list, so a backup on a basis the lots cannot vouch for never stays
    /// standing because one cancel did not take. Returns the writes made.
    fn hold_off(
        &mut self,
        symbol: &str,
        paced: bool,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) -> usize {
        match self.backups.get(symbol).cloned() {
            Some(row) if row.state == BackupState::Watching => {
                if paced && self.tried_recently(symbol, now_ns) {
                    return 0;
                }
                self.cancel_backup(row, ledger, now_ns, outcomes);
                1
            }
            Some(row) => usize::from(self.settle_unknown(row, ledger, now_ns, outcomes)),
            None => 0,
        }
    }

    /// Each symbol whose backup stop waits to be placed again after a cancel
    /// of ours ended its take-profit touch order (`tp_restore`,
    /// [`LiveVenueStatus::backup_restore_pending`]), with the symbol's lots as
    /// last handed in and the backup row the ledger holds now (safety audit #7
    /// F1): the venue-side flag a live execd's drain holds on, bounded
    /// (`HostService::note_backup_restore_pending`), and what it writes down
    /// when it stops waiting. Empty while nothing waits.
    pub fn backup_restore_waits(&self) -> Vec<BackupRestoreWait> {
        self.tp_restore
            .iter()
            .map(|(symbol, since)| BackupRestoreWait {
                account_id: self.config.account_id.clone(),
                symbol: symbol.clone(),
                since_ns: *since,
                lots: self
                    .last_lots
                    .iter()
                    .filter(|lot| {
                        self.symbol_of_instrument(lot.instrument.as_str())
                            .is_some_and(|held| held.eq_ignore_ascii_case(symbol))
                    })
                    .map(|lot| BackupRestoreLot {
                        lot_key: lot.lot_key.clone(),
                        qty: TossDec::of_fixed(lot.qty).to_text(),
                        stop: TossDec::of_fixed(lot.stop).to_text(),
                    })
                    .collect(),
                backup: self.backups.get(symbol).map(|row| {
                    format!(
                        "{} {} share(s), trigger {}",
                        row.state.code(),
                        TossDec::of_fixed(row.qty).to_text(),
                        TossDec::of_fixed(row.trigger).to_text()
                    )
                }),
            })
            .collect()
    }

    /// At the first sync after a seat: every `WATCHING` row whose conditional
    /// the list does not show is a lost answer (it fired, expired or was
    /// cancelled while execd was down — or the list is behind): the list
    /// decides it like any other.
    fn reconcile_seated(&mut self, list: &[TossConditional], ledger: &mut dyn BackupLedger) {
        let rows: Vec<BackupStop> = self.backups.values().cloned().collect();
        for row in rows {
            if row.state != BackupState::Watching {
                continue;
            }
            let shown = list.iter().any(|item| {
                item.active
                    && row
                        .conditional_id
                        .as_deref()
                        .is_some_and(|id| id == item.conditional_id)
            });
            if !shown {
                let mut unknown = row;
                unknown.state = BackupState::Unknown;
                let written = self.ledger_put(ledger, unknown);
                self.ledger_fault(written);
            }
        }
        // Re-audit 5: the whole list — one of our kind on a symbol with no
        // ledger row and no live lot is not this venue's: told, never touched.
        let lot_symbols: BTreeSet<String> = self
            .last_lots
            .iter()
            .filter_map(|lot| self.symbol_of_instrument(lot.instrument.as_str()))
            .map(|symbol| symbol.to_ascii_uppercase())
            .collect();
        for item in list.iter().filter(|item| item.active && item.ours_shape) {
            let ledgered = self
                .backups
                .keys()
                .any(|symbol| symbol.eq_ignore_ascii_case(&item.symbol));
            if ledgered || lot_symbols.contains(&item.symbol.to_ascii_uppercase()) {
                continue;
            }
            self.foreign(
                &item.symbol,
                &item.conditional_id,
                "no ledger row and no live lot",
            );
        }
    }

    /// States a conditional this venue did not place for an operator, once
    /// (re-audit 5): it is never modified or cancelled here.
    fn foreign(&mut self, symbol: &str, conditional_id: &str, why: &str) {
        let line = format!(
            "{BACKUP_STOP_FOREIGN}: conditional {conditional_id} on {symbol} is of our kind but \
             not this venue's ({why}) - never modified or cancelled here; an operator decides"
        );
        // One notice per conditional (T2.2 item 4): stated again, it is told
        // nothing new.
        if !self.notice(
            &format!("{BACKUP_STOP_FOREIGN}:{symbol}:{conditional_id}"),
            line,
        ) {
            return;
        }
        self.note_backup(BackupOutcome::Foreign {
            symbol: symbol.to_string(),
            conditional_id: conditional_id.to_string(),
        });
    }

    /// Re-audit 2: every whole `OPEN` list newer than the last one judged is
    /// held against the `WATCHING` rows whose last write settled before it was
    /// read (module doc). Safety audit 3 MED-2: another conditional of our kind
    /// on the row's symbol is judged ([`TossLiveVenue::duplicate`]: cancelled
    /// when provably ours, else a notice); a row
    /// whose conditional the list does not show is `UNKNOWN`, its ledger row
    /// first, and its own read is asked — the symbols' loop settles it
    /// ([`TossLiveVenue::settle_unknown`]), and an operator is told only once
    /// it is confirmed gone. Returns the writes made (a duplicate's cancel).
    fn check_watching(
        &mut self,
        ledger: &mut dyn BackupLedger,
        outcomes: &mut Vec<BackupOutcome>,
        now_ns: i64,
    ) -> usize {
        let Some(list) = self.io.conditional_orders() else {
            return 0;
        };
        if self
            .backup_list_judged_ns
            .is_some_and(|judged| judged >= list.at_ns)
        {
            return 0;
        }
        self.backup_list_judged_ns = Some(list.at_ns);
        let rows: Vec<BackupStop> = self
            .backups
            .values()
            .filter(|row| row.state == BackupState::Watching)
            .cloned()
            .collect();
        let mut writes = 0_usize;
        for row in rows {
            let settled = row
                .sent_at_ns
                .max(row.at_ns)
                .saturating_add(BACKUP_SETTLE_NS);
            if settled > list.at_ns {
                continue;
            }
            let own_id = row.conditional_id.clone().unwrap_or_default();
            let extras: Vec<TossConditional> = Self::standing(&list.value, &row.symbol)
                .into_iter()
                .filter(|item| item.conditional_id != own_id)
                .cloned()
                .collect();
            for extra in &extras {
                let budget = writes < MAX_BACKUP_WRITES_PER_SYNC;
                if self.duplicate(&row.symbol, &own_id, extra, budget, now_ns, outcomes) {
                    writes += 1;
                }
            }
            let shown = list
                .value
                .iter()
                .any(|item| item.active && !own_id.is_empty() && item.conditional_id == own_id);
            if shown {
                continue;
            }
            let symbol = row.symbol.clone();
            let mut unknown = row;
            unknown.state = BackupState::Unknown;
            let written = self.ledger_put(ledger, unknown);
            self.ledger_fault(written);
            self.backup_vanished.insert(symbol);
            if !own_id.is_empty() {
                // A fresh question: an answer to an earlier one says nothing
                // of this list.
                self.backup_reads.remove(&own_id);
                self.ask_own_read(&own_id, now_ns);
            }
        }
        writes
    }

    /// Safety audit 3 MED-2 (lead 2026-10-15): `extra`, of our kind, stands on
    /// `symbol` beside the ledger's `own_id`. Only one whose id this venue
    /// superseded ([`Superseded`]) and that stands exactly as it was — our
    /// shape for certain, its shares, its trigger — is provably ours: it is
    /// cancelled when `budget` allows (at most every [`BACKUP_RETRY_NS`]), and
    /// an operator is told ([`BACKUP_STOP_DUPLICATE`], an escalation) only when
    /// that cancel is refused, lost or not sent. Any other is stated once as a
    /// notice that blocks nothing ([`BACKUP_STOP_FOREIGN`]) and is never
    /// touched, whatever its figures (re-audit 5: a shape is no proof) — the
    /// owner's own stop set in the Toss app on a symbol we back included: it
    /// must not hold a `LIVE_ENABLE` back. Returns whether a write was made.
    fn duplicate(
        &mut self,
        symbol: &str,
        own_id: &str,
        extra: &TossConditional,
        budget: bool,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) -> bool {
        let ours = self
            .backup_superseded
            .get(symbol)
            .is_some_and(|superseded| {
                superseded.iter().any(|was| {
                    was.conditional_id == extra.conditional_id
                        && extra.shape_certain
                        && extra.quantity.to_fixed(was.qty.scale()) == Some(was.qty)
                        && extra
                            .trigger
                            .and_then(|trigger| trigger.to_fixed(was.trigger.scale()))
                            == Some(was.trigger)
                })
            });
        if !ours {
            // Not provably ours: the owner's own stop, or one of ours from
            // before a restart — the superseded ids live in this process only,
            // so after a restart none of ours can be proven and every duplicate
            // is a notice, never cancelled.
            let line = format!(
                "{BACKUP_STOP_FOREIGN}: conditional {} of our kind stands on {symbol} beside the \
                 ledger's {own_id} and nothing proves it this venue's (the owner's own stop, or \
                 one of ours from before a restart) - never modified or cancelled here; an \
                 operator decides",
                extra.conditional_id
            );
            if self.notice(
                &format!("{BACKUP_STOP_FOREIGN}:{symbol}:{}", extra.conditional_id),
                line,
            ) {
                self.note_backup(BackupOutcome::Foreign {
                    symbol: symbol.to_string(),
                    conditional_id: extra.conditional_id.clone(),
                });
            }
            return false;
        }
        let tried_recently = self
            .backup_duplicate_tried
            .get(&extra.conditional_id)
            .is_some_and(|at| now_ns.saturating_sub(*at) < BACKUP_RETRY_NS);
        if !budget || tried_recently {
            return false;
        }
        self.backup_duplicate_tried
            .insert(extra.conditional_id.clone(), now_ns);
        let answer = self
            .io
            .cancel_conditional(&extra.conditional_id, self.config.submit_wait);
        let outcome = match answer {
            TossSend::Accepted(()) => {
                if let Some(superseded) = self.backup_superseded.get_mut(symbol) {
                    superseded.retain(|was| was.conditional_id != extra.conditional_id);
                }
                self.backup_duplicate_tried.remove(&extra.conditional_id);
                // T2.2 item 3: the duplicate an earlier cancel left is gone.
                self.resolve(
                    &format!("backup:{symbol}:{}", extra.conditional_id),
                    BACKUP_STOP_DUPLICATE,
                );
                BackupOutcome::DuplicateCancelled {
                    symbol: symbol.to_string(),
                    conditional_id: extra.conditional_id.clone(),
                }
            }
            // Refused, lost or not sent: a duplicate of ours stays — an
            // operator is told, and the next list (past the retry pace) tries
            // again if it still stands.
            other => {
                let reason = send_reason(&other);
                self.escalate(
                    &format!("backup:{symbol}:{}", extra.conditional_id),
                    &format!(
                        "{BACKUP_STOP_DUPLICATE}: conditional {} on {symbol}, one this venue \
                         superseded, stands again beside the ledger's {own_id} and its cancel did \
                         not take ({reason}) - tried again while it stands; an operator decides",
                        extra.conditional_id
                    ),
                );
                BackupOutcome::Failed {
                    symbol: symbol.to_string(),
                    reason: format!("the cancel of duplicate {}: {reason}", extra.conditional_id),
                }
            }
        };
        self.push_backup(outcomes, outcome);
        true
    }

    /// Remembers `conditional_id` of `symbol`, as it stood (`qty`, `trigger`),
    /// as one this venue replaced or cancelled ([`Superseded`], MED-2).
    fn supersede(&mut self, symbol: &str, conditional_id: &str, qty: Qty, trigger: Price) {
        let superseded = self
            .backup_superseded
            .entry(symbol.to_string())
            .or_default();
        superseded.retain(|was| was.conditional_id != conditional_id);
        superseded.push(Superseded {
            conditional_id: conditional_id.to_string(),
            qty,
            trigger,
        });
        if superseded.len() > MAX_SUPERSEDED {
            superseded.remove(0);
        }
    }

    /// Asks `conditional_id`'s own read, at most every [`ROW_REFRESH_NS`];
    /// the first ask is what an answer must postdate (MED-2).
    fn ask_own_read(&mut self, conditional_id: &str, now_ns: i64) {
        let asked = self
            .backup_reads
            .entry(conditional_id.to_string())
            .or_insert((now_ns, i64::MIN));
        if now_ns.saturating_sub(asked.1) >= ROW_REFRESH_NS {
            asked.1 = now_ns;
            self.io.request_conditional_order(conditional_id);
        }
    }

    /// `conditional_id`'s own read (MED-2): `None` until an answer received
    /// at or after it was first asked (asked meanwhile), else `Some(standing)`
    /// — the conditional as Toss states it while it stands, `None` once it
    /// ended or Toss holds no conditional of that id.
    fn own_read(&mut self, conditional_id: &str, now_ns: i64) -> Option<Option<TossConditional>> {
        let answer = self
            .backup_reads
            .get(conditional_id)
            .and_then(|(first, _)| {
                self.io
                    .conditional_order(conditional_id)
                    .filter(|read| read.at_ns >= *first)
            });
        let Some(answer) = answer else {
            self.ask_own_read(conditional_id, now_ns);
            return None;
        };
        self.backup_reads.remove(conditional_id);
        Some(match answer.value {
            TossConditionalRead::Found(item) if item.active => Some(item),
            TossConditionalRead::Found(_) | TossConditionalRead::NotFound => None,
        })
    }

    fn create_backup(
        &mut self,
        symbol: &str,
        want: &Wanted,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) {
        let request = self.backup_request(symbol, want.qty, want.trigger, now_ns);
        let row = BackupStop {
            symbol: symbol.to_string(),
            instrument: want.instrument.clone(),
            state: BackupState::PendingCreate,
            conditional_id: None,
            client_order_id: request.client_order_id.clone(),
            qty: want.qty,
            trigger: want.trigger,
            expire_date: request.expire_date.clone(),
            sent_at_ns: now_ns,
            at_ns: now_ns,
        };
        if let Err(why) = self.ledger_put(ledger, row.clone()) {
            self.backups.remove(symbol);
            self.backup_tried.insert(symbol.to_string(), now_ns);
            self.push_backup(
                outcomes,
                BackupOutcome::Failed {
                    symbol: symbol.to_string(),
                    reason: format!("the ledger did not take the create: nothing sent ({why})"),
                },
            );
            return;
        }
        // A new key: its re-asks are counted afresh (LOW (e)).
        self.backup_reasks.remove(symbol);
        let answer = self
            .io
            .create_conditional(&request, self.config.submit_wait, None);
        self.settle_create(row, answer, ledger, now_ns, outcomes);
    }

    fn settle_create(
        &mut self,
        mut row: BackupStop,
        answer: TossSend<String>,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) {
        let symbol = row.symbol.clone();
        let outcome = match answer {
            TossSend::Accepted(conditional_id) => {
                row.state = BackupState::Watching;
                row.conditional_id = Some(conditional_id);
                row.at_ns = now_ns;
                let trigger = row.trigger;
                let written = self.ledger_put(ledger, row);
                self.ledger_fault(written);
                self.backup_tried.remove(&symbol);
                // T2.2 item 3: Toss took the symbol's conditional — not over
                // its per-order maximum.
                self.resolve(&format!("backup:{symbol}"), MAX_ORDER_AMOUNT_EXCEEDED);
                BackupOutcome::Placed { symbol, trigger }
            }
            TossSend::Unknown { stage } => {
                row.state = BackupState::Unknown;
                let written = self.ledger_put(ledger, row);
                self.ledger_fault(written);
                self.backup_tried.insert(symbol.clone(), now_ns);
                BackupOutcome::Failed {
                    symbol,
                    reason: format!("UNKNOWN: {stage}"),
                }
            }
            other => {
                // Refused, not sent, withdrawn or rate limited: nothing placed.
                self.note_over_max(&symbol, &other);
                let written = self.ledger_remove(ledger, &symbol);
                self.ledger_fault(written);
                self.backup_tried.insert(symbol.clone(), now_ns);
                BackupOutcome::Failed {
                    symbol,
                    reason: send_reason(&other),
                }
            }
        };
        self.push_backup(outcomes, outcome);
    }

    fn modify_backup(
        &mut self,
        row: BackupStop,
        want: &Wanted,
        trigger: Price,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) {
        let symbol = row.symbol.clone();
        let Some(conditional_id) = row.conditional_id.clone() else {
            return;
        };
        let request = self.backup_request(&symbol, want.qty, trigger, now_ns);
        let mut pending = row.clone();
        pending.state = BackupState::PendingModify;
        pending.qty = want.qty;
        pending.trigger = trigger;
        pending.expire_date = request.expire_date.clone();
        pending.sent_at_ns = now_ns;
        if let Err(why) = self.ledger_put(ledger, pending.clone()) {
            self.backups.insert(symbol.clone(), row);
            self.backup_tried.insert(symbol.clone(), now_ns);
            self.push_backup(
                outcomes,
                BackupOutcome::Failed {
                    symbol,
                    reason: format!("the ledger did not take the modify: nothing sent ({why})"),
                },
            );
            return;
        }
        let answer = self
            .io
            .modify_conditional(&conditional_id, &request, self.config.submit_wait);
        let outcome = match answer {
            TossSend::Accepted(new_id) => {
                // MED-2: the old id is ours no more - superseded.
                if new_id != conditional_id {
                    self.supersede(&symbol, &conditional_id, row.qty, row.trigger);
                }
                pending.state = BackupState::Watching;
                pending.conditional_id = Some(new_id);
                pending.at_ns = now_ns;
                let renewed = pending.qty == row.qty && pending.trigger == row.trigger;
                let expire_date = pending.expire_date.clone();
                let written = self.ledger_put(ledger, pending);
                self.ledger_fault(written);
                self.backup_tried.remove(&symbol);
                // T2.2 item 3: as at a create.
                self.resolve(&format!("backup:{symbol}"), MAX_ORDER_AMOUNT_EXCEEDED);
                if renewed {
                    BackupOutcome::Renewed {
                        symbol,
                        expire_date,
                    }
                } else {
                    BackupOutcome::Moved {
                        symbol,
                        from: row.trigger,
                        to: trigger,
                    }
                }
            }
            // A lost answer, or the conditional not found (fired, expired,
            // cancelled — or not yet visible): never read as gone. The list
            // decides; an operator is told meanwhile.
            TossSend::Unknown { .. }
            | TossSend::Refused {
                status: 404 | 422, ..
            } => {
                let reason = send_reason(&answer);
                pending.state = BackupState::Unknown;
                let written = self.ledger_put(ledger, pending);
                self.ledger_fault(written);
                self.backup_tried.insert(symbol.clone(), now_ns);
                self.escalate(
                    &format!("backup:{symbol}"),
                    &format!(
                        "{BACKUP_STOP_UNKNOWN}: the backup stop of {symbol} was modified and the \
                         answer was {reason} - Toss's conditional list decides which stands"
                    ),
                );
                BackupOutcome::Failed { symbol, reason }
            }
            other => {
                // Refused for itself or never sent: the old conditional stands.
                self.note_over_max(&symbol, &other);
                let written = self.ledger_put(ledger, row);
                self.ledger_fault(written);
                self.backup_tried.insert(symbol.clone(), now_ns);
                BackupOutcome::Failed {
                    symbol,
                    reason: send_reason(&other),
                }
            }
        };
        self.push_backup(outcomes, outcome);
    }

    fn cancel_backup(
        &mut self,
        row: BackupStop,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) {
        let symbol = row.symbol.clone();
        let Some(conditional_id) = row.conditional_id.clone() else {
            return;
        };
        let mut pending = row.clone();
        pending.state = BackupState::PendingCancel;
        pending.sent_at_ns = now_ns;
        if let Err(why) = self.ledger_put(ledger, pending.clone()) {
            self.backups.insert(symbol.clone(), row);
            self.backup_tried.insert(symbol.clone(), now_ns);
            self.push_backup(
                outcomes,
                BackupOutcome::Failed {
                    symbol,
                    reason: format!("the ledger did not take the cancel: nothing sent ({why})"),
                },
            );
            return;
        }
        let answer = self
            .io
            .cancel_conditional(&conditional_id, self.config.submit_wait);
        let outcome = match answer {
            TossSend::Accepted(()) => {
                self.supersede(&symbol, &conditional_id, row.qty, row.trigger);
                let written = self.ledger_remove(ledger, &symbol);
                self.ledger_fault(written);
                self.backup_tried.remove(&symbol);
                BackupOutcome::Cancelled { symbol }
            }
            TossSend::Unknown { .. }
            | TossSend::Refused {
                status: 404 | 422, ..
            } => {
                let reason = send_reason(&answer);
                pending.state = BackupState::Unknown;
                let written = self.ledger_put(ledger, pending);
                self.ledger_fault(written);
                self.backup_tried.insert(symbol.clone(), now_ns);
                BackupOutcome::Failed { symbol, reason }
            }
            other => {
                let written = self.ledger_put(ledger, row);
                self.ledger_fault(written);
                self.backup_tried.insert(symbol.clone(), now_ns);
                BackupOutcome::Failed {
                    symbol,
                    reason: send_reason(&other),
                }
            }
        };
        self.push_backup(outcomes, outcome);
    }

    /// A row whose answer was lost. Returns whether a write was made.
    fn settle_unknown(
        &mut self,
        row: BackupStop,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
        outcomes: &mut Vec<BackupOutcome>,
    ) -> bool {
        let symbol = row.symbol.clone();
        // A create whose answer was lost, inside its key's window: the same
        // request under the same key — Toss answers the first result.
        if row.conditional_id.is_none()
            && self.io.resend_is_idempotent(row.sent_at_ns, now_ns)
            && self.backup_reasks.get(&symbol).copied().unwrap_or(0) < MAX_UNKNOWN_REASKS
        {
            let due = self
                .backup_tried
                .get(&symbol)
                .is_none_or(|at| now_ns.saturating_sub(*at) >= RESEND_PACE_NS);
            if !due {
                return false;
            }
            self.backup_tried.insert(symbol.clone(), now_ns);
            *self.backup_reasks.entry(symbol.clone()).or_insert(0) += 1;
            let request = self.request_of(&row);
            // The window judged when the re-ask leaves (HIGH-2).
            let key_window = self.io.resend_remaining(row.sent_at_ns, now_ns);
            let answer = self
                .io
                .create_conditional(&request, self.config.submit_wait, key_window);
            match answer {
                TossSend::Accepted(_) => {
                    self.settle_create(row, answer, ledger, now_ns, outcomes);
                    // T2.2 item 3: the lost create's first result — the row's
                    // own conditional, settled.
                    self.resolve(&format!("backup:{symbol}"), BACKUP_STOP_UNKNOWN);
                }
                TossSend::Refused { status, .. } if first_result_refusal(status) => {
                    self.settle_create(row, answer, ledger, now_ns, outcomes);
                }
                // Not the first result: still UNKNOWN.
                _ => {}
            }
            return true;
        }
        // Otherwise only Toss's list, received after the write settled.
        let since = row
            .sent_at_ns
            .saturating_add(BACKUP_SETTLE_NS)
            .max(self.backup_seated_ns.unwrap_or(0));
        let Some(list) = self.conditional_list(since) else {
            self.ask_conditionals(now_ns);
            if now_ns.saturating_sub(row.sent_at_ns) > self.config.unknown_escalate_after_ns {
                self.escalate(
                    &format!("backup:{symbol}"),
                    &format!(
                        "{BACKUP_STOP_UNKNOWN}: the backup stop of {symbol} is unsettled and \
                         Toss's conditional list has not answered - an operator decides"
                    ),
                );
            }
            return false;
        };
        // Safety audit 3 MED-1: the conditional standing under the row's own
        // id is ours by identity, whatever the list states of it — a modify
        // refused or lost leaves it as it was, not as the row now says.
        // Re-audit 5: of the rest only one that is exactly the row is ours;
        // any other of our kind on the symbol is stated and never touched.
        let own_id = row.conditional_id.clone().unwrap_or_default();
        let (own, rest): (Vec<TossConditional>, Vec<TossConditional>) =
            Self::standing(&list, &symbol)
                .into_iter()
                .cloned()
                .partition(|item| !own_id.is_empty() && item.conditional_id == own_id);
        let own = own.into_iter().next();
        let exact: Vec<TossConditional> = rest
            .iter()
            .filter(|item| Self::exactly(item, &row))
            .cloned()
            .collect();
        let others: Vec<(String, String)> = rest
            .iter()
            .filter(|item| !Self::exactly(item, &row))
            .map(|item| (item.symbol.clone(), item.conditional_id.clone()))
            .collect();
        for (on, id) in &others {
            self.foreign(on, id, "not what the ledger row states");
        }
        let outcome = match (own, exact.as_slice()) {
            (Some(item), []) => self.adopt_own(row, &item, ledger, now_ns),
            // Safety audit 3 MED-2: a conditional this venue placed (the row
            // names its id) is never cleared on a list alone — its own read
            // decides: standing (the list lags), it is the row's again;
            // ended or not found, the row is cleared.
            (None, []) if !own_id.is_empty() => match self.own_read(&own_id, now_ns) {
                None => {
                    let asked = self
                        .backup_reads
                        .get(&own_id)
                        .map_or(now_ns, |(first, _)| *first);
                    if now_ns.saturating_sub(asked) > self.config.unknown_escalate_after_ns {
                        self.escalate(
                            &format!("backup:{symbol}"),
                            &format!(
                                "{BACKUP_STOP_UNKNOWN}: the backup stop of {symbol} ({own_id}) is \
                                 off Toss's conditional list and its own read has not answered - \
                                 an operator decides"
                            ),
                        );
                    }
                    return false;
                }
                Some(Some(item)) => self.adopt_own(row, &item, ledger, now_ns),
                Some(None) => {
                    if self.backup_vanished.remove(&symbol) {
                        self.escalate(
                            &format!("backup:{symbol}"),
                            &format!(
                                "{BACKUP_STOP_VANISHED}: the backup stop of {symbol} ({own_id}) \
                                 is gone from Toss - it fired, expired or was cancelled outside \
                                 this venue (its own read says so); a new one is placed while the \
                                 lot is open"
                            ),
                        );
                        self.push_backup(
                            outcomes,
                            BackupOutcome::Vanished {
                                symbol: symbol.clone(),
                                conditional_id: own_id.clone(),
                            },
                        );
                    }
                    let written = self.ledger_remove(ledger, &symbol);
                    self.ledger_fault(written);
                    BackupOutcome::Cleared { symbol }
                }
            },
            (None, []) => {
                let written = self.ledger_remove(ledger, &symbol);
                self.ledger_fault(written);
                BackupOutcome::Cleared { symbol }
            }
            (own, [item]) => {
                // MED-2: our own one under the row's old id stands beside the
                // exact one — the newer write took; the old one is ours,
                // superseded, and a duplicate the next list cancels.
                if let Some(old) = own
                    && let (Some(qty), Some(trigger)) = (
                        old.quantity.to_fixed(row.qty.scale()),
                        old.trigger
                            .and_then(|trigger| trigger.to_fixed(row.trigger.scale())),
                    )
                {
                    self.supersede(&symbol, &old.conditional_id, qty, trigger);
                }
                self.backup_vanished.remove(&symbol);
                let mut adopted = row;
                adopted.state = BackupState::Watching;
                adopted.conditional_id = Some(item.conditional_id.clone());
                adopted.at_ns = now_ns;
                let conditional_id = item.conditional_id.clone();
                let written = self.ledger_put(ledger, adopted);
                self.ledger_fault(written);
                self.backup_tried.remove(&symbol);
                // T2.2 item 3: the list settled the row on its own conditional.
                self.resolve(&format!("backup:{symbol}"), BACKUP_STOP_UNKNOWN);
                BackupOutcome::Adopted {
                    symbol,
                    conditional_id,
                }
            }
            (_, several) => {
                let reason = format!(
                    "{BACKUP_STOP_UNKNOWN}: {} conditional SELL orders exactly like ours stand on \
                     {symbol} where one of ours may - an operator decides which",
                    several.len()
                );
                self.escalate(&format!("backup:{symbol}"), &reason);
                return false;
            }
        };
        self.push_backup(outcomes, outcome);
        false
    }

    /// Safety audit 3 MED-1: `row` takes `item`, ours by its id, as Toss
    /// states it — its shares, its trigger and its expiry — and is `WATCHING`
    /// again; the next sync moves it toward what the lots want with a fresh
    /// modify. A figure that does not restate at the row's scale, or an expiry
    /// Toss does not state, leaves the row due a restating modify (an empty
    /// expiry is always due its renewal).
    fn adopt_own(
        &mut self,
        mut row: BackupStop,
        item: &TossConditional,
        ledger: &mut dyn BackupLedger,
        now_ns: i64,
    ) -> BackupOutcome {
        let symbol = row.symbol.clone();
        let qty = item.quantity.to_fixed(row.qty.scale());
        let trigger = item
            .trigger
            .and_then(|trigger| trigger.to_fixed(row.trigger.scale()));
        row.expire_date = match (qty, trigger, &item.expire_date) {
            (Some(_), Some(_), Some(expire_date)) => expire_date.clone(),
            _ => String::new(),
        };
        if let Some(qty) = qty {
            row.qty = qty;
        }
        if let Some(trigger) = trigger {
            row.trigger = trigger;
        }
        row.state = BackupState::Watching;
        row.conditional_id = Some(item.conditional_id.clone());
        row.at_ns = now_ns;
        let written = self.ledger_put(ledger, row);
        self.ledger_fault(written);
        self.backup_tried.remove(&symbol);
        self.backup_vanished.remove(&symbol);
        self.backup_reads.remove(&item.conditional_id);
        // T2.2 item 3: our own conditional, by its id, stands — the row is
        // settled.
        self.resolve(&format!("backup:{symbol}"), BACKUP_STOP_UNKNOWN);
        BackupOutcome::Adopted {
            symbol,
            conditional_id: item.conditional_id.clone(),
        }
    }

    fn push_backup(&mut self, outcomes: &mut Vec<BackupOutcome>, outcome: BackupOutcome) {
        self.note_backup(outcome.clone());
        outcomes.push(outcome);
    }

    /// Whether our own `SELL` waits for its symbol's conditional to be
    /// reduced first (module doc): `Some(why)` while the standing conditional
    /// holds more than the `SELL` leaves, at most [`BACKUP_SELL_HOLD_NS`];
    /// `None` when it may go — and every `None` drops the `SELL`'s hold
    /// (safety audit 3 HIGH-1: a symbol with no conditional of ours, one
    /// cancelled while the `SELL` waited included, holds nothing back).
    pub(super) fn backup_holds_sell(&mut self, sell: &OrderIntent, now_ns: i64) -> Option<String> {
        let Some(symbol) = self.symbol_of_instrument(sell.instrument_id().as_str()) else {
            self.sell_holds.remove(sell.intent_id());
            return None;
        };
        let Some(row) = self.backups.get(&symbol).cloned() else {
            self.sell_holds.remove(sell.intent_id());
            return None;
        };
        if row.state != BackupState::Watching {
            self.sell_holds.remove(sell.intent_id());
            return None;
        }
        let since = self
            .sell_holds
            .entry(sell.intent_id().to_string())
            .or_insert(SellHold {
                symbol: symbol.clone(),
                qty: sell.qty(),
                since_ns: now_ns,
            })
            .since_ns;
        if now_ns.saturating_sub(since) >= BACKUP_SELL_HOLD_NS {
            self.sell_holds.remove(sell.intent_id());
            return None;
        }
        let scale = row.qty.scale();
        let lots: i128 = self
            .last_lots
            .iter()
            .filter(|lot| {
                self.symbol_of_instrument(lot.instrument.as_str())
                    .is_some_and(|own| own.eq_ignore_ascii_case(&symbol))
            })
            .filter_map(|lot| units(TossDec::of_fixed(lot.qty), scale))
            .sum();
        let leaves = (lots - self.committed_sells(&symbol, scale, now_ns)).max(0);
        if i128::from(row.qty.raw()) <= leaves {
            self.sell_holds.remove(sell.intent_id());
            return None;
        }
        Some(format!(
            "the backup conditional on {symbol} holds {} shares and the SELL leaves {leaves}: \
             it is reduced first (CRIT-4)",
            row.qty.raw()
        ))
    }

    /// Safety audit 3 HIGH-1: the holds execd's own book has outlived. The
    /// chain returns without a send on several paths (a runner cancel, a
    /// refusal at admit, preflight or payload, the resend window closed): a
    /// hold whose intent `book` holds past `INTENT` / `PREFLIGHT` waits for
    /// nothing, and one older than the chain's resend window
    /// (`service::durable::BROKER_RESEND_WINDOW_NS`) can see no send under it
    /// — both are dropped. A younger hold of an intent still at `PREFLIGHT`
    /// is kept, counted or not ([`TossLiveVenue::hold_live`]).
    pub(super) fn prune_sell_holds(&mut self, book: &[BookedOrder], now_ns: i64) {
        if self.sell_holds.is_empty() {
            return;
        }
        let window = crate::service::durable::BROKER_RESEND_WINDOW_NS;
        let ended: BTreeSet<String> = book
            .iter()
            .filter(|booked| {
                booked.handoff.order.account_id() == self.config.account_id
                    && !matches!(
                        booked.record.state(),
                        OrderState::Intent | OrderState::Preflight
                    )
            })
            .map(|booked| booked.handoff.order.intent_id().to_string())
            .collect();
        self.sell_holds.retain(|intent, hold| {
            !ended.contains(intent) && now_ns.saturating_sub(hold.since_ns) <= window
        });
    }
}
