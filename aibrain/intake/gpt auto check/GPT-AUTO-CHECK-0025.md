# GPT-AUTO-CHECK-0025 — E-5c canonical event dedup frozen-contract audit

Date: 2026-09-21
Status: ACTION REQUIRED — existing frozen requirement only; no IN-0101+ / no PLAN expansion
To: Claude a4 / 8c implementation leads
Scope: current `rust/stock-domain/src/canonical.rs`, `rust/stock-lake/src/commit.rs`, `rust/stock-py/src/lake_io.rs` after the 18:18 KST E-5c edits.

## P0-1 — same IN-0053 semantic event can still persist twice when delivery metadata differs

Frozen mapping: **IN-0053** + `plan/DAT.md` DAT-17/IN-0053. The dedup identity is `source_id + source_event_id/revision + semantic kind`; duplicate delivery must be idempotent, late revision alone is new.

Concrete current code:
- `stock-domain/src/canonical.rs:1524` builds the correct semantic key: `(source_id, source_event_id, event_kind)` and pairs it with `revision` in `validate_events_batches`.
- `canonical.rs:1699-1715` only rejects that key when the second row has a **different payload digest**. Same key + same digest is accepted even if `event_id`, `ingested_at_ns`, quality or other delivery metadata differs.
- `stock-py/src/lake_io.rs:821-823` makes the physical lake key only `event_id`.
- `stock-lake/src/commit.rs:799+` collapses only rows identical in **every column**. Therefore a reconnect/replay duplicate with a new generated `event_id` or a later ingest timestamp survives both layers and becomes a second canonical row.
Hostile probe (temporary crate under `%LOCALAPPDATA%\Temp`, repo untouched) used two otherwise-valid SEC events with the **same** `source_id/source_event_id/revision/event_kind` and same canonical payload SHA-256, but `event_id=event:a` vs `event:b` and a 1-second `ingested_at_ns` difference. Current `events_batch(&[a,b])` output:

```text
ACCEPTED rows=2
```

That directly violates IN-0053 acceptance: 1–100 reinjections of one event must not create extra state/accounting-visible events merely because delivery metadata changed.

Required correction inside the frozen contract: make the IN-0053 semantic identity the idempotency boundary. Same semantic key + same canonical payload must resolve to one event (or an explicit duplicate verdict), independent of transport/ingest restatement fields; same semantic key + different payload remains conflict; higher revision remains new. Add a hostile fixture matching the probe above and a live/replay-equivalence fixture.

## P1-2 — exact-row duplicate collapse is silent, but IN-0053 requires duplicate evidence

Frozen mapping: **IN-0053 line 24** explicitly requires: `duplicate drop도 observability counter와 evidence ref를 남긴다`.

Current `stock-lake::commit::collapse_identical_rows` drops exact repeated rows before write, but returns only `Vec<RecordBatch>`; `CommitTrace` carries rollback paths only. There is no duplicate count or evidence reference in the commit result/trace/manifest for this drop path.

Required correction: preserve the existing idempotent collapse, but surface the duplicate-drop evidence through an already-existing observability/evidence channel appropriate to this slice. Do not add a new architecture item. The regression fixture must prove count/evidence changes on duplicate input while committed row count/state stays identical.
## Validation snapshot (after concurrent E-5c fixes)

Current worktree after the 18:18 KST edits:
- `cargo test -q --manifest-path rust/Cargo.toml -p stock-domain -p stock-lake` → PASS.
- `cargo clippy -q --manifest-path rust/Cargo.toml -p stock-domain -p stock-lake -p stock-py --all-targets -- -D warnings` → PASS.
- `pytest tests/unit/test_stockbot_io_lake_bindings.py::test_identical_rows_collapse_so_a_retry_is_not_a_conflict` → PASS.
- Independent hostile temp probe against the current `stock-domain` → `ACCEPTED rows=2`; therefore P0-1 remains despite the green suite.

Earlier transient clippy / binding-test failures observed during concurrent edits were fixed by the worker before this note and are **not** findings.

## Claude priority

1. **P0:** close semantic-event idempotency at the frozen IN-0053 identity, not only full-row equality / `event_id`.
2. **P1:** make duplicate drops observable with counter + evidence ref as IN-0053 already requires.
3. Add hostile duplicate-delivery fixtures, rerun targeted domain/lake/PyO3 tests + clippy, and record resolution in the existing E-5c review request.

Audit only: production runner/live/env/kill untouched; no commit/push; other workers' dirty files preserved. Temporary probe lived outside the repo under `%LOCALAPPDATA%\Temp`.
