"""Conservative session-denominator availability checkpoints and rollups."""
from __future__ import annotations

import json
import math
from dataclasses import asdict, dataclass, field
from datetime import UTC, date, datetime, timedelta
from itertools import pairwise
from pathlib import Path

from stockbot.shared.utils.atomic_json import append_jsonl, read_json_or_none, write_json

GOOD = "GOOD"
UNKNOWN = "UNKNOWN"
BAD = "BAD"
PASS = "PASS"
FAIL = "FAIL"
INSUFFICIENT = "INSUFFICIENT"
NOT_APPLICABLE = "NOT_APPLICABLE"
_INPUT_SCHEMA = "availability_inputs.v2"
_SESSION_SCHEMA = "availability_sessions.v2"


@dataclass(frozen=True)
class AvailabilityInputs:
    latest_data_at_utc: str | None
    reconcile_completed_at_utc: str | None
    reconcile_blocking_count: int | None
    reconcile_divergence_count: int | None
    order_attempts: int | None
    outstanding_orders: int | None
    order_rtt_ms: tuple[float, ...] = ()
    order_telemetry_complete: bool = False
    order_rtt_limit_ms: float = 5_000.0

    def to_dict(self) -> dict[str, object]:
        raw = asdict(self)
        raw["order_rtt_ms"] = list(self.order_rtt_ms)
        return raw

    @classmethod
    def from_dict(cls, raw: object) -> AvailabilityInputs | None:
        if not isinstance(raw, dict):
            return None

        def _optional_int(key: str) -> int | None:
            value = raw.get(key)
            if value is None:
                return None
            if not isinstance(value, int) or isinstance(value, bool):
                raise TypeError(key)
            return value

        try:
            values = raw.get("order_rtt_ms", [])
            if not isinstance(values, list):
                return None
            return cls(
                latest_data_at_utc=(
                    str(raw["latest_data_at_utc"])
                    if raw.get("latest_data_at_utc") is not None else None
                ),
                reconcile_completed_at_utc=(
                    str(raw["reconcile_completed_at_utc"])
                    if raw.get("reconcile_completed_at_utc") is not None else None
                ),
                reconcile_blocking_count=_optional_int("reconcile_blocking_count"),
                reconcile_divergence_count=_optional_int("reconcile_divergence_count"),
                order_attempts=_optional_int("order_attempts"),
                outstanding_orders=_optional_int("outstanding_orders"),
                order_rtt_ms=tuple(float(value) for value in values),
                order_telemetry_complete=raw.get("order_telemetry_complete") is True,
                order_rtt_limit_ms=float(raw.get("order_rtt_limit_ms", 5_000.0)),
            )
        except (KeyError, TypeError, ValueError):
            return None


@dataclass(frozen=True)
class AvailabilityCheckpoint:
    at_utc: str
    boot_id: str
    seq: int
    state: str
    loop: str
    pid: int
    monotonic_ns: int | None = None
    inputs: dict[str, object] = field(default_factory=dict)
    stale_state: str = UNKNOWN
    reconcile_state: str = UNKNOWN
    order_rtt_state: str = UNKNOWN

    def to_dict(self) -> dict[str, object]:
        return asdict(self)

    @classmethod
    def from_dict(cls, raw: object) -> AvailabilityCheckpoint | None:
        if not isinstance(raw, dict):
            return None
        try:
            monotonic_ns = raw.get("monotonic_ns")
            if monotonic_ns is not None and (
                not isinstance(monotonic_ns, int)
                or isinstance(monotonic_ns, bool)
                or monotonic_ns < 0
            ):
                return None
            seq = raw["seq"]
            pid = raw["pid"]
            if any(
                not isinstance(value, int) or isinstance(value, bool) or value < 0
                for value in (seq, pid)
            ):
                return None
            inputs = raw.get("inputs", {})
            if not isinstance(inputs, dict):
                return None
            checkpoint = cls(
                at_utc=str(raw["at_utc"]),
                boot_id=str(raw["boot_id"]),
                seq=seq,
                state=str(raw.get("state", UNKNOWN)),
                loop=str(raw["loop"]),
                pid=pid,
                monotonic_ns=monotonic_ns,
                inputs=inputs,
                stale_state=str(raw.get("stale_state", UNKNOWN)),
                reconcile_state=str(raw.get("reconcile_state", UNKNOWN)),
                order_rtt_state=str(raw.get("order_rtt_state", UNKNOWN)),
            )
        except (KeyError, TypeError, ValueError):
            return None
        return checkpoint if _parse(checkpoint.at_utc) is not None else None


@dataclass(frozen=True)
class AvailabilitySession:
    session_date: str
    open_at_utc: str
    close_at_utc: str

    def to_dict(self) -> dict[str, str]:
        return asdict(self)


