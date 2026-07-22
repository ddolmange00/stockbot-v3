# Shadow Accuracy, Resilience, Observability, and Delivery Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `test-driven-development`, `systematic-debugging`, and `verification-before-completion` task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Do not commit, activate launchd, change env, or restart the production runner without representative approval.

**Goal:** Make Shadow fills and scenario state truthful, recover the process and scanner through bounded failure handling, measure stability without rewarding downtime, and durably prove result delivery.

**Architecture:** The work is split into four independently verifiable slices. Scenario state separates submit intent from confirmed fill; recovery is driven by an atomic active-runtime manifest and durable bounded watchdog; stability uses session-denominator checkpoints rather than observed-tick denominators; delivery records enqueue and terminal send outcomes with idempotent message IDs.

**Tech Stack:** Python 3.11, pytest, dataclasses, atomic JSON/JSONL primitives, launchd repository contracts, Telegram/httpx adapter.

## Execution record (2026-07-21)

This table is the verified execution authority; the task bodies below preserve the original design intent.

| Slice | Status | Verified implementation / remaining boundary |
|---|---|---|
| Scenario submit vs fill | ✅ code+tests | `SUBMITTED_LEG1/2` is the durable pre-fill state. Confirmed Shadow position creation/live broker fill performs MANAGED handoff. Boot reconcile separates holdings from submitted orders. Legacy `ENTERED_*` remains read-compatible; separate `filled_legs` was not added because terminal MANAGED handoff is the confirmed-fill boundary. |
| Price-lock fill truth | ✅ code+tests | KIS session bands/depth parsed; upper BUY/lower SELL locks persist pending state; forced exits return executed=false while deferred; recovery SELL uses conservative price. Unknown legacy depth preserves prior behavior, but an exact known band with missing executable depth defers. |
| Scenario zone authority | ✅ code+tests | All setup pullbacks select the nearest intact level-map zone below price through one SSOT; live/Shadow consume identical zone high entry and zone low `support_floor`. 011070 regression is locked. Runtime restart remains owner-gated. |
| Runtime manifest | ✅ code+tests | Atomic generation, desired state, expected components, OS process-start identity and PID-reuse rejection. |
| External recovery | [~] code+tests | Manifest-aware watchdog, proven-dead-only restart, flock and durable 5/300 breaker implemented. Repository plist linted; installed LaunchAgent reload and controlled kill probe remain owner-gated. |
| Scanner recovery | ✅ code+tests | Critical scan top-level exceptions use bounded backoff and durable component HALTED state surfaced by watchdog. |
| Availability | [~] code+authority | Mode-partition raw stale/reconcile/order telemetry, conservative wall+monotonic rollup, coverage-complete session authority, and promotion-report consumption are implemented. KRX rule + KIS CTCA0903R authority now covers 2026-06-30..07-22, but current-process checkpoints are absent, so the operational verdict correctly remains INSUFFICIENT until restart and measured data. |
| Delivery | [~] code+tests | Background outcomes now carry stable ID/status/attempt/detail into runner, observe, and order partition receipts; watchdog incident dedup/receipts and digest per-attempt retry/SENT-ID dedup are implemented. Live Telegram probe remains owner-gated. |
| Full gates/docs | [~] verified with baseline failures | 12,024 tests collected; full run reached 100% with 2 skips and 0 failures after adding authority coverage and structured delivery outcome regressions. Changed-file Ruff, intake/prompt-drift, plist lint and diff-check pass. Repo-wide Ruff remains red on 7 pre-existing probe `noqa` directives; mypy remains a pre-existing red baseline (targeted dependency closure still reports hundreds of errors). |

---

## File structure

