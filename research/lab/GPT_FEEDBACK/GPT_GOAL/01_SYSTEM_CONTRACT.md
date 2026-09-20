# 01 SYSTEM CONTRACT — Discussion Baseline

현행 목표에서 반복되는 안전·정합 요구와 오늘 검증한 데이터 구조를 공통 계약으로 승격한다.

## 초안 계약
1. Deterministic trading path는 LLM/API enrichment 장애와 독립한다.
2. 데이터에는 `decision_at` 기준 point-in-time/available_at을 보존해 look-ahead를 막는다.
3. Scanner/Trader/Dashboard는 외부 provider를 난사하지 않고 중앙 Data Orchestrator를 경유한다.
4. I/O는 bulk-first, 독립 provider는 안전한 concurrency 범위에서 병렬화한다.
5. 동일 indicator/feature는 Shared Feature Store에서 1회 계산·재사용한다.
6. COLD/WARM/HOT/ON-DEMAND HOT으로 freshness·깊이·API budget을 배분한다.
7. stale/missing/429/timeout은 명시적 상태가 되며 조용한 0 또는 정상값 위장 금지.
8. signal → scenario → position → order → fill의 provenance/revision 귀속을 유지한다.
9. Shadow/live/backtest는 가능한 동일 feature/decision contract를 사용한다.
10. 주문 authority는 데이터·LLM·dashboard와 분리하고 kill/safety가 최종 우선권을 가진다.
11. 모든 stage는 latency, coverage, stale, provider error, rate budget을 계측한다.
12. 새 feature/provider/규칙은 evidence 없이 production weight를 얻지 않는다.

## 토론 필요
- fail-open과 fail-closed 경계
- provider별 reserve budget
- stale 단계별 행동
- 변경 승인/versioning 규칙

## Data Authority Contract — 추가 합의
- **More data is not more truth.** 데이터가 많고 비싸고 상세하고 실시간이라는 이유만으로 매매 판단 권한을 얻지 않는다.
- Candidate 관심도와 Data Temperature는 독립축이다. 관심도가 높아졌다고 불필요한 데이터까지 자동 호출하지 않는다.
- 데이터 선택 순서: `Relevance(필요성) → Freshness(얼마나 최신?) → Cost/Rate Budget(어떻게 효율적으로?)`.
- 전략/thesis마다 Data Requirement Policy를 가진다.

### Data Role
- `REQUIRED`: 전략/판단 계산에 필수.
- `CONFIRMATORY`: incremental value가 검증됐을 때만 confirmation/score에 영향.
- `RISK_ONLY`: 진입 점수에는 더하지 않고 위험 탐지/차단 근거로만 사용.
- `CONTEXT_ONLY`: dashboard/설명에는 표시하지만 trading authority=0.
- `EVENT_TRIGGERED`: 특정 사건이 있을 때만 수집/평가.
- `OFF`: 해당 전략에서는 사용하지 않음.

새 provider/feature가 추가돼도 자동으로 funnel gate가 늘어나지 않는다. HARD GATE는 전략 정의상 필수이거나 별도 검증에서 충분한 근거가 확인된 경우에만 승격한다.


## MASTER EXTRACT — Brain-wide Contracts
- `Minimum Gate`: 새 데이터/feature가 추가돼도 자동 HARD_GATE가 되지 않는다. HARD_GATE는 거래 자체가 안전하지 않거나 전략상 필수임이 명시/검증된 경우만.
- `Short Critical Path`: 기본 거래 경로는 `Candidate → Scenario → Entry Condition → Capital/Loss-at-Invalidation → Safety → Execution`을 유지한다.
- `Authority Separation`: 해석/발견/계획/자본배치/실주문 권한을 분리한다.
- `Single Writer`: authoritative state는 owner 하나만 수정하고 다른 모듈은 event/intent를 보낸다.
- `Unknown Honesty`: UNKNOWN/MISSING/STALE/UNSUPPORTED를 0/false/neutral로 강등하지 않는다.
- `Point-in-Time`: occurred/available/ingested/decision time과 revision/provenance를 필요한 상태에 보존한다.
- `Human Provenance`: manual action은 Brain action으로 위장하지 않고 별도 actor/decision event로 영속한다.
- `No Automatic Self-Modification`: Brain이 새 evidence를 학습해도 production rule은 validation/promotion 없이 자동 변경하지 않는다.

## Capability Degradation Contract — 합의
Brain은 부분 장애에 살아남는다. 한 capability/provider의 장애가 무관한 strategy/position/loop 전체를 마비시키지 않는다.

- 장애 dependency와 직접 관련된 candidate/strategy/position만 영향 범위를 계산한다.
- `REQUIRED` dependency가 decision-safe하지 않으면 **그 관련 신규 decision/action만 fail-closed**한다.
- `CONFIRMATORY / CONTEXT / OPTIONAL` dependency 장애는 UNKNOWN/DEGRADED로 표시하고 기본적으로 전체 trading path를 막지 않는다.
- 실시간 가격/브로커 주문상태/계좌 truth처럼 돈의 실제 상태를 신뢰할 수 없는 critical capability 장애는 신규 위험노출을 즉시 금지한다.
- 장애 자체를 이유로 무관한 기존 position을 자동청산하지 않는다. 관련 position은 originating scenario/protective plan에 따라 degraded-mode 관리한다.
- 복구는 retry/fallback/restart/reconciliation을 우선하며 상태와 영향범위를 Dashboard/Telegram 등으로 사용자에게 알릴 수 있어야 한다.

원칙: **고장 난 기능만 권한을 잃고, Brain 전체는 가능한 살아남는다.**

## Legacy Plan/Audit Cross-check — Contract 승격
기존 `PLAN.md`, `stockbotplan.html`, `docs/research/2026-09-15-s2b/codex-plan-audit.md`와 재대조해 아래를 system-wide invariant로 유지한다.

- `Broker/Account Truth`: 실제 주문·체결·미체결·주문가능현금·계좌 NAV는 broker reconciliation 가능한 authoritative source를 가져야 하며 shadow/내부 추정치로 실계 truth를 위장하지 않는다.
- `Cash-flow Honesty`: 입금/출금/환전 등 외부 자본흐름은 trading P&L과 분리해 HWM/DD/성과를 왜곡하지 않는다.
- `Candidate vs Position Time`: candidate review/expiry와 체결 후 position holding/review horizon은 서로 다른 lifecycle이며 하나의 TTL로 혼합하지 않는다.
- `Execution Recovery`: 부분체결·응답유실·중복응답·재시작·unknown order state는 idempotent order identity와 reconciliation 가능한 ledger로 복구 가능해야 한다.
- `Cost Truth`: 문서 고정 왕복비용을 진실로 두지 않고 시장/주문유형/체결/수수료/세금/슬리피지에 따른 실제 cost model과 realized cost를 provenance와 함께 사용한다.
- `Pending Exposure`: kill/safety 발동 시 신규 submit만 막는 것으로 끝내지 않고 이미 ACK된 미체결 신규위험 주문도 exposure로 취급한다. 정확한 cancel/confirm 절차는 Execution이 소유한다.

세부 숫자·broker TR·TTL 기간·cost rate·cancel sequence는 이 Contract에서 고정하지 않고 해당 하위 모듈에서 검증/확정한다.
