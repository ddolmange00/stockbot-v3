# IMP-40-LIFECYCLE — LIFECYCLE 구현 사양

## 목적

Candidate→Scenario→Entry→Capital→Safety→Execution→Position→Exit 전체를 Rust로 단일화한다.
이 단계부터 trading semantics의 canonical runtime이 완성되기 시작한다.

## 1. 모듈 소유권

    stock-strategy
      CandidateRegistry
      ScenarioFactory
      EntryEvaluator

    stock-position
      CapitalAccount
      ReservationLedger
      Safety
      PositionState
      PositionPolicy
      PortfolioExposure

    stock-execution
      OrderFSM
      Preflight
      BrokerAdapter
      Reconciler
      FillAttribution

    stock-runtime
      scheduler
      event bus
      orchestration only

stock-runtime이 strategy/risk 계산을 직접 하드코딩하지 않는다.

## 2. Runtime event envelope

    pub struct EngineEvent {
        pub event_id: EventId,
        pub kind: EngineEventKind,
        pub ordering: OrderingKey,
        pub pit: Pit4,
        pub source_revision: RevisionId,
        pub payload: EventPayload,
    }

    pub enum EventPayload {
        Market(MarketEvent),
        Candidate(CandidateEvent),
        Scenario(ScenarioEvent),
        Human(HumanCommand),
        Execution(ExecutionEvent),
        Capability(CapabilityEvent),
        Timer(TimerEvent),
    }

event 처리 후 side effect를 직접 실행하지 않고 intent를 낸다.

## 3. bounded priority queues

권장 분리:

    P0 safety        capacity 256
    P1 execution     capacity 1024
    P2 position      capacity 2048
    P3 hot-market    capacity 8192 + safe coalesce
    P4 scan          capacity 4096 + defer
    P5 research      별도 process/job

P0~P2 drop 금지.
queue full이 발생하면 new-risk block 또는 producer backpressure.
P3 market update는 symbol/revision 기준 최신값 coalesce 가능하되 decision snapshot에 사용된 revision은 보존.

## 4. Candidate → Scenario

    pub fn on_candidate_ready(
        candidate: &Candidate,
        facts: &FactSnapshot,
        package: &CompiledStrategy,
    ) -> Result<ScenarioRevision, StrategyError>;

Scenario는 최소 invalidation 1개.
price stop가 없어도 thesis/data/capital invalidation은 가능.

## 5. Entry

    pub enum EntryState {
        Watch,
        Armed,
        Triggered,
        OrderPending,
        Active,
    }

Entry transition은 current state + current ScenarioRevision + knowable facts만 사용.

    pub fn evaluate_entry(
        state: EntryState,
        scenario: &ScenarioRevision,
        facts: &FactSnapshot,
        package: &CompiledStrategy,
    ) -> Result<EntryDecision, EntryError>;

결과:
- Wait(reason)
- Arm
- Trigger(EntryIntent)
- Invalidate(reason)

## 6. CapitalAccount

KR/US 완전 독립:

    pub struct CapitalAccount {
        pub account_id: AccountId,
        pub market: MarketId,
        pub currency: Currency,
        pub cash_available: Money,
        pub cash_reserved: Money,
        pub deployed_cost: Money,
        pub unsettled: Money,
        pub revision: u64,
    }

상대 market account를 필드로 가지지 않는다.

## 7. reservation saga

원자적 흐름:

    Scenario/Entry intent
      ↓
    concrete CapitalRequest
      ↓
    reserve capital
      ↓
    OrderIntent persist
      ↓
    send to execd

DB pseudo:

    writer.write_transaction(|tx| {
        assert_account_revision(tx, expected_revision)?;
        assert_remaining_capital(tx, request)?;
        insert_reservation(tx, reservation)?;
        insert_order_intent(tx, order_intent)?;
        Ok(())
    })?;

중간 crash 후:
- reservation만 있고 intent 없음 같은 half-state가 생기지 않게 하나의 transaction.
- 외부 broker send는 transaction commit 뒤.

## 8. capital conservation

매 event 뒤 검사 가능한 invariant:

    opening_cash
    + external_inflows
    - external_outflows
    =
    cash_available
    + cash_reserved
    + deployed_cost
    + unsettled
    + realized_fees_and_tax_adjustment
    + realized_pnl_adjustment

실제 회계식은 정본 accounting 정의에 맞춰 하나로 고정하고 test helper로 재사용.

