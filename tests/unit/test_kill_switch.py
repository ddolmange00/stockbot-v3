"""Tests for the kill-switch re-reading helper (v3_trader/risk/kill_switch.py, S0d).

read_active() re-reads the state file each call so an externally-flipped switch is
observed mid-run (KillSwitch caches its state at construction and never re-reads).
Fail-safe: an unreadable/corrupt state file is treated as ACTIVE.
"""
from __future__ import annotations

import json

from v3_trader.risk.kill_switch import KillSwitch, read_active


def _path(tmp_path):
    return tmp_path / "kill_switch.json"


def test_read_active_absent_file_is_not_active(tmp_path):
    assert read_active(_path(tmp_path)) is False


def test_read_active_true_and_false(tmp_path):
    p = _path(tmp_path)
    p.write_text(json.dumps({"active": True}), encoding="utf-8")
    assert read_active(p) is True
    p.write_text(json.dumps({"active": False}), encoding="utf-8")
    assert read_active(p) is False


def test_read_active_corrupt_is_fail_safe_active(tmp_path):
    p = _path(tmp_path)
    p.write_text("{ not valid json", encoding="utf-8")
    assert read_active(p) is True  # fail-safe: unreadable -> ACTIVE


def test_read_active_observes_external_flip(tmp_path):
    # the core fix: a switch flipped on disk by another actor is seen on the next read
    p = _path(tmp_path)
    ks = KillSwitch(p)  # a long-lived instance caches inactive
    assert ks.is_active() is False
    p.write_text(json.dumps({"active": True, "reason": "operator"}), encoding="utf-8")
    # the cached instance still says inactive (the bug the helper works around)...
    assert ks.is_active() is False
    # ...but read_active re-reads and sees the trip
    assert read_active(p) is True
