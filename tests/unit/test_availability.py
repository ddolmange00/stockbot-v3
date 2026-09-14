from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.app.runtime.availability import (
    BAD,
    GOOD,
    INSUFFICIENT,
    NOT_APPLICABLE,
    PASS,
    UNKNOWN,
    AvailabilityCheckpoint,
    AvailabilityInputs,
    AvailabilitySession,
    AvailabilitySessionAuthority,
    derive_availability_state,
    load_availability_rollup,
    rollup_availability,
    write_session_authority,
)

_OPEN = datetime(2026, 7, 21, 0, 0, tzinfo=UTC)


def _cp(sec: int, seq: int, *, boot: str = "a", state: str = GOOD):
    stamped = (_OPEN + timedelta(seconds=sec)).isoformat()
    inputs = AvailabilityInputs(
        latest_data_at_utc=stamped,
        reconcile_completed_at_utc=stamped,
        reconcile_blocking_count=0,
        reconcile_divergence_count=0,
        order_attempts=0,
        outstanding_orders=0,
        order_telemetry_complete=True,
    )
    if state != GOOD:
        inputs = AvailabilityInputs(
            **{**inputs.__dict__, "latest_data_at_utc": None}
        )
    return AvailabilityCheckpoint(
        at_utc=stamped,
        boot_id=boot,
        seq=seq,
        state=state,
        loop="observe",
        pid=123,
        monotonic_ns=sec * 1_000_000_000,
        inputs=inputs.to_dict(),
    )


def test_tri_state_requires_fresh_data_reconcile_and_verified_no_order_neutrality():
    inputs = AvailabilityInputs(
        latest_data_at_utc=_OPEN.isoformat(),
        reconcile_completed_at_utc=_OPEN.isoformat(),
        reconcile_blocking_count=0,
        reconcile_divergence_count=0,
        order_attempts=0,
        outstanding_orders=0,
        order_telemetry_complete=True,
    )
    assert derive_availability_state(inputs, now=_OPEN) == (
        GOOD, GOOD, GOOD, NOT_APPLICABLE
    )


def test_tri_state_never_promotes_missing_future_or_diverged_inputs():
    missing = AvailabilityInputs(None, None, None, None, None, None)
    assert derive_availability_state(missing, now=_OPEN)[0] == UNKNOWN
    future = AvailabilityInputs(
        (_OPEN + timedelta(seconds=1)).isoformat(),
        _OPEN.isoformat(), 0, 0, 0, 0, order_telemetry_complete=True,
    )
    assert derive_availability_state(future, now=_OPEN)[0] == UNKNOWN
    diverged = AvailabilityInputs(
        _OPEN.isoformat(), _OPEN.isoformat(), 0, 1, 0, 0,
        order_telemetry_complete=True,
    )
    assert derive_availability_state(diverged, now=_OPEN)[0] == BAD


def test_order_rtt_is_good_bad_or_unknown_from_complete_attempt_telemetry():
    base = {
        "latest_data_at_utc": _OPEN.isoformat(),
        "reconcile_completed_at_utc": _OPEN.isoformat(),
        "reconcile_blocking_count": 0,
        "reconcile_divergence_count": 0,
        "order_attempts": 1,
        "outstanding_orders": 0,
        "order_telemetry_complete": True,
        "order_rtt_limit_ms": 5_000.0,
    }
    assert derive_availability_state(
        AvailabilityInputs(**base, order_rtt_ms=(100.0,)), now=_OPEN
    )[3] == GOOD
    assert derive_availability_state(
        AvailabilityInputs(**base, order_rtt_ms=(6_000.0,)), now=_OPEN
    )[3] == BAD
    assert derive_availability_state(
        AvailabilityInputs(**base, order_rtt_ms=()), now=_OPEN
    )[3] == UNKNOWN


