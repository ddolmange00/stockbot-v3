use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use stock_data::calendar::SessionState;
use stock_domain::{exec_mode::ExecutionMode, quality::Quality};
use stock_execution::{
    ApprovalEvidence, BrokerSnapshot, CapitalAccountSnapshot, MarketState, OrderEvent, OrderIntent,
    OrderRecord, PositionTruth, PreflightClock, PreflightIntent, PreflightQuote, Route,
    StaleThresholds, preflight, reduce_order,
};
use stock_position::{KillState, Purpose};
use stock_strategy::{CompiledPackage, registry::capability::CapabilityGate};

use super::{CompositionError, Result, RuntimeComposition, TruthView};
use crate::service::Time;

/// Strategy plugin boundary. It receives only a common-truth decision view.
/// Implementations own existing strategy semantics, not clocks or providers.
pub trait StrategyKernel {
    fn package(&self) -> &CompiledPackage;
    fn evaluate(&mut self, truth: &TruthView) -> Result<Vec<PlannedOrder>>;
    /// Protective management continues when entry capabilities are unavailable.
    fn protection_only(&self) -> bool {
        false
    }
}

pub struct PlannedOrder {
    pub intent: OrderIntent,
    pub purpose: Purpose,
}

/// Read-side execution evidence. No submit/cancel function can be injected.
pub trait ExecutionReadAdapter {
    fn observe(&mut self, order: &OrderIntent, truth: &TruthView) -> Result<ExecutionInputs>;
}

pub struct ExecutionInputs {
    pub broker: BrokerSnapshot,
    pub account: CapitalAccountSnapshot,
    pub position: Option<PositionTruth>,
    pub quote: Option<PreflightQuote>,
    pub kill: KillState,
    pub stale: StaleThresholds,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExecutionEvidence {
    pub intent_id: String,
    pub outcome: String,
    pub checks: Vec<String>,
}

/// Deliberately concrete and not a generic broker adapter. This type has no
/// network client, credential, callable submit hook, or real-mode constructor.
#[derive(Default)]
pub struct DryExecution {
    orders: BTreeMap<String, OrderRecord>,
}

impl DryExecution {
    pub const fn real_submit_count(&self) -> u32 {
        0
    }

