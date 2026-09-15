from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.markets.us.sources.kis_us_quote_feed import UsMinuteBar
from stockbot.strategies.us_intraday import (
    UsIntradayBuild,
    UsIntradayRequest,
    UsIntradayThresholds,
    append_us_intraday_evidence,
    build_us_intraday_evidence,
    build_us_intraday_evidence_record,
    intraday_candidate_types,
    intraday_threshold_hits,
)


def _request() -> UsIntradayRequest:
    return UsIntradayRequest(
        symbol="MOMO",
        prior_close=100.0,
        prior_high=102.0,
        prior_low=98.0,
        average_daily_volume20=39_000.0,
        excd="NAS",
    )


def _bars(*, count: int = 31, first_minute: int = 0) -> list[UsMinuteBar]:
    start = datetime(2026, 7, 10, 9, 30) + timedelta(minutes=first_minute)
    rows = []
    for index in range(count):
        stamp = start + timedelta(minutes=index)
        close = 103.0 + 3.0 * index / max(1, count - 2)
        rows.append(UsMinuteBar(
            date=stamp.strftime("%Y%m%d"),
            time=stamp.strftime("%H%M%S"),
            open=103.0 if index == 0 else close - 0.08,
            high=close + 0.1,
            low=close - 0.15,
            close=close,
            volume=200.0,
        ))
    return rows


def test_complete_minutes_produce_actual_gap_and_time_adjusted_momentum() -> None:
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)  # 10:00:30 ET
    evidence = build_us_intraday_evidence(_request(), _bars(), now=now).evidence

    assert evidence is not None
    assert evidence.completed_bars == 30  # forming 10:00 ET bar is excluded
    assert evidence.open == 103.0
    assert evidence.last < _bars()[-1].close
    assert evidence.gap_pct == pytest.approx(3.0)
    assert evidence.projected_rvol == pytest.approx(2.0)
    assert evidence.orb_high > evidence.open
    assert evidence.orb_high_15m >= evidence.orb_high
    assert intraday_candidate_types(
        evidence,
        prior_high=102.0,
        corporate_action_suspected=False,
        thresholds=UsIntradayThresholds(),
    ) == ("GAP_FOLLOW",)   # STR-3: INTRADAY_MOMENTUM 유형 폐기


def test_missing_opening_bar_never_invents_an_open_or_gap() -> None:
    now = datetime(2026, 7, 10, 14, 30, tzinfo=UTC)
    assert build_us_intraday_evidence(
        _request(), _bars(count=30, first_minute=1), now=now,
    ).evidence is None


def test_corporate_action_suspicion_blocks_both_intraday_strategy_types() -> None:
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)
    evidence = build_us_intraday_evidence(_request(), _bars(), now=now).evidence
    assert evidence is not None
    assert intraday_candidate_types(
        evidence,
        prior_high=102.0,
        corporate_action_suspected=True,
        thresholds=UsIntradayThresholds(),
    ) == ()


# ══════════════════════════════════════════════════════════════════════════════════════
# U-D 관측 원장 — 슬롯마다 덮어써지는 후보 파일이 지우던 raw 관측값을 전건 영속
# ══════════════════════════════════════════════════════════════════════════════════════


def test_every_refusal_carries_its_own_reason_instead_of_a_bare_none() -> None:
    """``None`` 하나로 뭉개던 6가지 거절을 사후 구분 가능하게(재교정의 1차 근거)."""
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)

    assert build_us_intraday_evidence(_request(), _bars(), now=now).reason is None
    assert build_us_intraday_evidence(
        _request(), _bars(count=30, first_minute=1), now=now,
    ).reason == "MISSING_OPENING_BAR"
    assert build_us_intraday_evidence(
        _request(), _bars(count=10), now=now,
    ).reason == "INSUFFICIENT_COMPLETED_BARS"
    assert build_us_intraday_evidence(
        UsIntradayRequest(
            symbol="MOMO", prior_close=0.0, prior_high=102.0, prior_low=98.0,
            average_daily_volume20=39_000.0,
        ),
        _bars(),
        now=now,
    ).reason == "INVALID_PRIOR_SESSION_INPUT"


def test_evidence_and_reason_are_mutually_exclusive_on_every_path() -> None:
    """단일 진입점 계약 — 증거가 있으면 사유는 없고, 없으면 반드시 사유가 있다."""
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)
    observed = build_us_intraday_evidence(_request(), _bars(), now=now)
    refused = build_us_intraday_evidence(_request(), _bars(count=10), now=now)

    assert observed.evidence is not None and observed.reason is None
    assert refused.evidence is None and refused.reason


