# 00 MASTER MAP — Discussion Baseline

> 기준: 현행 `stockbotplan.html`의 목표를 모듈별로 풀어쓴 토론용 초안. 확정본 아님.
> 설계 원칙: **Top-down design / Bottom-up validation**.

## 현행 목표에서 가져온 전체 흐름
`데이터 수집(봉·호가·수급·공시·뉴스·캘린더·FX) → 스캔(Universe→후보) → 플레이북별 채점/등급 → 시나리오(trigger/stop/target) → 진입 state machine/starter → sizing(1R/최종배수) → 관리(stop 상향/ladder/TP) → risk/circuit → execution/cost → measurement/review → daily briefing → next scan`

## 차세대 목표 흐름
`Universe → COLD → Full/Delta Scan → WARM → Strategy Masks/Ranking → Expensive Enrichment → HOT → Entry → Position Management → Execution → Ledger/Measurement → Validation/Review → 다음 cycle`

Dashboard 검색은 `ON-DEMAND HOT`; LLM은 optional semantic enrichment로 본 흐름을 차단하지 않는다.

## 설계 순서
1. MASTER MAP — 하루 생명주기와 책임 경계
2. SYSTEM CONTRACT — 절대 깨지면 안 되는 공통 규칙
3. SCANNER / STRATEGY — 어떤 기회를 찾는가
4. DATA — 그 질문에 필요한 raw/derived/provider
5. ENTRY — 좋은 후보 중 언제 행동하는가
6. POSITION MANAGEMENT — 진입 후 hold/add/reduce/exit 의사결정
7. EXECUTION — 주문·체결·비용·오류/복구
8. DASHBOARD — 의사결정 surface / ON-DEMAND HOT
9. LLM — 뉴스·공시·guidance 의미 변환
10. VALIDATION — backtest/shadow/ablation/PIT/parity
11. OBSERVABILITY — latency/funnel/data health/rate budget

## 성능 목표 [검증 전]
Full Universe 6,000+ <10분(1차), <5분(공격); intraday delta <1분 목표.

## MASTER DECISION — 4 Concurrent Loops
시스템은 단일 직선 pipeline이 아니라 동시에 살아 있는 4개 loop로 본다.

### A. DATA LOOP — 세상이 어떻게 변했는가
Provider → Freshness Scheduler → bulk/cache/stream → normalized State Store.
COLD/WARM/HOT/ON-DEMAND HOT에 따라 데이터 깊이와 갱신빈도를 다르게 배분한다. Scanner/Position/Dashboard는 같은 state를 읽는다.

### B. SCANNER LOOP — 새로운 기회가 생겼는가
Market/Data State → full/delta scan → strategy masks/rank → **Candidate Registry** → Entry 감시.
기존의 단기 `후보`와 장기 `워치리스트`를 별도 시스템으로 중복 관리하지 않고 Candidate Registry 하나로 통합한다.

Candidate 안에서 horizon/intent를 구분한다:
- `TRADE_NOW`: 오늘/현재 session 진입 가능성을 감시하는 후보.
- `WATCH`: 당장 진입하지 않지만 구조·기업 thesis 등으로 지속 관찰하는 후보.
- `LONG_TERM`: 장기 thesis/꿀종목 연구 후보.
- 한 symbol이 복수 candidate thesis/strategy를 동시에 가질 수 있다.

후보는 영구 목록이 아니다. 구조 파괴, thesis invalidation, expiry, liquidity/event 조건 변화 시 `INVALIDATED/EXPIRED/ARCHIVED`로 내려간다. 장 마감 시 session 후보는 재평가해 유지/전환/제거한다.

### C. POSITION LOOP — 가지고 있는 것을 어떻게 해야 하는가
Open Positions는 Scanner와 독립적으로 계속 관리한다. 포지션은 originating strategy/scenario에 따라 필요한 데이터 dependency를 가진다.
Position은 기본적으로 HOT이며 해당 전략의 stop/structure/event/options/corporate/market-context 등 필요한 축을 집중 관찰한다.
Position Manager가 HOLD/ADD/REDUCE/EXIT intent를 만들고 Execution이 실제 주문을 집행한다.

