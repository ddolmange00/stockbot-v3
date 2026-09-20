# 00 MASTER MAP — Stock Market Brain v1 Baseline

> 역할: 전체 시스템의 WHAT/WHY, 책임 경계, 공통 헌법만 정의한다. 세부 HOW는 각 하위 문서가 소유한다.
> 원본 보존: `_archive/00_MASTER_MAP_PRE_COMPACTION_2026-09-17.md`
> 원칙: **Top-down design / Bottom-up validation**.

## 1. North Star
우리는 단순 자동매매 앱이 아니라 **KR/US 시장을 관찰하고, 연결하고, 기억하고, 가설을 만들고, 검증하고, 행동하는 Stock Market Brain**을 만든다.
자동매매는 Brain의 행동 인터페이스 중 하나이며 Dashboard/Graph/Research/Analytics도 같은 Brain Core를 소비한다.

Feedback loop: `OBSERVE → CONNECT → HYPOTHESIZE → SCAN → DECIDE → ACT → MEASURE → VALIDATE → EVIDENCE UPDATE → OBSERVE`.
Brain이 새 evidence를 학습해도 validation/promotion 없이 production 규칙을 자동 변경하지 않는다.

## 2. Four Concurrent Loops
- `DATA LOOP`: 세상이 어떻게 변했는가. Provider → freshness/orchestration → normalized shared state.
- `SCANNER LOOP`: 새로운 기회가 생겼는가. Full/Delta/Event discovery → Candidate Registry → Entry 감시.
- `POSITION LOOP`: 가진 것을 어떻게 관리할 것인가. Strategy/Scenario dependency 기반 HOT 관찰 → PM intent.
- `HUMAN/DASHBOARD LOOP`: 사람이 무엇을 보고 개입하는가. Brain read model을 빠르게 읽고 manual action은 provenance와 함께 기록.
Validation과 Observability는 네 loop 아래에서 항상 동작한다.

## 3. Runtime / Session Model
Work mode는 `FULL / DELTA / EVENT / STREAM`을 기본 언어로 사용한다. FULL도 모든 provider 데이터를 무조건 재호출한다는 뜻이 아니라 scan scope reconciliation이다.
KR/KRX·NXT·US session은 Session Engine이 관리하며 trading logic에 고정 시간을 흩뿌리지 않는다.
Global Priority Scheduler는 `P0 Safety → P1 Execution/Entry → P2 Position Critical → P3 Market Delta → P4 Full Scan → P5 Research` 순으로 자원을 배분한다.
CPU/network/provider/broker/LLM budget을 독립 resource pool로 보고 서로 다른 자원 작업은 가능한 병렬화한다.

## 4. Brain Working Memory / Trading Lifecycle
Candidate는 symbol이 아니라 `symbol + candidate_id + strategy/thesis`다. 단기 후보와 장기 watch 관심은 Candidate Registry 하나에서 horizon/attention/thesis로 구분한다.
큰 거래 흐름은 `Discovery → Candidate → Scenario → Entry Intent → Portfolio/Capital → Safety → Execution → Position → PM → Outcome → Validation`이다.
Risk budget이 Scenario를 만들지 않는다. Scenario의 구조적 invalidation과 capital plan을 먼저 정의하고 loss-at-invalidation/NAV impact 등을 측정한다.
Capital은 `FREE → PLANNED → CONDITIONAL_RESERVE → DEPLOYED → RELEASING → FREE` lifecycle을 가진다.

## 5. Minimum Gate Principle
Brain이 복잡해져도 trading critical path를 gate 지옥으로 만들지 않는다.
기본 short path는 `Candidate → Scenario → Entry Condition → Capital/Loss-at-Invalidation → Safety → Execution`이다.
정보 역할은 `HARD_GATE / SOFT_EVIDENCE / CONTEXT / OBSERVATION`으로 구분하며 새 데이터가 추가됐다는 이유만으로 HARD_GATE를 늘리지 않는다.

