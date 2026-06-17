# Trading System Mode Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace env-driven order enablement with one explicit trading system mode whose default is shadow recording and whose paper execution path is opt-in.

**Architecture:** Keep KIS credentials and fixed numeric risk settings in env, but remove env as the authority for order capability. `order_loop` owns a `TradingSystemMode`: `shadow_record` builds the full read/evaluation stack but no `KisOrderClient`; `paper_execution` is the only mode that constructs a broker order client.

**Tech Stack:** Python 3.11, pytest, KIS paper REST adapter, launchd plist.

---

### Task 1: Runtime Mode Contract

**Files:**
- Create: `v3_trader/runtime/trading_system_mode.py`
- Modify: `v3_trader/runtime/order_loop.py`
- Test: `tests/unit/test_order_loop.py`

- [ ] Write failing tests proving default `build_order_runtime()` is `shadow_record` and has no `order_client`.
- [ ] Write failing tests proving explicit `paper_execution` attaches `KisOrderClient`.
- [ ] Implement `TradingSystemMode` and thread it into `OrderRuntime`.
- [ ] Run `pytest tests/unit/test_order_loop.py -q`.

### Task 2: Shadow Submit Recording

**Files:**
- Modify: `v3_trader/runtime/order_loop.py`
- Test: `tests/unit/test_order_loop_entry.py`

- [ ] Write failing test where an entering candidate in `shadow_record` returns a non-submitted shadow row without touching KIS order submit.
- [ ] Implement the shadow branch before OSM/sidecar/open-buy mutation.
- [ ] Run `pytest tests/unit/test_order_loop_entry.py -q`.

### Task 3: Entrypoint And Config Cleanup

**Files:**
- Modify: `v3_trader/runtime/order_loop.py`
- Modify: `env/trader.paper.env`
- Modify: `env/trader.paper.env.example`
- Modify: `logs/com.stockbot.v3.trader.order.plist`
- Test: `tests/unit/test_order_loop_tick.py`, `tests/unit/test_shadow_default.py`

- [ ] Replace env/arm/live-indicator order toggles with an explicit CLI execution mode.
- [ ] Make launchd default to shadow recording with live indicators and no order client.
- [ ] Remove legacy env-order-toggle comments from paper env examples.
- [ ] Run targeted tests.

### Task 4: Verification

**Files:**
- Existing test suite.

- [ ] Run `pytest tests/unit/test_order_loop.py tests/unit/test_order_loop_entry.py tests/unit/test_order_loop_tick.py tests/unit/test_shadow_default.py -q`.
- [ ] Run the broader project verification command used by the repo if targeted tests pass.