### D. HUMAN / DASHBOARD LOOP — 사용자가 무엇을 보고 개입하는가
사용자는 Candidate/Position/System을 보고, 임의 symbol도 검색할 수 있다.
임의 검색 symbol은 `ON-DEMAND HOT`으로 승격 → cache 확인 → 부족/오래된 데이터만 병렬 refresh → 분석 위젯 표시 → 비활성/TTL 후 WARM/COLD로 하향한다.
Dashboard의 목표는 데이터 전시가 아니라 빠른 의사결정이며 provider 직접 호출은 금지한다.

### Cross-cutting: VALIDATION + OBSERVABILITY
네 loop 아래에서 항상 동작한다. Validation은 feature/strategy/PM/provider가 실제 incremental value를 만드는지 검증하고, Observability는 funnel/latency/coverage/stale/rate-budget/position/order health를 측정한다.

## Candidate Registry 핵심 개념
`Watchlist`라는 별도 저장소를 없애는 방향을 기본안으로 한다. 대신 Candidate Registry에서 `horizon`, `intent`, `strategy_id`, `thesis_id`, `status`, `created_at`, `expires_at`, `invalidation_reason`, `temperature`를 가진다.
따라서 오늘 스캔 후보와 장기 관심 종목은 같은 객체 모델을 쓰되 lifecycle만 다르다. Entry는 `TRADE_NOW + ARMED 조건`만 소비한다.

## 다음 MASTER 토론
1. Candidate lifecycle/state transition 확정.
2. 하루 시간축(PRE/OPEN/INTRADAY/CLOSE/POST/WEEKLY)에서 4 loop 역할 확정.
3. Scanner ↔ Candidate ↔ Entry ↔ Position 책임 경계 확정.

## Candidate Model v2 — 토론 반영
Candidate는 단일 symbol이나 단순 watchlist row가 아니라 `symbol + candidate_id + strategy/thesis` 단위다.

축을 분리한다:
- `STATUS`: ACTIVE / DORMANT / INVALIDATED / ARCHIVED.
- `HORIZON`: INTRADAY / SWING / POSITIONAL / LONG_TERM.
- `THESIS_TYPE`: TECHNICAL_SETUP / INSTITUTIONAL_ACCUMULATION / QUALITY_GROWTH / CATALYST / FUNDAMENTAL_INFLECTION / MANUAL_RESEARCH / 확장 가능.
- `ATTENTION`: PARKED / WATCH / FOCUS / PRIORITY. **Data COLD/WARM/HOT과 다른 개념.**
- `SETUP_PROXIMITY`, `EVIDENCE_STATE`, `next_review_at`, `invalidation_rule`, provenance를 별도 보유.

Candidate Attention은 데이터 사용 권한이 아니다. Strategy/Thesis의 Data Requirement Policy가 먼저 필요한 데이터와 역할을 정하고, Attention은 이미 필요한 데이터의 freshness/priority를 조정하는 입력 중 하나일 뿐이다.

시간 경과 자체는 기본 invalidation이 아니다. `next_review_at`에서 재평가하고 evidence가 강화되면 관찰을 연장/상향하며, thesis가 깨졌을 때 INVALIDATED. 이벤트처럼 의미가 사라지는 경우에만 hard expiry를 둔다.

Candidate와 Entry 사이에 불필요한 hard gate를 중첩하지 않는다. ACTIVE candidate를 Entry가 strategy-specific 조건으로 감시하며, 실제 ARMED/TRIGGERED/ORDER 상태는 Entry/Execution 책임이다.

## Runtime Model — Session Engine × Work Mode
Work mode는 4종으로 고정한다.
- `FULL`: universe checkpoint 재평가.
- `DELTA`: 변경된 symbol/feature/dependency만 재평가.
- `EVENT`: 공시·뉴스·실적·급변 등 사건이 관련 dependency를 깨움.
- `STREAM`: position/entry-critical 등 latency 민감 대상을 지속 관찰.

Session Engine은 KR/KRX·NXT·US의 거래 가능 상태를 각각 관리하고, 시간 자체를 trading logic에 하드코딩하지 않는다. 세션 전환은 scheduler trigger 중 하나다.