def test_rollup_uses_explicit_session_denominator_not_observed_span():
    report = rollup_availability(
        [_cp(0, 1), _cp(30, 2), _cp(60, 3)],
        session_open=_OPEN,
        session_close=_OPEN + timedelta(seconds=120),
        max_checkpoint_gap_sec=45.0,
        pass_ratio=0.99,
    )
    assert report.available_seconds == 60.0
    assert report.denominator_seconds == 120.0
    assert report.ratio == 0.5
    assert report.verdict == "FAIL"


def test_gap_boot_change_or_non_good_checkpoint_never_earns_uptime():
    checkpoints = [
        _cp(0, 1),
        _cp(30, 2),
        _cp(100, 3),
        _cp(120, 4, boot="b"),
        _cp(150, 5, boot="b", state="UNKNOWN"),
    ]
    report = rollup_availability(
        checkpoints,
        session_open=_OPEN,
        session_close=_OPEN + timedelta(seconds=180),
        max_checkpoint_gap_sec=45.0,
    )
    assert report.available_seconds == 30.0


def test_missing_session_authority_or_checkpoints_is_insufficient():
    missing_session = rollup_availability([_cp(0, 1)], session_open=None, session_close=None)
    missing_data = rollup_availability(
        [], session_open=_OPEN, session_close=_OPEN + timedelta(seconds=60)
    )
    assert missing_session.verdict == INSUFFICIENT
    assert missing_data.verdict == INSUFFICIENT
    assert missing_session.verdict != PASS and missing_data.verdict != PASS


def test_full_consecutive_session_passes():
    report = rollup_availability(
        [_cp(0, 1), _cp(30, 2), _cp(60, 3)],
        session_open=_OPEN,
        session_close=_OPEN + timedelta(seconds=60),
        max_checkpoint_gap_sec=30.0,
        pass_ratio=0.99,
    )
    assert report.ratio == 1.0
    assert report.verdict == PASS


def test_monotonic_regression_never_earns_uptime():
    first = _cp(0, 1)
    second = _cp(30, 2)
    second = AvailabilityCheckpoint(
        **{**second.__dict__, "monotonic_ns": first.monotonic_ns}
    )
    report = rollup_availability(
        [first, second],
        session_open=_OPEN,
        session_close=_OPEN + timedelta(seconds=30),
        max_checkpoint_gap_sec=45.0,
    )
    assert report.available_seconds == 0.0


def test_loader_requires_complete_explicit_session_authority(tmp_path):
    assert load_availability_rollup(tmp_path).verdict == INSUFFICIENT
    write_session_authority(
        tmp_path,
        AvailabilitySessionAuthority(
            authority="verified-test-schedule",
            complete=True,
            coverage_start="2026-07-21",
            coverage_end="2026-07-21",
            closed_dates=(),
            sessions=(
                AvailabilitySession(
                    session_date="2026-07-21",
                    open_at_utc=_OPEN.isoformat(),
                    close_at_utc=(_OPEN + timedelta(seconds=60)).isoformat(),
                ),
            ),
        ),
    )
    for cp in (_cp(0, 1), _cp(30, 2), _cp(60, 3)):
        from stockbot.app.runtime.availability import append_availability_checkpoint

        append_availability_checkpoint(tmp_path, cp)
    report = load_availability_rollup(tmp_path, max_checkpoint_gap_sec=30.0)
    assert report.ratio == 1.0
    assert report.verdict == PASS


def test_loader_rejects_incomplete_or_corrupt_authority(tmp_path):
    write_session_authority(
        tmp_path,
        AvailabilitySessionAuthority(
            authority="partial-test-schedule",
            complete=False,
            coverage_start="2026-07-21",
            coverage_end="2026-07-21",
            closed_dates=(),
            sessions=(
                AvailabilitySession(
                    session_date="2026-07-21",
                    open_at_utc=_OPEN.isoformat(),
                    close_at_utc=(_OPEN + timedelta(seconds=60)).isoformat(),
                ),
            ),
        ),
    )
    assert load_availability_rollup(tmp_path).verdict == INSUFFICIENT
    (tmp_path / "availability_sessions.json").write_text("{broken", encoding="utf-8")
    assert load_availability_rollup(tmp_path).verdict == INSUFFICIENT


