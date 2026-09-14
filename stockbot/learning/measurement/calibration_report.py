"""Weekly calibration report — strategy net-R + §9.7 shape diagnostics (flow/11 ④, pure·trade-inert).

R4 학습 폐회로(system_flow_map §4-A4·flow/11 plan §④ "cohort→04 환류 절차")의 도구 절반. D3 선례
(``engine/exit_attribution/cohort_report.py`` 순수 + ``scripts/run_eod_cohort.py`` 래퍼)와 동형 구조로,
``trade_events`` 원장을 읽어 **전략별 net-R 성과 + 현 prior 값 + owner 검토 판정**을 생산한다.

**evidence-only(원칙 G·가중 자동 flip 금지)**: 이 리포트는 *판정 라벨*(HOLD/REVIEW)만 낸다 — **자동 조정
제안 값은 생성하지 않는다**. prior 갱신은 owner 가 이 evidence 를 검토한 뒤 레지스트리를 직접 수정하는
절차(flow/11 plan §④)로만 일어난다.

순수 절반(:func:`build_calibration_report`)은 I/O 무접촉(TradeEvent[] → dict)·결정론·단위테스트 가능.
어떤 프로덕션 상태·레지스트리·가중치도 쓰지 않는다(순수 read→report). I/O·파일 쓰기는 래퍼
(``scripts/run_calibration_report.py``)가 담당. order_loop 무접촉(offline/batch).

**재라벨 필터(flow/11 plan §④ [F2 파생·2026-07-05])**: 2026-07-05 이전 shadow trade 중 복수-playbook
표본은 setup_archetype 오라벨 가능(sleeve-aware primary 소급 재계산 전) → 별도 버킷으로 분리 표기하고
전략 net-R 캘리브레이션(main 버킷)에서 제외한다(혼합 집계 금지). 리포트가 이 필터를 결정론으로 적용한다.
"""

from __future__ import annotations

import math
from collections.abc import Iterable

from stockbot.learning.exit_attribution.closed_trade_builder import build_closed_trades
from stockbot.learning.trade_journal_cohort import build_cohort_stats
from stockbot.position.models import ManageParams
from stockbot.scenario.thesis_classifier import (
    _derive_style,  # SSOT union 재사용 — 검수 MAJOR(2026-07-06)
)
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeStatus
from stockbot.strategies.strategy_spec import STRATEGY_REGISTRY, StrategySpec

CALIBRATION_REPORT_VERSION = 1

# flow/11 plan §④ [F2 파생]: 이 날짜 이전(∧ 복수-playbook) shadow 표본은 setup_archetype 오라벨 가능 →
# main 캘리브레이션에서 분리(혼합 집계 금지). ISO 날짜 문자열 비교(entry_decision_ts[:10] < cutoff).
RELABEL_CUTOFF_DATE = "2026-07-05"

# 전략별 표본하한(대표님 스펙 §1): n<SAMPLE_MIN → HOLD(표본 부족)·이상 → REVIEW(owner 검토).
SAMPLE_MIN = 30

_VERDICT_HOLD = "HOLD(insufficient_sample)"
_VERDICT_REVIEW = "REVIEW(owner_review)"


def _feature(t: ClosedTrade) -> dict:
    fs = t.entry.feature_snapshot
    return dict(fs) if isinstance(fs, dict) else {}


def _allowed_playbooks(t: ClosedTrade) -> list[str]:
    """진입 동결 provenance 의 allowed_playbooks (shadow 스탬프). 부재/비정형 = 빈 리스트(honest)."""
    raw = _feature(t).get("allowed_playbooks")
    if not isinstance(raw, list):
        return []
    return [str(p) for p in raw if isinstance(p, str) and p]


def _candidate_types(t: ClosedTrade) -> list[str] | None:
    """진입 동결 provenance 의 candidate_types. 키 부재 = None(재구성 불가 = 미판정)."""
    raw = _feature(t).get("candidate_types")
    if not isinstance(raw, list):
        return None
    return [str(c) for c in raw if isinstance(c, str) and c]


def _realized_r(t: ClosedTrade) -> float | None:
    """청산 realized R-multiple. bool/비numeric/비유한/결손 = None(_eligible_pairs 와 동형 규율)."""
    pnl = t.outcome.pnl if t.outcome is not None else None
    r = pnl.realized_r_multiple if pnl is not None else None
    if isinstance(r, bool) or not isinstance(r, (int, float)) or not math.isfinite(r):
        return None
    return float(r)


