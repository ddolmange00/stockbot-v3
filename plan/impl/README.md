# IMPLEMENTATION GUIDE — PLATFORM-100 구현용 상세 사양

> **보관(2026-10-18)**: 각 IMP 의 Acceptance·순서 절은 PLATFORM-100 틀이다. 실행 계획 = `plan/FINAL-FORM.md`. 권위 순서는 정민님 최신 결정(`docs/research/2026-10-05-owner-decisions.md` 맨 위)과 FINAL-FORM 이 아래 순서보다 우선한다.

> 목적: PLAN/ARCHITECTURE/STRATEGY/IN-0011~0100의 설계를 실제 코드로 옮길 때 구현자가 임의 해석·축약·재설계를 하지 않게 하는 실행 사양이다.
> 권위: 의미/규칙 충돌 시 STRATEGY.md > ARCHITECTURE.md > PLAN.md > plan/*.md > 이 구현 가이드 순이다. 이 가이드는 정본을 바꾸지 않고 구현 모양을 구체화한다.
> 금지: 이 파일들을 이유로 새 전략 규칙이나 새 리스크 규칙을 발명하지 않는다.

## 0. 구현자가 매 작업 시작 전에 하는 것

1. git status --short / 최근 log 확인.
2. PLAN.md의 현재 사다리 단계와 plan/S8.md의 해당 단계를 읽는다.
3. 이 폴더의 해당 IMP 문서를 읽는다.
4. 관련 STR/DAT/MEA/OPS/LIVE 세부 문서를 읽는다.
5. 실제 기존 Python source를 parity 기준으로 읽되, 신규 Python 매매 의미론을 추가하지 않는다.
6. 작업 전에 "입력 / 출력 / owner / invariant / acceptance / 금지" 6개를 작업 노트에 적는다.
7. 구현 뒤 read-after-write + targeted test + full relevant test를 실행한다.
8. 테스트하지 않은 것은 PASS라고 쓰지 않는다.

## 1. 단계별 문서

- IMP-10-CONTRACT.md — stock-domain, schema, IPC, numeric, SQLite, fixed types.
- IMP-20-KERNEL.md — 순수 계산 kernel, feature registry, PyO3 parity.
- IMP-30-STRATEGY.md — strategy.toml → IR → spkg.pb, registry, activation.
- IMP-40-LIFECYCLE.md — candidate/scenario/entry/capital/PM/execution/reconcile.
- IMP-50-DATA.md — provider → Arrow/Parquet, PIT, stream gap, atomic dataset.
- IMP-60-HUMAN-OPS.md — Axum/Svelte, HumanCommand, service lifecycle, alerts.
- IMP-70-VALIDATION.md — replay, trial, untouched OOS, Golden Tape, evidence.
- IMP-80-SHADOW.md — production-shaped shadow, fill model 3-arm, live-dry.
- IMP-90-FAULT-SOAK.md — fault injection, resource pressure, 5-day soak.
- IMP-95-100-RELEASE.md — ReleaseBundle, deployment, verify_platform_100, rollback.
- IMP-CODE-RULES.md — Rust/Python/SQL/Proto 공통 구현 규칙과 금지 예시.
- strategy-conformance.md — STRATEGY.md 규칙 ↔ Rust 러너 위치·차이·결정 대기 대조표(2026-10-04).

## 2. 절대 공통 invariant

- production trading semantics는 Rust 하나가 소유한다.
- Python은 provider/ETL/research/statistics/semantic interpretation만 한다.
- live/shadow/replay/backtest는 같은 Rust domain/state transition을 사용한다.
- broker write는 stock-execd 하나만 가능하다.
- runtime은 OrderIntent만 만들고 broker client를 import/link하지 않는다.
- HUMAN/LLM/Graph/Scanner는 broker write 권한 0.
- mutable authoritative state는 single writer다.
- 모든 변경은 revision 또는 event로 남고 과거 row를 조용히 overwrite하지 않는다.
- 결측/UNKNOWN/STALE/CONFLICTED를 0/중립으로 바꾸지 않는다.
- open position은 진입 당시 strategy/scenario/PM package pin을 유지한다.
- duplicate/retry/restart가 자본·수량·주문을 두 번 움직이지 않는다.
- protective reduce/exit는 신규 risk gate와 분리한다.
- queue/cache/batch는 모두 bounded다.
- 문서의 [100] 요구는 test/evidence 없이는 done 금지.

## 3. 구현 완료의 의미

코드가 컴파일된 것 ≠ 완료.
unit test가 통과한 것 ≠ 완료.
Python parity만 맞은 것 ≠ 완료.

완료는 다음 4개가 같이 있어야 한다.

1. Domain invariant: 잘못된 상태를 만들기 어렵거나 불가능.
2. Golden fixture: 사람이 기대값을 계산할 수 있는 작은 사례.
3. Adversarial fixture: duplicate, missing, stale, restart, race, corruption.
4. Evidence: 최신 ReleaseBundle과 연결된 실행 결과.

## 4. "임의 변경 금지" 규칙

구현자가 설계와 다른 선택이 필요하다고 판단하면 코드부터 바꾸지 않는다.
작업 출력에 아래 형식으로 멈춘다.

    SPEC_CONFLICT
    canonical: <파일/절/문장>
    current_code: <경로/심볼>
    proposed_change: <한 줄>
    why_required: <컴파일/브로커/API/물리적 이유>
    affected_checks: <check ids>
    action: WAIT_FOR_DECISION

성능 최적화 때문에 의미를 바꾸는 것도 SPEC_CONFLICT다.

## 5. 코드 작성 순서

항상 아래 순서를 지킨다.

    schema/domain
        ↓
    constructor / validation
        ↓
    serialization / storage
        ↓
    pure transition
        ↓
    adapter
        ↓
    orchestration
        ↓
    surface
        ↓
    tests / evidence

UI나 runner부터 만들고 domain을 나중에 맞추는 순서는 금지한다.

## 6. 파일 하나의 최소 리뷰 질문

- 이 파일은 어떤 owner인가?
- 이 함수는 pure인가 I/O인가?
- 이 값은 decision_at에 knowable했는가?
- 이 state mutation은 어디에 durable하게 기록되는가?
- duplicate 호출되면 결과가 같은가?
- restart 중간에 죽으면 무엇이 남는가?
- old version과 schema가 섞이면 어떻게 실패하는가?
- queue/cache가 커지면 상한은 얼마인가?
- protective path가 low-priority scan 때문에 지연될 수 있는가?
- 이 변경이 Golden Tape hash를 바꿔야 하는가?

이 질문에 답이 없으면 구현 완료 금지.
