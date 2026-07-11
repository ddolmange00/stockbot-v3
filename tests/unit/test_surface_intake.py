"""Tests for the watchlist request intake (trade.infra.surface_intake, S6-B2).

The runner drains keyless-surface watch add/remove markers into the WatchlistCurationStore as
source="manual". Fail-soft: invalid markers are dropped (store unchanged); a corrupt/unloadable
store returns 0 WITHOUT raising and WITHOUT draining (retry after repair); a save failure returns 0
WITHOUT raising and RE-QUEUES the already-drained valid requests so the next tick retries them
(markers are drained before save, so requeue — not marker preservation — is the loss guard).
"""
from __future__ import annotations

from pathlib import Path

import trade.strategy.watchlist as wl
from trade.infra.surface_intake import consume_watchlist_requests
from trade.infra.surface_requests import write_request
from trade.shared.paths import watchlist_path, watchlist_requests_dir
from trade.strategy.watchlist import WatchlistCurationStore


def _load(state: Path) -> dict:
    return WatchlistCurationStore(watchlist_path(state)).load()


def test_intake_add_marker_registers_manual(tmp_path: Path) -> None:
    state = tmp_path / "state"
    write_request(
        watchlist_requests_dir(state), {"action": "add", "symbol": "005930", "reason": "지지선"}
    )
    n = consume_watchlist_requests(state, on_date="2026-06-15")
    assert n == 1
    rec = _load(state)["005930"]
    assert rec.active is True
    assert rec.registration_source == "manual"
    assert rec.registered_at == "2026-06-15"   # on_date reflected
    assert "지지선" in rec.registration_reason


def test_intake_remove_marker_deactivates(tmp_path: Path) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "add", "symbol": "005930", "reason": "r"})
    consume_watchlist_requests(state, on_date="2026-06-15")
    write_request(reqdir, {"action": "remove", "symbol": "005930", "reason": "이탈"})
    n = consume_watchlist_requests(state, on_date="2026-06-16")
    assert n == 1
    rec = _load(state)["005930"]
    assert rec.active is False
    assert rec.removed_at == "2026-06-16"
    assert rec.removal_reason == "이탈"


def test_intake_invalid_marker_drops_without_store_change(tmp_path: Path) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "frobnicate", "symbol": "005930"})  # unknown action
    write_request(reqdir, {"action": "add", "symbol": "   "})            # blank symbol
    n = consume_watchlist_requests(state, on_date="2026-06-15")
    assert n == 0                              # both raise ValueError in handler → not counted
    assert not watchlist_path(state).exists()  # nothing applied → store never written
    assert not list(reqdir.glob("*.json"))     # both markers dropped (poison-loop prevention)


def test_intake_corrupt_store_returns_zero_and_keeps_markers(tmp_path: Path) -> None:
    state = tmp_path / "state"
    state.mkdir()
    watchlist_path(state).write_text("{ not valid json", encoding="utf-8")
    m = write_request(watchlist_requests_dir(state), {"action": "add", "symbol": "005930"})
    n = consume_watchlist_requests(state, on_date="2026-06-15")
    assert n == 0        # unloadable store → do NOT drain (retry after repair)
    assert m.exists()    # marker preserved


def test_intake_serializes_under_curation_write_lock(tmp_path: Path) -> None:
    # lost-update guard: the scan thread (auto-curation after each scan) and the intake thread both
    # read-modify-write the same watchlist.json — intake must run its whole cycle under
    # CURATION_WRITE_LOCK so neither writer silently overwrites the other.
    import threading

    state = tmp_path / "state"
    write_request(watchlist_requests_dir(state), {"action": "add", "symbol": "005930"})
    done = threading.Event()

    def run() -> None:
        consume_watchlist_requests(state, on_date="2026-06-15")
        done.set()

    with wl.CURATION_WRITE_LOCK:
        t = threading.Thread(target=run, daemon=True)
        t.start()
        assert not done.wait(0.3)  # blocked while the "scan thread" holds the lock
    assert done.wait(2.0)          # proceeds once released
    assert _load(state)["005930"].active is True


def test_intake_save_failure_requeues_drained_requests(tmp_path: Path, monkeypatch) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "add", "symbol": "005930", "reason": "r"})

    def boom(_self, _records) -> None:
        raise OSError("disk full")

    monkeypatch.setattr(wl.WatchlistCurationStore, "save", boom)
    n = consume_watchlist_requests(state, on_date="2026-06-15")   # must not raise
    assert n == 0
    # the drained request is re-queued (fresh marker name, same payload) — the operator-acked
    # request survives a save failure and the next tick retries it.
    requeued = list(reqdir.glob("*.json"))
    assert len(requeued) == 1

    monkeypatch.undo()  # save repaired → the requeued marker applies on the next tick
    n2 = consume_watchlist_requests(state, on_date="2026-06-16")
    assert n2 == 1
    rec = _load(state)["005930"]
    assert rec.active is True
    assert rec.registration_source == "manual"
