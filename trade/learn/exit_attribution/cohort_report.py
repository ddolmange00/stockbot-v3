"""Cohort 측정 리포트 — trade_events 원장 → setup_archetype별 net-R 코호트 스냅샷 (flow/10_exit_attribution/plan.md D3).

학습루프 마지막 고리의 *측정·리포트* 절반: append-only ``trade_events.jsonl`` 을 읽어
:func:`build_closed_trades` 로 페어링하고 :func:`build_cohort_stats`(flat shrinkage)로 setup별 기대
net-R 을 집계한다.

**prior-first(대표님 2026-07-02)**: 이 리포트는 *어느 setup 이 net R 로 돈 버는지 측정*한다 — 이론 prior 로
채운 전략/가중 수치를 shadow 성과로 조정(calibrate)하는 표준 입력. **D3-flat**(owner 2026-06-29): 기존 ``build_cohort_stats`` 의 flat 1단
shrinkage 를 그대로 — 계층 shrinkage(global→style→playbook)는 표본 누적 + D1 taxonomy 선결 후 분리(§5 D1/D3).

순수 절반(:func:`build_cohort_report`)은 I/O 무접촉(TradeEvent[] → dict)·결정론·단위테스트 가능. I/O 절반
(:func:`read_trade_events`)은 ``read_jsonl`` 재사용(원칙 D·신규 I/O 미발명). order_loop 무접촉(offline/batch).
"""

from __future__ import annotations

import logging
from collections.abc import Iterable, Sequence
from pathlib import Path

from trade.learn.exit_attribution.closed_trade_builder import build_closed_trades
from trade.learn.exit_attribution.journal_writer import TRADE_EVENTS_STEM
from trade.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus
from trade.shared.quant.trade_journal_cohort import build_cohort_stats
from trade.shared.utils.atomic_json import read_jsonl
from trade.shared.utils.log_partition import dated_log_partition_paths

logger = logging.getLogger(__name__)

COHORT_REPORT_VERSION = 1


def summarize_leg_firing(trades: Sequence[ClosedTrade]) -> dict:
    """ClosedTrade[] → 불타기(pyramid)·2차진입(ladder) leg **실발화** 집계 (순수·결정론).

    M1(#12t) 이 복원한 ``TradeFill`` leg 메타(``is_pyramid``/``pyramid_count``/``tranche_id``)의 소비자
    (원칙 D — 신규 필드는 소비처가 있어야 dead 가 아니다). owner 의 "#12 leg 메타 태깅+실발화 검증" 완결:
    태깅(M1) 위에 **얼마나 자주 실제로 발화했나**를 원장에서 센다. 진입 leg1 은 ``_emit_fill`` 경로라 leg
    메타 default(None/False) → 불타기·사다리 add 만 카운트(entry 는 미포함). 0 이면 "샘플에 승자추세 부재로
    미발화"(버그 아님)를 정직 표면화 — shadow 표본이 커지면 이 수치가 실동적화 검증의 1급 입력이 된다.
    """
    pyramid_fills = 0
    pyramid_trades = 0
    max_pyramid_count = 0
    ladder_add_fills = 0
    ladder_trades = 0
    for t in trades:
        has_pyr = has_ladder = False
        for f in t.fills:
            if f.is_pyramid:
                pyramid_fills += 1
                has_pyr = True
                if f.pyramid_count is not None:
                    max_pyramid_count = max(max_pyramid_count, f.pyramid_count)
            if f.tranche_id is not None:  # 사다리 add leg(진입 leg1 은 tranche_id None)
                ladder_add_fills += 1
                has_ladder = True
        pyramid_trades += has_pyr
        ladder_trades += has_ladder
    return {
        "pyramid_add_fills": pyramid_fills,
        "pyramid_trades": pyramid_trades,
        "max_pyramid_count": max_pyramid_count,
        "ladder_add_fills": ladder_add_fills,
        "ladder_trades": ladder_trades,
    }


def trade_event_partition_paths(log_dir: str | Path) -> list[Path]:
    """파티션 디렉토리의 trade_events 파일들 — legacy 단일 + 날짜파티션, 결정론 정렬(D4-S1 span).

    전환-안전 span: legacy ``trade_events.jsonl``(날짜파티션 前 누적) + ``trade_events-YYYY-MM-DD.jsonl``
    (D4 신규). ``build_closed_trades`` 가 event_id 로 멱등 dedup 하므로 둘 다 읽어도 안전(전환 중 orphan 0).
    정렬 = legacy 먼저 → 날짜 오름차순(swing CLOSE day-3 가 ENTRY day-1 과 cross-file 페어링되도록 전부 포함).
    ⚠️ 압축(.gz·D4-S3)은 미포함(raw-only reader) — legacy + 활성/닫힌-미압축 날짜로 충분(압축은 reader 별도 후속).
    공통 ``dated_log_partition_paths`` 위임(전 로그 클래스 1소스).
    """
    return dated_log_partition_paths(log_dir, TRADE_EVENTS_STEM)