def _entry_date(t: ClosedTrade) -> str:
    """진입 결정 시각의 ISO 날짜(YYYY-MM-DD). ts[:10] — ISO 문자열은 사전식=시간순 정렬."""
    return t.entry.entry_decision_ts[:10]


def _is_relabel_pending(t: ClosedTrade, *, cutoff: str) -> bool:
    """재라벨 필터: cutoff 이전 진입 ∧ 복수-playbook = setup_archetype 오라벨 가능(main 제외 대상)."""
    return _entry_date(t) < cutoff and len(_allowed_playbooks(t)) > 1


def _manage_to_dict(m: ManageParams | None) -> dict | None:
    if m is None:
        return None
    return {
        "tp1_r": m.tp1_r,
        "tp1_fraction": m.tp1_fraction,
        "tp2_r": m.tp2_r,
        "tp2_fraction": m.tp2_fraction,
        "trail_r": m.trail_r,
        "arm_r": m.arm_r,
        "lock_r": m.lock_r,
    }


def _current_prior(spec: StrategySpec) -> dict:
    """현 레지스트리 prior 값 표(manage 5+2필드·stop_source·grade_risk_mult·eod_flatten). read-only 복사."""
    return {
        "manage": _manage_to_dict(spec.manage),
        "stop_source": spec.stop_source,
        "grade_risk_mult": dict(spec.grade_risk_mult) if spec.grade_risk_mult else None,
        "eod_flatten": spec.eod_flatten,
    }


def _strategy_rows(main_trades: list[ClosedTrade], *, sample_min: int) -> list[dict]:
    """전략(strategy_id 축)별 net-R + 현 prior + 판정. STRATEGY_REGISTRY 전량 등재(표본 0 = HOLD).

    net-R 집계는 ``build_cohort_stats(key_fn=strategy_id)`` 재사용(D3 선례·realized_r 엣지케이스 단일
    소스). shrinkage_k=0 = 원 평균(랭킹용 수축 아님 — 캘리브레이션은 정직 평균). closed_n = 집계 자격
    통과 표본(alpha_eligible ∧ realized_r ∧ strategy_id) = net-R 분모와 일치. 판정은 **라벨만**(조정값 0)."""
    cohorts = build_cohort_stats(
        main_trades, shrinkage_k=0.0, key_fn=lambda t: t.entry.strategy_id
    )
    by_sid = {c.setup_archetype: c for c in cohorts}  # key_fn 축이라 setup_archetype 필드에 strategy_id

    rows: list[dict] = []
    for spec in STRATEGY_REGISTRY:
        c = by_sid.get(spec.strategy_id)
        n = c.n if c is not None else 0
        rows.append(
            {
                "strategy_id": spec.strategy_id,
                "closed_n": n,
                "net_r_total": c.net_r_total if c is not None else None,
                "net_r_avg": c.expectancy_r if c is not None else None,
                "win_rate": c.win_rate if c is not None else None,
                "current_prior": _current_prior(spec),
                "verdict": _VERDICT_REVIEW if n >= sample_min else _VERDICT_HOLD,
            }
        )
    return rows


def _divergence(closed: list[ClosedTrade]) -> dict:
    """§9.7-①: primary_playbook(=setup_archetype) ≠ allowed_playbooks[0] 인 trade 수 + 그 부분집합 net-R.

    setup_archetype 또는 allowed_playbooks 부재는 판정 불가 → 제외(divergence 는 둘 다 있어야 정의). net-R
    은 그 부분집합 중 eligible(realized_r 존재) 표본만 합산(eligible_n 병기·미청산/결손 오염 차단)."""
    count = 0
    net_r_total = 0.0
    eligible_n = 0
    for t in closed:
        primary = t.entry.setup_archetype
        allowed = _allowed_playbooks(t)
        if not primary or not allowed:
            continue
        if primary != allowed[0]:
            count += 1
            r = _realized_r(t)
            if r is not None:
                net_r_total += r
                eligible_n += 1
    return {"count": count, "net_r_total": net_r_total, "eligible_n": eligible_n}