## 9. OrderIntent

    pub struct OrderIntent {
        pub intent_id: IntentId,
        pub idempotency_key: IdempotencyKey,
        pub account_id: AccountId,
        pub instrument_id: InstrumentId,
        pub side: Side,
        pub kind: OrderKind,
        pub tif: TimeInForce,
        pub qty: Qty,
        pub limit_price: Option<Price>,
        pub expected_position_revision: u64,
        pub scenario_pin: ScenarioPin,
        pub package_pin: PackagePin,
        pub entry_decision_id: DecisionId,
    }

idempotency key는 process restart에도 동일.

## 10. execution preflight

    pub fn preflight(
        intent: &OrderIntent,
        broker: &BrokerSnapshot,
        market: &MarketState,
        quote: Option<&CanonicalQuote>,
        account: &CapitalAccountSnapshot,
    ) -> Result<PreflightPermit, PreflightDeny>;

검사:
- account truth healthy
- execution mode
- approval
- session/order capability
- instrument status
- tick/lot
- qty positive
- buying power
- position revision
- quote freshness where required

전략 score를 다시 계산하지 않는다.

## 11. Order FSM

    Intent
      -> Preflight
      -> Submitted
      -> Ack
      -> Partial
      -> Filled / Cancelled / Rejected

어느 단계에서든 broker truth 불명:

    -> UnknownRecovery

UnknownRecovery:
- 신규 submit로 직접 전이 금지
- reconcile 결과로만 Ack/Partial/Filled/Cancelled/Rejected

## 12. broker error

    enum BrokerErrorClass {
        RetryableTransport,
        RateLimit,
        PermanentReject,
        Auth,
        MarketState,
        AmbiguousSubmit,
    }

AmbiguousSubmit:
    reconcile first
    never blind retry

## 13. partial fill

예:
100주 주문 / 40 fill

    reservation initial = 100 shares notional
    fill 40:
      deployed += 40
      remaining reservation = 60
    cancel remainder acknowledged:
      release 60

cancel 요청만 보낸 상태에서는 60 해제 금지.

## 14. Position lot

    pub struct PositionLot {
        pub lot_id: LotId,
        pub instrument_id: InstrumentId,
        pub qty: Qty,
        pub avg_cost: Price,
        pub management_owner: StrategyPackagePin,
        pub scenario_pin: ScenarioPin,
        pub opened_by_fill_ids: Vec<FillId>,
    }

broker net position과 lot attribution을 구분.

## 15. Intent netting

W01 ADD +20, W07 EXIT -30:

    Intent attribution:
      W01 +20
      W07 -30

    Broker delta:
      SELL 10

+20/-20 internally offset portion:
- INTERNAL_NETTED
- broker fee 0
- strategy counterfactual cost는 research에서 별도

## 16. PM transition

    pub fn reduce_position(
        state: &PositionState,
        event: &PositionEvent,
        context: &ManageContext,
        policy: &dyn PositionPolicy,
    ) -> Result<Vec<PositionIntent>, PositionError>;

본절:
- structural level priority
- no structure -> 0.75R fallback
- legacy 0.35R fixed 제거
- long stop monotonic upward unless explicit special policy

## 17. kill / stale

kill:
- new BUY/ADD deny
- resting BUY cancel request
- cancel acknowledged 전 state ambiguity 유지
- protective SELL/REDUCE 허용

stale:
- 5m warn
- 15m new entry/pyramid stop
- 30m operator escalation
- protective policy는 fallback path

## 18. orphan state

broker position 있는데 local 없음:

    OrphanBrokerState

임의 strategy owner 할당 금지.
보호/reconcile 우선.
operator attribution은 explicit HumanCommand.

## 19. E2E lifecycle fixture

최소:
- normal entry/full fill/TP
- partial/cancel
- lost ack/reconcile
- duplicate fill
- restart pending order
- kill while resting BUY
- protective SELL under kill
- strategy upgrade open position
- package disable open position
- capital insufficient
- stale market
- broker-only orphan

## Acceptance

- conservation invariant 0 error
- duplicate order 0
- duplicate fill accounting 0
- restart continuous semantics
- position pin stable
- KR/US account cross-reference 0
- broker write import in runtime 0
- UnknownRecovery blind retry 0

## 금지

- broker submit from runtime
- cancel request 시 reservation 즉시 release
- market state unknown인데 entry 허용
- open position을 최신 package로 자동 migrate
- lot attribution 없이 net position만 관리
