"""SC-3 — 2층 상위 종목에 **심층 분석을 자동으로 걸어 주는** 정책(순수 판정 + 영속 제출 분리).

## 왜 자동 트리거인가

스크린이 "이 종목을 깊게 보라"고 골라 놓고도 사람이 클릭해야 분석이 돌면, 상위 종목 대부분은
영영 분석되지 않는다(전 종목 분석은 1건 수초 × 수백이라 불가라서 2층으로 좁힌 것이다). 그래서
2층 상위는 **분석 job 이 자동으로 대기열에 들어가고**, KR 분석 작업
(``scripts/ops/data_jobs/company_analysis.py --market KR`` — 대기 요청을 먼저 소화)이 장외에 소비한다. 이 모듈은 그 job 을 만드는 **정책**만 소유한다 — 분석 자체는 하지 않는다.

## 하지 않는 것

* 주문·편입을 만들지 않는다. ``ANALYZE_SYMBOL`` job 은 읽기 전용 분석 요청이고, 편입은 계속
  데스크의 분석 → 편입 버튼(``portfolio_admission_jobs``)만 만든다.
* **이미 최신 분석이 있는 종목을 다시 걸지 않는다.** 분석 1건이 DART·KIS 를 수십 콜 부르므로
  중복은 그대로 외부 API 예산 낭비다.
* 예산을 넘겨 무한히 쌓지 않는다 — 하루 상한을 넘으면 **건너뛴 사유를 남기고** 다음 실행이 이어받는다.

판정(:func:`plan_analysis_triggers`)은 순수 함수이고, 영속(:func:`submit_analysis_triggers`)만
파일을 만진다. 그래서 "무엇을 왜 걸었나"를 네트워크·디스크 없이 테스트할 수 있다.
"""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJob,
    AnalyzeSymbolJobError,
    AnalyzeSymbolJobStatus,
    submit_analyze_symbol,
)
from stockbot.shared.contracts.core_screen_deep import (
    TRIGGER_CREATED,
    TRIGGER_SKIPPED,
    CoreScreenDeepRow,
    DeepAnalysisTrigger,
)

_KST = ZoneInfo("Asia/Seoul")

# 자동 생성 job 의 actor. 사람이 누른 요청(``desk``)과 **반드시 구분**된다 — 하루 상한과 감사는
# 자동분만 세야 하고, 대표님이 직접 요청한 분석이 자동 예산에 눌리면 안 된다.
AUTO_TRIGGER_ACTOR = "core_screen_auto"

# 판정 사유(문자열이 그대로 스냅샷·화면에 실린다).
REASON_NO_ANALYSIS = "durable_analysis_missing"
REASON_STALE_ANALYSIS = "durable_analysis_stale"
REASON_FRESH_ANALYSIS = "durable_analysis_fresh"
REASON_JOB_OPEN = "job_already_open"
REASON_RECENT_FAILURE = "recent_failed_job"
REASON_DAILY_CAP = "daily_cap_reached"


@dataclass(frozen=True)
class AnalysisTriggerPolicy:
    """자동 트리거 정책 — 전부 이름 있는 값(매직넘버 금지).

    ``daily_cap`` 이 예산 게이트다: 분석 1건이 DART·KIS 를 수십 콜 부르고 수초가 걸리므로,
    상위 20 을 매일 전부 새로 도는 것이 아니라 **아직 최신 분석이 없는 것부터** 하루 N 건씩
    채워 나간다(며칠이면 상위권이 전부 최신 분석을 갖게 된다).
    """

    top_n: int = 20
    max_analysis_age_days: int = 7
    failure_cooldown_days: int = 1
    daily_cap: int = 10
    actor: str = AUTO_TRIGGER_ACTOR

    def __post_init__(self) -> None:
        if self.top_n < 1:
            raise ValueError("top_n must be >= 1")
        if self.max_analysis_age_days < 1:
            raise ValueError("max_analysis_age_days must be >= 1")
        if self.failure_cooldown_days < 0:
            raise ValueError("failure_cooldown_days must be >= 0")
        if self.daily_cap < 0:
            raise ValueError("daily_cap must be >= 0")
        if not self.actor.strip():
            raise ValueError("actor is required")


@dataclass(frozen=True)
class PlannedTrigger:
    """한 종목의 판정 결과. ``create=False`` 여도 **사유와 함께** 남는다(블랙박스 금지)."""

    symbol: str
    name: str
    create: bool
    reason: str


def _parse_iso(value: str | None) -> datetime | None:
    if not value:
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed if parsed.tzinfo is not None else None


def _kst_date(value: datetime) -> str:
    return value.astimezone(_KST).strftime("%Y%m%d")


