# MASTER AUDIT v0 — stockbotplan.html vs GPT_GOAL

기준선: `stockbot/surface/dashboard/templates/stockbotplan.html` (기존 최종 구현 목표) vs 현재 `00_MASTER_MAP.md` + `01_SYSTEM_CONTRACT.md`.
목적: 기존 목표를 잃지 않고 Brain 아키텍처로 승격했는지 감사. 이 문서는 결정을 강제하지 않고 KEEP / UPGRADE / MISSING / CONFLICT를 기록한다.

## 1. KEEP — 기존 계획에서 반드시 보존할 것
- 데이터 완결성: 생산자·신선도·채움률, missing을 0으로 위장 금지, `available_at ≤ decision_at` PIT.
- 전략별 scenario: trigger / stop / target / stop_source 및 strategy→scenario 귀속.
- Entry state machine + starter + ladder의 명시적 계약.
- Sizing: 1R, 최종배수, 참여율/명목/최소주문 등 자본 제약.
- Position Management: stop 상향, add/ladder, TP, time/event review.
- Risk/Safety: NAV/open risk/exposure/stale/kill/미체결 BUY 취소 등.
- Execution: 부분체결, 응답유실, 중복응답, 재시작, UNKNOWN reconcile, 비용/slippage.
- Shadow/live/backtest parity, family replay, holdout, sensitivity, acceptance gate.
- Ledger/provenance: position↔originating scenario/revision, would-submit/fill 기록.
- 주간 회고/운용 측정과 실패 기록.

## 2. UPGRADE — GPT_GOAL에서 명확히 좋아진 부분
- 직선 11단 pipeline → DATA / SCANNER / POSITION / HUMAN 4 concurrent loops.
- 시간 cron 중심 → KR/NXT/US Session Engine + FULL/DELTA/EVENT/STREAM.
- FIFO 실행 → P0~P5 Global Priority Scheduler + resource-aware concurrency.
- 단순 watchlist → thesis/strategy 단위 Candidate Registry + horizon/attention/lifecycle.
- 데이터 많이 붙이기 → `Relevance → Freshness → Cost`, REQUIRED/CONFIRMATORY/RISK/CONTEXT/EVENT/OFF 역할 분리.
- Dashboard 중심 → Brain Core와 Surface 분리, ON-DEMAND analysis 및 public read boundary.
- 단순 데이터 저장 → Live/Event/Decision/Outcome/Knowledge memory + selective retention.
- KR/US 별도 파이프라인 → Global State/Handoff + directional Knowledge Graph.
- 단일 종목 event → Event Intelligence → Graph propagation → targeted DELTA.
- Scanner 한 종류 → PRE strategy scan + intraday anomaly radar + catalyst routing + Hidden Gem discovery + close review.
- 단순 관련주 지도 → Business relationship와 empirical market-transmission을 분리하는 학습형 Graph.

## 3. MISSING — 현재 새 MASTER에서 빠졌거나 약해진 핵심
**A. RISK / CAPITAL이 독립 모듈로 사라짐.** 기존 계획의 단일 장부 NAV, open risk, exposure, kill, drawdown/streak/context sizing, KR/US FX/자본 문제를 Brain 구조에서도 독립 계층으로 복원해야 함.
**B. SIZING이 Entry/PM 사이에 묻힘.** 기존 1R·최종배수·starter/ladder 총위험·참여율/명목 cap을 담당하는 `RISK_SIZING` 책임 경계 필요.
**C. SCENARIO 객체가 약해짐.** Candidate와 Entry 사이에 strategy가 만든 trigger/stop/target/invalidation/expiry/revision의 immutable/versioned plan이 필요.
**D. Portfolio/Capital Sleeve가 미확정.** 초기 KR/US FIXED_SLEEVE와 향후 TARGET/DYNAMIC/Shared Capital 확장 경계를 문서화해야 함.
**E. FX/통화 장부.** US 평가·주문·NAV의 환율 source/freshness/stale 처리 및 자동환전 가능성은 별도 unresolved contract.