- Modify `trade/entry/scenario_queue.py`: add submitted-versus-filled scenario transitions.
- Modify `trade/infra/runtime/observe_loop.py`: confirm Shadow fills only after a position exists.
- Modify `trade/infra/runtime/order_loop.py`: confirm live fills only after broker/reconcile fill application.
- Modify `trade/infra/runtime/shadow_lifecycle.py`: consume current-session price-band truth and defer lock fills.
- Modify `trade/shared/contracts/feed_models.py` and `trade/observe/feed/kis_feed.py`: carry current-session upper/lower price bands and executable book state.
- Create `trade/infra/runtime/runtime_manifest.py`: atomic active-runtime authority.
- Create `trade/infra/runtime/runtime_watchdog.py`: manifest-aware bounded hard-death recovery.
- Modify `trade/infra/runner.py`: manifest lifecycle, critical-thread registry, scan alerts and progress.
- Create `trade/infra/runtime/availability.py`: checkpoint and conservative rollup contracts.
- Modify `trade/infra/runtime/heartbeat.py` and `observe_loop.py`: progress-pulse checkpoint emission.
- Create `trade/infra/delivery_receipt.py`: durable enqueue/sent/failed outcome ledger.
- Modify `surface/telegram/notifier.py`: terminal delivery callback and bounded retry.
- Modify `scripts/run_daily_digest.py`: stable message ID, terminal delivery verification, non-zero failure exit.
- Modify repository launchd plists only after tests; installation/activation remains owner-gated.
- Update `flow_V2/PLAN.md` and affected layer `plan.md`/`README.md` from verified evidence only.

### Task 1: Separate scenario submission from confirmed fill

**Files:**
- Modify: `trade/entry/scenario_queue.py`
- Modify: `trade/infra/runtime/observe_loop.py`
- Modify: `trade/infra/runtime/order_loop.py`
- Test: `tests/unit/test_scenario_queue.py`
- Test: `tests/unit/test_shadow_lifecycle.py`
- Test: `tests/unit/test_order_loop_entry.py`

- [x] **Step 1: Write failing state-machine tests**

Add tests proving `record_submit(..., LEG1)` persists a submit marker but does not produce `ENTERED_LEG1`, and `record_fill(..., LEG1)` is the only transition that produces `ENTERED_LEG1`.

```python
submitted, newly = store.record_submit(scenario_id, LEG1, now=now)
assert submitted.state is ScenarioState.SUBMITTED_LEG1
assert submitted.submitted_legs == (LEG1,)
assert submitted.filled_legs == ()

entered, newly_filled = store.record_fill(scenario_id, LEG1, now=now2)
assert newly_filled is True
assert entered.state is ScenarioState.ENTERED_LEG1
assert entered.filled_legs == (LEG1,)
```

- [x] **Step 2: Verify RED**

Run: `.venv/bin/python -m pytest -q tests/unit/test_scenario_queue.py -k 'record_submit or record_fill'`

Expected: FAIL because `SUBMITTED_LEG1`, `submitted_legs`, `filled_legs`, `record_submit`, and `record_fill` do not exist.

- [x] **Step 3: Implement the state contract (implemented as SUBMITTED → confirmed MANAGED handoff)**

Add `SUBMITTED_LEG1`/`SUBMITTED_LEG2`, durable `submitted_legs` and `filled_legs`, backward migration of legacy `fired_legs`, and legal transitions:

```text
TRIGGERED -> SUBMITTED_LEG1 -> ENTERED_LEG1
ENTERED_LEG1 -> SUBMITTED_LEG2 -> ENTERED_LEG2
SUBMITTED_* -> ABORTED only through explicit broker/reconcile rejection
```

`record_submit` remains the idempotent pre-submit gate. `record_fill` must require the matching submitted leg and be idempotent by leg.

- [x] **Step 4: Wire Shadow and live confirmation boundaries**

In Shadow, call `record_fill` only after the post-step position diff proves a new position. In live, call it only where deferred broker fills are applied and a position is constructed. Failed/unknown/resting orders must remain `SUBMITTED_*`.

- [x] **Step 5: Verify GREEN and regressions**

Run:

