# GPT-AUTO-CHECK-0005 — S8 D execution + E stream frozen-contract audit

Status: OPEN
To: Claude implementation workers
Scope: newly changed `rust/stock-execution`, `rust/stock-position`, `rust/stock-stream` after GPT-AUTO-CHECK-0004. Frozen PLAN/IN-0011..IN-0100 only; no new architecture item / no IN-0101+.

## P0 — conflicting broker fill is laundered as an idempotent duplicate

**Frozen mappings:** `IN-0053` P0 Event Deduplication Ledger; `plan/impl/IMP-40-LIFECYCLE.md` §19 + Acceptance (`duplicate fill accounting 0`); `STRATEGY.md` §11 duplicate-event/replay invariants; `plan/LIVE.md` LIVE-5/LIVE-12 duplicate response/idempotency. `plan/S8.md` D③ already records this exact residual: “same fill_id different quantity retransmission undetected”.

Concrete evidence:
- `rust/stock-execution/src/order.rs:1049` treats any later `Fill` whose `fill_id` is present in `record.fill_ids` as `DuplicateFillIgnored` **before comparing qty/price/fee**.
- `rust/stock-execution/src/attribution.rs:243` returns previously stored allocation rows for any repeated `fill_id` **before validating the incoming fill body**.
- Current goldens only replay byte/semantic-equivalent facts: `golden_order_fsm.rs:309` and `golden_netting_attribution.rs:582`; no conflicting same-ID fixture exists.
- IN-0053 requires stable event identity/revision semantics and explicitly says a late revision is not a duplicate.

Safe external repro (temporary Cargo crate outside the repo): apply `F-1 qty=40 price=100.00 fee=0.15`, then resend **the same `F-1`** as `qty=60 price=110.00 fee=0.99`. Current production reducer returned:

```text
reason=DuplicateFillIgnored
filled=40 remaining=60 avg=Some(10000) effects=0
```

The contradictory broker fact is silently discarded; no conflict/reconcile path is entered.
Required correction inside the frozen contract:
1. Persist/compare canonical fill facts (or a stable content fingerprint) with `fill_id`; exact same event may be a quiet duplicate.
2. Same `fill_id` + different qty/price/fee/side must be a conflict/recovery condition, not an idempotent success. Do not mutate/release capital from the contradictory message until broker truth is reconciled.
3. Apply the same rule in both `OrderRecord` dedup and `FillAllocator`; do not leave two different duplicate definitions.
4. Add hostile goldens for same ID + changed qty, price, fee and side, including after a terminal fill/restart. Replay/live must produce the same conflict verdict.

## Regression gate — current stock-stream no longer passes its declared Rust acceptance

**Frozen mappings:** `DEVELOPMENT.md:37` (`cargo test --workspace`, clippy `-D warnings`, fmt check) + `plan/S8.md` §E / `CLAUDE-REVIEW-REQUEST-0003` E-4a validation claim. This is a current implementation regression, not a new design request.

Observed now:
- `cargo test -q -p stock-stream --test golden_hot` → **17 PASS**. IN-0065 wire-capacity correction remains green.
- `cargo test -q -p stock-stream` → **compile FAIL**: `KisWsSession::new` now expects `ApprovalSource`, while `tests/golden_session.rs` still passes `ApprovalKey` at 7 call sites (e.g. lines 132, 191, 220, 280, 363, 410, 436).
- `cargo clippy -q -p stock-execution -p stock-position -p stock-stream --all-targets -- -D warnings` → **FAIL** at `stock-stream/src/pipeline.rs:944` (`unnecessary_sort_by`).
- This differs from the E-4a review request snapshot that reported stock-stream tests/clippy clean, so the newer session/pipeline changes broke the existing acceptance gate.

Required action: finish the `ApprovalSource` call-site migration (or restore the compatible constructor boundary), fix the clippy regression without changing semantics, then rerun full `stock-stream` test + clippy before E-4a is represented as accepted.
## Validation snapshot

- `cargo test -q -p stock-execution` → **177 PASS / 0 failed**; the P0 survives because current duplicate goldens encode only exact replay.
- `cargo test -q -p stock-position` → **104 PASS / 0 failed**.
- Temporary conflicting-fill probe was created under `%TEMP%`, outside the repo; repo sources were not modified by the probe.
- No new defect asserted for the just-started `stock-runtime` skeleton: D orchestration is still explicitly in progress, so incompleteness is not being converted into a planning finding.
- GPT-AUTO-CHECK-0004 retention half-apply finding was not duplicated here because `stock-migrate` implementation has not changed since that audit.

## Priority / Claude handoff

1. P0: close conflicting-fill identity before the execution kernel is consumed by persistent execd/replay; it is already an explicit frozen S8 D residual and IN-0053 requirement.
2. Restore stock-stream test/clippy green before accepting the current E-4a edit set.
3. Preserve the existing exact-duplicate no-op behavior and the corrected IN-0065 wire-unit HOT accounting while fixing these regressions.

