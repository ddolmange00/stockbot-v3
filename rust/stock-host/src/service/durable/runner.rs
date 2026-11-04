//! The runner's read seam on the runtime writer (Shadow runner wave 2): the
//! capital view and the execution reads the runner plans from, the snapshot a
//! restarted runner continues from, the journal it replays and the active
//! strategy set it runs. The tick the runner commits is `tick.rs`.
//!
//! **Reads never write and never fence.** They run on the writer's own
//! connection, which is the only writer of `runtime.sqlite`, so a read cannot
//! interleave with a write of this process. A read that fails is returned as it
//! failed; the caller decides.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, params};
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_execution::{
    AccountKey, ExecutionEffect, FillAllocator, OrderEvent, OrderRecord, reduce_order,
};
use stock_position::FillId;
use stock_runtime::human::HumanHandoff;
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::ir::CompileContext;
use stock_strategy::registry::store::{self as registry_store, ActiveSet, RegistryError};

use super::DurableExecution;
use super::chain::{cancel_attempts, refused_cancels};
use crate::execution::{
    self as chain, BrokerTruthStamp, CapitalView, ExecutionEventRecord, ExecutionUpdate,
    IntentHandoff, LotAttribution, OpenLot, ProtectHandoff, RunnerState, StoredCandidate,
    StoredPosition, WorkingOrder,
};
use crate::human::parse;
use crate::service::{HostError, Result};

/// Most execution events one [`DurableExecution::execution_events_after`] page
/// returns. The runner drains in pages; each page replays the reducer once per
/// intent it touches.
pub(crate) const MAX_EVENT_PAGE: usize = 1024;

/// The corrections of one order [`DurableExecution::placing_handoff`] follows back.
const MAX_CORRECTIONS: usize = 64;

/// The durable account figures behind a [`CapitalView`], before the host adds
/// the clock and lifecycle gates it owns.
type AccountRow = (String, u8, i64, i64, i64, i64, i64, i64, i64);