@dataclass(frozen=True)
class AvailabilitySessionAuthority:
    """Complete, externally verified session denominator; never inferred from bot uptime."""

    authority: str
    complete: bool
    coverage_start: str
    coverage_end: str
    closed_dates: tuple[str, ...]
    sessions: tuple[AvailabilitySession, ...]

    def to_dict(self) -> dict[str, object]:
        return {
            "schema": _SESSION_SCHEMA,
            "authority": self.authority,
            "complete": self.complete,
            "coverage_start": self.coverage_start,
            "coverage_end": self.coverage_end,
            "closed_dates": list(self.closed_dates),
            "sessions": [session.to_dict() for session in self.sessions],
        }


@dataclass(frozen=True)
class AvailabilityRollup:
    available_seconds: float
    denominator_seconds: float | None
    ratio: float | None
    verdict: str
    checkpoint_count: int


def session_authority_path(root: str | Path) -> Path:
    return Path(root).resolve() / "availability_sessions.json"


def write_session_authority(
    root: str | Path, authority: AvailabilitySessionAuthority
) -> None:
    """Persist an explicit schedule supplied by a verified external authority.

    This function does not manufacture normal-day hours. Callers must supply actual open/close
    instants, including any early close, and mark the covered window complete.
    """
    if _validated_sessions(authority) is None:
        raise ValueError("availability session authority is invalid or overlapping")
    write_json(session_authority_path(root), authority.to_dict())


def read_session_authority(
    root: str | Path,
) -> AvailabilitySessionAuthority | None:
    try:
        raw = read_json_or_none(session_authority_path(root))
    except (OSError, TypeError, ValueError):
        return None
    if not isinstance(raw, dict) or raw.get("schema") != _SESSION_SCHEMA:
        return None
    rows = raw.get("sessions")
    authority = raw.get("authority")
    complete = raw.get("complete")
    coverage_start = raw.get("coverage_start")
    coverage_end = raw.get("coverage_end")
    closed_dates = raw.get("closed_dates")
    if (
        not isinstance(authority, str)
        or not authority.strip()
        or not isinstance(complete, bool)
        or not isinstance(coverage_start, str)
        or not isinstance(coverage_end, str)
        or not isinstance(closed_dates, list)
        or any(not isinstance(value, str) for value in closed_dates)
        or not isinstance(rows, list)
    ):
        return None
    sessions: list[AvailabilitySession] = []
    for row in rows:
        if not isinstance(row, dict):
            return None
        opened = row.get("open_at_utc")
        closed = row.get("close_at_utc")
        session_date = row.get("session_date")
        if (
            not isinstance(session_date, str)
            or not isinstance(opened, str)
            or not isinstance(closed, str)
        ):
            return None
        sessions.append(AvailabilitySession(session_date, opened, closed))
    result = AvailabilitySessionAuthority(
        authority,
        complete,
        coverage_start,
        coverage_end,
        tuple(closed_dates),
        tuple(sessions),
    )
    return result if _validated_sessions(result) is not None else None


def _validated_sessions(
    authority: AvailabilitySessionAuthority,
) -> list[tuple[datetime, datetime]] | None:
    try:
        coverage_start = date.fromisoformat(authority.coverage_start)
        coverage_end = date.fromisoformat(authority.coverage_end)
    except (TypeError, ValueError):
        return None
    if coverage_end < coverage_start:
        return None
    expected_dates = {
        coverage_start + timedelta(days=offset)
        for offset in range((coverage_end - coverage_start).days + 1)
    }
    try:
        closed_dates = {date.fromisoformat(value) for value in authority.closed_dates}
    except (TypeError, ValueError):
        return None
    if len(closed_dates) != len(authority.closed_dates) or not closed_dates <= expected_dates:
        return None
    parsed: list[tuple[datetime, datetime]] = []
    session_dates: set[date] = set()
    for session in authority.sessions:
        try:
            session_date = date.fromisoformat(session.session_date)
        except (TypeError, ValueError):
            return None
        opened = _parse(session.open_at_utc)
        closed = _parse(session.close_at_utc)
        if (
            opened is None
            or closed is None
            or closed <= opened
            or not coverage_start <= session_date <= coverage_end
            or session_date in session_dates
        ):
            return None
        session_dates.add(session_date)
        parsed.append((opened, closed))
    parsed.sort()
    if any(current[0] < previous[1] for previous, current in pairwise(parsed)):
        return None
    if session_dates & closed_dates or session_dates | closed_dates != expected_dates:
        return None
    return parsed


def availability_inputs_path(state_root: str | Path, loop: str) -> Path:
    return Path(state_root).resolve() / f"availability_inputs_{loop}.json"