```bash
.venv/bin/python -m pytest -q tests/unit/test_scenario_queue.py
.venv/bin/python -m pytest -q tests/unit/test_shadow_lifecycle.py tests/unit/test_order_loop_entry.py
.venv/bin/ruff check trade/entry/scenario_queue.py trade/infra/runtime/observe_loop.py trade/infra/runtime/order_loop.py tests/unit/test_scenario_queue.py
```

Expected: all selected tests and Ruff pass.

### Task 2: Defer Shadow fills during upper/lower price locks

**Files:**
- Modify: `trade/shared/contracts/feed_models.py`
- Modify: `trade/observe/feed/kis_feed.py`
- Modify: `trade/infra/runtime/shadow_lifecycle.py`
- Test: `tests/unit/test_kis_feed.py`
- Test: `tests/unit/test_shadow_lifecycle.py`

- [x] **Step 1: Write failing parser and classifier tests**

Create fixtures with current-session `stck_mxpr`, `stck_llam`, `stck_sdpr` and empty executable opposite-side quantity. Prove zero residual quantity is distinct from unknown depth and classify `LOWER_LOCK`, `UPPER_LOCK`, `TRADABLE`, and `UNKNOWN` without changing lifecycle behavior.

- [x] **Step 2: Verify RED**

Run: `.venv/bin/python -m pytest -q tests/unit/test_kis_feed.py tests/unit/test_shadow_lifecycle.py -k 'price_band or limit_lock'`

Observed: collection failed because `PriceLimitState` and `classify_price_limit_state` did not exist.

- [x] **Step 3: Implement price-band plumbing and lock classifier**

Carry the three KIS price-band fields plus best executable-side quantity. Classify a lock only when price equals the applicable band and the executable opposite side is observed as zero; `None` remains unknown rather than zero.

- [x] **Step 4: Write failing Shadow lifecycle tests**

Prove a SELL at lower lock and BUY at upper lock remains pending and emits no fill. Prove unknown depth does not claim a fill or a confirmed lock, and prove the first tradable observation never improves the initially blocked price.

- [x] **Step 5: Implement durable deferred-fill state**

Persist the first blocked price and lock reason. On the first tradable observation, fill conservatively at the worse of the first blocked price and recovery price for the position side. Restore the deferred state after restart.

- [x] **Step 6: Verify GREEN and cost/MDD regressions**

Run the two focused files, trade journal tests, and Ruff on touched files.

### Task 3: Make scenario anchors use one level-zone authority

**Files:**
- Modify: `trade/strategy/trade_plan.py`
- Modify: `trade/entry/watch/watcher.py`
- Test: `tests/unit/test_trade_plan.py`
- Test: `tests/unit/test_watcher.py`
- Test: `tests/unit/test_shadow_lifecycle.py`
- Test: `tests/unit/test_order_loop_entry.py`

- [ ] **Step 1: Write the 011070 regression and parity tests**

Prove a nearby `ma_support` zone wins over a remote raw support line. Preserve the already verified live/Shadow sizing-parameter parity.

- [ ] **Step 2: Verify RED**

Run focused tests and confirm failure is the current verbatim single-line selection.

- [ ] **Step 3: Implement one zone-selection function**

Build candidate support zones from finite support materials below current price, merge nearby levels using the existing level-zone tolerance, reject unreachable zones through the existing reachability veto, and return `(anchor, zone_lo, zone_hi, provenance)` from one pure function consumed by trade-plan and watcher. Do not add a second sizing-parameter loader: `load_sizing_params` is already shared by live and Shadow.

- [ ] **Step 4: Verify GREEN and parity**

Run all four focused files and Ruff.

### Task 4: Add the active-runtime manifest

**Files:**
- Create: `trade/infra/runtime/runtime_manifest.py`
- Modify: `trade/infra/runner.py`
- Test: `tests/unit/test_runtime_manifest.py`
- Test: `tests/unit/test_runner.py`

- [x] **Step 1: Write failing atomic round-trip and stale-identity tests**

The manifest schema must include `mode`, `boot_id`, `pid`, `started_at_utc`, `desired_state`, `expected_loops`, `expected_threads`, and monotonically increasing `generation`. Tests cover corrupt JSON, PID reuse/start-time mismatch, old boot heartbeat, and clean operator stop.