impl DurableExecution {
    /// Applies one capital action to the execution lots of `account` × `instrument` in
    /// one write transaction (`plan/LIVE.md` LIVE-12, `execution::apply_corporate_action`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::service) fn apply_corporate_action(
        &mut self,
        account: &str,
        instrument: &stock_domain::instrument::InstrumentId,
        action_id: &str,
        revision: u32,
        ex_date: &str,
        factor: stock_position::QtyFactor,
        now_ns: i64,
    ) -> Result<crate::execution::LotActionOutcome> {
        self.runtime_seam()?;
        Ok(self.writer.write_transaction(|tx| {
            crate::execution::apply_corporate_action(
                tx, account, instrument, action_id, revision, ex_date, factor, now_ns,
            )
        })?)
    }

    /// Writes `account`'s broker statements in one write transaction (FIX-1025 A9/A10,
    /// `execution::restate`).
    pub(in crate::service) fn restate(
        &mut self,
        account: &str,
        statements: &[crate::execution::Restatement],
        observed_at_ns: i64,
        source: &str,
        now_ns: i64,
    ) -> Result<crate::execution::Restated> {
        self.runtime_seam()?;
        Ok(self.writer.write_transaction(|tx| {
            crate::execution::restate(tx, account, statements, observed_at_ns, source, now_ns)
        })?)
    }

    pub(super) fn runtime_seam(&self) -> Result<()> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "the runner seam belongs to the runtime writer",
            ));
        }
        Ok(())
    }

    /// The durable part of [`CapitalView`]. `clock_blocks_new_risk` and
    /// `draining` are left `false`, and `fresh_instruments` holds every
    /// instrument the account may be asked about, for the host to judge: they
    /// are facts about the process (the clock, the drain, the account's broker
    /// reads — FIX-1025 D2), not the file.
    pub fn capital_view(&self, account: &AccountKey) -> Result<CapitalView> {
        self.runtime_seam()?;
        let id = account.account_id();
        let row: Option<AccountRow> = self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT market,scale,opening_raw,cash_raw,reserved_raw,deployed_raw,\
                     open_fee_basis_raw,realized_pnl_raw,revision \
                     FROM execution_accounts WHERE account_id=?1",
                    [id],
                    |r| {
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
                        ))
                    },
                )
                .optional()?)
        })?;
        let Some((market, scale, opening, cash, reserved, deployed, fee_basis, pnl, revision)) =
            row
        else {
            return Err(HostError::Contract("capital account is not initialized"));
        };
        if market != account.market().code() {
            return Err(HostError::Contract(
                "capital account belongs to another market",
            ));
        }
        let market = MarketId::from_code(&market)?;
        let money = |raw: i64| Money::new(raw, scale);
        Ok(self.writer.read(|conn| {
            let (kill, paused) = super::control::kill_view(conn, id);
            // A scoped kill that cannot be read stops the account's new risk
            // as an unreadable kill does (fail-closed).
            let (kill, kill_scopes) = match super::control::engaged_scopes(conn, id) {
                Ok(scopes) => (kill, scopes),
                Err(_) => (crate::execution::KillView::Unreadable, BTreeSet::new()),
            };
            let mut deployed_by_instrument = BTreeMap::new();
            let mut occupied_instruments = BTreeSet::new();
            for lot in open_lot_journal(conn, id)? {
                if lot.cost_basis.scale() != scale {
                    return Err(chain::invalid("lot cost basis scale differs from the account"));
                }
                let entry = deployed_by_instrument
                    .entry(lot.instrument_id.as_str().to_owned())
                    .or_insert(0_i64);
                *entry = entry
                    .checked_add(lot.cost_basis.raw())
                    .ok_or_else(|| chain::invalid("deployed overflow"))?;
                occupied_instruments.insert(lot.instrument_id.as_str().to_owned());
            }
            let mut pending_buy_by_instrument = BTreeMap::new();
            let mut stmt = conn.prepare(
                "SELECT i.instrument_id, r.amount_raw FROM capital_reservations r \
                 JOIN execution_intents i ON i.intent_id=r.reservation_id \
                 WHERE r.account_id=?1 AND r.state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED')",
            )?;
            let rows = stmt.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (instrument, amount) = row?;
                let entry = pending_buy_by_instrument.entry(instrument).or_insert(0_i64);
                *entry = entry
                    .checked_add(amount)
                    .ok_or_else(|| chain::invalid("reservation overflow"))?;
            }
            let mut stmt = conn.prepare(
                "SELECT DISTINCT instrument_id FROM open_orders WHERE account_id=?1 AND side='BUY' \
                 AND state NOT IN ('FILLED','CANCELLED','REJECTED')",
            )?;
            for instrument in stmt.query_map([id], |r| r.get::<_, String>(0))? {
                occupied_instruments.insert(instrument?);
            }
            // No per-instrument broker truth admits or refuses new risk (FIX-1025 D2, 정민님
            // 2026-10-25): the account's broker reads do, for the whole account
            // (`HostService::capital_view` empties this set while they are not fresh; the runner
            // refuses the account's new risk `BROKER_READ_STALE`). The set is every instrument
            // the account may be asked about — a candidate not closed, an open lot, a working
            // order — so no instrument is refused for lacking a broker row (execd's answers stay
            // execd's since FIX-1025 A11: they name no instrument here).
            let mut fresh_instruments: BTreeSet<String> = occupied_instruments.clone();
            let mut stmt = conn.prepare(
                "SELECT DISTINCT instrument_id FROM candidate_record WHERE state <> 'CLOSED'                  UNION SELECT instrument_id FROM open_orders WHERE account_id=?1                  AND state NOT IN ('FILLED','CANCELLED','REJECTED')",
            )?;
            for instrument in stmt.query_map([id], |r| r.get::<_, String>(0))? {
                fresh_instruments.insert(instrument?);
            }
            let mut stmt = conn.prepare(
                "SELECT instrument_id, state, observed_at_ns, valid_until_ns, evidence_json \
                 FROM execution_truth WHERE account_id=?1",
            )?;
            let broker_truth = stmt
                .query_map([id], |r| {
                    let evidence: String = r.get(4)?;
                    Ok((
                        r.get::<_, String>(0)?,
                        BrokerTruthStamp {
                            state: r.get(1)?,
                            observed_at_ns: r.get(2)?,
                            valid_until_ns: r.get(3)?,
                            // The broker's whole-share holding the answer stated (LIVE-12:
                            // what confirms a capital action); an answer that cannot be
                            // read or states none is `None`, never zero.
                            position_qty: serde_json::from_str::<chain::ReconcileObservation>(
                                &evidence,
                            )
                            .ok()
                            .and_then(|observation| observation.position_qty)
                            .filter(|qty| qty.scale() == 0)
                            .map(|qty| qty.raw()),
                            market_value: None,
                            position_cost: None,
                        },
                    ))
                })?
                .collect::<std::result::Result<BTreeMap<_, _>, _>>()?;
            let mut stmt =
                conn.prepare("SELECT intent_id FROM execution_intents WHERE account_id=?1")?;
            let registered_intents = stmt
                .query_map([id], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<BTreeSet<_>, _>>()?;
            Ok(CapitalView {
                account_id: id.to_owned(),
                market,
                scale,
                opening: money(opening)?,
                cash_available: money(cash)?,
                hard_reserved: money(reserved)?,
                deployed: money(deployed)?,
                open_fee_basis: money(fee_basis)?,
                realized_pnl: money(pnl)?,
                deployed_by_instrument: deployed_by_instrument
                    .into_iter()
                    .map(|(k, v)| Ok((k, money(v)?)))
                    .collect::<std::result::Result<_, DomainError>>()?,
                pending_buy_by_instrument: pending_buy_by_instrument
                    .into_iter()
                    .map(|(k, v)| Ok((k, money(v)?)))
                    .collect::<std::result::Result<_, DomainError>>()?,
                account_revision: u64::try_from(revision)
                    .map_err(|_| chain::invalid("account revision is negative"))?,
                kill,
                paused,
                clock_blocks_new_risk: false,
                draining: false,
                fresh_instruments,
                broker_truth: Some(broker_truth),
                broker_equity: None,
                occupied_instruments,
                registered_intents,
                kill_scopes,
            })
        })?)
    }

    /// What `account`'s live BUY reservations created after `as_of_ns` hold
    /// (their raw amounts at the account's scale, fee budgets included): the
    /// buys a broker answer as of `as_of_ns` cannot have counted yet (FIX-1025
    /// A9). Read-only.
    pub fn buys_reserved_after(&self, account: &AccountKey, as_of_ns: i64) -> Result<i64> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            Ok(conn.query_row(
                "SELECT COALESCE(SUM(amount_raw), 0) FROM capital_reservations \
                 WHERE account_id=?1 AND created_at_ns > ?2 \
                 AND state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED')",
                rusqlite::params![account.account_id(), as_of_ns],
                |r| r.get::<_, i64>(0),
            )?)
        })?)
    }

    /// The instruments of `account` whose holding `balance` may not state as the
    /// runtime's ledger counts it (FIX-1025 A10 — the runtime's half of the holding
    /// guard; lead 2026-10-25: a working order alone moves no holding, only a fill
    /// does). An instrument is unsettled when
    ///
    /// * a fill of it — a `Fill`, or a `ReconcileResolved` that states the order's
    ///   cumulative — reached this file at or after the answer's instant (its
    ///   receipt instant, on the late side: never one the answer could not have
    ///   seen), so the ledger may count shares the answer does not; or
    /// * one of its orders not settled here — working, or with shares not yet on a
    ///   lot — is not confirmed by the broker's own count in a today's-orders read
    ///   received at or after the answer
    ///   ([`crate::execution::BrokerBalanceFacts::orders_read`]): the broker may have
    ///   filled shares the answer counts and the ledger does not have yet. A working
    ///   order the read lists at the cumulative this file holds — a resting leg
    ///   nothing filled — holds nothing.
    ///
    /// Shares a broker row counted with no fill id naming them
    /// (`unattributed_filled`) are on their order's lot since 2026-10-21, as its
    /// unnamed step (`execution::storage` `unnamed_step`; IN-0053): the count is
    /// provenance, not a holding the ledger lacks, so a sealed order holding only
    /// such shares is settled — the KIS paper daily-order restatement seals every
    /// order that way, and before 2026-10-27 each one held its pair unsettled for
    /// good (no cash or fee restatement ever reached KR-PAPER-1 or US-PAPER-1).
    /// Only a named fill held for attribution (`pending_attribution`), or unnamed
    /// shares of an order with no broker id (no step names them, so no lot holds
    /// them), leave a sealed order unsettled.
    ///
    /// Read-only.
    pub fn instruments_unsettled_since(
        &self,
        account: &AccountKey,
        balance: &crate::execution::BrokerBalanceFacts,
    ) -> Result<BTreeSet<String>> {
        self.runtime_seam()?;
        let as_of_ns = balance.as_of_ns;
        Ok(self.writer.read(|conn| {
            let mut unsettled = BTreeSet::new();
            // A fill received since the answer: the intents moved since, each one's events.
            let mut moved = conn.prepare(
                "SELECT i.instrument_id FROM execution_intents i \
                 WHERE i.account_id=?1 AND i.updated_at_ns >= ?2 AND EXISTS ( \
                   SELECT 1 FROM execution_events e WHERE e.intent_id=i.intent_id \
                   AND e.occurred_at_ns >= ?2 \
                   AND (json_type(e.event_json,'$.event.Fill') IS NOT NULL \
                        OR json_type(e.event_json,'$.event.ReconcileResolved') IS NOT NULL))",
            )?;
            for instrument in moved.query_map(params![account.account_id(), as_of_ns], |r| {
                r.get::<_, String>(0)
            })? {
                unsettled.insert(instrument?);
            }
            // An order not settled here, unless the broker's newer count confirms it.
            let confirmed: BTreeMap<&str, i64> = balance
                .orders_read
                .as_ref()
                .filter(|read| read.as_of_ns >= as_of_ns)
                .map(|read| {
                    read.filled
                        .iter()
                        .map(|order| (order.intent_id.as_str(), order.filled_qty))
                        .collect()
                })
                .unwrap_or_default();
            let mut open = conn.prepare(
                "SELECT intent_id, instrument_id FROM open_orders WHERE account_id=?1 \
                 AND state NOT IN ('FILLED','CANCELLED','REJECTED') \
                 UNION SELECT intent_id, instrument_id FROM execution_intents \
                 WHERE account_id=?1 \
                 AND (json_array_length(json_extract(record_json,'$.pending_attribution')) > 0 \
                      OR (CAST(json_extract(record_json,'$.unattributed_filled.raw') AS INTEGER) > 0 \
                          AND json_extract(record_json,'$.order_id') IS NULL))",
            )?;
            let orders = open
                .query_map([account.account_id()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (intent, instrument) in orders {
                if unsettled.contains(&instrument) {
                    continue;
                }
                let (_, record) = chain::load(conn, &intent)?;
                // On a lot: nothing held for attribution, and unnamed shares only
                // under a broker id (their unnamed step).
                let named = record.pending_attribution().is_empty()
                    && (record.unattributed_filled().raw() == 0 || record.order_id().is_some());
                let counted = confirmed
                    .get(intent.as_str())
                    .is_some_and(|filled| *filled == record.cumulative_filled().raw());
                if !(named && counted) {
                    unsettled.insert(instrument);
                }
            }
            Ok(unsettled)
        })?)
    }

    /// Every open lot of `account`, by instrument then lot id.
    pub fn open_lots(&self, account: &AccountKey) -> Result<Vec<OpenLot>> {
        self.runtime_seam()?;
        Ok(self
            .writer
            .read(|conn| open_lot_journal(conn, account.account_id()))?)
    }

    /// Every registered order of `account` that is not terminal, by intent id.
    pub fn working_orders(&self, account: &AccountKey) -> Result<Vec<WorkingOrder>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT intent_id FROM open_orders WHERE account_id=?1 \
                 AND state NOT IN ('FILLED','CANCELLED','REJECTED') ORDER BY intent_id",
            )?;
            let ids = stmt
                .query_map([account.account_id()], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut orders = Vec::with_capacity(ids.len());
            for id in ids {
                let (handoff, record) = chain::load(conn, &id)?;
                let attempts = cancel_attempts(conn, &id)?.len();
                let cancel_requested = u32::try_from(attempts)
                    .map_err(|_| chain::invalid("cancel attempts exceed u32"))?
                    > refused_cancels(conn, &id)?;
                let order = &handoff.order;
                orders.push(WorkingOrder {
                    intent_id: id,
                    instrument_id: order.instrument_id().clone(),
                    side: order.side(),
                    purpose: handoff.plan.purpose,
                    kind: order.kind(),
                    qty: order.qty(),
                    remaining: record.remaining(),
                    filled: record.cumulative_filled(),
                    state: record.state(),
                    limit_price: order.limit_price(),
                    order_id: record.order_id().cloned(),
                    lots: plan_lots(&handoff),
                    cancel_requested,
                    revision: record.revision(),
                });
            }
            Ok(orders)
        })?)
    }

    /// The latest `ReconcileResolved` event the runtime applied for `intent_id`, as
    /// [`Self::execution_events_after`] states an event, or `None`.
    pub fn latest_reconcile_of(&self, intent_id: &str) -> Result<Option<ExecutionEventRecord>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT causal_seq,event_json FROM execution_events \
                 WHERE intent_id=?1 ORDER BY causal_seq DESC",
            )?;
            let rows = stmt
                .query_map(params![intent_id], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut latest = None;
            for (seq, body) in rows {
                let update: ExecutionUpdate = chain::decode(&body)?;
                if matches!(update.event, OrderEvent::ReconcileResolved { .. }) {
                    latest = Some(seq);
                    break;
                }
            }
            let Some(seq) = latest else {
                return Ok(None);
            };
            let mut found = BTreeMap::new();
            replay_intent(conn, intent_id, seq, &BTreeSet::from([seq]), &mut found)?;
            Ok(found.remove(&seq))
        })?)
    }

    /// OVERHAUL-1103 O-24b: the reason of the latest `PreflightDenied` or `Rejected` event of
    /// `intent_id`, or `None` (no refusal recorded).
    pub fn latest_refusal_of(&self, intent_id: &str) -> Result<Option<String>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT event_json FROM execution_events \
                 WHERE intent_id=?1 ORDER BY causal_seq DESC",
            )?;
            let rows = stmt
                .query_map(params![intent_id], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for body in rows {
                let update: ExecutionUpdate = chain::decode(&body)?;
                if let OrderEvent::PreflightDenied { reason } | OrderEvent::Rejected { reason } =
                    update.event
                {
                    return Ok(Some(reason));
                }
            }
            Ok(None)
        })?)
    }

    /// Execution events the runtime applied after `cursor`, in its commit order,
    /// at most `limit` of them (`1..=MAX_EVENT_PAGE`).
    pub fn execution_events_after(
        &self,
        cursor: u64,
        limit: usize,
    ) -> Result<Vec<ExecutionEventRecord>> {
        self.runtime_seam()?;
        if limit == 0 || limit > MAX_EVENT_PAGE {
            return Err(HostError::Contract(
                "an execution event page holds 1..=1024 events",
            ));
        }
        let cursor = i64::try_from(cursor)
            .map_err(|_| HostError::Contract("execution event cursor exceeds i64"))?;
        let limit = i64::try_from(limit).map_err(|_| HostError::Contract("page too large"))?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT causal_seq,event_json FROM execution_events \
                 WHERE causal_seq > ?1 ORDER BY causal_seq LIMIT ?2",
            )?;
            let page = stmt
                .query_map(params![cursor, limit], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let Some(last) = page.last().map(|(seq, _)| *seq) else {
                return Ok(Vec::new());
            };
            let wanted: BTreeSet<i64> = page.iter().map(|(seq, _)| *seq).collect();
            let mut intents = BTreeSet::new();
            for (_, body) in &page {
                intents.insert(chain::decode::<ExecutionUpdate>(body)?.intent_id);
            }
            // One reducer replay per intent, from the order's first event up to
            // the page's last, capturing the record after each wanted event.
            let mut found = BTreeMap::new();
            for intent in intents {
                replay_intent(conn, &intent, last, &wanted, &mut found)?;
            }
            page.into_iter()
                .map(|(seq, _)| {
                    found
                        .remove(&seq)
                        .ok_or_else(|| chain::invalid("execution event missing from its replay"))
                })
                .collect()
        })?)
    }

    /// Human protective handoffs not yet discharged by a fill, a reconcile or an
    /// expiry, in the order they were accepted.
    pub fn unresolved_protect_handoffs(&self) -> Result<Vec<ProtectHandoff>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT h.handoff_json FROM human_execution_handoffs h \
                 LEFT JOIN human_handoff_resolutions r ON r.command_id=h.command_id \
                 WHERE r.command_id IS NULL ORDER BY h.rowid",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut handoffs = Vec::new();
            for row in rows {
                if let HumanHandoff::Protect {
                    command_id,
                    account,
                    position,
                    quantity,
                    expires_at_ns,
                    order,
                } = parse::<HumanHandoff>(&row)?
                {
                    handoffs.push(ProtectHandoff {
                        command_id: command_id.as_str().to_owned(),
                        account_id: account.as_str().to_owned(),
                        position,
                        quantity,
                        expires_at_ns,
                        order,
                    });
                }
            }
            Ok(handoffs)
        })?)
    }

    /// Resolves `EXPIRY` every unresolved human protective handoff whose own
    /// `expires_at_ns` is before `now_ns` (`execution::resolve_protect_handoffs`, the
    /// rule a protective command applies to its account's handoffs), in one write
    /// transaction; how many it resolved. Nothing expired writes nothing.
    pub(in crate::service) fn expire_protect_handoffs(&mut self, now_ns: i64) -> Result<usize> {
        let expired: Vec<ProtectHandoff> = self
            .unresolved_protect_handoffs()?
            .into_iter()
            .filter(|handoff| now_ns > handoff.expires_at_ns)
            .collect();
        if expired.is_empty() {
            return Ok(0);
        }
        let accounts: BTreeSet<&str> = expired
            .iter()
            .map(|handoff| handoff.account_id.as_str())
            .collect();
        self.writer.write_transaction(|tx| {
            for account in &accounts {
                chain::resolve_protect_handoffs(tx, account, chain::Resolution::Expiry, now_ns)?;
            }
            Ok(())
        })?;
        Ok(expired.len())
    }

    /// A person's order handoffs (`plan/impl/STAGE-BOUNDARIES.md` §9-3: `Entry`, `Add`,
    /// `Cancel`, `Modify`) no tick has resolved yet, in the order they were accepted — what
    /// the runner places, refuses or lets expire, resolving each in its tick
    /// ([`crate::execution::HumanResolution`]).
    pub fn unresolved_order_handoffs(&self) -> Result<Vec<HumanHandoff>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT h.handoff_json FROM human_execution_handoffs h \
                 LEFT JOIN human_handoff_resolutions r ON r.command_id=h.command_id \
                 WHERE r.command_id IS NULL \
                   AND json_extract(h.handoff_json, '$.kind') \
                       IN ('Entry','Add','Cancel','Modify','StopRaise','TpLine','LotLines') \
                 ORDER BY h.rowid",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows.iter().map(|row| parse::<HumanHandoff>(row)).collect()
        })?)
    }

    /// A person's order of intent `intent_id` as an `ORDER` command is evaluated against, with its
    /// state and time in force (`control::order_of`, §9-3 U8); `None` for an id this runtime
    /// holds no order of. Read-only.
    pub(crate) fn human_order(
        &self,
        intent_id: &str,
    ) -> Result<Option<super::control::HumanOrderRow>> {
        self.runtime_seam()?;
        Ok(self
            .writer
            .read(|conn| super::control::order_of(conn, intent_id))?)
    }

    /// The person's `NEW_ENTRY` or `ADD` handoff that placed the order `intent_id` (§9-3 U8): the
    /// handoff resolved `ISSUED` with it as cause (`HUMAN_ORDER_ISSUED`), followed back through
    /// every correction that replaced an order with it (`MODIFY_REPLACED`) to the command that
    /// first placed it. `None` for an order no person's entry or add placed — a person's sell
    /// (its protective handoff resolves on its fill), a machine's order. Read-only.
    pub fn placing_handoff(&self, intent_id: &str) -> Result<Option<HumanHandoff>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut intent = intent_id.to_owned();
            // Each step moves to the order a replacement corrected, placed before it.
            for _ in 0..MAX_CORRECTIONS {
                let row: Option<String> = conn
                    .query_row(
                        "SELECT h.handoff_json FROM human_handoff_resolutions r \
                         JOIN human_execution_handoffs h ON h.command_id = r.command_id \
                         WHERE r.resolution = 'ISSUED' AND r.cause = ?1 \
                           AND r.code IN ('HUMAN_ORDER_ISSUED', 'MODIFY_REPLACED')",
                        [&intent],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(row) = row else {
                    return Ok(None);
                };
                match parse::<HumanHandoff>(&row)? {
                    HumanHandoff::Modify { order, .. } => intent = order.intent_id,
                    handoff @ (HumanHandoff::Entry { .. } | HumanHandoff::Add { .. }) => {
                        return Ok(Some(handoff));
                    }
                    _ => return Ok(None),
                }
            }
            Ok(None)
        })?)
    }

    /// The person's order handoffs a tick holds back now, by command (lead 6e 10-15,
    /// `human_handoff_waits`): what each waits on — the code and the cause it would be refused
    /// under were its TTL to run out still waiting.
    pub fn human_handoff_waits(&self) -> Result<BTreeMap<String, crate::execution::HumanWait>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT w.command_id, w.code, w.cause FROM human_handoff_waits w \
                 WHERE NOT EXISTS (SELECT 1 FROM human_handoff_resolutions r \
                                    WHERE r.command_id = w.command_id)",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(crate::execution::HumanWait {
                        command_id: r.get(0)?,
                        code: r.get(1)?,
                        cause: r.get(2)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .map(|wait| (wait.command_id.clone(), wait))
                .collect())
        })?)
    }

    /// Everything a restarted runner continues from ([`RunnerState`]): the
    /// engine sequence, every candidate record with its row version, the
    /// latest Family per instrument, every position state with its cursor and
    /// row version, the runs not sealed yet, the last journal number and the
    /// last recorded tick number.
    pub fn runner_state(&self) -> Result<RunnerState> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let issued_seq = super::tick::stored_issued(conn)?.unwrap_or(0);
            let mut stmt = conn.prepare(
                "SELECT record_json,row_version FROM candidate_record ORDER BY candidate_id",
            )?;
            let candidates = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .map(|row| {
                    let (record, version) = row?;
                    Ok(StoredCandidate {
                        record: chain::decode(&record)?,
                        row_version: u64::try_from(version)
                            .map_err(|_| chain::invalid("candidate row version is negative"))?,
                    })
                })
                .collect::<std::result::Result<Vec<_>, DomainError>>()?;
            let mut stmt =
                conn.prepare("SELECT fact_json FROM instrument_family ORDER BY instrument_id")?;
            let families = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .map(|row| chain::decode(&row?))
                .collect::<std::result::Result<Vec<_>, DomainError>>()?;
            let mut stmt = conn.prepare(
                "SELECT position_id,account_id,lot_id,applied_cursor,row_version,state_json,\
                 sidecar_json FROM position_state ORDER BY position_id",
            )?;
            let positions = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                })?
                .map(|row| {
                    let (position_id, account_id, lot, cursor, version, state, sidecar) = row?;
                    Ok(StoredPosition {
                        position_id,
                        account_id,
                        lot_id: stock_execution::LotId::new(lot).map_err(chain::invalid)?,
                        state: chain::decode(&state)?,
                        sidecar: chain::decode(&sidecar)?,
                        applied_cursor: u64::try_from(cursor)
                            .map_err(|_| chain::invalid("applied cursor is negative"))?,
                        row_version: u64::try_from(version)
                            .map_err(|_| chain::invalid("position row version is negative"))?,
                    })
                })
                .collect::<std::result::Result<Vec<_>, DomainError>>()?;
            // Where the runner stands in the execution events (generation 29, `runner_cursor`).
            let execution_cursor = conn
                .query_row(
                    "SELECT execution_cursor FROM runner_cursor WHERE id=1",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
                .map(|cursor| {
                    u64::try_from(cursor)
                        .map_err(|_| chain::invalid("execution cursor is negative"))
                })
                .transpose()?;
            let last_tick_seq =
                super::tick::last_tick(conn)?.map_or(0, |(_, receipt)| receipt.tick_seq);
            // What the last commits stated of the judgment layer (generation 26): the runner
            // writes only what changes from it.
            let judge_view = super::judge_view::read(conn, None)?;
            // The day's records of each market's latest session (generation 29, FIX-1025 B6):
            // the runner states only what changes from them.
            let mut day_candidates = Vec::new();
            let mut day_names = Vec::new();
            for market in stock_domain::sqlite::day_records::MARKETS {
                let latest: Option<String> = conn.query_row(
                    "SELECT max(session) FROM candidate_day WHERE market=?1",
                    [market],
                    |r| r.get(0),
                )?;
                if let Some(session) = latest {
                    day_candidates.extend(stock_domain::sqlite::day_records::candidate_days(
                        conn, &session, market,
                    )?);
                }
                let latest: Option<String> = conn.query_row(
                    "SELECT max(session) FROM candidate_day_names WHERE market=?1",
                    [market],
                    |r| r.get(0),
                )?;
                if let Some(session) = latest {
                    day_names.extend(stock_domain::sqlite::day_records::candidate_names(
                        conn, &session, market,
                    )?);
                }
            }
            Ok(RunnerState {
                issued_seq,
                candidates,
                families,
                positions,
                execution_cursor,
                last_tick_seq,
                judge_view,
                day_candidates,
                day_names,
            })
        })?)
    }

    /// Execution frames the outbox still admits before `commit_tick` refuses a
    /// tick for backpressure: `MAX_UNACKED` less the frames no peer has
    /// acknowledged yet, never below zero — the primary link's
    /// ([`Self::live_outbox_room`] is the live link's, §9-5).
    pub fn outbox_room(&self) -> Result<u64> {
        self.runtime_seam()?;
        Ok(super::MAX_UNACKED.saturating_sub(self.unacked_on(super::Link::Primary)?))
    }

    /// [`Self::outbox_room`] of the live link (§9-5): a tick that carries a
    /// live account's frame is refused whole while it has no room; `None`
    /// while the live link is not open.
    pub fn live_outbox_room(&self) -> Result<Option<u64>> {
        self.runtime_seam()?;
        if !self.has_live_link() {
            return Ok(None);
        }
        Ok(Some(
            super::MAX_UNACKED.saturating_sub(self.unacked_on(super::Link::Live)?),
        ))
    }

    /// The active strategy set under `ctx`, every member's stored artifact
    /// verified again ([`registry_store::load_active`]) on the writer's own
    /// connection.
    ///
    /// Nothing ever activated is revision 0 with no member — the revision the
    /// `stockctl packages` commands call "nothing activated" — so a runtime
    /// with nothing deployed loads no package and decides nothing, instead of
    /// refusing to boot. A ledger that contradicts itself, or a stored artifact
    /// that no longer reproduces its source under `ctx`, is refused: the
    /// caller gets no set rather than a partial one.
    pub fn active_set(&self, ctx: &CompileContext<'_>) -> Result<ActiveSet> {
        self.runtime_seam()?;
        match registry_store::load_active(&self.writer, ctx) {
            Ok(Some(set)) => Ok(set),
            Ok(None) => Ok(ActiveSet {
                revision: 0,
                held: Default::default(),
                members: BTreeMap::new(),
            }),
            Err(RegistryError::Domain(error)) => Err(HostError::Domain(error)),
            Err(error) => Err(HostError::Composition(format!(
                "active strategy set: {error}"
            ))),
        }
    }
}

