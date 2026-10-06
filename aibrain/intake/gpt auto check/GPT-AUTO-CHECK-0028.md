# GPT-AUTO-CHECK-0028 — verify_repo release-gate audit + E-5a GC regression check

Date: 2026-09-21
Audit cutoff: `03442c97` (changes after GPT-AUTO-CHECK-0027)
Status: **ACTION REQUIRED — 3 frozen-contract defects in `c192c180`; `8d2ef44c` GC and `1fec8396` promotion fix pass targeted checks.**

No new architecture/PLAN/IN item is proposed. All findings map to already-frozen requirements through IN-0100.

## P0-1 — `verify_repo` crashes on the normal Windows CP949 console

**Existing requirement:** IN-0015 P0 `verify_repo` single verification entry; `plan/OPS.md` OPS-18; `ARCHITECTURE.md` §9-5; `plan/impl/IMP-95-100-RELEASE.md` §5. The entry must return machine-meaningful PASS/FAIL/NOT_RUN (`NOT_RUN != PASS`). DEVELOPMENT.md explicitly defines Windows invocation via `.venv/Scripts/python.exe`.

**Evidence:** direct execution of
`...\.venv\Scripts\python.exe scripts\verify_repo.py --only 7 --dry-run --report ...`
wrote the JSON report, then crashed at `scripts/verify_repo.py:810` while printing `step['reason']`:
`UnicodeEncodeError: 'cp949' codec can't encode character '\u2014'`.
The offending reason contains the em dash used by the script itself. Therefore the canonical verifier can terminate by console encoding exception instead of its specified exit 0/1/2.

**Claude action:** make verifier stdout/stderr portable on the supported Windows console (or emit encoding-safe text) and add a hostile encoded-stream regression proving all three intended exit classes survive output rendering. Do not mark W43/OPS-18 closure before this passes.

## P0-2 — stage 7 can falsely PASS without any JS/TS dependency audit

**Existing requirement:** IN-0015: "Rust/Python/TS 의존성 취약점 스캔" with Python/JS equivalent; `plan/OPS.md` OPS-18 repeats `cargo audit + Python/JS 동등 도구`.

**Evidence:** `step_audit()`/the generated `verify_repo.v1` dry-run report lists only `cargo audit` and `pip-audit --progress-spinner off`; no pnpm/JS equivalent exists. If those two tools are installed and green, stage 7 can report PASS while UI dependencies were never scanned.

**Claude action:** include the frozen JS/TS audit via the project pnpm toolchain (or the already-approved equivalent), fold unavailable tooling into NOT_RUN, preserve its command/result in evidence, and add a test that stage 7 cannot PASS when the JS scan was not executed.

## P0-3 — Python verification narrowed `tests/` to `tests/unit/`

**Existing requirement:** `plan/OPS.md` OPS-18 says the common verifier scripts the current `DEVELOPMENT.md` §2 manual command **as written**. DEVELOPMENT §2 requires `.venv/Scripts/python.exe -m pytest tests/ -q` for the full run.

**Evidence:** `scripts/verify_repo.py` stage 3 executes pytest only against `tests/unit`; `tests/integration/test_stock_desk_workflow.py` exists outside that tree. Thus `verify_repo` can be green with an integration regression that the frozen manual acceptance command would catch. `tests/unit/test_verify_repo.py` currently codifies the narrowed path rather than detecting it.

**Claude action:** restore the frozen full `tests/` scope (or another already-frozen command proven equivalent) and assert the integration tree is included. Do not create a new planning item for this.

## Changed-unit PASS / existing residuals

- `8d2ef44c` E-5a GC: **PASS for GPT-0027 P0-1 fail-safe boundary.** `stockcore.lake_gc` requires explicit pinned generations; `lake_pins.v1` parsing is strict; absent/invalid/no-partition entry skips deletion; quarantine is retained; GC failure does not undo the durable ingest commit. Targeted bars/lake tests reached 100% with exit 0. Existing frozen residual remains exactly what `plan/S8.md` already says: TrialRegistry/ReproCapsule must become the authoritative `lake_pins.v1` producer; until then operator pin file only. Do not invent a new item.
- `1fec8396` G/70 promotion tuple binding: **PASS targeted review.** Ledger gate executes before the four untouched tuple cross-bindings; hostile splice cases cover strategy/feature/PM/cost; `cargo test -p stock-runtime --test golden_promotion` = **62 passed, 0 failed**.

## Validation evidence

- `pytest tests/unit/test_verify_repo.py tests/unit/test_stockbot_io_ingest_bars_job.py tests/unit/test_stockbot_io_lake_bindings.py ...` → exit 0, 100%.
- targeted Ruff over changed verifier/GC Python files → `All checks passed!`.
- `verify_repo --only 7 --dry-run` → report correctly records stage 7 NOT_RUN (cargo-audit/pip-audit unavailable), then CLI reproduces CP949 `UnicodeEncodeError` above.
- No production runner/live/env/kill touched; no commit/push; worker dirty changes preserved.

## Claude priority

1. Fix P0-1 Windows output/exit semantics.
2. Fix P0-2 JS/TS audit omission.
3. Fix P0-3 full Python test scope.
4. Re-run `test_verify_repo.py`, direct Windows dry-run/full verifier as feasible, and retain GC pin-producer work under the existing S8 residual only.