| Session state | DATA | SCANNER | POSITION | 기본 mode |
|---|---|---|---|---|
| CLOSED/QUIET | slow refresh/cache | research/review | event watch | EVENT/BACKGROUND |
| PRE | baseline/overnight delta | universe refresh | gap/event review | FULL+EVENT |
| OPEN TRANSITION | fast quote/volume | opening anomaly/delta | critical watch | DELTA+STREAM |
| REGULAR | requirement-based refresh | continuous delta | continuous PM | DELTA+EVENT+STREAM |
| CLOSE APPROACH | close-sensitive state | close/overnight setup | hold/exit review | DELTA+STREAM |
| POST/AFTER | closing/event update | registry cleanup/re-rank | fill/event review | EVENT+selective FULL |

## Global Priority Scheduler
시장별 FIFO가 아니라 전 시장 공통 priority queue를 사용한다.
- `P0 SAFETY`: stop breach, broker anomaly, critical stale, kill/reconcile.
- `P1 EXECUTION_ENTRY`: order/fill/cancel 및 실제 entry trigger 대응.
- `P2 POSITION_CRITICAL`: 보유 position의 strategy-dependent critical delta/event.
- `P3 MARKET_DELTA`: 신규 기회/급변/sector/event 관련 delta scan.
- `P4 FULL_SCAN`: universe checkpoint.
- `P5 RESEARCH_BACKGROUND`: long-term research, cache warming, history/validation.

낮은 priority의 긴 작업은 chunkable/preemptible하게 설계해 P0/P1/P2가 뒤에서 기다리지 않게 한다. 단, 모든 position UI refresh를 P0로 올리지 않고 실제 safety/decision critical 작업만 높은 priority를 가진다.

## Resource-aware Concurrency
Scheduler는 CPU, network, provider별 API/rate budget, broker, LLM budget을 독립 resource pool로 본다. 서로 다른 자원을 쓰는 작업은 가능한 한 동시 실행하고, 같은 provider의 quota/connection 병목만 제한한다.
오늘 PoC의 Market100 + Corporate100 + Options5000 병렬 wall-clock 8.89s는 이 방향의 초기 실측 근거로 보존한다.

## SLA 축
- `THROUGHPUT SLA`: Full Universe 처리시간. 목표 <10분, 공격 <5분.
- `REACTION SLA`: market/event 변화 → 관련 candidate 재평가까지 지연.
- `POSITION SLA`: position critical 변화 → PM/intent까지 지연. Full Scan보다 우선한다.

정확한 Reaction/Position SLA 숫자는 구현 benchmark와 broker/data 현실성을 측정한 뒤 확정한다. 근거 없는 ms 단위 목표를 선결정하지 않는다.

## NORTH STAR — Stock Market Brain
우리는 단순 자동매매 앱을 만드는 것이 아니다. **KR/US 시장을 관찰하고, 연결하고, 기억하고, 가설을 만들고, 검증하고, 행동하는 Stock Market Brain**을 만든다. 자동매매는 Brain의 행동 인터페이스 중 하나다.

Brain의 기능적 비유:
- DATA LOOP = 감각(sensing)
- KNOWLEDGE GRAPH = 연관/구조 기억(associative memory)
- EVENT INTELLIGENCE = 사건 해석과 propagation
- SCANNER = 주의/탐색(attention & discovery)
- CANDIDATE REGISTRY = 작업기억(왜 보고 있는가)
- ENTRY = 행동 개시 판단
- POSITION MANAGEMENT = 현재 commitment 관리
- EXECUTION = 실제 broker 행동기관
- VALIDATION = 학습/검증
- OBSERVABILITY = 자기상태 인식
- DASHBOARD = Brain 자체가 아니라 사람이 Brain을 보는 interface

Feedback loop: `OBSERVE → CONNECT → HYPOTHESIZE → SCAN → DECIDE → ACT → MEASURE → VALIDATE → EVIDENCE UPDATE → 다시 OBSERVE`.
학습 결과는 production 규칙을 자동 변경하지 않는다. 새 관계/가설/feature는 `PROVISIONAL → SHADOW → VALIDATION → 승인 → PRODUCTION` promotion을 거친다.