def write_availability_inputs(
    state_root: str | Path,
    loop: str,
    inputs: AvailabilityInputs,
    *,
    boot_id: str,
) -> None:
    if not boot_id:
        raise ValueError("availability inputs require a non-empty boot_id")
    write_json(
        availability_inputs_path(state_root, loop),
        {"schema": _INPUT_SCHEMA, "boot_id": boot_id, "inputs": inputs.to_dict()},
    )


def read_availability_inputs(
    state_root: str | Path, loop: str, *, boot_id: str
) -> AvailabilityInputs | None:
    try:
        raw = read_json_or_none(availability_inputs_path(state_root, loop))
    except (OSError, TypeError, ValueError):
        return None
    if (
        not isinstance(raw, dict)
        or raw.get("schema") != _INPUT_SCHEMA
        or raw.get("boot_id") != boot_id
    ):
        return None
    return AvailabilityInputs.from_dict(raw.get("inputs"))


def _freshness_state(value: str | None, *, now: datetime, max_age_sec: float) -> str:
    stamped = _parse(value) if value is not None else None
    if stamped is None:
        return UNKNOWN
    age = (now.astimezone(UTC) - stamped).total_seconds()
    if not math.isfinite(age) or age < 0:
        return UNKNOWN
    return GOOD if age <= max_age_sec else BAD


def derive_availability_state(
    inputs: AvailabilityInputs | None,
    *,
    now: datetime,
    max_stale_age_sec: float = 120.0,
    max_reconcile_age_sec: float = 120.0,
) -> tuple[str, str, str, str]:
    if inputs is None:
        return UNKNOWN, UNKNOWN, UNKNOWN, UNKNOWN
    stale = _freshness_state(
        inputs.latest_data_at_utc, now=now, max_age_sec=max_stale_age_sec
    )
    reconcile_fresh = _freshness_state(
        inputs.reconcile_completed_at_utc,
        now=now,
        max_age_sec=max_reconcile_age_sec,
    )
    counts = (inputs.reconcile_blocking_count, inputs.reconcile_divergence_count)
    if reconcile_fresh != GOOD or any(
        value is None or isinstance(value, bool) or value < 0 for value in counts
    ):
        reconcile = BAD if reconcile_fresh == BAD else UNKNOWN
    elif any(value > 0 for value in counts if value is not None):
        reconcile = BAD
    else:
        reconcile = GOOD

    attempts = inputs.order_attempts
    outstanding = inputs.outstanding_orders
    valid_counts = (
        isinstance(attempts, int) and not isinstance(attempts, bool) and attempts >= 0
        and isinstance(outstanding, int) and not isinstance(outstanding, bool) and outstanding >= 0
    )
    if not valid_counts or not inputs.order_telemetry_complete:
        order_rtt = UNKNOWN
    elif attempts == 0 and outstanding == 0 and not inputs.order_rtt_ms:
        order_rtt = NOT_APPLICABLE
    elif attempts == len(inputs.order_rtt_ms) and attempts > 0 and all(
        math.isfinite(value) and value >= 0 for value in inputs.order_rtt_ms
    ):
        order_rtt = (
            GOOD
            if max(inputs.order_rtt_ms) <= inputs.order_rtt_limit_ms
            else BAD
        )
    else:
        order_rtt = UNKNOWN

    axes = (stale, reconcile, order_rtt)
    if BAD in axes:
        overall = BAD
    elif stale == GOOD and reconcile == GOOD and order_rtt in (GOOD, NOT_APPLICABLE):
        overall = GOOD
    else:
        overall = UNKNOWN
    return overall, stale, reconcile, order_rtt


def append_availability_checkpoint(
    state_root: str | Path, checkpoint: AvailabilityCheckpoint
) -> Path:
    stamped = _parse(checkpoint.at_utc)
    if stamped is None:
        raise ValueError("checkpoint at_utc must be a valid timestamp")
    path = Path(state_root).resolve() / f"availability-{stamped.date().isoformat()}.jsonl"
    append_jsonl(path, checkpoint.to_dict())
    return path


def _parse(value: str) -> datetime | None:
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except (TypeError, ValueError):
        return None
    return parsed.replace(tzinfo=UTC) if parsed.tzinfo is None else parsed.astimezone(UTC)


