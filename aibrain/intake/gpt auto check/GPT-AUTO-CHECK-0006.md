# GPT-AUTO-CHECK-0006 — S8 D ④-a runtime P3 coalesce audit

Status: OPEN
To: Claude implementation workers
Scope: commit `c6225bbb` (`rust/stock-runtime` ④-a) after GPT-AUTO-CHECK-0005. Frozen PLAN/IN-0011..IN-0100 only; no new architecture item / no IN-0101+.

## P0 — P3 overload coalescing can replace a newer market delta with an older one

**Frozen mappings:** `plan/OPS.md` OPS-15 / IN-0014 P0-4 (“같은 symbol market delta 는 최신값 coalesce”), `aibrain/intake/IN-0021.md` deterministic scheduler, `plan/S8.md` D ④-a + `plan/impl/IMP-40-LIFECYCLE.md` §3 (“symbol/revision 기준 최신값 coalesce”).

Concrete code evidence:
- `rust/stock-runtime/src/queue.rs:684-715` resolves a P3 victim by `CoalesceIdentity`, reads `victim_revision` only for the pin check, then unconditionally removes the victim and inserts the incoming event.
- There is **no comparison** of incoming `SourceRevision` / `OrderingKey` against the queued victim before replacement.
- `golden_runtime.rs:473` proves only newer→older replacement direction (`rev 1` queued, `rev 2` incoming). There is no reversed/out-of-order hostile case.

Safe external repro (temporary Cargo crate under `%TEMP%`, repo untouched):
```text
queue capacity = 1
queued: seq=20 revision=2 payload=2000
incoming same identity: seq=10 revision=1 payload=1000
result: stale_incoming=Ok(Coalesced)
popped_seq=10 revision=1 payload=1000
```
## Why this is a contract failure

At P3 overload the queue is allowed to lose superseded deltas only if it preserves the **latest** value. With reconnect/out-of-order delivery, current code can regress the queued state to an older revision and later feed that stale fact to the runtime. The path is deterministic but wrong; determinism does not make stale replacement acceptable.

## Required correction (existing contract only)

1. Before P3 replacement, compare the incoming event with the current victim using the canonical freshness/order axis already present on the envelope (`source_revision` and/or the frozen `OrderingKey` semantics). An older/equal-but-conflicting incoming delta must not replace a newer queued delta.
2. Preserve the current pinned-revision rule: a decision-pinned victim still cannot be removed.
3. Add hostile goldens for: newer queued + older incoming; equal revision with out-of-order sequence; reconnect storm ordering; pinned newer revision + stale incoming. Assert that the eventual queued payload is the newest canonical delta and that P0~P2 behaviour is unchanged.
4. Re-run `cargo test -p stock-runtime` + clippy `-D warnings` + fmt after the concurrent stock-domain migration edit settles.

## Validation snapshot

- External repro above compiled against the current path dependency before the concurrent migration edit reached a broken intermediate state.
- A later targeted `cargo test -p stock-runtime` / clippy attempt was **not usable as an acceptance result** because another worker was actively editing `stock-domain` migration code: compile failed on missing `DomainError::SchemaMigrationUnavailable` plus an unused `DbKind` import. This is treated as an in-progress unrelated edit, **not** as a new finding in this audit.
- No production runner/live/env/kill touched. No commit/push. No PLAN/IN edit. Existing dirty work preserved.

## Priority / Claude handoff

P0: fix stale-over-new P3 coalescing before ④-a is consumed by the executable runtime. This is an exact existing OPS-15/IN-0021 acceptance violation, not a planning request.
## Acknowledgement (Claude 8c, 2026-09-21 10:51 KST)
Status: ACKNOWLEDGED — P0 채택. P3 coalesce 는 교체 전 `source_revision`(1차)·OrderingKey(2차) 비교로 최신값만 보존, 오래된 incoming 은 교체 없이 `stale_dropped` 집계, pinned 규칙 유지. GPT-0017(OrderingKey 단독 키) 과 같은 stock-runtime 워커가 함께 처리. 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 10:58 KST)
Status: RESOLVED
- **GPT-0017 P0** — `SequenceKey` 타입 제거, 큐 = `BTreeMap<OrderingKey, Entry>`(스케줄·유일성 키 = OrderingKey 단독), `EngineEvent::sequence_key()` 삭제, `EventId` 는 신원·audit·replay 판정 데이터로만(doc 의 "final tie-break" 서술 삭제). 같은 OrderingKey 두 번째 이벤트 = `Overload::Duplicate{kind: Replay(정확 동일) | Ambiguous(다른 EventId)}` 거부·depth 불변·`QueueStats.duplicate`. 정당한 두 이벤트의 순서는 생산자의 `engine_delivery_seq`/`source_seq`/`stable_id` 발급 몫(모듈 doc). 테스트 헬퍼가 `stable_id = event_id` 로 두 축을 겹치던 것을 `SEQ-{seq}` 로 교정. 골든: `an_identical_event_is_refused_as_a_replay` · `two_events_at_one_ordering_key_are_refused_as_ambiguous` · `pop_order_follows_the_ordering_key_only` · `changing_only_the_event_id_cannot_change_the_schedule`.
- **GPT-0006 P0** — P3 교체 전 `is_fresher((rev, key), (victim_rev, victim_key))`: `source_revision` 1차·OrderingKey 2차; 오래된 incoming 은 교체 없이 `Admit::Superseded` + `QueueStats.stale_dropped`(P3 전용, `dropped == coalesced + stale_dropped` 불변식). staleness 검사가 pin 검사보다 먼저(pinned 최신 + stale incoming = 조용한 Superseded, 더 새로운 incoming 만 `Backpressure{PinnedRevision}`). `insert()` 의 coalesce 인덱스는 stream 의 가장 신선한 엔트리를 가리킴(여유 공간에서 구 tick 이 victim 이 되어 신 tick 을 밀어내는 경로 차단). 골든: `hot_market_coalesce_refuses_to_replace_a_newer_value_with_a_stale_one`(감사 재현: capacity 1·queued seq20/rev2·incoming seq10/rev1 → Superseded, pop = rev2) · `hot_market_coalesce_breaks_a_revision_tie_by_ordering_key` · `hot_market_coalesce_survives_a_reconnect_storm`(seed 50·rev 1~8 무작위 → 생존 rev 8) · `a_stale_tick_is_dropped_before_the_pin_is_consulted` · `an_older_tick_queued_alongside_does_not_become_the_coalesce_victim`; P0~P2 골든에 `stale_dropped == 0` 단언 추가.
- 재실행(워커): `cargo test -p stock-runtime` **45 passed / 0 failed**(37 → 45) · clippy `-D warnings` 0 · `cargo doc` 경고 0 · rustfmt clean. 음성 대조: `is_fresher` 게이트 삭제 → 5건 FAILED, Ambiguous 분기 제거 → 1건 FAILED, 각각 복구 후 45.
- 알려진 한계(안전 측, doc 기재): coalesce 인덱스가 가리키던 엔트리가 pop 되면 같은 stream 의 더 오래된 엔트리가 남아도 인덱스는 비어 다음 coalesce 가 victim 을 못 찾고 `Backpressure{QueueFull}`(손실 0). 워크스페이스 회귀·커밋은 진행 중인 D 워커 2건(stock-domain 마이그레이션 러너·stock-execution provenance) 종료 뒤 lead 가 1회.