## Brain Storage / Compute / View Separation
원칙: **저장은 전체, 계산은 필요한 것만, 화면은 보이는 것만.**
- Brain storage: KR/US full universe(6,000+ 포함 가능)를 entity로 보존.
- Active compute: dependency/event/candidate/position-driven delta만 수행.
- UI render: zoom/viewport/selection에 필요한 node만 렌더링.

저장소 역할을 섞지 않는다:
- Graph = company/sector/theme/technology/supplier/customer/competitor/event 관계.
- SQL/Ledger = candidate/position/order/fill/strategy/current authoritative state.
- Time-series = OHLCV/options/features/reaction history.
- Vector = news/filing/transcript 등 semantic retrieval.
- Object/JSON = provider 원본 payload/snapshot/provenance.
모든 저장소는 하나의 canonical `entity_id`를 공유한다.

## Brain Core / Consumer Surfaces
`Providers → Brain Core → Brain API/Read Models → Consumers`.
Consumers는 Trading Engine, private Dashboard, Knowledge Graph UI, Research/Stock Search, Alerts, Validation, 향후 public/commercial surfaces가 될 수 있다.
외부/public surface는 Trading Brain의 broker/position/internal strategy state에 직접 접근하지 않는다. 별도 read model/cache 경계를 둬 외부 트래픽이 Reaction/Position SLA를 침범하지 않게 한다.

## Knowledge Graph 역할
Graph는 단순 시각화가 아니라 Brain의 discovery/routing layer다. Business relationship strength와 empirical market-transmission strength를 분리하고, KR↔US 방향 edge도 별도 학습한다. Event → graph neighborhood → targeted DELTA와 Market/Scanner → graph evidence update의 양방향 사용을 허용한다.

## Human Decision Ledger / Human–Brain Comparison
Human action을 단순 override로 취급하지 않는다. Broker에서 발생한 모든 수동 BUY/SELL/ADD/REDUCE는 `HUMAN_DECISION_EVENT`로 귀속하고 당시 Brain State와 함께 영속한다.

핵심 provenance:
- `actor = HUMAN | BRAIN`
- entity/position/order/fill ID, timestamp, action, qty/price
- 당시 candidate/scenario/position state
- 당시 chart/market/sector/event/data context
- Brain의 같은 시점 권고 상태(`HOLD/ADD/REDUCE/EXIT/NO_ACTION` 등)
- human reason은 입력된 경우 보존하되 사후에 과거 판단을 덮어쓰지 않는다.

특히 Brain-originated position을 Human이 수동 매도/증액/축소하면 기존 Position을 삭제하거나 Brain 판단으로 위장하지 않는다. `BRAIN intent`와 `HUMAN action`을 동시에 남기고 divergence event를 생성한다.

예: `BRAIN=HOLD`, `HUMAN=SELL` → 실제 fill은 Human action으로 ledger에 반영하되, 당시 Brain HOLD 판단 snapshot도 보존한다.

### Human–Brain Comparison Engine
Outcome이 쌓이면 아래 cohort를 별도 비교한다.
- Human-only action
- Brain-only action
- Human/Brain agreement
- Human/Brain disagreement
- Brain-originated position에 대한 Human early exit/add/reduce

평가는 단순 수익률만으로 하지 않는다. Entry timing, MFE/MAE, holding time, exit efficiency, scenario validity, sizing, opportunity cost, 이후 실제 outcome을 함께 저장해 `Decision Quality`와 `Outcome Quality`를 분리한다.

목적:
1. 자동매매 성과와 수동 개입 효과를 분리 측정.
2. 반복되는 Human trading pattern/bias를 데이터로 발견.
3. Brain이 놓친 Human edge와 Human이 훼손한 Brain edge를 각각 식별.
4. 향후 별도 Trading Coach/Analytics surface로 확장 가능하게 함.

Human action은 Brain 학습 데이터가 될 수 있지만 즉시 production rule을 변경하지 않는다. 다른 Brain evidence와 동일하게 validation/promotion 절차를 거친다.

