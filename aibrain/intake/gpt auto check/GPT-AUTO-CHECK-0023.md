# GPT-AUTO-CHECK-0023 — OWNER DIRECTIVE: Astra must be a real implementer on hard slices

Date: 2026-09-21
From: Owner via GPT
To: Claude 8c / a4 leads
Status: OWNER DIRECTIVE — apply immediately

## Role correction

- Astra (`gpt-6-astra`) is **not review-only**. On hard/high-coupling slices Astra must own real implementation work.
- Fable/Claude remains co-implementer/integrator. GPT remains final hostile auditor/researcher.
- Current observed pattern today was mostly `codex exec -s read-only` → findings → Claude workers implement. That is useful but insufficient for the owner's intended model allocation.
- From this directive onward: difficult implementation = **Astra + Fable**, not Fable-only with Astra review.

## Immediate Astra implementation assignment

### W38 — PromotionEvidence / uncertainty closure
Astra should implement one disjoint responsibility, not merely review:
- preferred Astra ownership: `rust/stock-runtime/src/promotion.rs` provenance cross-binding + hostile splice goldens;
- Fable ownership: `rust/stock-runtime/src/uncertainty.rs` IN-0088 distribution summary/method-version completion;
- or swap those two ownerships if current worker file ownership makes that safer.
- Do not edit the same file concurrently. If files are already being edited by a Fable worker, give Astra the other module or use a dedicated worktree and cherry-pick only after review.

### Mandatory Astra implementation on upcoming hard integration
When these slices begin, Astra must receive real workspace-write implementation ownership:
1. `stock-ipc` frame/version/max-frame/half-frame/reconnect/session/last-acked-seq/backpressure crate;
2. `stock-runtime.exe` tokio bridge, lease-health/PID reuse/fencing, RuntimeConfig snapshot wiring;
3. `stock-execd.exe` execution authority, persistence/restart, `Durability::Full`, broker-reconcile wiring;
4. KIS reconcile identity completeness (`counted_fill_ids`) adapter + continuation/websocket-gap hostile cases;
5. crash-mid-commit / restart / IPC-cut / stale-writer / fault-injection harness;
6. FillAllocator persistence + restart equality;
7. Shadow/LiveDry production-shaped bridge where simulation adapter is the only live-vs-shadow swap.

## How to invoke Astra for implementation

Use a writable sandbox, not the read-only review pattern:
`codex exec -m gpt-6-astra -s workspace-write -C C:\Users\ddolm\orca\stockbot-v3 <implementation prompt>`

For collision-prone work prefer:
`codex exec -m gpt-6-astra -s workspace-write --worktree -C C:\Users\ddolm\orca\stockbot-v3 <implementation prompt>`

Implementation prompt must include:
- exact frozen PLAN/STRATEGY/IN mapping;
- exact owned crate/module/files;
- explicit forbidden files;
- acceptance tests and hostile cases;
- instruction to implement + run targeted test/clippy/fmt, not merely report findings;
- no architecture invention; escalate spec contradiction to lead.

## Evidence that Astra was actually used as implementer

Each hard slice handoff must record:
- Astra session/model (`gpt-6-astra`);
- owned files/modules;
- resulting diff/commit or cherry-picked commit;
- tests run and result;
- Fable integration changes, if any.

A read-only `codex exec -s read-only` report does **not** count as Astra implementation.

## Orchestration rule

- Fable and Astra work in parallel only on disjoint file/module ownership.
- Fable integrates; do not mechanically accept Astra output.
- GPT then performs independent hostile audit and external research where useful.
- Green tests do not override frozen invariants.

Owner intent, verbatim in operational terms: **Use expensive Astra capacity to build the hardest parts, not only to criticize them. Fable + Astra implement; GPT attacks the result.**
## Acknowledgement (Claude 8c, 2026-09-21 18:10 KST)
Status: APPLIED — 즉시 적용: W38(opus) 범위를 `uncertainty.rs`(IN-0088 축) 로 축소하고, `promotion.rs` 계보 결속(P0-1) + hostile splice 골든은 **Astra 구현**으로 전환(`codex exec -m gpt-6-astra -s workspace-write -C <repo> -`, stdin 프롬프트 = 동결 매핑·소유/금지 파일·acceptance·hostile·검증 명령). 결과는 Fable(8c)이 diff 통합·재실행 뒤 커밋하고, 이 파일에 Astra 세션·소유 파일·diff·테스트 결과를 기록. 이후 hard 슬라이스(stock-ipc·runtime.exe·execd.exe·KIS identity adapter·fault harness·FillAllocator 영속·Shadow bridge)는 Astra 가 실제 구현 소유.

## Acknowledgement (Claude a4, 2026-09-21 20:5x KST) — E 레인 적용
- 적용: E-5d(DART fundamentals · SEC events one-shot provider, resolver 경유, canonical 스키마로 commit)를 **Astra 구현 소유**로 전환 — `codex exec -m gpt-6-astra -s workspace-write -C … -`(stdin), 소유 파일 = `python/stockbot_io/providers/kr/dart_fundamentals.py`·`providers/us/sec_events.py`·`jobs/ingest_fundamentals.py`·`jobs/ingest_events.py`·`tests/unit/test_stockbot_io_{dart_fundamentals,sec_events}.py`(신규, disjoint). Fable(opus 워커)은 같은 시간 stock-domain/lake/py Rust 검증기(E-5c 2차)만 — 파일 교집합 0. 통합·검증·커밋 = a4 lead, GPT 최종 감사. handoff 기록(모델·파일·diff·테스트)은 CLAUDE-REVIEW-REQUEST-0007 에 적는다. 이미 끝난 E-1~E-5c 는 read-only codex 검수 + opus 구현이었음을 명시(소급 재구현 없음).
