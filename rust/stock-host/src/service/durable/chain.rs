use super::*;
use crate::execution::{
    self as chain, CrashPoint, ExecutionAdapter, ExecutionPlan, ExecutionUpdate, IntentHandoff,
    ObservationScope, ReconcileObservation,
};
use rusqlite::{OptionalExtension, Transaction, params};
use stock_domain::{
    error::DomainError,
    exec_mode::ExecutionMode,
    execution::OrderState,
    numeric::{Money, Qty},
    sqlite::ipc,
};
use stock_execution::{
    ApprovalEvidence, BrokerOrderView, BrokerTermination, ExpectedOrder, FillProgress, LagBudget,
    OrderEvent, OrderKey, PositionTruth, PreflightClock, PreflightIntent, classify, preflight,
};
use stock_runtime::lifecycle::ServiceKind;

impl DurableExecution {
    fn owner(&self, kind: ServiceKind) -> Result<()> {
        if self.kind != kind {
            return Err(HostError::Contract("execution write ownership violation"));
        }
        Ok(())
    }
    pub(super) fn wire_identity(wire: &Wire) -> Result<String> {
        Ok(match wire {
            Wire::Reconcile { request_id } => {
                validate_id(request_id)?;
                request_id.clone()
            }
            Wire::Intent { handoff } => format!("intent:{}", handoff.order.intent_id()),
            Wire::ExecutionUpdate { update } => format!("event:{}", update.event_id),
            Wire::ExecutionTruth { observation } => format!("truth:{}", observation.observation_id),
            Wire::HumanHandoff { handoff } => format!("human:{}", handoff.command_id()),
            _ => return Err(HostError::Contract("not a durable execution message")),
        })
    }

    pub(super) fn consume_wire(
        tx: &Transaction<'_>,
        kind: ServiceKind,
        wire: &Wire,
        now: Time,
    ) -> std::result::Result<(), DomainError> {
        match (kind, wire) {
            (ServiceKind::Execd, Wire::Reconcile { .. }) => Ok(()),
            // Human handoffs are durable evidence only: `record` classifies them in
            // execd's idempotency_keys (dry handoff / expired). A protective or
            // reconcile adapter that acts on them is the remaining execd slice.
            (ServiceKind::Execd, Wire::HumanHandoff { .. }) => Ok(()),
            (ServiceKind::Execd, Wire::Intent { handoff }) => {
                chain::accept(tx, handoff, now.unix_ns)
            }
            (ServiceKind::Runtime, Wire::ExecutionUpdate { update }) => {
                if update.occurred_at_ns > now.unix_ns {
                    return Err(chain::invalid("future execution event"));
                }
                chain::runtime_event(tx, update)
            }
            (ServiceKind::Runtime, Wire::ExecutionTruth { observation }) => {
                chain::runtime_truth(tx, observation, now.unix_ns)
            }
            _ => Err(chain::invalid(
                "execution producer/consumer ownership violation",
            )),
        }
    }