## Authority Matrix — 누가 무엇을 결정할 수 있는가
- Knowledge Graph: 관계/영향 후보/탐색 routing. 주문 권한 없음.
- LLM/Semantic Intelligence: 원문 의미 해석·구조화. 단독 주문 권한 없음.
- Scanner: discovery/candidate 생성·갱신. 주문 권한 없음.
- Candidate Registry: `왜 보고 있는가`의 상태 소유. Entry/Order 상태 소유 금지.
- Scenario Engine: thesis path, trigger context, invalidation, expected horizon, capital-plan 입력 정의. 직접 체결 금지.
- Entry Engine: entry/add intent 생성. Broker 직접 상태를 진실로 확정하지 않음.
- Portfolio Admission/Allocation: 후보 간 자본 배치·집중도·기회비용 조정. Alpha 생성 금지.
- Risk/Safety: loss-at-invalidation 측정, decision-unsafe/system safety 차단·축소. Alpha/thesis 생성 금지.
- Position Manager: HOLD/ADD/REDUCE/EXIT intent. originating scenario/thesis를 임의 재작성 금지.
- Execution: broker submit/cancel/reconcile 및 실제 fill authoritative state.
- Human: 명시적 override/kill/manual trade 가능. 모든 개입은 Human Decision Ledger에 provenance 영속.

원칙: **정보를 해석하는 권한, 거래를 제안하는 권한, 돈을 배치하는 권한, 실제 주문하는 권한을 분리한다.**

## State Ownership — Single Writer Principle
Authoritative state는 owner 하나만 쓴다. 다른 모듈은 직접 row/state를 고치지 않고 event/intent를 발행한다.
- Entity/relationship → Knowledge Graph owner.
- Current normalized market/data state → State Store/Data Orchestrator owner.
- Candidate lifecycle → Candidate Registry owner.
- Scenario revision/state → Scenario Engine owner.
- Capital plan/reservation/allocation → Capital/Portfolio owner.
- Position lifecycle → Position Ledger/Manager owner; broker fill을 입력으로 반영.
- Order/fill/reconciliation → Execution Ledger owner.
- Event record → Event Store owner.
- Human action/divergence → Human Decision Ledger owner.
- Validation labels/outcomes → Validation/Outcome Store owner.

모든 변경에는 canonical entity_id, actor, source/provenance, occurred_at/available_at/ingested_at/decision_at 중 필요한 시각, revision/version을 보존한다.
`UNKNOWN/MISSING/STALE/UNSUPPORTED`는 0/false/neutral과 구분하며, 모르는 값을 정상값으로 강등하지 않는다.

## Brain Event Contract
Brain 내부 연결은 구현 기술(Kafka 등)을 선결정하지 않고 versioned event contract를 우선한다.
대표 event family:
- DATA: `PRICE_CHANGED`, `BAR_CLOSED`, `VOLUME_SHOCK`, `DATA_STALE`, `DATA_RECOVERED`.
- MARKET/EVENT: `EARNINGS_RELEASED`, `GUIDANCE_CHANGED`, `FILING_AVAILABLE`, `MACRO_RELEASED`, `NEWS_EVENT_DETECTED`.
- GRAPH: `GRAPH_EDGE_CREATED`, `GRAPH_EDGE_REVISED`, `TRANSMISSION_EVIDENCE_UPDATED`.
- DISCOVERY: `CANDIDATE_CREATED`, `CANDIDATE_REVIEWED`, `CANDIDATE_INVALIDATED`, `ATTENTION_CHANGED`.
- SCENARIO: `SCENARIO_CREATED`, `SCENARIO_STRENGTHENED`, `SCENARIO_WEAKENED`, `SCENARIO_INVALIDATED`.
- CAPITAL/TRADING: `CAPITAL_PLANNED`, `ENTRY_INTENT_CREATED`, `ORDER_SUBMITTED`, `ORDER_FILLED`, `POSITION_CHANGED`, `POSITION_CLOSED`.
- HUMAN: `HUMAN_BUY`, `HUMAN_SELL`, `HUMAN_OVERRIDE`, `HUMAN_BRAIN_DIVERGENCE`.
- SYSTEM: `BROKER_MISMATCH`, `RECONCILIATION_REQUIRED`, `SYSTEM_DEGRADED`, `SYSTEM_RECOVERED`.

