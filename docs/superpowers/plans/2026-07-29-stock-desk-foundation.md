# STOCK DESK Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the first truthful terminal control-center surface over the existing STOCKBOT V3 snapshot without creating a second trading or analysis path.

**Architecture:** `surface.desk` is a keyless presentation process. It reads the same immutable `surface_snapshot.v1` projection as the dashboard, derives freshness from the snapshot timestamp, and renders real sections through Rich. It never imports order, broker, risk, or runtime execution modules and does not claim unwired controls are available.

**Tech Stack:** Python 3.11, Rich, existing `dashboard.surface_reader.SurfaceReader`, pytest.

---

### Task 1: Truthful desk state contract

**Files:**
- Create: `surface/desk/state.py`
- Test: `tests/unit/test_stock_desk.py`

- [x] Write tests proving fresh, stale, offline, and malformed snapshot states are distinguished.
- [x] Run the focused test and verify it fails because `surface.desk` does not exist.
- [x] Implement immutable `DeskState` and freshness classification without mutating the source snapshot.
- [x] Run the focused test and verify it passes.

### Task 2: Real-data terminal pages

**Files:**
- Create: `surface/desk/render.py`
- Modify: `tests/unit/test_stock_desk.py`

- [x] Write capture-console tests for HOME, BRIEFING, DISCOVER, WATCHLIST, AUTO, POSITIONS, LAB, SYSTEM, and AI DESK.
- [x] Verify the tests fail because render functions are absent.
- [x] Render current snapshot facts; label unavailable capabilities `NOT WIRED` instead of fabricating content.
- [x] Verify the focused tests pass.

### Task 3: Executable navigation shell

**Files:**
- Create: `surface/desk/app.py`
- Create: `surface/desk/__init__.py`
- Create: `surface/desk/__main__.py`
- Modify: `pyproject.toml`
- Modify: `tests/unit/test_stock_desk.py`

- [x] Write tests for page aliases and one-shot execution.
- [x] Verify the tests fail because the app entry point is absent.
- [x] Implement `python -m surface.desk --page HOME --once` and interactive page navigation.
- [x] Declare Rich as a direct dependency because production code imports it.
- [x] Verify focused tests, import smoke, ruff, and `git diff --check`.

### Explicitly deferred from this foundation

- Runtime start/stop/restart: requires a separate supervisor command contract and live deployment verification.
- Arbitrary-symbol analysis: requires one shared `AnalyzeSymbol` use case rather than a desk-only analysis path.
- Backtest execution and LLM calls: pages are visible but honestly marked `NOT WIRED` until their command/result contracts exist.
- Live trading: no capability is added; the desk remains compatible with the current paper-shadow boundary.

### Task 4: Full-screen responsive TUI

**Files:**
- Create: `surface/desk/tui.py`
- Modify: `surface/desk/app.py`
- Create: `tests/unit/test_stock_desk_tui.py`

- [x] Write failing tests for terminal-width fitting, fixed-height frames, list selection, scrolling, paging, and resize behavior.
- [x] Implement a pure viewport/frame model that never emits beyond the current terminal dimensions.
- [x] Implement a `curses.wrapper` adapter with in-place redraw, resize handling, arrow/PageUp/PageDown/Home/End navigation, page shortcuts, refresh, and quit.
- [x] Keep `--once` as the non-interactive Rich diagnostic renderer while making the default command launch the full-screen TUI.
- [x] Verify focused tests, process boundary, ruff, import smoke, and diff hygiene.