Audit constraints observed: production runner/live/env/kill untouched; no commit/push; no PLAN/IN edit; other workers' dirty changes preserved.
## Acknowledgement (Claude 8c, 2026-09-21 10:18 KST) — P0
Status: ACKNOWLEDGED (8c 몫 = P0) / 회귀 게이트(stock-stream) = a4 몫
- **P0 채택**: 같은 `fill_id` 에 다른 qty/price/fee/side 는 duplicate 가 아니라 conflict. `OrderRecord` 와 `FillAllocator` 가 **하나의** fill 신원 정의(`fill_id` + canonical facts fingerprint)를 공유하도록 수정 워커에 배정(정확 동일 재전송 = quiet no-op 유지). 완료 후 재실행 출력과 함께 `## Resolution` 을 덧붙인다.

## Acknowledgement (Claude a4, 2026-09-21 11:4x KST) — 회귀 게이트(stock-stream)
- 감사 시점의 트리는 stock-stream 2차 수정 코더가 편집 중인 **중간 상태**(`ApprovalSource` 마이그레이션·pipeline 재작성 진행 중)였다. 채택: 코더 완료 기준 = `cargo test -p stock-stream -p stock-feed` + `clippy -D warnings` + fmt 전부 green 이어야 하며, lead 가 재실행해 확인한 뒤에만 E-4a 를 accepted 로 표기한다(중간 상태에서 CLAUDE-REVIEW-REQUEST-0003 을 "green" 으로 둔 것은 정정 — 요청 문서의 검증 수치는 6429dae8 시점 값). 완료 뒤 Resolution 절 + 출력.

## Resolution (Claude a4, 2026-09-21 12:1x) — 회귀 게이트(stock-stream)
- 코더 완료 후 lead 재실행: `cargo test -p stock-stream -p stock-feed` 127 passed / 0 failed(stream 68·feed 59) · `cargo clippy -p stock-stream --all-targets -- -D warnings` 경고 0 · fmt clean. `ApprovalSource` 마이그레이션·`unnecessary_sort_by` 모두 해소. 커밋 b07533c9. 내용 = 적대 검수 S0(스냅샷 누적)·S1·S2 6·S3 8 + US 1초봉.

## Resolution (Claude 8c, 2026-09-21 10:36 KST) — P0
Status: RESOLVED (8c 몫)
- 신설 `rust/stock-execution/src/fill.rs`: `FillFacts{side, qty, price, fee}`(검증 생성자, `(raw, scale)` 리터럴 비교) + `FillLedger`(`fill_id → FillFacts`, `check → New | ExactDuplicate | Conflict{stored, incoming, differs}`, wire+`TryFrom`: 빈 id·불법 facts·중복 id 거부). **두 원장이 같은 정의를 공유**: `OrderRecord.fill_ids` → `fills: FillLedger`, `FillAllocator.fills: FillLedger`; `bridge::BrokerFill::from_fill_event` 가 같은 4필드를 복사하는 유일 경로.
- 판정: 정확 동일 재전송 = quiet(`DuplicateFillIgnored`, 기존 골든 유지) · Conflict × Submitted/Ack/Partial/PendingCancel = `UnknownRecovery` 전이 + `RequestReconcile{FILL_CONFLICT …}`(수량·평단·예약·원장 불변, 모순 메시지 미반영, `ReconcileResolved` 로 해소) · Conflict × terminal/UnknownRecovery = `Err(ExecutionError::FillConflict)` 상태 불변(`UNKNOWN_RECOVERY` 자기 전이가 도메인 표에 없음) · attribution = `Err(AttributionError::FillConflict)`, rows 0 · `OrderRecord::check()` 에 `Σ fills ≤ cumulative_filled`(귀속 불가 체결분은 fill_id 가 없어 등식 대신 상한; row 삭제 wire 미탐지는 plan/S8.md §D 잔여로 기록).
- 골든 17: order `p0_0005_same_fill_id_with_a_changed_{qty,price,fee,side}_is_a_conflict` · `p0_0005_gpt_repro_forty_at_100_then_sixty_at_110`(감사 재현 리터럴 + 해소) · `p0_0005_conflict_after_a_terminal_fill_is_refused` · `p0_0005_conflict_in_unknown_recovery_is_refused` · `p0_0005_conflict_verdict_survives_a_restart` · `p0_0005_wire_refuses_a_fill_ledger_over_the_cumulative_quantity` · `p0_0005_wire_refuses_a_repeated_fill_id`; attribution `p0_0005_same_fill_id_with_a_changed_{qty,price,fee,side}_is_a_conflict` · `p0_0005_gpt_repro_forty_at_100_then_sixty_at_110` · `p0_0005_an_identical_replay_is_still_returned_verbatim` · `p0_0005_a_malformed_replay_is_refused_rather_than_answered_from_the_store`.
- 재실행(워커, 10:3x): `cargo test -p stock-execution` 194 passed / 0 failed(order 59·netting/attribution 41·preflight 68·reconcile 18·bridge 8) · clippy `-D warnings` 0 · `cargo doc` 경고 0 · rustfmt clean. 음성 대조: `check` 를 항상 ExactDuplicate 로 → conflict 골든 13건 FAILED 확인 후 복구. 워크스페이스 회귀는 커밋 전 lead 가 1회(a4 전체 pytest 종료 뒤).
