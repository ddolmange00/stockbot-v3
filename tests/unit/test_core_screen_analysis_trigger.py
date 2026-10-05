"""SC-3 분석 자동 트리거 — 판정 정책·중복 방지·예산 게이트 잠금(순수 판정 + durable 제출).

잠그는 계약:
  · 2층 상위 중 **최신 분석이 없거나 오래된** 종목만 건다(중복은 DART·KIS 예산 낭비).
  · 이미 열린 job(PENDING/RUNNING)이 있으면 다시 걸지 않는다.
  · 방금 실패한 job 은 쿨다운 동안 재시도하지 않는다(실패 루프 방지).
  · 하루 상한을 넘으면 **건너뛴 사유를 남기고** 다음 실행이 이어받는다(조용한 누락 금지).
  · 자동 생성 job 의 ``actor`` 는 사람 요청과 구분된다 — 상한이 대표님 요청을 눌러선 안 된다.
  · 제출 실패도 삼키지 않고 SKIPPED + 사유로 남는다.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJob,
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
)
from stockbot.analysis.core_screen_analysis_trigger import (
    AUTO_TRIGGER_ACTOR,
    REASON_DAILY_CAP,
    REASON_FRESH_ANALYSIS,
    REASON_JOB_OPEN,
    REASON_NO_ANALYSIS,
    REASON_RECENT_FAILURE,
    REASON_STALE_ANALYSIS,
    AnalysisTriggerPolicy,
    plan_analysis_triggers,
    submit_analysis_triggers,
)
from stockbot.shared.contracts.core_screen_deep import (
    DEEP_ALL_AXES,
    DEEP_ALL_FAMILIES,
    TRIGGER_CREATED,
    TRIGGER_SKIPPED,
    CoreScreenDeepRow,
)

_NOW = datetime(2026, 8, 4, 6, 0, tzinfo=UTC)


def _row(symbol: str, score: float = 80.0) -> CoreScreenDeepRow:
    return CoreScreenDeepRow(
        symbol=symbol, name=f"종목{symbol}", board="KOSPI", sector="유통", sector_code="1011",
        composite_score=score,
        family_scores=dict.fromkeys(DEEP_ALL_FAMILIES, score),
        axis_percentiles=dict.fromkeys(DEEP_ALL_AXES, score),
        axis_values=dict.fromkeys(DEEP_ALL_AXES, 0.1),
        axis_basis=dict.fromkeys(DEEP_ALL_AXES, ""),
        axis_population=dict.fromkeys(DEEP_ALL_AXES, 0),
    )


def _job(symbol: str, status: AnalyzeSymbolJobStatus, *, actor: str = AUTO_TRIGGER_ACTOR,
         requested: datetime = _NOW, completed: datetime | None = None) -> AnalyzeSymbolJob:
    kwargs: dict[str, object] = {
        "request_id": f"analyze-{symbol}-{status.value}",
        "actor": actor,
        "symbol": symbol,
        "fallback_name": symbol,
        "requested_at": requested.isoformat(),
        "status": status,
    }
    if status is not AnalyzeSymbolJobStatus.PENDING:
        kwargs["started_at"] = requested.isoformat()
    if status is AnalyzeSymbolJobStatus.FAILED:
        kwargs["completed_at"] = (completed or requested).isoformat()
        kwargs["detail"] = "worker failed"
    if status is AnalyzeSymbolJobStatus.SUCCEEDED:
        kwargs["completed_at"] = (completed or requested).isoformat()
        kwargs.update(
            analysis_id="a", analysis_revision="r", evidence_set_id="e", surface_snapshot="s"
        )
    return AnalyzeSymbolJob(**kwargs)


def test_symbols_without_a_durable_analysis_are_queued():
    plans = plan_analysis_triggers(
        [_row("000001", 90.0), _row("000002", 80.0)],
        analysis_pit_by_symbol={}, jobs=[], now=_NOW,
    )

    assert [p.symbol for p in plans] == ["000001", "000002"]
    assert all(p.create for p in plans)
    assert all(p.reason == REASON_NO_ANALYSIS for p in plans)


def test_fresh_analysis_is_not_reanalyzed_but_a_stale_one_is():
    fresh = (_NOW - timedelta(days=2)).isoformat()
    stale = (_NOW - timedelta(days=30)).isoformat()

    plans = plan_analysis_triggers(
        [_row("000001", 90.0), _row("000002", 80.0)],
        analysis_pit_by_symbol={"000001": fresh, "000002": stale},
        jobs=[], now=_NOW,
    )

    by_symbol = {p.symbol: p for p in plans}
    assert by_symbol["000001"].create is False
    assert by_symbol["000001"].reason.startswith(REASON_FRESH_ANALYSIS)
    assert by_symbol["000002"].create is True
    assert by_symbol["000002"].reason == REASON_STALE_ANALYSIS


def test_open_job_blocks_a_duplicate_request():
    for status in (AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING):
        plans = plan_analysis_triggers(
            [_row("000001")], analysis_pit_by_symbol={}, jobs=[_job("000001", status)], now=_NOW,
        )
        assert plans[0].create is False and plans[0].reason == REASON_JOB_OPEN


def test_recent_failure_is_not_retried_immediately_but_an_old_one_is():
    recent = _job(
        "000001", AnalyzeSymbolJobStatus.FAILED,
        requested=_NOW - timedelta(hours=2), completed=_NOW - timedelta(hours=1),
    )
    old = _job(
        "000001", AnalyzeSymbolJobStatus.FAILED,
        requested=_NOW - timedelta(days=9), completed=_NOW - timedelta(days=9),
    )

    blocked = plan_analysis_triggers(
        [_row("000001")], analysis_pit_by_symbol={}, jobs=[recent], now=_NOW
    )
    assert blocked[0].create is False and blocked[0].reason == REASON_RECENT_FAILURE

    retried = plan_analysis_triggers(
        [_row("000001")], analysis_pit_by_symbol={}, jobs=[old], now=_NOW
    )
    assert retried[0].create is True


def test_daily_cap_counts_only_this_actor_and_leaves_a_reason():
    policy = AnalysisTriggerPolicy(daily_cap=2, top_n=5)
    manual = _job("000009", AnalyzeSymbolJobStatus.SUCCEEDED, actor="desk")
    rows = [_row(f"00000{i}", 90.0 - i) for i in range(1, 6)]

    plans = plan_analysis_triggers(
        rows, analysis_pit_by_symbol={}, jobs=[manual], now=_NOW, policy=policy
    )

    created = [p for p in plans if p.create]
    skipped = [p for p in plans if not p.create]
    assert len(created) == 2                      # 상위 2개만(사람 요청은 예산을 먹지 않는다)
    assert [p.symbol for p in created] == ["000001", "000002"]
    assert all(p.reason.startswith(REASON_DAILY_CAP) for p in skipped)


def test_jobs_created_today_by_this_actor_consume_the_cap():
    policy = AnalysisTriggerPolicy(daily_cap=2, top_n=5)
    already = _job(
        "000009", AnalyzeSymbolJobStatus.SUCCEEDED,
        requested=_NOW - timedelta(hours=3),
        completed=_NOW - timedelta(hours=2),
    )

    plans = plan_analysis_triggers(
        [_row(f"00000{i}") for i in range(1, 4)],
        analysis_pit_by_symbol={}, jobs=[already], now=_NOW, policy=policy,
    )

    assert sum(1 for p in plans if p.create) == 1


def test_only_the_top_n_rows_are_considered():
    policy = AnalysisTriggerPolicy(top_n=2)
    plans = plan_analysis_triggers(
        [_row(f"00000{i}", 90.0 - i) for i in range(1, 6)],
        analysis_pit_by_symbol={}, jobs=[], now=_NOW, policy=policy,
    )
    assert [p.symbol for p in plans] == ["000001", "000002"]


def test_naive_now_is_rejected():
    with pytest.raises(ValueError):
        plan_analysis_triggers([], analysis_pit_by_symbol={}, jobs=[], now=datetime(2026, 8, 4))


# ══════════════════════════════════════════════════════════════════════════════════════
# durable 제출
# ══════════════════════════════════════════════════════════════════════════════════════


def test_submission_creates_durable_jobs_with_the_auto_actor(tmp_path):
    plans = plan_analysis_triggers(
        [_row("000001"), _row("000002")], analysis_pit_by_symbol={}, jobs=[], now=_NOW
    )

    receipts = submit_analysis_triggers(tmp_path, plans, now=_NOW)

    assert [r.state for r in receipts] == [TRIGGER_CREATED, TRIGGER_CREATED]
    stored = AnalyzeSymbolJobStore(tmp_path).load_all().jobs
    assert {job.symbol for job in stored} == {"000001", "000002"}
    assert all(job.actor == AUTO_TRIGGER_ACTOR for job in stored)
    assert all(job.status is AnalyzeSymbolJobStatus.PENDING for job in stored)
    assert all(r.request_id for r in receipts)


def test_skipped_plans_are_recorded_without_creating_jobs(tmp_path):
    plans = plan_analysis_triggers(
        [_row("000001")], analysis_pit_by_symbol={"000001": _NOW.isoformat()},
        jobs=[], now=_NOW,
    )

    receipts = submit_analysis_triggers(tmp_path, plans, now=_NOW)

    assert receipts[0].state == TRIGGER_SKIPPED and receipts[0].reason
    assert AnalyzeSymbolJobStore(tmp_path).load_all().jobs == ()


def test_invalid_symbol_becomes_a_skipped_receipt_not_a_crash(tmp_path):
    """job 계약이 거부하는 코드(KRX 6자 단축코드가 아닌 것)는 건너뜀 영수증이 된다 — 조용히 사라지면 화면이
    거짓말한다. 영문을 섞은 단축코드(``0013V0``)는 2026-10-06 부터 정상 코드다."""
    plans = plan_analysis_triggers(
        [_row("0013v0")], analysis_pit_by_symbol={}, jobs=[], now=_NOW
    )

    receipts = submit_analysis_triggers(tmp_path, plans, now=_NOW)

    assert receipts[0].state == TRIGGER_SKIPPED
    assert receipts[0].reason.startswith("submit_failed:")
    assert AnalyzeSymbolJobStore(tmp_path).load_all().jobs == ()


def test_policy_rejects_incoherent_values():
    for kwargs in ({"top_n": 0}, {"max_analysis_age_days": 0}, {"daily_cap": -1}, {"actor": " "}):
        with pytest.raises(ValueError):
            AnalysisTriggerPolicy(**kwargs)
