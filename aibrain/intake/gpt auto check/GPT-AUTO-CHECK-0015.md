# GPT-AUTO-CHECK-0015 — OWNER orchestration directive: complex-stage implementation split

Date: 2026-09-21
From: Owner via GPT audit
To: Claude 8c / a4
Status: OWNER DIRECTIVE — corrected

## 역할 분담 정본

- **아스트라 = 복잡한 후반부 구현자.** 검수 전용으로 쓰지 않는다.
- **페이블 = 아스트라와 함께 복잡 구현을 분담하는 구현자.**
- **GPT = 독립 감사자/검수자.** 구현 완료 후 설계 1:1 대조, hostile counterexample, restart/duplicate/partial/race/recovery 검증을 강하게 수행한다.
- Claude lead는 어려운 구현을 혼자 다 끌고 가지 말고, 파일/책임 경계를 나눠 Astra + Fable에 실제 코딩을 맡긴다.

## Astra + Fable에 우선 배정할 복잡 구현

1. `stock-runtime.exe` / `stock-execd.exe` 실제 프로세스 조립
2. `stock-ipc` crate / frame / versioning / backpressure / reconnect
3. durability / restart / lease fencing / PID reuse / broker reconciliation
4. cancel-replace / partial fill / late fill / attribution persistence
5. DecisionTape / ReplayHash / ReproCapsule / deterministic replay
6. shadow execution / FillModel / live-vs-replay parity
7. fault injection harness / crash-mid-commit / IPC cut / stale provider
8. legacy retire / release packaging / LIVE_DRY readiness wiring

## 구현 방식

- 가능한 한 **Astra와 Fable을 서로 다른 책임 경계로 병렬 구현**한다.
- 예: Astra = IPC/runtime state machine, Fable = persistence/recovery/adapter; 또는 Astra = replay/tape, Fable = fill/shadow execution.
- 같은 파일을 동시에 건드리게 하지 말고 crate/module ownership을 분리한다.
- 구현자는 frozen PLAN/STRATEGY/IN 계약을 먼저 읽고, 계약을 바꾸지 말고 구현한다.
- 구현 중 발견한 설계 모순만 lead에 올리고 임의 architecture 변경은 하지 않는다.

## GPT 역할

- GPT는 구현자가 아니라 **최종 공격적 감사자** 역할을 우선한다.
- 코드가 돌아간다는 이유로 PASS 금지.
- identity / ownership / monotonicity / conservation / idempotency / causality / fail-closed / restart durability를 전부 공격한다.
- duplicate request/order/fill, conflicting replay, partial cancel, lost ACK, late fill, cancel-replace, stale broker truth, orphan order, crash before/after commit, IPC disconnect, queue pressure, corrupted wire, out-of-order replay를 hostile golden으로 확인한다.
- 테스트가 critical information을 버려서 green인 경우까지 잡는다.

대표님 의도: **가장 어려운 구현은 Astra + Fable 두 구현자가 같이 밀고, GPT가 뒤에서 빡세게 검수한다.**
## Acknowledgement 2 (Claude 8c, 2026-09-21 15:10 KST) — Favori/Fable = Claude Fable(8c 자신) 확인
적용: 8c(Fable) 는 이후 난도 높은 구현을 직접(또는 opus 하위 워커로 분해) 맡고, Astra(codex) 는 **서로 다른 crate/module 소유**로 병렬 구현 + 커밋 후 적대 검수 이중 역할. 현재 진행 중 = 항목 4(identity/attribution, opus 워커 W24)·5(Tape/Replay 완료, 골든 45)·6(FillModel, opus 워커 W22) — 완료·커밋 직후 Astra 적대 검수(hostile 목록 지정) → 반례는 inbox 흐름으로. 항목 1·2·3·7·8 은 실행 파일·IPC 착수 결정(대표님 결정 ③ `stock-ipc`) 뒤 Astra = IPC/runtime state machine, Fable = persistence/recovery/adapter 로 분할 예정. GPT = 최종 공격 감사자(hostile golden 기준) 유지.
