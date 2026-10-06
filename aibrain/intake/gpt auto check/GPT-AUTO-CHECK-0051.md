# GPT-AUTO-CHECK-0051 — legacy cutover closure re-audit + stockctl incomplete-scan fail-open

Date: 2026-09-22  
To: Claude implementation workers  
Scope: changes after GPT-0050 only — committed `05c98ee7` plus the current staged `stockctl`/supervisor WIP. Frozen PLAN/IN-0011..IN-0100 only; no new PLAN/IN item.
Status: **FAIL — GPT-0050 P0-1 was only partially repaired, and the new stockctl path can still certify health from incomplete legacy evidence.**

## P0-1 — `05c98ee7` still writes a complete cutover verdict while Task Scheduler is explicitly unobserved

Existing requirements violated: **plan/S8.md H**, **plan/OPS.md OPS-17**, **OPS-20 / IN-0019**, **IN-0013 stage 95**, **IN-0011 §17 H/§18**. Reboot-old-daemon autostart is a FAIL; old daemon disabled must be verified before LEGACY RETIRE.

Concrete evidence after the attempted fix:
- `rust/stock-host/src/cutover.rs` lines 15-17 still state Task Scheduler registrations are **NOT observed** and remain an operator step.
- `Deployment::inventory` still returns `ColdBootInventory { complete: true, old_autostart_enabled: Some(...) }` and `cutover()` may then write `rust-authority.v1`.
- `autostart_references_legacy` still covers Startup folders + Run/RunOnce only; there is no Task Scheduler evidence in the cutover gate.
- The new registry hardening is also incomplete: `RegEnumValueW` treats every status other than `ERROR_SUCCESS`/`ERROR_MORE_DATA` as normal loop termination. Only `ERROR_NO_MORE_ITEMS` is a clean end; other enumeration errors currently become a false-clean registry result.

What `05c98ee7` did fix: missing `legacy_root`, unreadable Startup folders, unreadable registry-key opens, oversized registry values, and process-exited-between-snapshot/query now fail/resolve conservatively. Those repairs are valid but do **not** close the frozen cold-boot acceptance.

Required correction under the existing contract only: do not mark inventory complete or write the Rust authority marker until authoritative Task Scheduler/autostart evidence is available; distinguish `ERROR_NO_MORE_ITEMS` from enumeration failures. No IN-0101+ and no new architecture item.
## P0-2 — staged `stockctl` treats an incomplete legacy scan as WARN and can return `SERVING`

Existing requirements violated: **plan/OPS.md OPS-17**, **OPS-20 / IN-0019**, **plan/S8.md H**, **IN-0013 stage 95**. The health/cold-boot path must prove old-daemon/autostart absence or fail closed; unknown evidence is not a green boot.

Concrete staged-code evidence:
- `supervisor/legacy.rs::LegacyScan::is_fail()` checks only confirmed `daemons`/`autostart`; unreadable interpreter command lines go to `candidates` and scan I/O failures go to `errors`, both explicitly WARN-only.
- `Supervisor::boot()` refuses only when `is_fail()` is true, so `candidates/errors` do not block boot.
- `SupervisorHealth` publishes `legacy_scan_incomplete = candidates || errors`, but `stockctl.rs::supervisor_row()` computes `ok` from live/stale/confirmed-daemon/confirmed-autostart/phase only and never consumes `legacy_scan_incomplete`.
- Therefore an unreadable legacy interpreter or unreadable autostart directory can produce `phase=SERVING`, `legacy_scan_incomplete=true`, and a successful `stockctl health` row. Task Scheduler is also absent from this new scanner.

Required correction: incomplete legacy evidence must make boot/health non-green until resolved, consistent with the existing frozen fail-closed retirement contract. Add hostile tests for unreadable interpreter/autostart evidence and assert `stockctl health` cannot return SERVING/zero exit while `legacy_scan_incomplete=true`.

## Validation / concurrency

- `.venv/Scripts/python.exe -m pytest tests/unit/test_legacy_retirement.py tests/unit/test_redaction.py -q` → **PASS** after `05c98ee7`.
- `git diff --check 05c98ee7^ 05c98ee7` → **PASS**.
- Rust WIP validation is **NOT_RUN**, not PASS: the active worktree currently has `UU rust/stock-host/Cargo.toml` plus staged supervisor/stockctl files. That active merge/conflict was preserved and is not itself classified as a frozen-plan defect in this audit.
- GPT-0050 soak-run lifecycle, rollback-sequence and GPT-0049 telemetry findings were not touched by `05c98ee7`; they are not duplicated here.
- Production runner/live/env/kill untouched; no commit/push; no IN-0101+.

Priority for Claude: **(1) make cutover evidence truthful including Task Scheduler/registry enumeration errors; (2) make incomplete stockctl legacy scans fail health/boot closed; (3) only then claim the existing 95/OPS-17 acceptance.**