    fn enqueue_chain(
        &mut self,
        wire: &Wire,
        now: Time,
        fault: CrashPoint,
        effect: impl FnOnce(&Transaction<'_>) -> std::result::Result<(), DomainError>,
    ) -> Result<()> {
        let id = Self::wire_identity(wire)?;
        let body = serde_json::to_vec(wire)?;
        if self
            .writer
            .read(|conn| already_recorded(conn, &id, &body))?
        {
            return Ok(());
        }
        if self.counts()?.1 >= MAX_UNACKED {
            return Err(HostError::Contract("execution outbox backpressure"));
        }
        let mut staged = self.session.clone();
        let frame = if staged.health() == Health::Connected {
            staged.send(&body)?
        } else {
            // Durable admission is legal before reconnect. Advance the same
            // checkpoint without pretending an authenticated peer is present.
            let seq = staged
                .last_sent_seq()
                .checked_add(1)
                .ok_or(HostError::Contract("sequence exhausted"))?;
            let frame = Frame::new(Channel::Execution, seq, &body)?;
            staged = Session::restore(SessionCheckpoint::new(
                Channel::Execution,
                staged.session_id(),
                seq,
                staged.last_acked_seq(),
                staged.peer_last_acked(),
                staged.last_received_seq(),
            )?)?;
            frame
        };
        self.writer.write_transaction(|tx| {
            effect(tx)?;
            record(tx, &id, &body, now.unix_ns)?;
            ipc::enqueue(
                tx,
                CHANNEL,
                staged.session_id(),
                frame.header().seq,
                &stock_ipc::encode(&frame),
                now.unix_ns,
            )?;
            chain::crash(fault, CrashPoint::BeforeCommit)
        })?;
        self.session = staged;
        chain::crash(fault, CrashPoint::AfterEvent)?;
        Ok(())
    }

    pub fn initialize_account(
        &mut self,
        account: &stock_execution::AccountKey,
        opening: Money,
    ) -> Result<()> {
        self.owner(ServiceKind::Runtime)?;
        Ok(self
            .writer
            .write_transaction(|tx| chain::initialize_account(tx, account, opening))?)
    }

    pub fn submit_plan(
        &mut self,
        plan: ExecutionPlan,
        mode: ExecutionMode,
        now: Time,
        fault: CrashPoint,
    ) -> Result<String> {
        self.owner(ServiceKind::Runtime)?;
        let request = IntentHandoff {
            order: plan.order()?,
            plan,
            mode,
        };
        request.validate()?;
        let id = request.order.intent_id().to_owned();
        self.enqueue_chain(
            &Wire::Intent {
                handoff: Box::new(request.clone()),
            },
            now,
            fault,
            |tx| chain::reserve(tx, &request, now.unix_ns, fault),
        )?;
        Ok(id)
    }

    fn event(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        // Semantic retries use the original revision/time, not the state now
        // reached by this event. Changed facts under that id are a conflict.
        let saved = self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT event_json FROM execution_events WHERE event_id=?1",
                    [id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
        })?;
        if let Some(saved) = saved {
            let saved: ExecutionUpdate = chain::decode(&saved)?;
            if saved.event != event || saved.intent_id != intent {
                return Err(HostError::Contract("execution event identity conflict"));
            }
            return Ok(());
        }
        let (_, record) = self.writer.read(|conn| chain::load(conn, intent))?;
        let update = ExecutionUpdate {
            event_id: id.into(),
            intent_id: intent.into(),
            expected_revision: record.revision(),
            event,
            occurred_at_ns: now.unix_ns,
        };
        self.enqueue_chain(
            &Wire::ExecutionUpdate {
                update: Box::new(update.clone()),
            },
            now,
            fault,
            |tx| chain::execd_event(tx, &update),
        )
    }

    pub fn intake(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        if !matches!(
            event,
            OrderEvent::Ack
                | OrderEvent::Fill { .. }
                | OrderEvent::CancelRequested
                | OrderEvent::CancelAck { .. }
                | OrderEvent::CancelRejected
                | OrderEvent::Rejected { .. }
                | OrderEvent::Unknown { .. }
        ) {
            return Err(HostError::Contract(
                "adapter cannot assert preflight/submission/reconcile",
            ));
        }
        let (request, record) = self.writer.read(|conn| chain::load(conn, intent))?;
        if request.mode == ExecutionMode::LiveDryRun {
            return Err(HostError::Contract("live-dry order was not submitted"));
        }
        if record.state() == OrderState::UnknownRecovery {
            if let OrderEvent::Fill {
                fill_id,
                qty,
                price,
                fee,
            } = event
            {
                let fill = chain::ObservedFill {
                    fill_id,
                    qty,
                    price,
                    fee,
                };
                self.writer.write_transaction(|tx| {
                    chain::persist_fill(tx, &request, &fill, now.unix_ns, false)
                })?;
                return Ok(());
            }
            return Err(HostError::Contract("unknown order requires reconciliation"));
        }
        self.event(id, intent, event, now, fault)
    }