def read_trade_events_span(log_dir: str | Path) -> tuple[list[TradeEvent], int]:
    """파티션 디렉토리의 모든 trade_events 파티션을 span-read → (TradeEvent[], malformed_skipped).

    legacy 단일 + 날짜파티션(D4). 연결 순서 = :func:`trade_event_partition_paths`(결정론). 파일별 malformed
    count 합산. 어느 파일이든 JSON 라인 손상은 :func:`read_trade_events` 가 raise(무결성 표면화·silent 금지).
    """
    events: list[TradeEvent] = []
    malformed = 0
    for path in trade_event_partition_paths(log_dir):
        ev, m = read_trade_events(path)
        events.extend(ev)
        malformed += m
    return events, malformed


def read_trade_events(path: str | Path) -> tuple[list[TradeEvent], int]:
    """``trade_events.jsonl`` → (TradeEvent[], malformed_skipped).

    파일 부재 → ``([], 0)``. JSON 라인 자체 손상은 ``read_jsonl`` 이 raise(파일 무결성 표면화·silent 금지).
    개별 record 의 구조 위반(필수 필드 결손·잘못된 event_type)은 honest-skip + 경고 + count — 한 줄이 배치를
    죽이지 않게(builder per-trade 격리 철학과 정합). 반환 count 는 리포트 funnel 투명성에 노출(날조 금지).
    """
    rows = read_jsonl(path)  # corrupt JSON line → json.JSONDecodeError (data integrity surfaced)
    events: list[TradeEvent] = []
    malformed = 0
    for i, row in enumerate(rows, start=1):
        if not isinstance(row, dict):
            malformed += 1
            logger.warning("read_trade_events: %s line %d not a JSON object — skip", path, i)
            continue
        try:
            events.append(TradeEvent.from_dict(row))
        except (ValueError, TypeError) as exc:
            malformed += 1
            logger.warning(
                "read_trade_events: %s line %d malformed event — skip: %s", path, i, exc
            )
    return events, malformed


def build_cohort_report(
    events: Iterable[TradeEvent],
    *,
    mode: str,
    asof_session: str,
    created_at: str,
    run_id: str | None = None,
    git_sha: str | None = None,
    shrinkage_k: float = 10.0,
    malformed_events: int = 0,
) -> dict:
    """TradeEvent[] → cohort 측정 리포트 dict (순수·결정론).

    같은 (events, 메타 인자) → 같은 dict. summary funnel(total/closed/open/eligible)은 "왜 cohort 가 빈손인지"(전부 OPEN·setup
    None·realized_r 결손) 진단을 노출한다. cohorts 는 ``expectancy_r_shrunk`` 내림차순(build_cohort_stats).
    """
    trades = build_closed_trades(events)
    cohorts = build_cohort_stats(trades, shrinkage_k=shrinkage_k)
    # P2-5(flow/13 S00): setup x conviction 등급 복합 축 — 등급별 net-R 단조성(A>B>C) 조정 체크포인트.
    grade_cohorts = build_cohort_stats(trades, shrinkage_k=shrinkage_k, by_grade=True)
    # R1(flow/13 §R): strategy_id 축 — 전략별 net-R 판정(정책 조회 키 = 성과 귀속 키 통일).
    #   구 레코드는 strategy_id=None → _eligible_pairs 가 자동 skip(빈 리스트 허용).
    strategy_cohorts = build_cohort_stats(
        trades, shrinkage_k=shrinkage_k, key_fn=lambda t: t.entry.strategy_id
    )

    closed = sum(1 for t in trades if t.status is TradeStatus.CLOSED)
    open_count = sum(1 for t in trades if t.status is TradeStatus.OPEN)
    # eligible = cohort 입력 자격 통과 trade 수 = Σ cohort.n (setup ∧ realized_r ∧ alpha_eligible).
    eligible = sum(c.n for c in cohorts)

    return {
        "generator": "cohort_report",
        "version": COHORT_REPORT_VERSION,
        "mode": mode,
        "asof_session": asof_session,
        "created_at": created_at,
        "run_id": run_id,
        "git_sha": git_sha,
        "shrinkage_k": shrinkage_k,
        "summary": {
            "total_trades": len(trades),
            "closed_trades": closed,
            "open_trades": open_count,
            "eligible_trades": eligible,
            "cohort_count": len(cohorts),
            "malformed_events_skipped": malformed_events,
        },
        # #12t 실발화: 불타기·2차진입 leg 이 실제로 몇 번 발화했나(M1 leg 메타 소비자·원칙 D).
        "leg_firing": summarize_leg_firing(trades),
        "cohorts": [c.to_dict() for c in cohorts],
        "grade_cohorts": [c.to_dict() for c in grade_cohorts],
        "strategy_cohorts": [c.to_dict() for c in strategy_cohorts],
    }


__all__ = [
    "COHORT_REPORT_VERSION",
    "build_cohort_report",
    "read_trade_events",
    "read_trade_events_span",
    "summarize_leg_firing",
    "trade_event_partition_paths",
]