/// Every open lot of `account` from the lot journal, joined to its
/// `open_positions` row for the revision and opening instant.
fn open_lot_journal(
    conn: &Connection,
    account: &str,
) -> std::result::Result<Vec<OpenLot>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT instrument_id FROM execution_intents WHERE account_id=?1 \
         ORDER BY instrument_id",
    )?;
    let instruments = stmt
        .query_map([account], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut lots = Vec::new();
    for instrument in instruments {
        let instrument = InstrumentId::new(instrument)?;
        let mut open = Vec::new();
        for ledger in chain::books(conn, account, &instrument)?.values() {
            open.extend(
                ledger
                    .lots()
                    .iter()
                    .filter(|lot| lot.qty().raw() > 0)
                    .cloned(),
            );
        }
        open.sort_by(|a, b| a.lot_id().cmp(b.lot_id()));
        for lot in open {
            let position_id = format!("{account}:{}", lot.lot_id().as_str());
            // The lot's revision is the fills applied to it, the one execd counts (preflight
            // check 12): a broker restatement of its book (FIX-1025 A10) advances the row's
            // `state_revision` with the shares it states, never the fills' count.
            let (revision, opened_at_ns): (i64, i64) = conn
                .query_row(
                    "SELECT state_revision - (SELECT count(*) FROM execution_restatements r \
                     WHERE r.account_id=?2 AND r.lot_id=?3 AND r.kind='LOT_BOOK'), opened_at_ns \
                     FROM open_positions WHERE position_id=?1",
                    params![&position_id, account, lot.lot_id().as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| chain::invalid("open lot has no open_positions row"))?;
            lots.push(OpenLot {
                position_id,
                lot_id: lot.lot_id().clone(),
                instrument_id: instrument.clone(),
                qty: lot.qty(),
                avg_cost: lot.avg_cost(),
                cost_basis: lot.cost_basis(),
                entry_fee_basis: lot.entry_fee_basis(),
                pin: lot.management_owner().clone(),
                position_revision: u64::try_from(revision)
                    .map_err(|_| chain::invalid("position revision is not positive"))?,
                opened_at_ns,
                opened_by_fill_ids: lot.opened_by_fill_ids().to_vec(),
            });
        }
    }
    Ok(lots)
}

/// The lots a plan's intents name, in plan order.
fn plan_lots(handoff: &IntentHandoff) -> Vec<stock_execution::LotId> {
    handoff
        .plan
        .intents
        .iter()
        .filter_map(|intent| intent.lot_id().cloned())
        .collect()
}

/// Replays one intent's events through the order reducer up to `through`,
/// recording the record after every event in `wanted`.
fn replay_intent(
    conn: &Connection,
    intent: &str,
    through: i64,
    wanted: &BTreeSet<i64>,
    found: &mut BTreeMap<i64, ExecutionEventRecord>,
) -> std::result::Result<(), DomainError> {
    let (handoff, _) = chain::load(conn, intent)?;
    let order = &handoff.order;
    let mut record = OrderRecord::new(order.clone()).map_err(chain::invalid)?;
    let mut stmt = conn.prepare(
        "SELECT causal_seq,event_json FROM execution_events \
         WHERE intent_id=?1 AND causal_seq <= ?2 ORDER BY causal_seq",
    )?;
    let events = stmt
        .query_map(params![intent, through], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (seq, body) in events {
        let update: ExecutionUpdate = chain::decode(&body)?;
        let next = reduce_order(&record, &update.event).map_err(chain::invalid)?;
        record = next.next;
        if !wanted.contains(&seq) {
            continue;
        }
        // The lots each event moved (`storage::lot_fill`): a settled fill's
        // own rows; an unnamed step's, under its deterministic id, when the
        // journal booked it under that id (a record the 2026-10-21 boot
        // backfill booked carries one step for its whole unnamed quantity);
        // an attribution names shares already booked and moved none — except
        // on a journal written before 2026-10-21, where it opened the lot, so
        // its rows are read when they exist.
        let mut allocations = Vec::new();
        for effect in &next.effects {
            match effect {
                ExecutionEffect::SettleFill { fill_id, .. } => {
                    allocations.extend(lot_attribution(conn, order.account_id(), fill_id)?);
                }
                ExecutionEffect::AttributeFill { fill_id, .. } => {
                    if lot_journaled(conn, order.account_id(), fill_id)? {
                        allocations.extend(lot_attribution(conn, order.account_id(), fill_id)?);
                    }
                }
                ExecutionEffect::UnattributedFill { .. } => {
                    let Some(order_id) = record.order_id() else {
                        continue;
                    };
                    let step =
                        stock_execution::unnamed_fill_id(order_id, record.cumulative_filled())
                            .map_err(chain::invalid)?;
                    if lot_journaled(conn, order.account_id(), &step)? {
                        allocations.extend(lot_attribution(conn, order.account_id(), &step)?);
                    }
                }
                _ => {}
            }
        }
        found.insert(
            seq,
            ExecutionEventRecord {
                causal_seq: u64::try_from(seq)
                    .map_err(|_| chain::invalid("negative execution event sequence"))?,
                event_id: update.event_id,
                intent_id: update.intent_id,
                account_id: order.account_id().to_owned(),
                instrument_id: order.instrument_id().clone(),
                side: order.side(),
                purpose: handoff.plan.purpose,
                event: update.event,
                occurred_at_ns: update.occurred_at_ns,
                order_id: record.order_id().cloned(),
                state: record.state(),
                cumulative_filled: record.cumulative_filled(),
                remaining: record.remaining(),
                cancelled: record.cancelled(),
                allocations,
                lots: plan_lots(&handoff),
                preflight: update.preflight,
            },
        );
    }
    Ok(())
}

/// Whether the durable lot journal holds a row for `fill_id`.
fn lot_journaled(
    conn: &Connection,
    account: &str,
    fill_id: &FillId,
) -> std::result::Result<bool, DomainError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_lot_events WHERE account_id=?1 AND fill_id=?2)",
        params![account, fill_id.as_str()],
        |r| r.get(0),
    )?)
}

/// How the durable lot journal attributed one fill.
fn lot_attribution(
    conn: &Connection,
    account: &str,
    fill_id: &FillId,
) -> std::result::Result<Vec<LotAttribution>, DomainError> {
    let allocator: String = conn
        .query_row(
            "SELECT allocator_json FROM execution_lot_events WHERE account_id=?1 AND fill_id=?2",
            params![account, fill_id.as_str()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| chain::invalid("settled fill has no lot journal row"))?;
    let allocator: FillAllocator = chain::decode(&allocator)?;
    allocator
        .applied(fill_id)
        .ok_or_else(|| chain::invalid("lot journal row does not carry its fill"))?
        .iter()
        .map(|allocation| {
            Ok(LotAttribution {
                lot_id: allocation
                    .lot_id()
                    .cloned()
                    .ok_or_else(|| chain::invalid("a lot-less allocation reached the journal"))?,
                side: allocation.side(),
                qty: allocation.allocated_qty(),
                fee: allocation.allocated_fee(),
                pin: allocation.pin().clone(),
            })
        })
        .collect()
}
