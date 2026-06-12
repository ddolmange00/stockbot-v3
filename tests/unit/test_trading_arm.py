"""B-1-4 TradingArm — expiring per-session entry gate. read_trading_arm is FAIL-CLOSED: any
absent/unreadable/malformed/expired arm → disarmed (block new entries), the kill switch's
safety direction applied to the inverse gate."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path

from v3_trader.risk.trading_arm import (
    arm_for_minutes,
    read_trading_arm,
    write_trading_arm,
)

_NOW = datetime(2026, 6, 13, 1, 0, tzinfo=UTC)


def _arm_file(tmp_path: Path) -> Path:
    return tmp_path / "trading_arm.json"


# --------------------------- fail-CLOSED (disarmed) ---------------------------

def test_absent_file_is_disarmed(tmp_path):
    assert read_trading_arm(_arm_file(tmp_path), _NOW) is False


def test_unreadable_file_is_disarmed(tmp_path):
    p = _arm_file(tmp_path)
    p.write_text("{ not json")  # malformed
    assert read_trading_arm(p, _NOW) is False


def test_non_dict_json_is_disarmed(tmp_path):
    p = _arm_file(tmp_path)
    p.write_text("[1, 2, 3]")  # valid JSON, not an object
    assert read_trading_arm(p, _NOW) is False


def test_non_utf8_bytes_is_disarmed_not_crash(tmp_path):
    # Codex /codex-safety CRITICAL: a non-UTF-8 arm file raises UnicodeDecodeError from read_text()
    # (a ValueError subclass, NOT caught by OSError). Must fail-CLOSED (disarmed), never propagate —
    # an uncaught exception each tick would crash the loop BEFORE the protective-exit section.
    p = _arm_file(tmp_path)
    p.write_bytes(b"\xff\xfe\x00bad")
    assert read_trading_arm(p, _NOW) is False  # disarmed, no exception


def test_huge_int_json_is_disarmed_not_crash(tmp_path):
    # Codex /codex-safety CRITICAL (round 2): a JSON number exceeding Python 3.11's int-string digit
    # limit (4300) makes json.loads raise a bare ValueError (NOT JSONDecodeError). Must fail-CLOSED,
    # never propagate — same crash-before-protective-exit hazard as the non-UTF-8 case.
    p = _arm_file(tmp_path)
    p.write_text('{"armed_until_utc": ' + "9" * 5000 + "}")
    assert read_trading_arm(p, _NOW) is False  # disarmed, no exception


def test_overflow_timestamp_is_disarmed_not_crash(tmp_path):
    # Codex /codex-safety CRITICAL (round 3): fromisoformat SUCCEEDS for an extreme value but
    # _coerce_utc's astimezone(UTC) shifts it out of datetime's range → OverflowError (none of
    # OSError/ValueError/TypeError/RecursionError). Must fail-CLOSED, never propagate.
    p = _arm_file(tmp_path)
    p.write_text('{"armed_until_utc": "0001-01-01T00:00:00+23:59"}')  # astimezone(UTC) underflows
    assert read_trading_arm(p, _NOW) is False  # disarmed, no exception


def test_aware_non_utc_armed_until_is_coerced(tmp_path):
    # A +09:00 (KST) armed_until is converted to UTC for the comparison: 10:30+09:00 == 01:30Z =
    # _NOW(01:00Z) + 30min → armed now, expired at +31min.
    p = _arm_file(tmp_path)
    p.write_text('{"armed_until_utc": "2026-06-13T10:30:00+09:00"}')
    assert read_trading_arm(p, _NOW) is True
    assert read_trading_arm(p, _NOW + timedelta(minutes=31)) is False


def test_arm_for_minutes_clamps_to_max(tmp_path):
    # deep-review MAJOR: a fat-fingered --arm-minutes (extra digit) must NOT arm for days. Clamp to
    # MAX_ARM_MINUTES so the gate's own operator-error defense has no 1-keystroke footgun.
    from v3_trader.risk.trading_arm import MAX_ARM_MINUTES
    p = _arm_file(tmp_path)
    armed_until = arm_for_minutes(p, 48000.0, _NOW)  # ~33 days requested
    assert armed_until == _NOW + timedelta(minutes=MAX_ARM_MINUTES)  # clamped
    assert read_trading_arm(p, _NOW + timedelta(minutes=MAX_ARM_MINUTES - 1)) is True
    assert read_trading_arm(p, _NOW + timedelta(minutes=MAX_ARM_MINUTES + 1)) is False
    # the clamp keeps the arm well under a day → expires before the next unattended (09:00) run
    assert read_trading_arm(p, _NOW + timedelta(days=1)) is False


def test_missing_timestamp_is_disarmed(tmp_path):
    p = _arm_file(tmp_path)
    p.write_text('{"armed_until_utc": null}')
    assert read_trading_arm(p, _NOW) is False


def test_unparseable_timestamp_is_disarmed(tmp_path):
    p = _arm_file(tmp_path)
    p.write_text('{"armed_until_utc": "not-a-date"}')
    assert read_trading_arm(p, _NOW) is False


def test_expired_arm_is_disarmed(tmp_path):
    p = _arm_file(tmp_path)
    write_trading_arm(p, _NOW - timedelta(minutes=1))  # in the past
    assert read_trading_arm(p, _NOW) is False


def test_exactly_at_expiry_is_disarmed(tmp_path):
    # armed_until == now → NOT in the future (strict <) → disarmed (boundary).
    p = _arm_file(tmp_path)
    write_trading_arm(p, _NOW)
    assert read_trading_arm(p, _NOW) is False


# --------------------------- armed (fresh) ---------------------------

def test_fresh_arm_is_armed(tmp_path):
    p = _arm_file(tmp_path)
    write_trading_arm(p, _NOW + timedelta(minutes=30))
    assert read_trading_arm(p, _NOW) is True


def test_arm_for_minutes_roundtrip(tmp_path):
    p = _arm_file(tmp_path)
    armed_until = arm_for_minutes(p, 480.0, _NOW)
    assert armed_until == _NOW + timedelta(minutes=480)
    assert read_trading_arm(p, _NOW) is True
    assert read_trading_arm(p, _NOW + timedelta(minutes=479)) is True   # still inside the window
    assert read_trading_arm(p, _NOW + timedelta(minutes=481)) is False  # expired


def test_naive_now_coerced_to_utc(tmp_path):
    # A naive `now` is interpreted as UTC (mirrors candidate-expiry coercion) so the comparison
    # never raises offset-naive vs offset-aware.
    p = _arm_file(tmp_path)
    write_trading_arm(p, _NOW + timedelta(minutes=10))
    naive_now = datetime(2026, 6, 13, 1, 0)  # no tzinfo
    assert read_trading_arm(p, naive_now) is True


def test_naive_armed_until_coerced(tmp_path):
    # An arm whose stored timestamp is naive is interpreted as UTC too (any clock can write it).
    p = _arm_file(tmp_path)
    p.write_text('{"armed_until_utc": "2026-06-13T01:30:00"}')  # naive, +30 min from _NOW
    assert read_trading_arm(p, _NOW) is True
    assert read_trading_arm(p, _NOW + timedelta(minutes=31)) is False
