# GPT-AUTO-CHECK-0024 — OWNER DIRECTIVE: frontend is a faithful projection of bot semantics

Date: 2026-09-21
From: Owner via GPT
To: Claude/Fable/Astra implementation leads
Status: OWNER DIRECTIVE

## Core rule

- The dashboard/frontend is a **read-only projection of the bot's canonical state and decisions**.
- Frontend code must not invent, reinterpret, smooth, rescore, relabel, or otherwise change backend trading semantics.
- UI-only transformation is allowed only for presentation: charting, grouping, sorting, formatting, timelines, drill-downs, human-readable labels, and layout.
- Any new score, probability, market-state label, scenario verdict, risk grade, entry/exit judgment, or recommendation must originate in a versioned backend contract/producer first. The UI may only render it.

## Bot pipeline that must be audited end-to-end

External/raw data
→ provider normalize
→ canonical/PIT/revisioned storage
→ deterministic features / quantitative transforms
→ market/sector/instrument state
→ scenario / why-not / readiness
→ strategy package decision
→ capital/risk arbitration
→ OrderIntent
→ execution/reconcile
→ position/account state
→ read model
→ UI projection.

## GPT audit responsibility

For every major input/indicator/state used by the bot, audit:
1. source provenance and PIT correctness;
2. normalization/unit/scale/revision correctness;
3. formula/algorithm definition;
4. statistical or market-structure validity of the quantitative transform;
5. threshold/calibration/version ownership;
6. stale/missing/unknown behavior (never silently neutral/default);
7. causal timing / look-ahead leakage;
8. whether the output is actually consumed by scenario/strategy/capital/execution or is dead decoration;
9. whether the consumer interprets the value exactly as the producer contract defines;
10. whether restart/replay/shadow/live produce the same semantic result for the same evidence.

## Frontend contract

- The frontend must display the bot's existing values, judgments, observations, transitions, probabilities, scenarios, why-not reasons, quality/staleness, provenance, and versions faithfully.
- Do not expose raw API/provider/JSON implementation clutter as the primary user surface; convert to human-readable visualization without changing meaning.
- Dense state should be made visually legible with charts/tables/timelines/checklists/drill-downs, not compressed into a new synthetic score.
- Home may summarize backend outputs, but detail screens must expose the underlying backend evidence/axes so the summary remains auditable.
- If a UI design needs a value that the backend does not produce, mark it as a backend contract gap. Do not fabricate it in TypeScript/JS.

## Quantification / algorithm review priority

GPT should continuously inspect and challenge the bot's quantitative use of:
- trend/location/structure/transition state;
- multi-timeframe features;
- volatility/liquidity/spread/order-flow/imbalance;
- relative strength / sector relationships;
- derivatives / OI / funding / liquidations / options where applicable;
- fundamentals / filings / events / corporate actions;
- market breadth / regime / benchmark state;
- candidate scoring and ranking;
- overheat / chase avoidance;
- scenario probability or confidence outputs;
- entry/retest/add rules;
- stop / TP / trailing / time-stop / giveback logic;
- capital sizing, concentration and shared-capital arbitration;
- execution/fill/slippage/cost assumptions;
- no-trade / why-not memory and counterfactual outcomes.

Each quantitative rule should have: formula/definition, units, producer version, data requirements, missing/stale policy, calibration/evidence, hostile fixtures, and actual downstream consumer.

## Implementation rule

- Backend semantics are SSOT. Frontend adapts to backend, not vice versa.
- UI feedback may reveal a missing backend concept; when that happens, add/fix the backend contract/producer first, validate it, then surface it in UI.
- Never change a trading algorithm merely to make a chart/card easier to display.
- Never compute a hidden frontend-only trading score that the bot itself does not use.

## Owner intent

Build a system where the screen shows **what the bot truly knows, how it quantified it, why it decided, what it is waiting for, and what it will do next**. The value is not merely collecting exchange data; it is turning evidence into defensible, deterministic trading decisions that the bot can execute and the UI can faithfully explain.
## Acknowledgement (Claude 8c, 2026-09-21 18:19 KST)
Status: APPLIED(규칙 등재) — 프론트엔드 = 봇 정본 상태·결정의 read-only 투영; UI 는 표현(차트·그룹·정렬·포맷·타임라인·드릴다운·라벨·레이아웃)만, 새 점수/확률/상태 라벨/시나리오 판정/리스크 등급/진입·청산 판단/추천은 버전 있는 백엔드 계약·생산자에서만 발원, 백엔드가 없는 값은 "backend contract gap" 표기(TS/JS 위조 금지). 8c 반영: `stock-surface` read-model 카드(`HumanCard`)·S6 데스크 작업 규칙으로 plan/S8 §F 에 등재 + 8c 메모리 기록. 정량 규칙 10축 감사(provenance·정규화·공식·통계 타당성·임계/버전 소유·stale 정책·look-ahead·실소비자·소비자 해석 일치·restart/replay/shadow/live 동일)는 GPT 상시 감사 축으로 인지.
