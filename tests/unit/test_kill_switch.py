"""Tests for the kill-switch re-reading helper (engine/risk/kill_switch.py, S0d).

read_active() re-reads the state file each call so an externally-flipped switch is
observed mid-run (KillSwitch caches its state at construction and never re-reads).
Fail-safe: an unreadable/corrupt state file is treated as ACTIVE.
"""
from __future__ import annotations

import json
from pathlib import Path

from stockbot.risk.kill_switch import KillSwitch, read_active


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


# ── broadened fail-safe guard (2026-06-13) ─────────────────────────────────────────────
# The old narrow ``except (json.JSONDecodeError, OSError)`` let several read/parse failures ESCAPE
# and crash read_active — which runs EACH tick BEFORE the protective-exit/synthetic-stop SELL. Each
# case below produces an error that is NOT a JSONDecodeError/OSError, so it would have propagated
# under the old guard; all must now fail-SAFE ACTIVE (True). (kill_switch.py:_load broadened to
# (OSError, ValueError, TypeError, RecursionError), mirroring trading_arm fail-CLOSED.)


def test_read_active_non_utf8_bytes_is_fail_safe_active(tmp_path):
    # read_text() raises UnicodeDecodeError (a ValueError, NOT OSError/JSONDecodeError).
    p = _path(tmp_path)
    p.write_bytes(b"\xff\xfe\x00\x01 not utf-8")
    assert read_active(p) is True


def test_read_active_huge_int_is_fail_safe_active(tmp_path):
    # json.loads raises a bare ValueError (Python 3.11 int-string digit limit, >4300 digits) — not a
    # JSONDecodeError. Both a bare huge number and one embedded as a dict value hit the same scanner.
    p = _path(tmp_path)
    p.write_text("1" * 4400, encoding="utf-8")
    assert read_active(p) is True
    p.write_text('{"active": ' + "1" * 4400 + "}", encoding="utf-8")
    assert read_active(p) is True


def test_read_active_huge_float_is_fail_safe_active(tmp_path):
    # An enormous exponent parses to float('inf') — not a dict → non-dict fail-safe (the "overflow"
    # family input; for the kill switch there is no datetime coercion so it never raises OverflowError,
    # but the input must still be handled, never crash).
    p = _path(tmp_path)
    p.write_text("1e999999", encoding="utf-8")
    assert read_active(p) is True


def test_read_active_deeply_nested_is_fail_safe_active(tmp_path):
    # Deep nesting overflows the JSON scanner's recursion → RecursionError (NOT a ValueError/OSError).
    p = _path(tmp_path)
    p.write_text("[" * 60000 + "]" * 60000, encoding="utf-8")
    assert read_active(p) is True


def test_read_active_exists_permission_error_is_fail_safe_active(tmp_path, monkeypatch):
    # The specific gap: exists() was OUTSIDE the old try, so an OSError it raises (e.g. PermissionError
    # on a parent dir lacking traverse permission — EACCES is NOT in pathlib's ignore list, so exists()
    # re-raises) would crash read_active. Now exists() is inside the broadened guard → fail-safe ACTIVE.
    p = _path(tmp_path)
    p.write_text(json.dumps({"active": False}), encoding="utf-8")

    def boom(self):
        raise PermissionError("traverse denied")

    monkeypatch.setattr(Path, "exists", boom)
    assert read_active(p) is True


def test_read_active_backstop_on_unexpected_construction_error(tmp_path, monkeypatch):
    # Defense-in-depth: even if KillSwitch construction raised something _load does NOT enumerate
    # (here a KeyError — not OSError/ValueError/TypeError/RecursionError), read_active's outer backstop
    # must still fail-safe ACTIVE rather than propagate into the protective-exit tick.
    p = _path(tmp_path)

    def boom(self):
        raise KeyError("unforeseen")

    monkeypatch.setattr(KillSwitch, "_load", boom)
    assert read_active(p) is True