def plan_analysis_triggers(
    rows: Sequence[CoreScreenDeepRow],
    *,
    analysis_pit_by_symbol: Mapping[str, str],
    jobs: Sequence[AnalyzeSymbolJob],
    now: datetime,
    policy: AnalysisTriggerPolicy | None = None,
) -> tuple[PlannedTrigger, ...]:
    """2층 상위 → 만들 job / 건너뛸 job (순수).

    입력은 사실뿐이다: 2층 랭킹 행 · 종목별 durable ``CompanyAnalysis`` 의 ``pit_cutoff`` ·
    현재 job 원장 · 지금 시각. 우선순위는 2층 점수 순이고, 예산이 모자라면 **상위부터** 채운다.
    """
    p = policy or AnalysisTriggerPolicy()
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    today = _kst_date(now)
    stale_before = now - timedelta(days=p.max_analysis_age_days)
    failure_cutoff = now - timedelta(days=p.failure_cooldown_days)

    open_symbols = {
        job.symbol
        for job in jobs
        if job.status in (AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING)
    }
    recently_failed = {
        job.symbol
        for job in jobs
        if job.status is AnalyzeSymbolJobStatus.FAILED
        and (completed := _parse_iso(job.completed_at)) is not None
        and completed >= failure_cutoff
    }
    created_today = sum(
        1
        for job in jobs
        if job.actor == p.actor
        and (requested := _parse_iso(job.requested_at)) is not None
        and _kst_date(requested) == today
    )
    budget = max(0, p.daily_cap - created_today)

    plans: list[PlannedTrigger] = []
    for row in rows[: p.top_n]:
        analysed_at = _parse_iso(analysis_pit_by_symbol.get(row.symbol))
        if row.symbol in open_symbols:
            plans.append(PlannedTrigger(row.symbol, row.name, False, REASON_JOB_OPEN))
            continue
        if analysed_at is not None and analysed_at >= stale_before:
            plans.append(
                PlannedTrigger(
                    row.symbol, row.name, False,
                    f"{REASON_FRESH_ANALYSIS}:{analysed_at.astimezone(_KST):%Y-%m-%d}",
                )
            )
            continue
        if row.symbol in recently_failed:
            plans.append(PlannedTrigger(row.symbol, row.name, False, REASON_RECENT_FAILURE))
            continue
        reason = REASON_NO_ANALYSIS if analysed_at is None else REASON_STALE_ANALYSIS
        if budget <= 0:
            plans.append(
                PlannedTrigger(
                    row.symbol, row.name, False,
                    f"{REASON_DAILY_CAP}:{p.daily_cap}({reason})",
                )
            )
            continue
        budget -= 1
        plans.append(PlannedTrigger(row.symbol, row.name, True, reason))
    return tuple(plans)


def submit_analysis_triggers(
    state_dir: str | Path,
    plans: Sequence[PlannedTrigger],
    *,
    now: datetime,
    policy: AnalysisTriggerPolicy | None = None,
) -> tuple[DeepAnalysisTrigger, ...]:
    """판정 결과를 durable ``ANALYZE_SYMBOL`` job 으로 제출하고 **영수증**을 돌려준다.

    제출 실패(계약 위반 등)는 삼키지 않고 ``SKIPPED`` + 사유로 남긴다 — 조용히 사라지면 화면은
    "걸렸다"고 믿고 워커는 영원히 돌지 않는다.
    """
    p = policy or AnalysisTriggerPolicy()
    receipts: list[DeepAnalysisTrigger] = []
    for plan in plans:
        if not plan.create:
            receipts.append(
                DeepAnalysisTrigger(
                    symbol=plan.symbol, name=plan.name,
                    state=TRIGGER_SKIPPED, reason=plan.reason,
                )
            )
            continue
        try:
            job = submit_analyze_symbol(
                state_dir,
                symbol=plan.symbol,
                fallback_name=plan.name or plan.symbol,
                actor=p.actor,
                requested_at=now.isoformat(),
            )
        except (AnalyzeSymbolJobError, OSError) as exc:
            receipts.append(
                DeepAnalysisTrigger(
                    symbol=plan.symbol, name=plan.name, state=TRIGGER_SKIPPED,
                    reason=f"submit_failed:{type(exc).__name__}",
                )
            )
            continue
        receipts.append(
            DeepAnalysisTrigger(
                symbol=plan.symbol, name=plan.name, state=TRIGGER_CREATED,
                reason=plan.reason, request_id=job.request_id,
            )
        )
    return tuple(receipts)


__all__ = [
    "AUTO_TRIGGER_ACTOR",
    "REASON_DAILY_CAP",
    "REASON_FRESH_ANALYSIS",
    "REASON_JOB_OPEN",
    "REASON_NO_ANALYSIS",
    "REASON_RECENT_FAILURE",
    "REASON_STALE_ANALYSIS",
    "AnalysisTriggerPolicy",
    "PlannedTrigger",
    "plan_analysis_triggers",
    "submit_analysis_triggers",
]
