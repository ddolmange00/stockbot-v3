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

from stockbot.learning.exit_attribution.closed_trade_builder import build_closed_trades
from stockbot.learning.exit_attribution.journal_writer import TRADE_EVENTS_STEM
from stockbot.learning.trade_journal_cohort import CohortStats, build_cohort_stats
from stockbot.shared.contracts.shadow_comparison import SHADOW_COMPARISON_ARMS
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus
from stockbot.shared.paths import shadow_comparison_book_dir
from stockbot.shared.utils.atomic_json import read_jsonl
from stockbot.shared.utils.log_partition import dated_log_partition_paths
from stockbot.strategies.strategy_spec import resolve_strategy_id

logger = logging.getLogger(__name__)

# W5-L1(2026-07-17): situation·regimexside 축을 additive 로 얹어 v1 → v2. 스키마가 3 코호트 축을
# 획득했음을 다운스트림 diff 에 신호(기존 cohorts/grade/strategy 배열은 byte-parity·version scalar 만 상승).
COHORT_REPORT_VERSION = 2

# W5-L1: situation·regimexside 층화 귀속 리포트의 sparse-cell 하한(prior 10). n < 하한 = 판정 보류.
# ``trade_journal_cohort`` 는 의도적으로 SAMPLE_MIN 을 소유하지 않으므로(CohortStats.to_dict 주석 —
# "모듈이 SAMPLE_MIN 을 소유하지 않음") 소비 레이어인 이 리포트가 표본 충분성을 판정한다. 판정 문구가
# 아니라 표본 부족 플래그/노트만 각인(no-promote·오판 날조 금지).
SITUATION_COHORT_MIN_N = 10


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


def trade_event_partition_paths(
    log_dir: str | Path, *, include_comparison_arms: bool = False,
) -> list[Path]:
    """파티션 디렉토리의 trade_events 파일들 — legacy 단일 + 날짜파티션, 결정론 정렬(D4-S1 span).

    전환-안전 span: legacy ``trade_events.jsonl``(날짜파티션 前 누적) + ``trade_events-YYYY-MM-DD.jsonl``
    (D4 신규). ``build_closed_trades`` 가 event_id 로 멱등 dedup 하므로 둘 다 읽어도 안전(전환 중 orphan 0).
    정렬 = legacy 먼저 → 날짜 오름차순(swing CLOSE day-3 가 ENTRY day-1 과 cross-file 페어링되도록 전부 포함).
    ⚠️ 압축(.gz·D4-S3)은 미포함(raw-only reader) — legacy + 활성/닫힌-미압축 날짜로 충분(압축은 reader 별도 후속).
    공통 ``dated_log_partition_paths`` 위임(전 로그 클래스 1소스).
    """
    roots = [Path(log_dir)]
    if include_comparison_arms:
        roots.extend(shadow_comparison_book_dir(log_dir, arm.value) for arm in SHADOW_COMPARISON_ARMS)
    return [path for root in roots for path in dated_log_partition_paths(root, TRADE_EVENTS_STEM)]


def read_trade_events_span(
    log_dir: str | Path, *, include_comparison_arms: bool = False,
) -> tuple[list[TradeEvent], int]:
    """파티션 디렉토리의 모든 trade_events 파티션을 span-read → (TradeEvent[], malformed_skipped).

    legacy 단일 + 날짜파티션(D4). 연결 순서 = :func:`trade_event_partition_paths`(결정론). 파일별 malformed
    count 합산. 어느 파일이든 JSON 라인 손상은 :func:`read_trade_events` 가 raise(무결성 표면화·silent 금지).
    """
    events: list[TradeEvent] = []
    malformed = 0
    for path in trade_event_partition_paths(
        log_dir, include_comparison_arms=include_comparison_arms,
    ):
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


def _situation_of(t: ClosedTrade) -> str | None:
    """진입 stamped ``strategy_id`` → 레지스트리 situation (W2-S1 8종). 미상/미등록 = None(honest-skip).

    situation 은 strategy_id 의 정적 성격 축(레지스트리 SSOT)이라 진입 시점 별도 스탬프 없이 여기서 파생한다
    — 생산자(order_loop/shadow_lifecycle sink)는 W1-C2 스코프(무접촉)이고, strategy_id 는 이미 EntrySnapshot
    1급 필드로 스탬프되므로 중복 저장 없이 귀속 축을 얻는다(구 레코드도 strategy_id 만 있으면 자동 소급).
    """
    sid = t.entry.strategy_id
    if not sid:
        return None
    spec = resolve_strategy_id(sid)
    return spec.situation if spec is not None else None