    pub fn drive(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        if !matches!(record.state(), OrderState::Intent | OrderState::Preflight) {
            return Ok(());
        }
        let prepared = adapter
            .preflight(&request, now.unix_ns)
            .map_err(|_| HostError::Contract("adapter preflight observation unavailable"))?;
        let fresh = self.writer.read(|conn| {
            chain::fresh(
                conn,
                request.order.account_id(),
                request.order.instrument_id().as_str(),
                now.unix_ns,
            )
        })?;
        let truth = PositionTruth::new(
            !fresh,
            true,
            Some(if fresh {
                stock_domain::reconcile::ReconcileState::Matched
            } else {
                stock_domain::reconcile::ReconcileState::Recovering
            }),
            now.unix_ns,
        )
        .map_err(|_| HostError::Contract("invalid position truth"))?;
        let intent = PreflightIntent::from_order_intent(
            &request.order,
            request.account().market(),
            request.plan.purpose,
            request.mode,
        )
        .map_err(chain::invalid)?;
        let permit = preflight(
            &intent,
            &prepared.broker,
            &prepared.market,
            prepared.quote.as_ref(),
            &prepared.account,
            Some(&truth),
            &ApprovalEvidence::none(),
            PreflightClock::new(now.unix_ns),
        );
        if let Err(deny) = permit {
            return self.event(
                &format!("{id}:preflight-denied"),
                id,
                OrderEvent::PreflightDenied {
                    reason: chain::json(&deny)?,
                },
                now,
                fault,
            );
        }
        if record.state() == OrderState::Intent {
            self.event(
                &format!("{id}:preflight"),
                id,
                OrderEvent::PreflightPassed,
                now,
                CrashPoint::None,
            )?;
        }
        let payload = adapter
            .build_payload(&request.order)
            .map_err(|_| HostError::Contract("adapter payload build failed"))?;
        let payload_hash = chain::digest(&payload)?;
        self.writer.write_transaction(|tx| {
            let old: Option<String> = tx
                .query_row(
                    "SELECT payload_json FROM execution_would_submits WHERE intent_id=?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(old) = old {
                if old != chain::json(&payload)? {
                    return Err(chain::invalid("would-submit payload changed on retry"));
                }
            } else {
                tx.execute(
                    "INSERT INTO execution_would_submits VALUES (?1,?2,?3,?4,?5,0)",
                    params![
                        id,
                        chain::json(&payload)?,
                        payload_hash,
                        request.mode.code(),
                        now.unix_ns
                    ],
                )?;
            }
            Ok(())
        })?;
        if request.mode == ExecutionMode::LiveDryRun {
            return Ok(());
        }
        self.event(
            &format!("{id}:submit"),
            id,
            OrderEvent::Submitted {
                order_id: chain::assigned_id(&request)?,
            },
            now,
            CrashPoint::None,
        )?;
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
        let response = adapter.simulate(&record);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        match response {
            Err(error) => self.event(
                &format!("{id}:ambiguous"),
                id,
                OrderEvent::Unknown { reason: error },
                now,
                CrashPoint::None,
            ),
            Ok(events) => {
                if events.len() > 16 {
                    return self.event(
                        &format!("{id}:response-overflow"),
                        id,
                        OrderEvent::Unknown {
                            reason: "adapter response exceeds bounded batch".into(),
                        },
                        now,
                        CrashPoint::None,
                    );
                }
                // The `IMP-80` §13 triple, before the headline arm's fills enter
                // the ledger. All three arms in one transaction, and ahead of the
                // events, so no crash can leave a fill whose counterfactual arms
                // were never written: the direction that can survive a crash is
                // arms without fills, which the order state already says is
                // unresolved. An adapter that prices no arms writes nothing.
                if let Some(arms) = adapter.shadow_results(id) {
                    self.writer.write_transaction(|tx| {
                        chain::insert_shadow_results(tx, id, arms, &payload_hash)
                    })?;
                }
                for (index, event) in events.into_iter().enumerate() {
                    self.intake(&format!("{id}:response:{index}"), id, event, now, fault)?;
                }
                Ok(())
            }
        }
    }