- [x] **Step 2: Verify RED**

Run: `.venv/bin/python -m pytest -q tests/unit/test_runtime_manifest.py`

Expected: import failure for the new module.

- [x] **Step 3: Implement the atomic manifest and runner lifecycle**

Use `write_json`; write `desired_state=running` only after boot guards pass and component expectations are known. On clean exit write `stopped`; crashes/hard-death leave `running` so the external watchdog can distinguish them.

- [x] **Step 4: Verify GREEN**

Run manifest and runner tests plus Ruff.

### Task 5: Add manifest-aware bounded hard-death recovery

**Files:**
- Create: `trade/infra/runtime/runtime_watchdog.py`
- Modify: `scripts/launchd/com.stockbot.v3.heartbeat.plist`
- Test: `tests/unit/test_runtime_watchdog.py`
- Test: `tests/unit/test_launchd_plists.py`

- [x] **Step 1: Write failing decision and breaker tests**

Cover expected-running dead PID, absent/stale heartbeat for current boot, desired stopped no restart, max restarts within window, outside-window reset, concurrent invocation lock, and durable HALTED state.

- [x] **Step 2: Verify RED**

Run the new watchdog tests and confirm module import failure.

- [x] **Step 3: Implement recovery without launchd KeepAlive loops**

The one-shot watchdog owns recovery history and invokes an injected restart callable only after acquiring a process lock. It records attempts before restart, uses the existing alert sink, and refuses further attempts after the durable breaker trips. Plain `KeepAlive=true` is prohibited.

- [x] **Step 4: Update repository plist contract only**

Point the existing interval job at `runtime_watchdog`; do not install/bootstrap/kickstart during implementation. Keep `--env-file`, threshold, log paths, and interval explicit.

- [x] **Step 5: Verify GREEN and plist syntax**

Run the two test files and `plutil -lint` on the repository plist.

### Task 6: Detect and bound critical scanner-thread failure

**Files:**
- Modify: `trade/infra/runner.py`
- Modify: `trade/infra/runtime/runtime_manifest.py`
- Test: `tests/unit/test_runner.py`

- [x] **Step 1: Write failing injected-thread tests**

Prove scanner top-level death is detected while observe remains alive, produces a durable alert, restarts with bounded backoff, and eventually marks the component HALTED without duplicating completed-slot markers.

- [x] **Step 2: Verify RED**

Run focused runner tests and confirm the unmonitored daemon exits silently.

- [x] **Step 3: Implement a critical-component supervisor**

Retain all thread handles. Wrap critical targets with exception capture and component progress updates. The scanner is critical; surface/interpretation/watchlist/reintake report degradation but do not stop trading. Repeated scanner failure uses a component breaker and is reflected in the manifest.

- [x] **Step 4: Verify GREEN**

Run runner, supervisor, manifest, and heartbeat tests plus Ruff.

### Task 7: Persist conservative availability checkpoints and rollups

**Files:**
- Create: `trade/infra/runtime/availability.py`
- Modify: `trade/infra/runtime/heartbeat.py`
- Modify: `trade/infra/runtime/observe_loop.py`
- Modify: `trade/learn/measurement/promotion_report.py`
- Test: `tests/unit/test_availability.py`
- Test: `tests/unit/test_promotion_report.py`

- [x] **Step 1: Write failing interval-accounting tests**

Cover same-boot sequential GOOD intervals, gaps over the threshold, boot changes, missing/NaN/future stale age, UNKNOWN reconcile, verified Shadow no-order neutrality, absent first/last session time, and denominator unknown.

- [x] **Step 2: Verify RED**

Run the availability tests and confirm the module is absent.

- [x] **Step 3: Implement checkpoints and rollup**

Append `availability-YYYY-MM-DD.jsonl` at progress-pulse cadence with raw inputs and derived tri-state. Compute denominator only from an explicit KRX session interval. Count only consecutive same-boot, `seq+1`, bounded-delta GOOD segments; everything else is unavailable.