def rollup_availability(
    checkpoints: list[AvailabilityCheckpoint],
    *,
    session_open: datetime | None,
    session_close: datetime | None,
    max_checkpoint_gap_sec: float = 90.0,
    pass_ratio: float = 0.99,
) -> AvailabilityRollup:
    if session_open is None or session_close is None:
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, len(checkpoints))
    start = session_open.astimezone(UTC)
    end = session_close.astimezone(UTC)
    denominator = (end - start).total_seconds()
    if denominator <= 0 or not checkpoints:
        return AvailabilityRollup(
            0.0,
            denominator if denominator > 0 else None,
            None,
            INSUFFICIENT,
            len(checkpoints),
        )
    parsed = sorted(
        ((at, cp) for cp in checkpoints if (at := _parse(cp.at_utc)) is not None),
        key=lambda item: item[0],
    )
    available = 0.0
    for (prev_at, prev), (cur_at, cur) in pairwise(parsed):
        delta = (cur_at - prev_at).total_seconds()
        prev_inputs = AvailabilityInputs.from_dict(prev.inputs)
        cur_inputs = AvailabilityInputs.from_dict(cur.inputs)
        prev_state = derive_availability_state(prev_inputs, now=prev_at)[0]
        cur_state = derive_availability_state(cur_inputs, now=cur_at)[0]
        if not (
            prev_state == GOOD
            and cur_state == GOOD
            and prev.boot_id == cur.boot_id
            and cur.seq == prev.seq + 1
            and prev.monotonic_ns is not None
            and cur.monotonic_ns is not None
            and cur.monotonic_ns > prev.monotonic_ns
            and 0 < delta <= max_checkpoint_gap_sec
        ):
            continue
        interval_start = max(prev_at, start)
        interval_end = min(cur_at, end)
        if interval_end > interval_start:
            available += (interval_end - interval_start).total_seconds()
    ratio = min(1.0, available / denominator)
    return AvailabilityRollup(
        available,
        denominator,
        ratio,
        PASS if ratio >= pass_ratio else FAIL,
        len(parsed),
    )


def load_availability_rollup(
    root: str | Path,
    *,
    max_checkpoint_gap_sec: float = 90.0,
    pass_ratio: float = 0.99,
    required_start_date: str | None = None,
    required_end_date: str | None = None,
    required_session_dates: tuple[str, ...] = (),
) -> AvailabilityRollup:
    """Load one mode partition and recompute availability from raw persisted evidence.

    Missing/incomplete/corrupt session authority or corrupt checkpoint input is fail-closed as
    INSUFFICIENT. The stored derived state is deliberately ignored by ``rollup_availability``.
    """
    authority = read_session_authority(root)
    if authority is None or not authority.complete or not authority.sessions:
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    sessions = _validated_sessions(authority)
    if sessions is None:
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    if (required_start_date is None) != (required_end_date is None):
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    if required_start_date is not None and required_end_date is not None:
        try:
            required_start = date.fromisoformat(required_start_date)
            required_end = date.fromisoformat(required_end_date)
            coverage_start = date.fromisoformat(authority.coverage_start)
            coverage_end = date.fromisoformat(authority.coverage_end)
        except (TypeError, ValueError):
            return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
        if (
            required_end < required_start
            or required_start < coverage_start
            or required_end > coverage_end
        ):
            return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
        sessions = sorted(
            (
                _parse(session.open_at_utc),
                _parse(session.close_at_utc),
            )
            for session in authority.sessions
            if required_start <= date.fromisoformat(session.session_date) <= required_end
        )
        # _validated_sessions above proved both values are non-None and close > open.
        sessions = [(opened, closed) for opened, closed in sessions if opened and closed]
        if not sessions:
            return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    authority_session_dates = {session.session_date for session in authority.sessions}
    try:
        required_dates = {date.fromisoformat(value) for value in required_session_dates}
        session_dates = {date.fromisoformat(value) for value in authority_session_dates}
    except (TypeError, ValueError):
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    if not required_dates <= session_dates:
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    checkpoints: list[AvailabilityCheckpoint] = []
    try:
        paths = sorted(Path(root).resolve().glob("availability-*.jsonl"))
        for path in paths:
            for line in path.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                checkpoint = AvailabilityCheckpoint.from_dict(json.loads(line))
                if checkpoint is None:
                    return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
                checkpoints.append(checkpoint)
    except (OSError, TypeError, ValueError, json.JSONDecodeError):
        return AvailabilityRollup(0.0, None, None, INSUFFICIENT, 0)
    denominator = sum((closed - opened).total_seconds() for opened, closed in sessions)
    if not checkpoints:
        return AvailabilityRollup(0.0, denominator, None, INSUFFICIENT, 0)
    available = sum(
        rollup_availability(
            checkpoints,
            session_open=opened,
            session_close=closed,
            max_checkpoint_gap_sec=max_checkpoint_gap_sec,
            pass_ratio=pass_ratio,
        ).available_seconds
        for opened, closed in sessions
    )
    ratio = min(1.0, available / denominator)
    return AvailabilityRollup(
        available,
        denominator,
        ratio,
        PASS if ratio >= pass_ratio else FAIL,
        len(checkpoints),
    )
