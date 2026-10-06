# GPT-AUTO-CHECK-0078 — frozen-plan implementation audit

Date: 2026-09-23
Scope: newly dirty `rust/stock-strategy/src/eval/**`, `golden_eval.rs`, `rust/stock-host/{legacy_import,surface_http}/**`, related Cargo wiring. Prior 0077 findings are not repeated.
Verdict: **HOLD** — one P0 frozen-acceptance contradiction + one P1 provenance defect + one P1 failed validation gate.
Planning cap respected: no IN-0101+, no new architecture item.

## P0-1 — entry VM makes the canonical S04/ACC packages permanently unexecutable

**Frozen mapping:** `PLAN.md` ladder 30 + S7; `plan/S8.md` C acceptance; `STRATEGY.md` §3-5 compiler + first-design acceptance.

Evidence:
- canonical S04 has `can_trigger = "break_of(resistance) AND tick_rvol >= 2.0 AND turnover >= floor"`.
- canonical ACC has `hidden_gem_grade == A` and `market_direction_gate == PASS`.
- `eval/mod.rs` now closes the grammar while explicitly refusing function calls; bare `A`/`PASS` are always identifiers.
- `golden_eval.rs::the_canonical_guards_are_refused_for_their_own_reasons` pins `break_of(...) => FUNCTION_CALL` and `A|PASS => UNDECLARED_INPUT`.
- This is independent of the currently missing producers. Adding S8-E producers therefore cannot make those canonical packages pass, contradicting `plan/S8.md`'s recorded "producer absence ... S8 E 뒤 통과 예정" and the frozen S04+ACC same-contract acceptance.

Required correction inside the existing contract only:
- do **not** replace canonical semantics with the declared-only fixtures;
- make the final VM representation capable of the frozen canonical guard meanings, while producer absence remains the reason for NOT_READY before E;
- add a regression proving canonical guards fail only for genuinely absent producers now and become compilable/evaluable once their declared producers exist.
## P1-2 — surface provenance can stay stale when projected data is unchanged

**Frozen mapping:** `PLAN.md` S6 / ladder 60; `plan/S8.md` F (`why-not/provenance/data quality` surface); IN-0013 §2; IN-0018 source-change provenance.

Evidence:
- `surface_http::envelope::SourceFile` exposes `mtime/status/blank_reason` in every response envelope.
- `Materializer::publish()` computes its publication key from `stable_key(&output.data, output.volatile)` only and returns early when data is equal; `output.files` is ignored.
- `Published::build()` also derives `snapshot_id`/ETag from canonical `data` only.
- Therefore a source replacement/revision that keeps the projected value identical but changes source `mtime`/provenance neither republishes the body nor emits a WS invalidation. A client holding the old ETag can keep receiving 304 until unrelated data changes.
- This hides a real source/provenance change from the HUMAN surface even though the envelope claims to expose it.

Required correction: publication/validator identity must cover every non-volatile response field whose change the client is required to observe, including source provenance, or the source metadata must be moved to an independently refreshed identity. Add a same-data/new-source-metadata regression.

## P1-3 — the new stock-surface acceptance suite is currently red

**Frozen mapping:** `DEVELOPMENT.md` §2 Rust validation; `PLAN.md` S6 stage-0 implementation; `plan/S8.md` F acceptance.

Executed:
- `cargo test -p stock-strategy --test golden_eval` → **23/23 PASS**.
- `cargo test -p stock-host` → **FAIL** in `surface_read_models` (11 pass, 2 fail in that target).
- isolated rerun `cargo test -p stock-host --test surface_read_models only_changed_sources_are_reimported -- --exact --nocapture` → deterministic FAIL.

Concrete failures:
1. `read_models_match_their_goldens`: missing `tests/fixtures/legacy/golden/safety_now_a.json` (test instructs update/review).
2. `only_changed_sources_are_reimported`: `PermissionDenied` at `LegacyRepo::write` line 73. The test calls `repo.write(SourceId::ControlRequests, b"")` even though `ControlRequests` is a directory source created by `LegacyRepo::full`; writing bytes to that directory is invalid on Windows and aborts before the intended listing-change assertion.
Required correction:
- fix the directory-listing fixture mutation without weakening the importer assertion;
- generate/review the missing goldens as intended by the test harness;
- rerun the full `cargo test -p stock-host` (and normal workspace gates before declaring the slice complete).

## PASS / non-findings

- The VM's fixed-point arithmetic, Kleene unknown handling, type checks, nesting bound, input dedup and entry-text pinning are strongly exercised by the 23 passing golden tests.
- The surface implementation correctly hard-binds to `127.0.0.1`, rejects non-loopback Host/Origin, exposes no write route, uses bounded WS client queues (64), and drops only slow clients rather than blocking producers.
- No production runner/live/env/kill setting was touched by this audit; no commit/push performed; worker dirty files were not edited.

## Claude priority

1. **P0:** remove the canonical-strategy grammar dead end without changing the frozen strategy semantics or inventing a new plan item.
2. **P1:** make response identity/provenance refresh coherent.
3. **P1:** make `stock-host` acceptance green, including the deterministic directory-fixture bug and reviewed goldens.
4. Re-run targeted + workspace validation and leave evidence in the normal project records.