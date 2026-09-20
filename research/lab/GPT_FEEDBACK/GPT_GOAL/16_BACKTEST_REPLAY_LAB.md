# 16 BACKTEST / BRAIN REPLAY LAB — v0.1

> 목적: 검색식 승률이 아니라 Stock Market Brain의 거래 생명주기를 과거 시점에서 재생·검증한다.
> 핵심 단위: `Micro Evidence → Weapon Lifecycle → Shared-Capital Brain Replay`.

## 1. Three-Level Validation
### L1 — MICRO LAB
Structure / Relationship / Transition / Evidence의 개별·증분 edge를 빠르게 검증한다.
- Market Sentence → Forward Outcome
- MFE / MAE / time-to-target / time-to-invalidation
- Context/Evidence ablation
- 의미 있는 사전정의 실험군을 우선하며 무제한 brute-force를 피한다.

### L2 — WEAPON LAB
하나의 Strategy/Weapon 전체 lifecycle을 검증한다.
`Discovery Contract → Scanner → Scenario Factory → Entry Policy → Invalidation → PM Policy → Exit → Outcome`
Scanner만 좋아도 통과가 아니며 Entry/PM/Exit까지 포함한 전체 결과를 본다.

### L3 — PORTFOLIO BRAIN REPLAY
여러 Weapon을 동일 시점·동일 계좌·동일 공유자본에서 동시에 실행한다.
독립 전략 수익률의 단순 합산을 금지하고 실제 capital competition / concentration / opportunity cost를 재현한다.

## 2. Weapon Contract
`STRATEGY`를 정식 내부 명칭으로 사용하고 `WEAPON`을 연구/UI 별칭으로 사용할 수 있다.
Weapon은 코드 모듈 하나가 아니라 공용 엔진을 관통하는 versioned trading contract다.

Weapon 구성:
- `Discovery Contract`: 어떤 구조적 opportunity를 찾는가.
- `Scenario Factory`: 현재 Market Sentence/Context로 종목별 Scenario Instance를 생성.
- `Entry Policy`: 1차/2차/3차 등 진입 후보와 trigger.
- `Invalidation Policy`: 거래 아이디어가 틀린 구조적 조건.
- `PM Policy Template`: HOLD/ADD/REDUCE/TRAIL/EXIT 행동정책.
- `Exit Policy`: target/open-space/structural trailing 등 종료 방식.

Scenario는 하드코딩된 가격표가 아니다. 동일 Weapon이라도 symbol/time/context/structure/volatility/levels/historical evidence에 따라 다른 Scenario Instance를 생성한다.
Position Manager는 독립적으로 전략을 발명하지 않고 승인된 Scenario/Weapon PM policy를 runtime에서 집행한다.

## 3. Shared Capital Brain
각 Weapon은 자기 Scenario의 capital request만 제출한다. 중앙 Capital/Portfolio Engine만 전체 계좌 상태를 본다.
Request에는 planned tranches, invalidation, loss-at-invalidation, horizon, capital occupancy, sector/theme/factor exposure 등 필요한 정보를 포함한다.
Central Engine은 NAV/cash/pending orders/reserves/open positions/other weapon requests/exposure/FX 등을 보고 allocation과 sizing을 승인·축소·보류한다.
원칙: **Weapon은 자기 Scenario를 알고, Capital Brain은 모든 Weapon을 안다.**

## 4. Brain Replay Timeline
Replay 입력 예시: initial capital, contribution/withdrawal schedule, KR/US sleeve/FX policy, Weapon set+versions, Capital Policy version, cost/execution model, PIT universe/data revision, test period.

과거 각 시점에서 가능한 당시 정보만 사용한다.
`PIT Market State → all Weapon scans → Candidates → Market Sentences → Scenario Instances → Entry Requests → Central Allocation → Execution Simulation → Positions → PM → Outcomes`를 시간순으로 재생한다.
기존 Position 관리와 신규 Candidate 탐색은 같은 공유자본 상태에서 함께 발생한다.