def _regime_of(t: ClosedTrade) -> str | None:
    """진입 동결 feature_snapshot 의 ``market_regime`` (scan-time·look-ahead-safe). 부재/비문자열 = None.

    생산자가 아직 market_regime 을 feature_snapshot 에 스탬프하지 않으면 전 레코드 None → regime 축 코호트는
    빈손(honest-skip). strategy_cohorts 가 구 레코드 strategy_id=None 에서 빈손이던 것과 동형의 additive 패턴 —
    생산자가 배선되면 자동 채워진다(prior-first).
    """
    v = t.entry.feature_snapshot.get("market_regime")
    return v if isinstance(v, str) and v else None


def _side_of(t: ClosedTrade) -> str:
    """진입 side (현 long-only → 항상 "LONG"·non-None). SHORT 예약 시 축이 자동 분화된다."""
    return t.entry.side.value


def _regime_side_key(t: ClosedTrade) -> str | None:
    """regime x side 복합 코호트 키. regime 미상이면 None(honest-skip — side 는 항상 존재)."""
    regime = _regime_of(t)
    if regime is None:
        return None
    return f"regime={regime}|side={_side_of(t)}"


def _situation_regime_key(t: ClosedTrade) -> str | None:
    """situation x regime 복합 코호트 키. 둘 중 하나라도 미상이면 None(honest-skip)."""
    situation = _situation_of(t)
    regime = _regime_of(t)
    if situation is None or regime is None:
        return None
    return f"situation={situation}|regime={regime}"


def _llm_arm_of(t: ClosedTrade) -> str | None:
    """ENTRY_SNAPSHOT의 명시 LLM 비교 arm. 실행하지 않은 비교군은 절대 추정하지 않는다."""
    raw = t.entry.feature_snapshot.get("llm_selection")
    if not isinstance(raw, dict):
        return None
    cohort = raw.get("cohort")
    return cohort if isinstance(cohort, str) and cohort else None


def _llm_lineage_key(t: ClosedTrade) -> str | None:
    """LLM_SELECTED 거래를 모델·프롬프트·fact fingerprint 단위로 귀속한다."""
    raw = t.entry.feature_snapshot.get("llm_selection")
    if not isinstance(raw, dict) or raw.get("cohort") != "LLM_SELECTED":
        return None
    fields = {
        "model": raw.get("model"),
        "prompt": raw.get("prompt_revision"),
        "facts": raw.get("fact_fingerprint"),
    }
    if any(not isinstance(value, str) or not value for value in fields.values()):
        return None
    return "|".join(f"{key}={value}" for key, value in fields.items())


def _selection_policy_key(t: ClosedTrade) -> str | None:
    """선정 출처 **와 규칙 revision** 단위 귀속 키.

    같은 결정론 출처라도 규칙이 다르면 다른 정책이다 — 상한 5·종목당 1 로 뽑던 과거 거래
    (``candidate_rank_asc...v1``)와 적격 전부를 뽑는 현행(``eligible_all...v2``)을 한 셀로 합치면
    "결정론 성과"가 두 정책의 평균이 되어 어느 쪽도 판정할 수 없다.
    """
    raw = t.entry.feature_snapshot.get("llm_selection")
    if not isinstance(raw, dict):
        return None
    cohort = raw.get("cohort")
    rule = raw.get("selection_rule")
    if not isinstance(cohort, str) or not cohort:
        return None
    if not isinstance(rule, str) or not rule:
        return None
    return f"source={cohort}|rule={rule}"