def test_threshold_hits_are_the_same_source_the_typing_reads() -> None:
    """원장의 임계 도달 여부와 실제 타입 부여가 어긋날 수 없음을 잠근다."""
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)
    evidence = build_us_intraday_evidence(_request(), _bars(), now=now).evidence
    assert evidence is not None
    hits = intraday_threshold_hits(
        evidence, prior_high=102.0, thresholds=UsIntradayThresholds(),
    )
    assert hits == {
        "gap_up": True,
        "above_prior_high": True,
        "gap_hold": True,
        "momentum_from_open": True,
        "projected_rvol": True,
        "near_session_high": True,
    }
    # 도달 못 한 조건 하나가 곧 그 타입의 부재다(같은 함수를 읽으므로 구조적으로 일치).
    high_bar = UsIntradayThresholds(projected_rvol=99.0)
    assert intraday_threshold_hits(
        evidence, prior_high=102.0, thresholds=high_bar,
    )["projected_rvol"] is False
    assert intraday_candidate_types(
        evidence,
        prior_high=102.0,
        corporate_action_suspected=False,
        thresholds=high_bar,
    ) == ("GAP_FOLLOW",)


def test_an_observed_row_carries_the_raw_measurements_and_the_pit_cutoff() -> None:
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)
    build = build_us_intraday_evidence(_request(), _bars(), now=now)
    row = build_us_intraday_evidence_record(
        _request(),
        build,
        thresholds=UsIntradayThresholds(),
        trading_date="2026-07-10",
        slot="1000",
        at_utc="2026-07-10T14:00:31+00:00",
        pit_cutoff=now.isoformat(),
    )

    assert row["schema_version"] == "us_intraday_evidence.v1"
    assert row["outcome"] == "OBSERVED"
    assert row["reason"] is None
    assert row["slot"] == "1000"
    assert row["trading_date"] == "2026-07-10"
    assert row["pit_cutoff"] == now.isoformat()
    assert row["symbol"] == "MOMO"
    assert row["gap_pct"] == pytest.approx(3.0)
    assert row["projected_rvol"] == pytest.approx(2.0)
    assert row["return_from_open_pct"] == pytest.approx(
        build.evidence.return_from_open_pct
    )
    assert row["near_session_high_pct"] == pytest.approx(
        build.evidence.near_session_high_pct
    )
    assert row["completed_bars"] == 30
    assert row["thresholds"]["projected_rvol"] == 2.0  # 임계 값 동봉(재교정 근거)
    assert row["threshold_hits"]["gap_up"] is True
    assert row["candidate_types"] == ["GAP_FOLLOW"]   # STR-3: INTRADAY_MOMENTUM 유형 폐기
    # 법인행위 veto 는 스캔 계층 소유다 — 여기서 추측하지 않고 미적용임을 명시한다.
    assert row["corporate_action_veto_applied"] is False


def test_a_symbol_that_produced_nothing_is_still_a_row_with_its_reason() -> None:
    """조용한 탈락 금지 — 관측값이 없었다는 사실도 관측 결과다."""
    now = datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC)
    build = build_us_intraday_evidence(_request(), _bars(count=10), now=now)
    row = build_us_intraday_evidence_record(
        _request(),
        build,
        thresholds=UsIntradayThresholds(),
        trading_date="2026-07-10",
        slot="1130",
        at_utc="2026-07-10T15:30:02+00:00",
        pit_cutoff=now.isoformat(),
    )

    assert row["outcome"] == "NO_EVIDENCE"
    assert row["reason"] == "INSUFFICIENT_COMPLETED_BARS"
    assert row["symbol"] == "MOMO"
    assert row["prior_close"] == 100.0  # 요청 맥락은 남고
    for fabricated in ("gap_pct", "projected_rvol", "threshold_hits", "candidate_types"):
        assert fabricated not in row  # 없는 값을 0 이나 빈 리스트로 강등하지 않는다


