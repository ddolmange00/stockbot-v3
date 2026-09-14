"""Tests for the surface→core request-marker primitive (trade.infra.surface_requests, S6-B2).

write_request drops a time-sorted unique JSON marker; consume_requests drains them in time order,
never raises, and drops corrupt/failed markers (best-effort-once, poison-loop prevention).
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

import stockbot.surface.surface_requests as sr


def _fixed_clock(monkeypatch, seconds: list[int]) -> None:
    times = iter(datetime(2026, 6, 15, 0, 0, s, tzinfo=UTC) for s in seconds)
    monkeypatch.setattr(sr, "utc_now", lambda: next(times))


def test_write_request_creates_unique_time_sorted_markers(tmp_path: Path, monkeypatch) -> None:
    _fixed_clock(monkeypatch, [1, 2, 3])
    d = tmp_path / "req"
    paths = [sr.write_request(d, {"i": i}) for i in range(3)]
    names = [p.name for p in paths]
    assert len(set(names)) == 3           # unique (uuid suffix)
    assert names == sorted(names)         # write order == lexical (=time) order
    assert all(p.parent == d for p in paths)  # dir auto-created


def test_consume_requests_drains_in_time_order(tmp_path: Path, monkeypatch) -> None:
    _fixed_clock(monkeypatch, [1, 2, 3])
    d = tmp_path / "req"
    for i in range(3):
        sr.write_request(d, {"i": i})
    seen: list[dict] = []
    n = sr.consume_requests(d, seen.append)
    assert n == 3
    assert seen == [{"i": 0}, {"i": 1}, {"i": 2}]   # payloads delivered in time order
    assert not list(d.glob("*.json"))               # all drained


def test_consume_requests_drops_corrupt_marker(tmp_path: Path) -> None:
    d = tmp_path / "req"
    good = sr.write_request(d, {"ok": True})
    bad = d / "20260615T000000000000-deadbeef.json"   # sorts before the good marker
    bad.write_text("{ this is not valid json", encoding="utf-8")
    seen: list[dict] = []
    n = sr.consume_requests(d, seen.append)
    assert n == 1                # only the valid marker counted
    assert seen == [{"ok": True}]
    assert not bad.exists()       # corrupt marker deleted (no infinite re-read)
    assert not good.exists()


def test_consume_requests_handler_exception_drops_marker(tmp_path: Path) -> None:
    d = tmp_path / "req"
    m = sr.write_request(d, {"x": 1})

    def boom(_payload: dict) -> None:
        raise RuntimeError("handler blew up")

    n = sr.consume_requests(d, boom)   # must NOT raise (never propagates to the loop)
    assert n == 0                      # failed apply is not counted
    assert not m.exists()              # best-effort-once: marker dropped even on failure


def test_consume_requests_missing_dir_returns_zero(tmp_path: Path) -> None:
    calls: list[dict] = []
    n = sr.consume_requests(tmp_path / "does_not_exist", calls.append)
    assert n == 0
    assert calls == []


def test_consume_requests_pathological_marker_never_raises(tmp_path: Path) -> None:
    # never-raise 계약의 최악 손상 입력: 깊은 중첩(json.loads → RecursionError)은 (OSError, ValueError)
    # 류 좁은 catch 를 뚫는다 — read_json_state(fail-safe SSOT) 사용으로 스레드가 살아남고, 마커는
    # drop 돼 재기동 poison-loop 이 되지 않아야 한다.
    d = tmp_path / "req"
    d.mkdir()
    poison = d / "00000000T000000000000-deadbeef.json"
    poison.write_text("[" * 5000 + "]" * 5000, encoding="utf-8")
    good = sr.write_request(d, {"x": 1})

    calls: list[dict] = []
    n = sr.consume_requests(d, calls.append)   # must NOT raise
    assert n == 1                              # good marker still applied
    assert calls == [{"x": 1}]
    assert not poison.exists()                 # poison dropped — no restart crash-loop
    assert not good.exists()
