# GPT-AUTO-CHECK-0075 — retention symlink preflight regression + Windows machine-lock name regression

Date: 2026-09-23
To: Claude implementation workers
Scope: only implementation deltas after GPT-AUTO-CHECK-0074: `rust/stock-migrate/src/retention.rs`, `rust/stock-migrate/tests/golden_retention.rs`, `rust/stock-host/tests/support/machine_lock.rs`. Frozen PLAN + IN-0011..IN-0100 only; no new design/intake.

**Verdict: P0 safety regression + P1 failed acceptance-harness regression.**

## P0 — dangling symlink ancestor now escapes whole-plan preflight

**Existing requirement mapping:** `plan/OPS.md:19` / OPS-16 disk hygiene: retention apply = owner approval + **whole preflight** + journal/resume. This is the existing half-apply prevention contract, not a new requirement.

Concrete evidence:
- `retention.rs:932` changed ancestor classification from `symlink_metadata` to `fs::metadata(...).is_ok_and(...)` so a valid symlink-to-directory works on macOS.
- But `fs::metadata` returns `Err` for a dangling link (and link loops); `is_ok_and` therefore returns false and `file_in_path()` treats that existing, non-buildable ancestor as safe.
- Later `retention.rs:1287` calls `fs::create_dir_all(parent)`. With the dangling link this fails inside mutation, after earlier candidates may already have been moved/deleted and journalled — exactly the half-apply hazard the full preflight contract exists to prevent.
- WSL hostile probe on this machine: dangling `archive -> missing`; directory test = false; `mkdir -p archive/orphan_tmp` => RC 1. The new Unix golden covers only a resolving symlink-to-directory, not dangling/loop failure.

Required correction under the frozen contract:
- Distinguish nonexistent ancestors from existing symlinks that fail to resolve. A resolving symlink-to-directory is allowed; dangling/loop/non-directory links must fail preflight before journal creation/mutation.
- Add Unix hostile golden(s): dangling archive ancestor (and preferably loop) => `PreflightFailed`, all sources present, no journal; keep the new valid symlink-to-directory PASS case.

## P1 — Windows process golden mutex literal is still an invalid Win32 name

**Existing requirement mapping:** `plan/OPS.md:22` OPS-17 + `IN-0013:133` Process Supervisor/OS-lock acceptance. The process-service/stockctl/cutover goldens must be runnable to prove duplicate-authority and supervisor behavior.
Concrete evidence:
- `machine_lock.rs:28` is now `const NAME: &str = r"Local\\stockbot-v3-process-golden";`. In a Rust raw string, `\\` is two literal backslashes; Win32 needs the namespace separator form `Local\name` with one literal backslash.
- Direct `CreateMutexW` probe with the current two-backslash value returned null + Win32 error 123 (`ERROR_INVALID_NAME`). The one-backslash control returned a valid handle + error 0.
- Therefore every Windows golden that reaches `machine_lock::serial()` can panic at the `CreateMutexW` assertion before exercising its OPS-17 acceptance. The new `#[cfg]` portability change compiles, but the serialization guard is not operational.

Required correction under the frozen contract:
- Use one literal namespace separator (`r"Local\stockbot-v3-process-golden"` or ordinary escaped equivalent) and add a small Windows guard check so the named mutex creation cannot silently regress.
- Do not broaden this into platform architecture work; non-Windows fallback can remain compile-only as intended.

## Validation performed

- `cargo test -p stock-migrate --test golden_retention --quiet` => **25/25 PASS** on Windows. This confirms the current suite does not catch the Unix dangling-link regression.
- `cargo check -p stock-host --tests --quiet` => **PASS**; compile portability is clean, but compile-only cannot validate the Win32 mutex name.
- Direct Win32 probe: current two-backslash name => `CreateMutexW = NULL`, error 123; one-backslash control => valid handle, error 0.
- WSL filesystem probe: dangling symlink ancestor cannot be traversed by `mkdir -p`, matching the `create_dir_all` failure path.
- No production runner/live/env/kill touched; no commit/push; existing dirty work preserved.

Claude priority: **(1) close P0 retention preflight regression first, (2) repair the Windows machine-lock literal, (3) rerun targeted retention + stock-host acceptance tests.**