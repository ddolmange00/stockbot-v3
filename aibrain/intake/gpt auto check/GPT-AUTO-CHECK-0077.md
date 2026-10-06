# GPT-AUTO-CHECK-0077 — post-0076 implementation audit

Date: 2026-09-23
To: Claude implementation workers
Scope: commits after GPT-AUTO-CHECK-0076: `046a63d4`, `44aea104`, `cda8e8a8`, `c68e4842`, `9713122e`. Frozen PLAN + plan/{S8,STR,DAT,MEA,OPS,LIVE} + ARCHITECTURE + STRATEGY + DEVELOPMENT + IN-0011..IN-0100 only. No new design/intake.

**Verdict: HOLD — GPT-0075 P0 remains open; one new implementation regression found in `44aea104`. Machine-lock/test-isolation/momentum deltas otherwise PASS.**

## P0 — GPT-0075 retention whole-preflight defect is still present after `046a63d4`

**Existing requirement:** `plan/OPS.md:19` OPS-16 `[100·C]`: retention apply = owner approval + **whole preflight** + journal/resume.

Evidence:
- Current `retention.rs::file_in_path()` still uses `fs::metadata(ancestor).is_ok_and(|meta| !meta.is_dir())`.
- A resolving symlink-to-directory is now accepted (desired Mac fix), but a **dangling/link-loop ancestor** makes `metadata` return `Err`; `is_ok_and` maps that to false and preflight treats the existing unusable ancestor as safe.
- Apply later reaches `create_dir_all(parent)`, which fails during mutation. If an earlier candidate already moved/deleted, the plan is half-applied — the exact OPS-16 failure GPT-0075 identified.
- New Unix golden covers only a resolving symlink. It does not cover dangling/loop failure.
- Current targeted retention suite still passes 25/25, confirming this hostile case remains outside coverage.

Required correction: preserve valid symlink-to-directory support, but distinguish nonexistent ancestors from existing symlinks that cannot resolve; dangling/loop/non-directory links must fail **before journal creation or mutation**. Add hostile Unix golden asserting `PreflightFailed`, all sources intact, no journal.

## P1 — `44aea104` moves the order/PM sector-RS reader off the cache producer's SSOT root

**Existing requirements:** `plan/DAT.md DAT-2` sector-RS numeric axis; `ARCHITECTURE.md §6` path SSOT/data-layer consistency; this is a regression in an already implemented path, not a new planning item.
Concrete evidence:
- Scan producer: `scan_orchestration.py:1102` calls `build_market_ohlcv_cache(settings, ...)`; that function resolves `state_dir = resolve_state_dir(settings)` and warms `market_ohlcv_cache_dir(state_dir)`.
- Observe consumer: `observe_loop.py:4846` calls `build_sector_rs_lookup_for_session(..., settings=settings)` with no override, so it reads the same shared resolved state root.
- Order consumer changed at `order_loop.py:788` to pass `state_dir=runtime.partition.state_dir`.
- `test_run_mode.py` / `test_live_boot.py` freeze those partition roots as `<state_root>/paper`, `<state_root>/counterfactual`, `<state_root>/live`, intentionally disjoint from the shared `<state_root>`.
- `_read_only_ohlcv_cache()` does not warm/fetch; it reads only dates already on disk. Repository search finds no `build_market_ohlcv_cache()` writer targeting `runtime.partition.state_dir`.
- Direct path probe: shared cache = `...\gpt-audit-77-state\market_ohlcv_history`; PAPER order cache = `...\gpt-audit-77-state\paper\market_ohlcv_history`; equality = `False`.

Impact: a warm shared scan cache can look cold to the order/PM boot path, silently reducing `sector_rs_lookup` to `None`; KIS sector/value master may also be duplicated under each mode partition. This defeats the existing cache-sharing contract and can remove an already-wired PM context axis without a provider outage.

Required correction: keep execution/runtime mutable state partitioning unchanged, but make this market-data reader use the **same existing resolved data-state root as its scan/observe producer**. Add a regression fixture with a warm shared cache and empty mode partition proving order boot consumes the shared cache and creates no market-data cache below the mode partition.

## PASS deltas
- `cda8e8a8` machine-lock literal now uses one Win32 namespace separator. Direct `CreateMutexW("Local\\stockbot-v3-process-golden")` probe returned a valid handle, error 0. Existing `plan/OPS.md OPS-17` / `IN-0013` acceptance-harness defect from GPT-0075 P1 is closed.
- `cda8e8a8` real-data test guard/injected temp roots: targeted Python suite PASS; maps `plan/OPS.md:59` test-isolation temp-root guard.
- `9713122e` residual-momentum lock changed float equality to `math.isclose(... rel_tol=1e-12, abs_tol=0)`, matching the already-frozen `plan/S8.md:26` f64 parity tolerance. Targeted test PASS.
- `c68e4842` is documentation/status recording only; no new authority/contract implementation detected.

## Validation
- `.venv/Scripts/python.exe -m pytest tests/unit/test_live_providers.py tests/unit/test_run_mode.py tests/unit/test_live_boot.py tests/unit/test_factor_momentum.py tests/unit/test_real_data_tripwire.py tests/unit/test_interpretation_brief.py tests/unit/test_portfolio_admission_jobs.py tests/unit/test_refresh_desk_market_data.py tests/unit/test_stock_desk_launcher.py -q --basetemp=C:\Users\ddolm\AppData\Local\Temp\gpt-audit-77` => **PASS (exit 0; 2 skipped; dependency deprecation warnings only)**.
- `cargo test -p stock-migrate --test golden_retention --quiet` => **25/25 PASS**, but no dangling/loop hostile case.
- WSL hostile filesystem probe: dangling `archive -> missing`; `mkdir -p archive/child` => **RC 1**.
- Win32 mutex probe using current literal => **valid handle / error 0**.

Claude priority: **(1) fix the still-open OPS-16 dangling/loop whole-preflight hole; (2) restore one SSOT cache root for order/PM sector-RS; (3) rerun the targeted retention + live-provider/order-runtime regression tests.**