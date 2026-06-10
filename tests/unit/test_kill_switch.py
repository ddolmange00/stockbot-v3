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


def test_read_active_non_dict_json_is_fail_safe_active(tmp_path):
    # valid JSON but NOT an object: data.get would raise AttributeError and escape the
    # decode-error guard, crashing read_active every tick. Must fail-safe ACTIVE like an
    # unreadable file (deep-review 2026-06-11, pre-shakeout abort-path robustness).
    p = _path(tmp_path)
    for payload in ("[]", '"active"', "42", "true", "null"):
        p.write_text(payload, encoding="utf-8")
        assert read_active(p) is True, f"non-dict {payload!r} must fail-safe ACTIVE"


def test_deactivate_tolerates_non_dict_state(tmp_path):
    # _read_reason (audit lookup during deactivate) must not raise on a non-dict state.
    p = _path(tmp_path)
    p.write_text("[]", encoding="utf-8")
    ks = KillSwitch(p)
    assert ks.is_active() is True  # non-dict -> fail-safe active
    ks.deactivate()  # must not raise even though prior state is non-dict
    assert read_active(p) is False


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


def test_activate_writes_atomically_and_creates_parent(tmp_path):
    # audit 2026-06-10: activate/deactivate가 atomic write_json 사용 — 부모 디렉토리 부재여도
    # 생성하고, reader는 항상 complete 파일만 본다.
    nested = tmp_path / "deep" / "state" / "kill_switch.json"  # 부모 미존재
    ks = KillSwitch(nested)
    ks.activate("daily_loss")
    assert nested.exists()
    assert read_active(nested) is True
    data = json.loads(nested.read_text(encoding="utf-8"))
    assert data["active"] is True and data["reason"] == "daily_loss"


def test_deactivate_creates_parent_and_is_atomic(tmp_path):
    # deactivate는 mkdir 없던 write_text라 부모 부재 시 깨질 수 있었음 → write_json으로 해소.
    nested = tmp_path / "fresh" / "kill_switch.json"
    ks = KillSwitch(nested)
    ks.deactivate()  # 부모 미존재 상태에서 호출해도 raise 안 함
    assert nested.exists()
    assert read_active(nested) is False


def test_resolve_kill_switch_path_is_absolute(tmp_path, monkeypatch):
    # audit 2026-06-10: 상대 SHARED_STATE_DIR도 절대경로로 resolve(cwd마다 다른 파일 → fail-OPEN 차단).
    from common.utils.env_loader import Settings
    from v3_trader.runtime.order_loop import _resolve_kill_switch_path

    monkeypatch.chdir(tmp_path)
    s = Settings({"SHARED_STATE_DIR": "shared/state"}, "test")
    p = _resolve_kill_switch_path(s)
    assert p.is_absolute()
    assert p == (tmp_path / "shared" / "state" / "kill_switch.json")
    # 명시 override도 절대화
    s2 = Settings({"KILL_SWITCH_PATH": "rel/ks.json"}, "test")
    assert _resolve_kill_switch_path(s2).is_absolute()