def test_a_provider_error_is_labelled_as_such_not_as_a_data_shortfall() -> None:
    row = build_us_intraday_evidence_record(
        _request(),
        UsIntradayBuild(None, "PROVIDER_ERROR"),
        thresholds=UsIntradayThresholds(),
        trading_date="2026-07-10",
        slot="1400",
        at_utc="2026-07-10T18:00:02+00:00",
        pit_cutoff="2026-07-10T18:00:00+00:00",
        provider_error="PROVIDER_ERROR: TimeoutError",
    )
    assert row["outcome"] == "NO_EVIDENCE"
    assert row["reason"] == "PROVIDER_ERROR: TimeoutError"


def test_rows_partition_by_us_trading_date_so_a_late_slot_stays_in_its_session(
    tmp_path,
) -> None:
    """14:00 ET 는 이미 KST 익일 — 벽시계 파티션이면 한 세션이 두 파일로 쪼개진다."""
    base = tmp_path / "ledger" / "observe"
    for slot, at_utc in (
        ("1000", "2026-07-10T14:00:31+00:00"),
        ("1400", "2026-07-10T18:00:31+00:00"),  # KST 로는 2026-07-11 03:00
    ):
        append_us_intraday_evidence(base, build_us_intraday_evidence_record(
            _request(),
            build_us_intraday_evidence(
                _request(), _bars(), now=datetime(2026, 7, 10, 14, 0, 30, tzinfo=UTC),
            ),
            thresholds=UsIntradayThresholds(),
            trading_date="2026-07-10",
            slot=slot,
            at_utc=at_utc,
            pit_cutoff=at_utc,
        ))

    written = sorted(p.name for p in base.glob("*.jsonl"))
    assert written == ["us_intraday_evidence-2026-07-10.jsonl"]
    rows = [
        json.loads(line)
        for line in (base / written[0]).read_text(encoding="utf-8").splitlines()
    ]
    assert [row["slot"] for row in rows] == ["1000", "1400"]  # append-only·유실 0


def test_a_malformed_trading_date_cannot_forge_a_partition_filename(tmp_path) -> None:
    row = build_us_intraday_evidence_record(
        _request(),
        UsIntradayBuild(None, "PROVIDER_ERROR"),
        thresholds=UsIntradayThresholds(),
        trading_date="../../escape",
        slot="1000",
        at_utc="2026-07-10T14:00:31+00:00",
        pit_cutoff="2026-07-10T14:00:30+00:00",
    )
    with pytest.raises(ValueError, match="session_date must be YYYY-MM-DD"):
        append_us_intraday_evidence(tmp_path, row)


class TestUsScanRunnerSlotWiring:
    """슬롯 라벨 관통과 '전건 기록' 구조를 러너 쪽에서 잠근다."""

    def test_the_slot_label_matches_the_worker_marker_token(self) -> None:
        from stockbot.app.us_scan_runner import parse_slot_arg

        assert parse_slot_arg([]) is None                       # 수동 실행 = 슬롯 없음
        assert parse_slot_arg(["--slot", "1130"]) == "1130"
        assert parse_slot_arg(["--dry-run", "--slot", "1400"]) == "1400"

    def test_a_malformed_slot_fails_loud_instead_of_stamping_a_lie(self) -> None:
        from stockbot.app.us_scan_runner import parse_slot_arg

        for bad in (["--slot"], ["--slot", "11:30"], ["--slot", "2500"], ["--slot", "999"]):
            with pytest.raises(SystemExit):
                parse_slot_arg(bad)

    def test_every_probed_symbol_is_recorded_before_the_evidence_filter(self) -> None:
        """append 가 ``build.evidence is not None`` 분기 **밖**에 있어야 탈락도 행이 된다."""
        import ast
        from pathlib import Path

        source = (
            Path(__file__).resolve().parents[2] / "stockbot/app/us_scan_runner.py"
        ).read_text(encoding="utf-8")
        loaders = [
            node for node in ast.walk(ast.parse(source))
            if isinstance(node, ast.FunctionDef) and node.name == "load_intraday"
        ]
        assert len(loaders) == 1
        parents = {}
        for node in ast.walk(loaders[0]):
            for child in ast.iter_child_nodes(node):
                parents[child] = node
        appends = [
            node for node in ast.walk(loaders[0])
            if isinstance(node, ast.Call)
            and getattr(node.func, "id", None) == "append_us_intraday_evidence"
        ]
        assert len(appends) == 1
        cursor = appends[0]
        while cursor in parents:
            cursor = parents[cursor]
            assert not isinstance(cursor, ast.If), "조용한 탈락 — 조건부 기록 금지"