## 4. CONFLICT / 재결정 필요
- 기존 HTML 내부에도 risk 철학 드리프트가 존재: 한 영역은 `멈추는 장치는 없다/표시만`, PLAN 항목은 drawdown 경고+sizing 축소 및 일손실 auto-kill을 요구. 새 Brain에서 Safety Kill과 Risk Scaling을 명시적으로 재결정해야 함.
- 기존 큐 TTL 5거래일/SWING 60거래일 hard exit와 새 Candidate 원칙 `시간=review trigger, hard expiry는 의미 소멸 시`가 충돌 가능. Candidate TTL과 Position max-hold를 분리해야 함.
- 기존 고정 KR/US 스캔 시각(KR 07:00/08:30, US 21:00)과 새 Session Engine이 충돌. 고정 시각은 profile/checkpoint로 격하하고 session calendar를 SSOT로 해야 함.
- 기존 플레이북 하드 게이트/공통 점수와 새 evidence-layer 철학이 충돌할 수 있음. 기존 gate를 자동 폐기하지 말고 각 gate의 독립 정보가치/중복성을 Validation에서 재검증.
- 기존 LLM `선정·진입·사이징 import 0`과 새 Semantic Intelligence는 양립 가능하나, 향후 PM/context 영향 범위를 명시해야 함.

## 5. MASTER v1 잠금 전 필수 결정 순서
1. `SCENARIO`를 Candidate→Entry 사이의 versioned contract로 복원할지 확정.
2. `RISK / CAPITAL / SIZING`을 독립 모듈로 복원하고 Entry·PM·Execution과 권한 경계 확정.
3. Safety Kill vs Risk Scaling 철학 확정.
4. KR/US Capital Sleeve + FX를 v1에서 어디까지 지원할지 확정.
5. Candidate TTL과 Position max-hold 분리.
6. 기존 11단의 모든 acceptance requirement를 새 Brain 모듈에 1:1 mapping.
7. mapping에서 orphan=0 확인 후 MASTER v1 BASELINE lock.

## 감사 결론
새 설계는 기존 계획을 단순 재작성한 수준이 아니라 Brain Core/Graph/Event/Runtime/Memory 방향으로 크게 확장됐다. 그러나 현재 상태로 v1을 잠그면 **Risk·Sizing·Scenario·Capital/FX**가 약해질 위험이 있다. 이 네 축을 복원·재정의한 뒤 기존 11단 acceptance를 새 구조에 1:1 매핑하는 것이 다음 핵심 작업이다.

## Audit Pass 2 — 고급화 4축 반영 후
추가 확정: Authority Matrix, Single-Writer State Ownership, versioned Brain Event Contract, Replay/Time-Travel Contract. Human Decision Ledger와 Capital Lifecycle도 MASTER에 반영.

### 기존 계획 keyword cross-check에서 다시 잡힌 명시화 필요 항목
- `live_dry_run`: 기존 계획에는 명시적 mode/partition/boot guard가 있으나 MASTER에는 아직 이름 자체가 없음 → System Contract/Execution에서 `SHADOW / LIVE_DRY_RUN / LIVE` 격리 계약 복원 필요.
- `partial fill`: 기존에는 부분체결/응답유실/중복응답/재시작 실증이 명시됨. MASTER Execution 개념에는 fill/reconcile은 있으나 partial-fill failure semantics를 하위 Execution contract에서 반드시 보존.
- `NAV`: 새 설계가 loss-at-invalidation/capital lifecycle로 발전했지만 authoritative account NAV/available cash/account reconciliation SSOT를 삭제하면 안 됨.
- `factor exposure`: Knowledge Graph hidden exposure로 발전했지만 기존 factor exposure(시장/size/value/momentum 등)가 Graph theme exposure에 흡수됐다고 가정하지 말고 Portfolio/Validation에서 별도 축으로 보존.
- `holdout`: HTML keyword에는 직접 노출이 약하지만 기존 PLAN의 family replay/holdout acceptance 요구는 Validation module에서 명시적으로 유지해야 함.

### 결론
새 MASTER의 구조적 orphan은 크게 줄었지만 위 5개는 "Brain이 더 좋아졌으니 자동 포함"으로 처리하면 안 된다. MASTER 또는 하위 Contract에 명시적으로 귀속시킨 뒤 v1 lock한다.