def _annotate_sparse(cohorts: Sequence[CohortStats]) -> list[dict]:
    """CohortStats[] → to_dict[] + sparse-cell 표본 부족 플래그/노트(W5-L1·no-promote).

    각 셀에 ``sample_insufficient``(n < :data:`SITUATION_COHORT_MIN_N`) + ``sample_note``(부족 시 표본
    부족 문구, 충분 시 None)를 additive 로 각인한다. 판정("좋다/나쁘다") 문구는 넣지 않는다 — 소표본 셀이
    prior 로 승격되지 않게 표본 크기만 정직 표면화(오판 날조 금지). 기존 cohorts/grade/strategy 리포트는
    이 wrapper 를 거치지 않아 byte-parity 유지.
    """
    out: list[dict] = []
    for c in cohorts:
        d = c.to_dict()
        insufficient = c.n < SITUATION_COHORT_MIN_N
        d["sample_insufficient"] = insufficient
        d["sample_note"] = (
            f"표본 부족(n={c.n} < {SITUATION_COHORT_MIN_N}) — 판정 보류" if insufficient else None
        )
        out.append(d)
    return out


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
    # W5-L1(flow_V2/learn §W5-L1): 성과 귀속 situation·regimexside 층화 축(additive — 기존 setup 축
    #   대체 금지). situation=strategy_id 레지스트리 파생, regime=feature_snapshot(생산자 배선 시 채워짐).
    #   구 레코드/미상 축은 key_fn None → honest-skip(빈 리스트 허용). 각 셀은 _annotate_sparse 로 표본
    #   부족(n<10) 노트를 각인(no-promote). 크립토 P9(engine-keyed 귀속 = 측정 오염) 예방 축.
    situation_cohorts = build_cohort_stats(trades, shrinkage_k=shrinkage_k, key_fn=_situation_of)
    regime_side_cohorts = build_cohort_stats(
        trades, shrinkage_k=shrinkage_k, key_fn=_regime_side_key
    )
    situation_regime_cohorts = build_cohort_stats(
        trades, shrinkage_k=shrinkage_k, key_fn=_situation_regime_key
    )
    llm_arm_cohorts = build_cohort_stats(
        trades, shrinkage_k=shrinkage_k, key_fn=_llm_arm_of
    )
    llm_lineage_cohorts = build_cohort_stats(
        trades, shrinkage_k=shrinkage_k, key_fn=_llm_lineage_key
    )

    closed = sum(1 for t in trades if t.status is TradeStatus.CLOSED)
    open_count = sum(1 for t in trades if t.status is TradeStatus.OPEN)
    # eligible = cohort 입력 자격 통과 trade 수 = Σ cohort.n (setup ∧ realized_r ∧ alpha_eligible).
    eligible = sum(c.n for c in cohorts)
    arm_counts = {c.setup_archetype: c.n for c in llm_arm_cohorts}
    comparison_coverage = {
        arm: arm_counts.get(arm, 0)
        for arm in ("LLM_SELECTED", "DETERMINISTIC_BASELINE", "ELIGIBLE_NOT_SELECTED")
    }
    policy_trial_ids = sorted({
        t.entry.policy_trial_id for t in trades
        if isinstance(t.entry.policy_trial_id, str) and t.entry.policy_trial_id
    })
    selection_policy_cohorts = build_cohort_stats(
        trades, shrinkage_k=shrinkage_k, key_fn=_selection_policy_key
    )
    # 장전 LLM 선정 제거(2026-09-14) 이후 LLM 팔은 **과거 기록**이다. 실험이 돌지 않는 날에
    # "LLM 표본 부족"을 매일 경고로 올리면 운영자가 경고를 무시하게 된다 — 실험 가동 여부를
    # 먼저 판정하고, 가동 중일 때만 표본·비교 경고를 낸다.
    llm_experiment_operating = comparison_coverage["LLM_SELECTED"] > 0
    warnings: list[str] = []
    if llm_experiment_operating:
        if comparison_coverage["LLM_SELECTED"] < SITUATION_COHORT_MIN_N:
            warnings.append("LLM_SELECTED_SAMPLE_INSUFFICIENT")
        if any(
            comparison_coverage[arm] == 0
            for arm in ("DETERMINISTIC_BASELINE", "ELIGIBLE_NOT_SELECTED")
        ):
            warnings.append("LLM_COUNTERFACTUAL_COMPARISON_NOT_AVAILABLE")
    if len(selection_policy_cohorts) > 1:
        warnings.append("MULTIPLE_SELECTION_POLICIES_MIXED")
    if len(policy_trial_ids) > 1:
        warnings.append("MULTIPLE_POLICY_TRIALS_MIXED")
    if len(llm_lineage_cohorts) > 1:
        warnings.append("MULTIPLE_LLM_LINEAGES_MIXED")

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
        "llm_arm_cohorts": _annotate_sparse(llm_arm_cohorts),
        "llm_lineage_cohorts": _annotate_sparse(llm_lineage_cohorts),
        "selection_policy_cohorts": _annotate_sparse(selection_policy_cohorts),
        "llm_comparison": {
            "status": "OPERATING" if llm_experiment_operating else "NOT_OPERATING",
            "coverage": comparison_coverage,
            "comparison_ready": all(
                comparison_coverage[arm] >= SITUATION_COHORT_MIN_N
                for arm in comparison_coverage
            ),
            "policy_trial_ids": policy_trial_ids,
            "warnings": warnings,
            "note": (
                "실제로 기록된 비교 arm만 집계합니다. 미실행 baseline/non-selected 거래의 성과는 "
                "0이나 추정치로 만들지 않습니다."
            ),
        },
        # W5-L1: 층화 귀속 축(additive·sparse no-promote·honest-skip).
        "situation_cohorts": _annotate_sparse(situation_cohorts),
        "regime_side_cohorts": _annotate_sparse(regime_side_cohorts),
        "situation_regime_cohorts": _annotate_sparse(situation_regime_cohorts),
    }


__all__ = [
    "COHORT_REPORT_VERSION",
    "SITUATION_COHORT_MIN_N",
    "build_cohort_report",
    "read_trade_events",
    "read_trade_events_span",
    "summarize_leg_firing",
    "trade_event_partition_paths",
]