## 6. Knowledge / Event / Cross-Market Context
Knowledge Graph는 company/sector/theme/technology/value-chain 관계를 표현하는 discovery/routing 및 portfolio exposure layer다.
Business relationship과 empirical market-transmission strength를 분리하며 KR→US와 US→KR 영향도 별도 evidence로 학습한다.
Event Intelligence는 earnings/guidance/filing/news/macro 등 사건을 구조화하고 필요 시 Graph neighborhood를 깨워 targeted DELTA를 발생시킨다.
Open Position의 material event도 Event Sentinel을 통해 Scenario/PM 재평가를 발생시키되 LLM은 단독 주문/청산 authority를 갖지 않는다.

## 7. Brain Memory / Storage
Memory는 Live State, Event, Decision, Outcome/Market, Knowledge를 구분한다. 당시 판단과 사후 결과를 덮어쓰지 않는다.
Graph/SQL-Time Ledger/Time-series/Vector/Object storage의 역할을 분리하고 canonical `entity_id`로 연결한다.
원칙은 **저장은 전체, 계산은 필요한 것만, 화면은 보이는 것만**이다.
재구성 가능한 raw data보다 당시 Brain state/decision/graph revision/derived evidence 같은 고유 자산을 우선 보존한다. Archive backend는 local부터 시작해 향후 cloud adapter로 교체 가능하게 한다.

## 8. Authority / State Ownership
해석, 발견, Scenario, 자본배치, PM intent, broker execution 권한을 분리한다. LLM/Graph/Scanner는 단독 주문 권한이 없다.
Authoritative state는 Single Writer를 원칙으로 Candidate/Scenario/Capital/Position/Order/Event/Human/Validation owner를 분리한다.
모든 핵심 변경은 actor/source/provenance/time/revision을 보존하고 `UNKNOWN/MISSING/STALE/UNSUPPORTED`를 정상값으로 위장하지 않는다.

## 9. Human ↔ Brain
수동 BUY/SELL/ADD/REDUCE는 override로 소실시키지 않고 Human Decision Ledger에 당시 Brain state와 함께 저장한다.
Brain intent와 Human action이 다르면 divergence를 기록해 Human-only / Brain-only / agreement / disagreement 성과와 decision quality를 분리 측정한다.

## 10. Replay / Validation / Promotion
Brain은 특정 `decision_at` 당시 알 수 있었던 point-in-time state를 재구성해 동일 decision contract로 replay 가능해야 한다.
Backtest/Shadow/Live는 가능한 동일 판단경로를 공유하며 미래 outcome은 당시 입력과 분리한다.
초기 운영 목표는 SHADOW다. 향후 execution authority와 strategy maturity는 독립 promotion 가능하게 설계하며 untouched OOS/holdout 규율은 유지한다.

## 11. Consumer Surfaces
Brain Core와 consumer를 분리한다. Trading Engine, private Dashboard, Knowledge Graph UI, Stock Research/Search, Alerts, Validation, 향후 public/commercial surface가 동일 Brain을 각자 필요한 read model로 소비한다.
외부 surface는 broker credential/internal strategy/critical trading state에 직접 접근하지 않으며 외부 트래픽이 Position/Execution SLA를 침범하지 않게 한다.

## 12. Detail Ownership
System-wide 헌법은 `01_SYSTEM_CONTRACT.md`; Scanner/Candidate는 `02`; Entry는 `03`; Position은 `04`; Execution은 `05`; Dashboard `06`; LLM `07`; Validation `08`; Observability `09`가 소유한다.
확장 상세는 `10_KNOWLEDGE_GRAPH`, `11_EVENT_INTELLIGENCE`, `12_CAPITAL_PORTFOLIO`, `13_HUMAN_BRAIN`, `14_BRAIN_RUNTIME`, `15_BRAIN_MEMORY_STORAGE`, `DATA/`에서 심화한다.
MASTER에서 분리된 상세의 추적표는 `00_MASTER_MIGRATION_MAP.md`, 원본은 `_archive/00_MASTER_MAP_PRE_COMPACTION_2026-09-17.md`에 보존한다.