def test_loader_rejects_authority_that_does_not_cover_required_trade_window(tmp_path):
    write_session_authority(
        tmp_path,
        AvailabilitySessionAuthority(
            authority="verified-test-schedule",
            complete=True,
            coverage_start="2026-07-21",
            coverage_end="2026-07-21",
            closed_dates=(),
            sessions=(
                AvailabilitySession(
                    session_date="2026-07-21",
                    open_at_utc=_OPEN.isoformat(),
                    close_at_utc=(_OPEN + timedelta(seconds=60)).isoformat(),
                ),
            ),
        ),
    )
    report = load_availability_rollup(
        tmp_path,
        required_start_date="2026-07-20",
        required_end_date="2026-07-21",
    )
    assert report.verdict == INSUFFICIENT
    assert report.ratio is None


def test_loader_selects_required_session_by_market_date_even_if_authority_unsorted(tmp_path):
    later = _OPEN + timedelta(days=1)
    write_session_authority(
        tmp_path,
        AvailabilitySessionAuthority(
            authority="verified-test-schedule",
            complete=True,
            coverage_start="2026-07-21",
            coverage_end="2026-07-22",
            closed_dates=(),
            sessions=(
                AvailabilitySession(
                    session_date="2026-07-22",
                    open_at_utc=later.isoformat(),
                    close_at_utc=(later + timedelta(seconds=120)).isoformat(),
                ),
                AvailabilitySession(
                    session_date="2026-07-21",
                    open_at_utc=_OPEN.isoformat(),
                    close_at_utc=(_OPEN + timedelta(seconds=60)).isoformat(),
                ),
            ),
        ),
    )
    for cp in (_cp(0, 1), _cp(30, 2), _cp(60, 3)):
        from stockbot.app.runtime.availability import append_availability_checkpoint

        append_availability_checkpoint(tmp_path, cp)
    report = load_availability_rollup(
        tmp_path,
        required_start_date="2026-07-21",
        required_end_date="2026-07-21",
        max_checkpoint_gap_sec=30.0,
    )
    assert report.denominator_seconds == 60.0
    assert report.ratio == 1.0


def test_authority_rejects_unclassified_calendar_date(tmp_path):
    with pytest.raises(ValueError, match="invalid or overlapping"):
        write_session_authority(
            tmp_path,
            AvailabilitySessionAuthority(
                authority="verified-test-schedule",
                complete=True,
                coverage_start="2026-07-21",
                coverage_end="2026-07-22",
                closed_dates=(),
                sessions=(
                    AvailabilitySession(
                        session_date="2026-07-21",
                        open_at_utc=_OPEN.isoformat(),
                        close_at_utc=(_OPEN + timedelta(seconds=60)).isoformat(),
                    ),
                ),
            ),
        )


def test_loader_rejects_trade_date_classified_as_closed(tmp_path):
    write_session_authority(
        tmp_path,
        AvailabilitySessionAuthority(
            authority="verified-test-schedule",
            complete=True,
            coverage_start="2026-07-21",
            coverage_end="2026-07-22",
            closed_dates=("2026-07-22",),
            sessions=(
                AvailabilitySession(
                    session_date="2026-07-21",
                    open_at_utc=_OPEN.isoformat(),
                    close_at_utc=(_OPEN + timedelta(seconds=60)).isoformat(),
                ),
            ),
        ),
    )
    report = load_availability_rollup(
        tmp_path,
        required_start_date="2026-07-21",
        required_end_date="2026-07-22",
        required_session_dates=("2026-07-22",),
    )
    assert report.verdict == INSUFFICIENT
    assert report.ratio is None