    fn execute(
        &mut self,
        planned: PlannedOrder,
        view: &TruthView,
        mode: ExecutionMode,
        input: ExecutionInputs,
        quality: Quality,
        last_market_event_ns: i64,
    ) -> Result<ExecutionEvidence> {
        if !matches!(
            mode,
            ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun
        ) {
            return Err(contract("dry adapter refuses physical execution modes"));
        }
        let intent = &planned.intent;
        let id = intent.intent_id().to_string();
        let key = intent.idempotency_key().to_string();
        if let Some(old) = self.orders.get(&key) {
            if old.intent() != intent {
                return Err(contract("idempotency key reused with different intent"));
            }
            return Ok(ExecutionEvidence {
                intent_id: id,
                outcome: "DUPLICATE".into(),
                checks: Vec::new(),
            });
        }
        let narrow = PreflightIntent::from_order_intent(intent, view.market, planned.purpose, mode)
            .map_err(|e| contract(e.to_string()))?;
        // Canonical calendar verdict can only restrict the read adapter's claim.
        let broker = BrokerSnapshot::new(
            input.broker.account_truth(),
            input.broker.session_open() && view.session == Some(SessionState::Regular),
            input.broker.order_capability(),
            input.broker.instrument_status(),
            input.broker.lot_size(),
            input.broker.observed_at_ns(),
        )
        .map_err(|e| contract(e.to_string()))?;
        let market = MarketState::new(quality, last_market_event_ns, input.kill, input.stale);
        let permit = match preflight(
            &narrow,
            &broker,
            &market,
            input.quote.as_ref(),
            &input.account,
            input.position.as_ref(),
            &ApprovalEvidence::none(),
            PreflightClock::new(view.decision_at_ns),
        ) {
            Ok(permit) => permit,
            Err(deny) => {
                return Ok(ExecutionEvidence {
                    intent_id: id,
                    outcome: format!("DENY:{}", deny.reason.code()),
                    checks: Vec::new(),
                });
            }
        };
        if permit.route != Route::Shadow {
            return Err(contract("non-shadow permit reached dry adapter"));
        }
        let record = OrderRecord::new(planned.intent).map_err(|e| contract(e.to_string()))?;
        let record = reduce_order(&record, &OrderEvent::PreflightPassed)
            .map_err(|e| contract(e.to_string()))?
            .next;
        // Same order reducer as live; only the physical boundary is replaced.
        let virtual_id = stock_position::OrderId::new(format!("dry:{key}"))
            .map_err(|e| contract(e.to_string()))?;
        let record = reduce_order(
            &record,
            &OrderEvent::Submitted {
                order_id: virtual_id,
            },
        )
        .map_err(|e| contract(e.to_string()))?
        .next;
        let record = reduce_order(&record, &OrderEvent::Ack)
            .map_err(|e| contract(e.to_string()))?
            .next;
        let outcome = record.state().code().to_string();
        self.orders.insert(key, record);
        Ok(ExecutionEvidence {
            intent_id: id,
            outcome,
            checks: permit.checks.iter().map(|c| c.code().to_string()).collect(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecisionEvidence {
    pub delivery_seq: u64,
    pub strategy_id: String,
    pub instrument: String,
    pub semantic_fingerprint: String,
    pub gate: CapabilityGate,
    pub executions: Vec<ExecutionEvidence>,
}

/// Production dispatcher used identically by every adapter mode. It does not
/// implement a substitute trading strategy just to make a parity test pass.
pub struct StrategyDispatch {
    kernels: BTreeMap<String, Box<dyn StrategyKernel>>,
    execution: DryExecution,
}

impl StrategyDispatch {
    pub fn new(
        kernels: Vec<Box<dyn StrategyKernel>>,
        runtime: &RuntimeComposition,
    ) -> Result<Self> {
        let mut registered = BTreeMap::new();
        for kernel in kernels {
            let package = kernel.package();
            let id = package.frozen.ir.identity.strategy_id.clone();
            for requirement in &package.frozen.ir.data_contract.required {
                if !runtime
                    .boot
                    .config
                    .bindings
                    .iter()
                    .any(|b| b.capability == requirement.capability.as_str())
                {
                    return Err(contract(format!(
                        "unbound required capability: {}",
                        requirement.capability
                    )));
                }
            }
            if registered.insert(id, kernel).is_some() {
                return Err(contract("duplicate strategy id"));
            }
        }
        Ok(Self {
            kernels: registered,
            execution: DryExecution::default(),
        })
    }

    pub fn real_submit_count(&self) -> u32 {
        self.execution.real_submit_count()
    }

    /// No public method accepts a fabricated TruthView for dispatch: views are
    /// drained from the composition owner immediately before evaluation.
    pub fn drive(
        &mut self,
        runtime: &mut RuntimeComposition,
        now: Time,
        execution_reads: &mut impl ExecutionReadAdapter,
    ) -> Result<Vec<DecisionEvidence>> {
        let mut decisions = Vec::new();
        for view in runtime.drain(now)? {
            for (id, kernel) in &mut self.kernels {
                let package = kernel.package();
                let gate = CapabilityGate::evaluate(
                    &package.frozen.ir.data_contract,
                    &view.capabilities,
                    now.unix_ns,
                );
                let semantic_fingerprint =
                    stock_domain::fingerprint::compute(&package.abi, &view.semantic_fingerprint()?);
                let mut executions = Vec::new();
                let protection = kernel.protection_only();
                let package_hash = package.package_hash.clone();
                // Execution-critical = what this package declared it requires.
                // An optional capability going stale is evidence, not a reason
                // to age the market data the order actually depends on.
                let critical: BTreeSet<_> = package
                    .frozen
                    .ir
                    .data_contract
                    .required
                    .iter()
                    .map(|requirement| requirement.capability.clone())
                    .collect();
                // No declared-critical observation at all: the capability gate
                // is the authority there (it reports MISSING, which preflight
                // denies on for anything that adds risk), so the age axis stays
                // out of it rather than inventing one.
                let last_market_event_ns = view
                    .execution_market_event_ns(&critical)
                    .unwrap_or(view.decision_at_ns);
                if view.clock_healthy
                    && view.session.is_some()
                    && (protection
                        || (gate.blocked.is_empty() && view.session == Some(SessionState::Regular)))
                {
                    let orders = kernel.evaluate(&view)?;
                    let mut ids = BTreeSet::new();
                    for order in orders {
                        if order.intent.instrument_id().as_str() != view.instrument
                            || order.intent.package_pin().package_hash() != package_hash
                            || !ids.insert(order.intent.intent_id().to_string())
                            || (protection
                                && (order.intent.side() == stock_position::Side::Buy
                                    || order.purpose.is_new_risk()))
                        {
                            return Err(contract(
                                "strategy intent escaped its package, instrument or authority",
                            ));
                        }
                        let read = execution_reads.observe(&order.intent, &view)?;
                        executions.push(self.execution.execute(
                            order,
                            &view,
                            runtime.boot.config.mode,
                            read,
                            if gate.blocked.is_empty() {
                                Quality::Healthy
                            } else {
                                Quality::Missing
                            },
                            last_market_event_ns,
                        )?);
                    }
                }
                decisions.push(DecisionEvidence {
                    delivery_seq: view.delivery_seq,
                    strategy_id: id.clone(),
                    instrument: view.instrument.clone(),
                    semantic_fingerprint,
                    gate,
                    executions,
                });
            }
        }
        Ok(decisions)
    }
}

/// Adapter metadata is the only declared parity difference. Decision evidence
/// (including order outcomes and ordering) must compare byte-for-byte.
#[derive(Clone, Debug, Serialize)]
pub struct RunEvidence {
    pub mode: ExecutionMode,
    pub config_hash: String,
    pub decisions: Vec<DecisionEvidence>,
    pub real_submit_count: u32,
}

pub fn verify_parity(runs: &[RunEvidence; 3]) -> Result<String> {
    if runs.iter().map(|r| r.mode.code()).collect::<BTreeSet<_>>()
        != BTreeSet::from([
            ExecutionMode::Replay.code(),
            ExecutionMode::Shadow.code(),
            ExecutionMode::LiveDryRun.code(),
        ])
        || runs.iter().any(|r| r.real_submit_count != 0)
        || runs[0].decisions.is_empty()
        || !runs[0].decisions.iter().any(|d| !d.executions.is_empty())
        || runs
            .iter()
            .skip(1)
            .any(|r| r.decisions != runs[0].decisions)
    {
        return Err(contract(
            "replay/shadow/live-dry parity failed or evidence is vacuous",
        ));
    }
    Ok(stock_runtime::config::digest(&serde_json::to_vec(
        &runs[0].decisions,
    )?))
}

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}
