"""TradingArm — an EXPIRING per-session confirmation that gates NEW entries (B-1-4).

The order loop's launchd job auto-starts every weekday and (with ENABLE_TRADING +
--enable-live-indicators) is order-capable. The ONLY thing keeping it from trading UNATTENDED is
the operator remembering to roll ENABLE_TRADING back — a missed roll-back means unattended BUYs
with nobody watching the kill switch. The trading arm is the structural defense: when
``REQUIRE_TRADING_ARM`` is on, NEW entries require a FRESH arm (``armed_until_utc`` in the future).
The operator arms one attended session (``--arm-minutes N``); the arm EXPIRES, so the next day's
unattended run finds it stale and places no BUYs — even if ENABLE_TRADING was left on. Exits, the
synthetic stop, kill switch, and position management are NEVER gated by the arm (entry-only, like
the kill switch's effect on entries).

Fail-CLOSED (the kill switch's safety direction applied to the inverse gate): an absent /
unreadable / malformed / expired arm file is treated as DISARMED — a damaged arm freezes new
entries rather than failing open into unattended trading. Opt-in: with ``REQUIRE_TRADING_ARM``
off (default) the arm is not consulted and behaviour is unchanged.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta
from pathlib import Path

from common.utils.atomic_json import write_json
from common.utils.logging import get_logger

log = get_logger(__name__)

# Shared state root (operator arms; the loop reads) — sibling of kill_switch.json.
TRADING_ARM_FILE = "trading_arm.json"

# Upper bound on a single arm window. The arm's safety property is "it EXPIRES before the next
# unattended run" — unattended launchd runs are at most daily (weekday 09:00, ≥24h apart), so a
# window must stay well under 24h. 720 min (12h) comfortably covers a full attended session
# (~6.5h) yet expires the SAME day, long before the next 09:00 run. A fat-fingered --arm-minutes
# (e.g. 4800/48000 from an extra digit) is CLAMPED to this so the gate's own defense-against-
# operator-error cannot itself be turned into multi-day unattended trading by one keystroke
# (deep-review MAJOR — B-1-4 is a guard against operator error; it must not have a 1-keystroke footgun).
MAX_ARM_MINUTES = 720.0


def _coerce_utc(dt: datetime) -> datetime:
    """A naive datetime is interpreted as UTC; an aware one is converted to UTC. Mirrors the
    candidate-expiry coercion so an arm written by any clock compares safely against utc_now."""
    return dt.replace(tzinfo=UTC) if dt.tzinfo is None else dt.astimezone(UTC)


def read_trading_arm(state_path: Path, now: datetime) -> bool:
    """True iff a FRESH arm exists (``armed_until_utc`` strictly in the future). Fail-CLOSED:
    absent / unreadable / malformed / non-dict / unparseable timestamp / expired → False (DISARMED).

    Re-read EACH tick (like ``read_active`` for the kill switch) so an operator arming mid-run is
    observed, and so an arm EXPIRING mid-session disarms new entries on the very next tick.
    """
    # ANY failure to read/parse/validate the arm → fail-CLOSED (disarmed). This read runs EACH tick
    # BEFORE order_tick (the protective-exit section), so an exception here would propagate out and
    # freeze the synthetic-stop SELL — strictly worse than a disarmed false-negative. So the whole
    # read+parse is wrapped in ONE broad guard. Codex /codex-safety hardened the narrow
    # ``(JSONDecodeError, OSError)`` catch which let through: ``read_text`` UnicodeDecodeError on
    # non-UTF-8 bytes, ``json.loads`` ValueError (3.11 int-digit-limit) / RecursionError (deep
    # nesting), and ``exists()``/``read_text`` PermissionError (an OSError raised by exists() was
    # outside the old try). ``ValueError`` subsumes JSONDecodeError + UnicodeDecodeError + the
    # int-digit + fromisoformat-format errors; OSError covers IO; RecursionError/TypeError the rest.
    try:
        if not state_path.exists():
            return False  # not armed yet — the normal "no arm" state (silent, no per-tick log spam)
        data = json.loads(state_path.read_text())
        raw = data.get("armed_until_utc") if isinstance(data, dict) else None
        if not isinstance(raw, str):
            return False  # valid file but no usable arm timestamp → disarmed
        armed_until = _coerce_utc(datetime.fromisoformat(raw))
    except (OSError, ValueError, TypeError, RecursionError, OverflowError):
        # OverflowError: fromisoformat SUCCEEDS for an extreme value (e.g. 0001-01-01T00:00:00+23:59)
        # but _coerce_utc's astimezone(UTC) shifts it out of datetime's range → OverflowError, which is
        # none of the above (Codex /codex-safety round-3). Folded into the same fail-CLOSED guard.
        log.error(
            "trading_arm_state_unreadable",
            extra={"path": str(state_path), "action": "failing_closed_disarmed"},
        )
        return False
    return _coerce_utc(now) < armed_until


def write_trading_arm(state_path: Path, armed_until: datetime) -> None:
    """Atomically arm trading until ``armed_until`` (atomic write: a reader sees old-or-complete,
    never a truncated arm). The operator runs this via ``--arm-minutes`` at boot for one session."""
    write_json(state_path, {"armed_until_utc": _coerce_utc(armed_until).isoformat()})
    log.warning("trading_armed", extra={"armed_until_utc": _coerce_utc(armed_until).isoformat()})


def arm_for_minutes(state_path: Path, minutes: float, now: datetime) -> datetime:
    """Arm for ``minutes`` from ``now`` (CLAMPED to ``MAX_ARM_MINUTES``); returns the ``armed_until``
    written. minutes must be > 0 (the caller only arms on a positive --arm-minutes). Clamping is
    toward the SAFE direction (a shorter window can only make entries pause earlier, never enable
    multi-day unattended trading); a clamp is logged so the operator sees their value was capped."""
    effective = min(minutes, MAX_ARM_MINUTES)
    if effective < minutes:
        log.warning(
            "trading_arm_minutes_clamped",
            extra={"requested": minutes, "clamped_to": effective, "max": MAX_ARM_MINUTES},
        )
    armed_until = _coerce_utc(now) + timedelta(minutes=effective)
    write_trading_arm(state_path, armed_until)
    return armed_until