    /// Every durable `IMP-80` §13 three-arm result this file holds.
    ///
    /// `execution_shadow_results` is the authority for the two non-headline arms —
    /// `OrderEvent` carries no arm, so the ledger holds the REALISTIC fills and
    /// nothing else — and this is how a restarted execd hands the triples back to
    /// an adapter's projection (`ShadowExecutionAdapter::restore`).
    pub fn shadow_results(&self) -> Result<Vec<crate::execution::ArmResults>> {
        Ok(self.writer.read(chain::shadow_results)?)
    }

    pub fn recover_chain(&mut self, now: Time) -> Result<()> {
        let ids = self.writer.read(|conn| {
            let mut stmt =
                conn.prepare("SELECT intent_id FROM execution_intents ORDER BY intent_id")?;
            Ok(stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })?;
        for id in ids {
            let (_, record) = self.writer.read(|conn| chain::load(conn, &id))?;
            if self.kind == ServiceKind::Execd
                && matches!(
                    record.state(),
                    OrderState::Submitted | OrderState::PendingCancel
                )
            {
                self.event(
                    &format!("{id}:restart:{}", record.revision()),
                    &id,
                    OrderEvent::Unknown {
                        reason: "restart at unresolved adapter boundary".into(),
                    },
                    now,
                    CrashPoint::None,
                )?;
            }
        }
        self.writer.write_transaction(|tx| {
            tx.execute("UPDATE execution_truth SET state='RECOVERING'", [])?;
            Ok(())
        })?;
        Ok(())
    }

    pub fn reconcile_observation(
        &mut self,
        observation: ReconcileObservation,
        now: Time,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        chain::validate_truth(&observation, now.unix_ns)?;
        let wire = Wire::ExecutionTruth {
            observation: Box::new(observation.clone()),
        };
        let identity = Self::wire_identity(&wire)?;
        let body = serde_json::to_vec(&wire)?;
        if self
            .writer
            .read(|conn| already_recorded(conn, &identity, &body))?
        {
            return Ok(());
        }
        let ids=self.writer.read(|conn|{
            let mut stmt=conn.prepare("SELECT intent_id FROM execution_intents WHERE account_id=?1 AND instrument_id=?2 ORDER BY intent_id")?;
            Ok(stmt.query_map(params![observation.account_id,observation.instrument_id.as_str()],|r|r.get::<_,String>(0))?.collect::<std::result::Result<Vec<_>,_>>()?)
        })?;
        let mut matched = observation.scope != ObservationScope::Partial
            && observation.valid_until_ns >= now.unix_ns
            && observation.position_qty.is_some();
        let mut expected_qty = 0_i64;
        let mut seen = std::collections::BTreeSet::new();
        if observation
            .orders
            .iter()
            .any(|o| !seen.insert(o.intent_id.clone()))
        {
            return Err(HostError::Contract("duplicate reconcile order"));
        }
        for id in &ids {
            let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
            let observed = observation.orders.iter().find(|o| &o.intent_id == id);
            if matches!(record.state(), OrderState::Intent | OrderState::Preflight) {
                matched &= observed.is_none();
                continue;
            }
            let Some(observed) = observed else {
                // A sealed order is expected to be absent from an open-order listing;
                // its absence from a complete listing, or any working order's absence,
                // is the broker disagreeing with the book.
                let sealed = record.state().is_terminal()
                    && record.unattributed_filled().raw() == 0
                    && record.pending_attribution().is_empty();
                if sealed && observation.scope == ObservationScope::OpenOrders {
                    // Its durable fills are still part of what the broker's position
                    // must add up to (GPT-0055): absence from the listing is not
                    // absence from the book.
                    expected_qty = expected_qty
                        .checked_add(if request.order.side() == stock_position::Side::Buy {
                            record.cumulative_filled().raw()
                        } else {
                            -record.cumulative_filled().raw()
                        })
                        .ok_or(HostError::Contract("position overflow"))?;
                    let prefix = format!("{}:{id}", observation.observation_id);
                    self.writer.write_transaction(|tx| {
                        chain::finding(
                            tx,
                            &prefix,
                            &request,
                            &record,
                            None,
                            "MATCHED",
                            "sealed order absent from an open-order listing, as expected",
                            now.unix_ns,
                            true,
                        )
                    })?;
                    continue;
                }
                self.writer.write_transaction(|tx| {
                    chain::missing_order(tx, &request, &record, &observation)
                })?;
                matched = false;
                continue;
            };
            if observed.state == OrderState::UnknownRecovery {
                matched = false;
                continue;
            }
            let mut fill_ids = std::collections::BTreeSet::new();
            let mut filled = 0_i64;
            for fill in &observed.fills {
                if !fill_ids.insert(fill.fill_id.clone()) || fill.qty.scale() != 0 {
                    return Err(HostError::Contract("duplicate/fractional reconcile fill"));
                }
                filled = filled
                    .checked_add(fill.qty.raw())
                    .ok_or(HostError::Contract("reconcile overflow"))?;
            }
            if filled != observed.cumulative_filled.raw() {
                matched = false;
                continue;
            }
            let remaining = request.order.qty().raw() - observed.cumulative_filled.raw();
            let view = BrokerOrderView::new(
                OrderKey::new(
                    Some(stock_execution::IntentId::new(id).map_err(chain::invalid)?),
                    Some(observed.broker_order_id.clone()),
                    request.order.instrument_id().clone(),
                    request.order.side(),
                ),
                observed.state,
                if observed.state == OrderState::Cancelled {
                    Some(BrokerTermination::CancelReported)
                } else {
                    None
                },
                FillProgress::new(observed.cumulative_filled, Qty::new(remaining, 0)?)
                    .map_err(chain::invalid)?,
                observed.avg_fill_price,
                stock_domain::time::Pit4::new(
                    observation.observed_at_ns,
                    observation.observed_at_ns,
                    now.unix_ns,
                    now.unix_ns,
                )?,
            )
            .map_err(chain::invalid)?;
            let expected =
                ExpectedOrder::from_record(&record, request.plan.intent_revision, now.unix_ns)
                    .map_err(chain::invalid)?;
            let classified = classify(
                Some(&expected),
                Some(&view),
                LagBudget {
                    now_ns: now.unix_ns,
                    query_attempts: 0,
                    max_query_attempts: 1,
                    max_missing_lag_ns: 0,
                },
            )
            .map_err(chain::invalid)?;
            let prefix = format!("{}:{id}", observation.observation_id);
            // A sealed order with nothing unnamed has no transition left: once
            // `unattributed_filled` is zero, the reducer refuses every event a
            // terminal record is handed, including a reconciliation restating
            // its own truth. Every routine broker order list restates exactly
            // that, and omitting the order instead is the divergence branch
            // above — so an answer that agrees is recorded as already
            // reconciled rather than replayed into the reducer.
            let settled = record.state().is_terminal()
                && record.unattributed_filled().raw() == 0
                && record.pending_attribution().is_empty()
                && record.order_id() == Some(&observed.broker_order_id)
                && observed.state == record.state()
                && observed.cumulative_filled == record.cumulative_filled()
                && observed.cancelled == record.cancelled();
            if !settled {
                if !record.state().is_terminal() && record.state() != OrderState::UnknownRecovery {
                    self.event(
                        &format!("{prefix}:query"),
                        id,
                        OrderEvent::Unknown {
                            reason: "broker reconciliation".into(),
                        },
                        now,
                        CrashPoint::None,
                    )?;
                }
                let resolved = OrderEvent::ReconcileResolved {
                    observed: observed.state,
                    order_id: Some(observed.broker_order_id.clone()),
                    cumulative_filled: observed.cumulative_filled,
                    avg_fill_price: observed.avg_fill_price,
                    observed_cancelled: Some(observed.cancelled),
                    counted_fill_ids: Some(fill_ids.iter().cloned().collect()),
                };
                self.event(
                    &format!("{prefix}:resolve"),
                    id,
                    resolved.clone(),
                    now,
                    CrashPoint::None,
                )?;
                for fill in &observed.fills {
                    self.event(
                        &format!("{prefix}:fill:{}", fill.fill_id.as_str()),
                        id,
                        OrderEvent::Fill {
                            fill_id: fill.fill_id.clone(),
                            qty: fill.qty,
                            price: fill.price,
                            fee: fill.fee,
                        },
                        now,
                        CrashPoint::None,
                    )?;
                }
                let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
                if !record.pending_attribution().is_empty() {
                    if !record.state().is_terminal() {
                        self.event(
                            &format!("{prefix}:attribute-query"),
                            id,
                            OrderEvent::Unknown {
                                reason: "resolve named fill attribution".into(),
                            },
                            now,
                            CrashPoint::None,
                        )?;
                    }
                    self.event(
                        &format!("{prefix}:attribute"),
                        id,
                        resolved,
                        now,
                        CrashPoint::None,
                    )?;
                }
            }
            let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
            // The classifier's verdict is part of "clean": a restated order whose
            // identity or fill decomposition disagrees is a divergence even when
            // the reducer had nothing left to replay.
            let clean = record.state() == observed.state
                && record.unattributed_filled().raw() == 0
                && record.pending_attribution().is_empty()
                && classified.state == stock_domain::reconcile::ReconcileState::Matched;
            matched &= clean;
            expected_qty = expected_qty
                .checked_add(if request.order.side() == stock_position::Side::Buy {
                    record.cumulative_filled().raw()
                } else {
                    -record.cumulative_filled().raw()
                })
                .ok_or(HostError::Contract("position overflow"))?;
            self.writer.write_transaction(|tx|{
                chain::finding(tx,&prefix,&request,&record,Some(observed),if clean {"MATCHED"} else {classified.state.code()},&classified.evidence.detail,now.unix_ns,clean)?;
                if clean {tx.execute("UPDATE execution_reconcile SET resolved_at_ns=?2 WHERE order_id=?1 AND resolved_at_ns IS NULL",params![id,now.unix_ns])?;}
                Ok(())
            })?;
        }
        matched &= observation
            .orders
            .iter()
            .all(|o| ids.contains(&o.intent_id))
            && observation
                .position_qty
                .is_some_and(|q| q.scale() == 0 && q.raw() == expected_qty);
        self.enqueue_chain(&wire,now,CrashPoint::None,|tx|{
            chain::store_truth(tx,&observation,matched)?;
            tx.execute("INSERT INTO execution_reconcile VALUES (?1,?2,?3,NULL,?4,?5,?6,?7,?8,?9)",params![observation.observation_id,observation.account_id,observation.instrument_id.as_str(),if matched {"MATCHED"} else {"DIVERGED_UNKNOWN"},chain::json(&expected_qty)?,chain::json(&observation)?,"account/instrument reconcile",now.unix_ns,if matched {Some(now.unix_ns)} else {None}])?;
            if matched {tx.execute("UPDATE execution_reconcile SET resolved_at_ns=?3 WHERE account_id=?1 AND instrument_id=?2 AND order_id IS NULL AND resolved_at_ns IS NULL",params![observation.account_id,observation.instrument_id.as_str(),now.unix_ns])?;}
            Ok(())
        })
    }
}