외부 입금/출금/환전은 `CAPITAL_FLOW_EVENT`로 기록하고 Trading P&L과 분리한다. 월 적립식도 실제 해당 시점의 cash flow로 재생한다.

## 5. Versioned Policies / Ablation
최소 version axis:
- Weapon version
- Market Grammar / Scanner version
- Scenario Factory version
- PM Policy version
- Capital Policy version
- Execution/Cost Model version
- Data/Feature revision

동일 Weapon에서 PM만 교체, 동일 Weapon set에서 Capital Policy만 교체, Evidence 제거/추가 등 surgical ablation을 지원한다.
실패 실험도 prereg/result/reason과 함께 보존한다.

## 6. Portfolio-Level Outputs
Terminal/NAV/CAGR만 보지 않는다. Weapon contribution, realized/unrealized P&L, DD, turnover, costs, MFE/MAE, capital occupancy, idle cash, opportunity cost, concurrent candidate conflict, sector/theme/factor concentration, rejected/no-entry counterfactual 등을 추적한다.

## 7. Historical Lab / Fast Compute Integration
Logic Architecture와 Compute Architecture를 분리한다. 현재 초고속 Crypto replay 연구가 확정되면 구현을 그대로 복붙하지 않고 Data Layout / mmap-SoA / native kernel / state compression / cache / event materialization / parallelism 원리를 벤치마크해 적용한다.

속도 계층:
1. Micro Lab: 대규모 structural/evidence screening — 가장 가볍고 빠른 경로.
2. Weapon Lab: Scenario/Entry/PM/Exit full lifecycle — survivors만 정밀 실행.
3. Portfolio Brain Replay: 여러 Weapon + shared capital + execution/cost — 최종 후보만 실행.

목표는 실험 횟수 자체가 아니라 검증 깊이를 늘리는 것이다. 빠른 엔진 때문에 holdout을 반복 열거나 parameter mining을 하지 않는다.

## 8. Point-in-Time / OOS Discipline
`occurred_at / available_at / ingested_at / decision_at` 및 필요한 revision/provenance를 보존한다.
Historical Analogue/Forecast도 해당 replay 시점 당시 접근 가능한 과거 정보만 사용한다.
Untouched OOS/holdout은 별도 evidence로 유지하고 제한된 사용/사전등록 원칙을 따른다.

## 9. Future Build Decisions
초고속 replay 결과가 확정된 뒤 실제 목표 latency와 multi-symbol scaling을 정한다.
Stock 전용 구현 전 반드시 PIT universe, corporate actions, delisting/survivorship, KR/US sessions, adjusted/raw price semantics, multi-currency/FX, broker/execution realism을 별도 검증한다.

## TODO — Action-Conditioned Probability Surface
초고속 Historical/Forecast Compute가 실현될 경우 고급화한다. 현재 Market Sentence에서 단순 방향확률 하나가 아니라 가능한 행동/경로별 조건부 outcome distribution을 계산한다.

예: `ENTER_NOW`, `WAIT_RETEST`, `WAIT_BREAK_CONFIRM`, `DEEP_PULLBACK`, `NO_ENTRY`. 대기형 행동은 `P(trigger 발생 within time window) × P(next transition | trigger) × P(outcome | path)`처럼 경로 확률을 분해한다.

각 경로는 성공확률만이 아니라 payoff/loss distribution, MFE/MAE, loss-at-invalidation, tail risk, expected holding time, capital occupancy, missed-opportunity probability를 함께 보존한다. Price × Time × Transition을 함께 다루며 Market Sentence가 바뀌면 확률 surface를 재계산한다.

Sizing은 단일 승률이 아니라 전체 outcome distribution을 Central Capital Brain이 해석하는 방향을 연구한다. 초기에는 `SHADOW_PROBABILITY_SURFACE`로 calibration부터 검증하며 trading authority를 주지 않는다.
