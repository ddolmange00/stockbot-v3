"""TradingArm — an EXPIRING per-session confirmation that gates NEW entries (B-1-4).

The order loop's launchd job auto-starts every weekday and (with ENABLE_TRADING, plus the
SHADOW DEFAULT live indicators that a paper run wires automatically) is order-capable. The ONLY
thing keeping it from trading UNATTENDED is the operator remembering to roll ENABLE_TRADING back —
a missed roll-back means unattended BUYs with nobody watching the kill switch. The trading arm is
the structural defense: when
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

from datetime import UTC, datetime, timedelta
from pathlib import Path

from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.logging import get_logger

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
    # The file read/parse uses the shared fail-safe reader: read_json_state NEVER raises (the broad
    # ``(OSError, ValueError, TypeError, RecursionError)`` guard + exists()-inside-try live ONCE there,
    # shared with the kill switch, so the two gates cannot drift apart again — the kill switch once had
    # a narrow catch that let UnicodeDecodeError / huge-int ValueError / RecursionError / exists()
    # OSError ESCAPE). This runs EACH tick BEFORE order_tick (the protective-exit section), so it must
    # never propagate — a disarmed false-negative is strictly safer than crashing the protective SELL.
    from stockbot.shared.legacy_retirement import (
        AuthorityProbeError,
        require_legacy_authority_for_protective_write,
    )
    try:
        require_legacy_authority_for_protective_write()
    except AuthorityProbeError:
        # Unverifiable authority = disarmed (the strictly safer false-negative), never a crash.
        return False
    state = read_json_state(state_path)
    if state is JsonStateRead.MISSING:
        return False  # not armed yet — the normal "no arm" state (silent, no per-tick log spam)
    if state is JsonStateRead.UNREADABLE:
        log.error(
            "trading_arm_state_unreadable",
            extra={"path": str(state_path), "action": "failing_closed_disarmed"},
        )
        return False
    raw = state.get("armed_until_utc") if isinstance(state, dict) else None
    if not isinstance(raw, str):
        return False  # valid file but no usable arm timestamp → disarmed (silent)
    try:
        armed_until = _coerce_utc(datetime.fromisoformat(raw))
    except (ValueError, TypeError, OverflowError):
        # The timestamp parse is the only step left that can raise: fromisoformat raises ValueError/
        # TypeError on a bad-format string; _coerce_utc's astimezone(UTC) can raise OverflowError for
        # an extreme value (e.g. 0001-01-01T00:00:00+23:59) shifted out of datetime's range (Codex
        # /codex-safety round-3). All → fail-CLOSED disarmed.
        log.error(
            "trading_arm_state_unreadable",
            extra={"path": str(state_path), "action": "failing_closed_disarmed"},
        )
        return False
    return _coerce_utc(now) < armed_until


def write_trading_arm(state_path: Path, armed_until: datetime) -> None:
    """Atomically arm trading until ``armed_until`` (atomic write: a reader sees old-or-complete,
    never a truncated arm). The operator runs this via ``--arm-minutes`` at boot for one session."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    write_json(state_path, {"armed_until_utc": _coerce_utc(armed_until).isoformat()})
    log.warning("trading_armed", extra={"armed_until_utc": _coerce_utc(armed_until).isoformat()})


def arm_for_minutes(state_path: Path, minutes: float, now: datetime) -> datetime:
    """Arm for ``minutes`` from ``now`` (CLAMPED to ``MAX_ARM_MINUTES``); returns the ``armed_until``
    written. minutes must be > 0 (the caller only arms on a positive --arm-minutes). Clamping is
    toward the SAFE direction (a shorter window can only make entries pause earlier, never enable
    multi-day unattended trading); a clamp is logged so the operator sees their value was capped."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    effective = min(minutes, MAX_ARM_MINUTES)
    if effective < minutes:
        log.warning(
            "trading_arm_minutes_clamped",
            extra={"requested": minutes, "clamped_to": effective, "max": MAX_ARM_MINUTES},
        )
    armed_until = _coerce_utc(now) + timedelta(minutes=effective)
    write_trading_arm(state_path, armed_until)
    return armed_until