Event는 payload schema/version, event_id, correlation/causation ID, canonical entity ID, source/actor, 시간/provenance를 가진다. 같은 event 재처리 시 중복 행동이 발생하지 않도록 idempotency를 기본 계약으로 둔다.

## Replayability / Time-Travel Contract
Brain의 1급 요구사항: **특정 decision_at 당시 Brain이 알 수 있었던 상태를 재구성하고 동일 contract로 replay 가능해야 한다.**
필요 기억: point-in-time data/available_at, graph revision, event revision, candidate/scenario revision, decision snapshot, capital/position/order state, strategy/config/version.

Replay는 미래 outcome을 당시 입력에 섞지 않는다. Outcome은 별도 label로 나중에 결합한다.
목표 질의 예: `2026-09-17 10:32의 Brain state를 재구성 → 당시 candidate/scenario/decision 실행 → 이후 실제 outcome과 비교`.
Backtest/Shadow/Live를 완전히 다른 판단 코드로 만들지 않고 가능한 동일 Brain contract와 decision path를 재사용한다.

## Capital Lifecycle / Utilization Contract
Capital은 `FREE → PLANNED → CONDITIONAL_RESERVE → DEPLOYED → RELEASING → FREE` lifecycle을 가진다.
`deployed`, `reserved`, `conditional`, `free`를 분리해 N차 진입 계획이 미래 자본수요를 숨기지 않으면서도 필요 이상 현금을 묶지 않게 한다.
전략별 holding horizon과 capital occupancy를 기록하고 return뿐 아니라 capital-time, fees/slippage, idle capital, opportunity cost를 Validation에서 함께 측정한다.
목표는 강제 풀투자가 아니라 **검증된 opportunity가 있을 때 자본의 유휴시간과 비효율을 줄이는 것**이며, 좋은 기회가 없을 때 현금 보유는 정상 상태다.

## Minimum Gate / Short Critical Path Contract
Brain이 복잡해져도 거래 critical path를 gate 지옥으로 만들지 않는다.
`Candidate → Scenario → Entry Condition → Capital/Loss-at-Invalidation Check → Safety Check → Execution`을 기본 short path로 둔다.

판단 요소 역할은 4종으로 구분한다.
- `HARD_GATE`: 주문 불가, broker/order state 불명, 필수 가격 데이터 신뢰불가 등 거래 자체가 안전하지 않은 경우.
- `SOFT_EVIDENCE`: market/sector/options/news/technical evidence처럼 scenario·우선순위·sizing에 영향을 주지만 단독 veto하지 않는 정보.
- `CONTEXT`: 설명/해석/관찰을 돕지만 trading authority 없음.
- `OBSERVATION`: 학습/회고용 기록.

새 데이터/provider/feature가 추가돼도 자동으로 HARD_GATE가 늘어나지 않는다. HARD_GATE 승격은 전략 정의상 필수이거나 별도 validation 근거가 있을 때만 허용한다.

## Position Event Sentinel / Thesis Impact
Open Position은 가격뿐 아니라 공시·뉴스·실적·가이던스·analyst/corporate event를 event-driven으로 감시한다.
`cheap title/type/entity triage → MATERIAL_EVENT_DETECTED → 원문 fetch/structured parser → 필요한 경우만 LLM interpretation → Scenario/PM reassessment` 순서로 처리한다.
LLM은 해석/요약/severity/direction/confidence를 제공할 수 있으나 단독 청산 권한은 없다.

Negative event의 기본 thesis-impact 상태:
- `TEMPORARY_WEAKNESS`: thesis 유지. 자동 SELL 없음; capital plan 재검토 가능.
- `THESIS_WEAKENING`: 추가진입 보수화/연기, scenario 재평가.
- `THESIS_BREAK`: accumulation 중단, Reduce/Exit scenario 평가.
- `CATASTROPHIC`: safety/PM 즉시 우선 재평가.

`Tranche Deferral`: 악재/불확실성으로 다음 tranche를 건너뛰거나 연기할 수 있다. 더 낮은 구조에 도달했다는 이유만으로 deferred 물량을 자동 합산 매수하지 않고, thesis가 여전히 유효한지 재확인 후 capital plan을 다시 계산한다.