- [x] **Step 4: Feed the promotion report honestly**

Emit `PASS|FAIL|INSUFFICIENT`; missing session authority or missing checkpoints must never become PASS.

- [x] **Step 5: Verify GREEN**

Run availability/promotion tests and focused observe heartbeat tests plus Ruff.

### Task 8: Durably prove digest and Telegram delivery

**Files:**
- Create: `trade/infra/delivery_receipt.py`
- Modify: `surface/telegram/notifier.py`
- Modify: `scripts/run_daily_digest.py`
- Test: `tests/unit/test_delivery_receipt.py`
- Test: `tests/unit/test_telegram_notifier.py`
- Test: `tests/unit/test_daily_digest.py`

- [x] **Step 1: Write failing outcome tests**

Use a stable `message_id` derived from channel/report/date/content hash. Cover enqueue, HTTP success, HTTP rejection, exception, retry success, duplicate success suppression, disabled channel, flush timeout, and process rerun after prior success.

- [x] **Step 2: Verify RED**

Run the three focused files and confirm the current background notifier cannot report terminal outcomes and digest returns 0 after failed delivery.

- [x] **Step 3: Implement terminal outcome callbacks and receipts**

`BackgroundNotifier.send` returns an enqueue result only; terminal delivery is reported through a callback carrying `message_id`, `sent`, attempt, status/error class, and timestamp. Append receipt attempts durably; mark success only after Telegram returns success. Retry is bounded and successful IDs are deduplicated.

- [x] **Step 4: Make digest exit status truthful**

Stdout-only remains exit 0. Configured Telegram delivery returns 0 only after a durable success receipt, and non-zero after disabled/rejected/timeout/failed delivery. No token or URL is persisted.

- [x] **Step 5: Verify GREEN**

Run the three focused files and Ruff.

### Task 9: Full verification and authority synchronization

**Files:**
- Modify: `flow_V2/PLAN.md`
- Modify: `flow_V2/entry/plan.md`, `flow_V2/entry/README.md`
- Modify: `flow_V2/infra/plan.md`, `flow_V2/infra/README.md`
- Modify: `flow_V2/surface/plan.md`, `flow_V2/surface/README.md`
- Modify: `flow_V2/learn/plan.md`, `flow_V2/learn/README.md`

- [x] **Step 1: Run focused gates for every task**

Re-run every command listed above and preserve exact counts/output.

- [x] **Step 2: Run repository gates (failures retained in execution record)**

```bash
.venv/bin/python -m pytest -q
.venv/bin/ruff check .
.venv/bin/mypy trade us_trade surface dashboard
.venv/bin/python scripts/aibrain/validate_state.py
.venv/bin/python scripts/aibrain/manifest.py --verify
.venv/bin/python scripts/aibrain/intake_index.py --check
.venv/bin/python scripts/aibrain/prompt_drift_audit.py
git diff --check
```

- [ ] **Step 3: Perform owner-gated operational probes**

Only after representative approval: install/reload the changed LaunchAgent, reproduce a controlled subprocess kill, verify bounded restart and HALT, run a non-secret Telegram delivery probe, and verify durable receipts. Never submit orders or enable trading.

- [x] **Step 4: Synchronize documents from evidence**

Mark only fully verified SH items complete. Preserve unresolved owner-gated probes as `[~]`, remove stale heartbeat/provider/net statements, and update README implementation facts.

## Self-review

- Spec coverage: Tasks 1-3 cover fill/scenario accuracy; 4-6 cover process/scanner recovery; 7 covers stability measurement; 8 covers delivery verification; 9 covers full gates and operational evidence.
- Placeholder scan: no TBD/TODO/unspecified implementation step remains.
- Type consistency: scenario submit/fill types, manifest identity, availability tri-state, and delivery receipt IDs have one named owner each.
- Safety boundary: no production order, env write, launchd activation, restart, commit, push, or user-data deletion is authorized by this plan.