def _fallback_shape(closed: list[ClosedTrade]) -> dict:
    """§9.7-②: style=SWING 인데 primary(setup_archetype)가 SWING_* 아닌 trade 수.

    provenance 에 style 필드 부재(현 sink 미스탬프) → **SSOT `_derive_style`(candidate_types+allowed_playbooks
    union — S05 검수가 정정한 그 사유)로 재구성**. 검수 MAJOR(2026-07-06): prefix-only 재구성은 확장 스윙
    (types 에서 SWING 탈락·playbooks 에만 잔존) = 이 진단의 표적 모집단을 무음 탈락시켰다. 양 리스트 모두
    부재 = 재구성 불가 → '미판정'(unresolved) 카운트(정직·날조 금지). primary 부재도 미판정."""
    count = 0
    unresolved = 0
    for t in closed:
        style_raw = _feature(t).get("style")
        if isinstance(style_raw, str) and style_raw:
            style_is_swing = style_raw == "SWING"
        else:
            cts = _candidate_types(t)
            pbs = _allowed_playbooks(t)
            if not cts and not pbs:  # 양쪽 다 부재/빈 = 재구성 불가
                unresolved += 1
                continue
            style_is_swing = _derive_style(cts or (), pbs or ()) == "SWING"
        if not style_is_swing:
            continue
        primary = t.entry.setup_archetype
        if not primary:
            unresolved += 1
            continue
        if not primary.startswith("SWING_"):
            count += 1
    return {"count": count, "unresolved": unresolved}


def build_calibration_report(
    events: Iterable,
    *,
    mode: str,
    asof_session: str,
    created_at: str,
    run_id: str | None = None,
    git_sha: str | None = None,
    window_start: str | None = None,
    window_end: str | None = None,
    sample_min: int = SAMPLE_MIN,
    relabel_cutoff: str = RELABEL_CUTOFF_DATE,
    malformed_events: int = 0,
) -> dict:
    """TradeEvent[] → 주간 캘리브레이션 리포트 dict (순수·결정론·evidence-only).

    같은 (events, 메타 인자) → 같은 dict. ``window_start``(ISO 날짜) 지정 시 진입일 < window_start 인 trade 는
    기간 밖으로 제외(entry_date 귀속·ENTRY/CLOSE cross-file 페어링은 span reader 가 이미 처리). in-window trade 는
    재라벨 필터로 main / relabel_pending 로 분리(혼합 집계 금지). 전략 net-R 은 main 만·§9.7 진단은 in-window
    closed 전체(라벨링 현상 자체의 진단)."""
    all_trades = build_closed_trades(events)

    if window_start:
        in_window = [t for t in all_trades if _entry_date(t) >= window_start]
    else:
        in_window = list(all_trades)
    if window_end:  # 검수 MINOR(2026-07-06): backdated 재실행 시 asof 이후 진입 혼입 차단(상한 집행)
        in_window = [t for t in in_window if _entry_date(t) <= window_end]
    out_of_window = len(all_trades) - len(in_window)

    main_trades: list[ClosedTrade] = []
    relabel_pending: list[ClosedTrade] = []
    for t in in_window:
        if _is_relabel_pending(t, cutoff=relabel_cutoff):
            relabel_pending.append(t)
        else:
            main_trades.append(t)

    closed_in_window = [t for t in in_window if t.status is TradeStatus.CLOSED]
    open_in_window = sum(1 for t in in_window if t.status is TradeStatus.OPEN)

    return {
        "generator": "calibration_report",
        "version": CALIBRATION_REPORT_VERSION,
        "mode": mode,
        "asof_session": asof_session,
        "created_at": created_at,
        "run_id": run_id,
        "git_sha": git_sha,
        "window_start": window_start,
        "window_end": window_end,
        "sample_min": sample_min,
        "relabel_cutoff": relabel_cutoff,
        "summary": {
            "total_trades": len(all_trades),
            "in_window_trades": len(in_window),
            "out_of_window_trades": out_of_window,
            "closed_trades": len(closed_in_window),
            "open_trades": open_in_window,
            "main_bucket_trades": len(main_trades),
            "relabel_pending_trades": len(relabel_pending),
            "malformed_events_skipped": malformed_events,
        },
        "strategies": _strategy_rows(main_trades, sample_min=sample_min),
        # 검수 MINOR(2026-07-06): 레지스트리 밖(은퇴/개명) strategy_id 의 main trade 수 — silent 탈락 방지
        "unknown_strategies_n": sum(
            1
            for _t in main_trades
            if (_t.entry.strategy_id or "")
            and _t.entry.strategy_id not in {s.strategy_id for s in STRATEGY_REGISTRY}
        ),
        "divergence": _divergence(closed_in_window),
        "fallback_shape": _fallback_shape(closed_in_window),
        "relabel_pending": {
            "count": len(relabel_pending),
            "note": (
                "asof < cutoff AND multi-playbook — setup_archetype may be mislabeled "
                "(sleeve-aware primary not backfilled); excluded from strategy net-R calibration."
            ),
        },
    }


__all__ = [
    "CALIBRATION_REPORT_VERSION",
    "RELABEL_CUTOFF_DATE",
    "SAMPLE_MIN",
    "build_calibration_report",
]