def test_read_active_malformed_active_value_is_fail_safe_active(tmp_path):
    # Valid dict but a non-bool / missing "active" is a DAMAGED kill state, not a clean inactive —
    # bool(None/0/[]) == False used to fail OPEN (entries proceed) on a corrupt switch. Now anything
    # that is not a real bool fails SAFE ACTIVE (Codex /codex-safety 2026-06-13). A real bool False
    # (what deactivate writes) stays inactive — covered by test_read_active_true_and_false.
    p = _path(tmp_path)
    for payload in (
        "{}",                       # missing "active"
        '{"active": null}',
        '{"active": 0}',
        '{"active": 1}',            # int 1 is NOT a bool
        '{"active": "true"}',       # string, not bool
        '{"active": []}',
        '{"other": "field"}',
    ):
        p.write_text(payload, encoding="utf-8")
        assert read_active(p) is True, f"malformed active {payload!r} must fail-safe ACTIVE"


def test_deactivate_tolerates_corrupt_non_utf8_state(tmp_path):
    # _read_reason (audit lookup during deactivate) must tolerate a non-UTF-8 / unparseable state,
    # not just a non-dict one — a corrupt file must never block the operator's manual reset.
    p = _path(tmp_path)
    p.write_bytes(b"\xff\xfe corrupt")
    ks = KillSwitch(p)
    assert ks.is_active() is True  # corrupt → fail-safe active
    ks.deactivate()  # must not raise even though the prior state is unreadable
    assert read_active(p) is False


def test_resolve_kill_switch_path_is_absolute(tmp_path, monkeypatch):
    # audit 2026-06-10: 상대 DATA_STATE_DIR도 절대경로로 resolve(cwd마다 다른 파일 → fail-OPEN 차단).
    from stockbot.app.runtime.order_loop import _resolve_kill_switch_path
    from stockbot.shared.utils.env_loader import Settings

    monkeypatch.chdir(tmp_path)
    s = Settings({"DATA_STATE_DIR": "data/state"}, "test")
    p = _resolve_kill_switch_path(s)
    assert p.is_absolute()
    assert p == (tmp_path / "data" / "state" / "kill_switch.json")
    # 명시 override도 절대화
    s2 = Settings({"KILL_SWITCH_PATH": "rel/ks.json"}, "test")
    assert _resolve_kill_switch_path(s2).is_absolute()


# -- read_pause_active (조작 레이어 B-2, 2026-07-19 — kill read_active 동형 fail-safe) --

def test_read_pause_active_matrix(tmp_path):
    from stockbot.risk.kill_switch import read_pause_active
    from stockbot.shared.utils.atomic_json import write_json
    p = tmp_path / "entry_pause.json"
    # MISSING = 정상(pause 아님)
    assert read_pause_active(p) is False
    # 정상 active true/false
    write_json(p, {"active": True, "reason": "operator", "at": "2026-07-19T00:00:00+00:00"})
    assert read_pause_active(p) is True
    write_json(p, {"active": False})
    assert read_pause_active(p) is False
    # 손상: non-bool active → 보수적으로 paused(True)
    write_json(p, {"active": "yes"})
    assert read_pause_active(p) is True
    # 손상: non-dict → paused
    p.write_text("[1,2,3]", encoding="utf-8")
    assert read_pause_active(p) is True
    # 손상: 깨진 JSON → paused
    p.write_text("{broken", encoding="utf-8")
    assert read_pause_active(p) is True


def test_dashboard_kill_payload_parity(tmp_path):
    """조작 레이어 B-1: 대시보드가 write 하는 kill 페이로드가 KillSwitch/read_active 와 형식 호환
    (스키마 드리프트 기계 고정 — 대시보드는 KillSwitch 를 import 못 하므로[경계] dict 직접 write)."""
    from stockbot.risk.kill_switch import read_active
    from stockbot.shared.utils.atomic_json import write_json
    p = tmp_path / "kill_switch.json"
    # 대시보드 ON 페이로드(activate 형식과 동일 키)
    write_json(p, {"active": True, "reason": "operator:dashboard — panic", "activated_at": "2026-07-19T00:00:00+00:00"})
    assert read_active(p) is True
    # 대시보드 OFF 페이로드(deactivate 형식과 동일)
    write_json(p, {"active": False})
    assert read_active(p) is False
