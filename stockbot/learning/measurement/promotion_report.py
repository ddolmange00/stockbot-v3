"""SH-7.4 Tier-1 승격 판정 REPORT — 순수 지표(promotion_metrics)를 PASS/FAIL/INSUFFICIENT 로 조립.

측정·판정 근거 제공만 한다(auto-promotion·부작용 없음 — 학습층 규율: risk/주문 정책 자동변경 금지).
계약 = flow_V2/risk/plan.md §승격 판정 계약 · flow_V2/learn/plan.md §표본 계약(owner 값 2026-07-20).

불변식(실자본 게이트라 load-bearing):
  · **None ≠ PASS**: 측정 불가(insufficient/undefined)한 기준은 INSUFFICIENT 이지 절대 PASS 아니다.
    종합 verdict = 전 기준 PASS 여야 PASS · 표본 하한 미달 또는 INSUFFICIENT 존재(그리고 FAIL 없음)면
    INSUFFICIENT · 하나라도 FAIL 이면 FAIL. None 이 통과로 읽히면 실자본 사고.
  · **정렬 소유**: MDD·연속손실은 순서 의존이라 이 리포트가 시간순(청산일 근사 entry_date + trade_id)
    정렬을 소유한다(순수 지표 모듈은 정렬 안 함·look-ahead-free).
  · **net SSOT**: net-R 은 persisted `realized_r_multiple` 직독(shadow_trade_summary.net_r) — 재계산·이원화 0.
  · **판정 모집단 = 계약 SSOT(alpha_eligible ∧ setup)** — `trade_journal_cohort._eligible_pairs` 와 동일.
    운영 청산(`ALPHA_EXCLUDED_EXIT_REASONS` — RISK_GOVERNOR_FLATTEN·NAV_BASIS_MIGRATION·
    DATA_STALE_FORCED_EXIT·MANUAL_OVERRIDE·UNKNOWN_RECONCILED_EXIT·EVICTED_NO_STRATEGY)은 전략
    신호가 아니므로 표본·기대값에서 제외한다. 넓은 모집단으로 판정하면
    비-전략 청산이 FAIL 을 PASS 로 뒤집고 표본 문턱을 패딩한다(quant-review F1 실측).
  · net_expectancy = 그 모집단의 raw 평균 — `cohort_report.expectancy_r` 도 같은 모집단의 raw 평균이라
    (shrunk 은 별 필드 `expectancy_r_shrunk`) 두 축이 일치한다(이원화 0).

Tier-2(실자본·cohortxregime·검정력 표본)는 Phase-6 먼 얘기 → 확장점만 두고 여기서 짓지 않는다(하단 주석).
"""
from __future__ import annotations

import math
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from stockbot.app.runtime.availability import AvailabilityRollup, load_availability_rollup
from stockbot.learning.exit_attribution.closed_trade_builder import ClosedTradeBuildResult
from stockbot.learning.measurement.promotion_metrics import promotion_metrics
from stockbot.learning.measurement.shadow_trade_summary import (
    entry_date,
    gross_pnl,
    load_shadow_closed_trade_build_result_with_malformed,
    net_r,
)
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeStatus

PASS = "PASS"
FAIL = "FAIL"
INSUFFICIENT = "INSUFFICIENT"

# HHI 비교 허용오차: 완전 균등(h≈0)일 때 표본 수 차이로 h⁻·h⁺ 가 1e-17 규모로 갈리는 부동소수 노이즈를
# 실제 집중도 차이로 오판(FAIL)하지 않게. HHI 의미 정밀도는 ~4자리라 1e-9 tol 은 진짜 차이를 안 가린다.
_HHI_TOL = 1e-9


@dataclass(frozen=True)
class PromotionThresholds:
    """Tier-1 승격 임계 — 버전된 단일 config(owner 결정 2026-07-20). Tier-1 은 shadow 조정 가능."""

    version: str = "tier1-2026-07-20"
    min_closed_n: int = 30              # 표본 하한(정상작동 확인 — MIN_CLOSED_N=50 prior신뢰와 별개 축)
    min_entry_days: int = 15            # 서로 다른 진입 발생일
    min_net_expectancy_r: float = 0.0   # net expectancy ≥ 0(Tier1 — 손해만 안 보면)
    max_mdd_ratio: float = 1.5          # 관측 MDD / E[MDD] ≤ k(잠정·조임 안 함)
    max_positive_dominance: float = 0.50  # 단일 최대수익 / 총 양수익
    min_cost_cushion: float = 2.0       # 거래당 gross 규모(절대값) / 왕복비용
    effn_win_divisor: float = 3.0       # effective_positive_n ≥ win_count / 이 값
    min_availability_ratio: float = 0.99


DEFAULT_TIER1 = PromotionThresholds()


def load_promotion_availability(
    root: str | Path,
    *,
    required_start_date: str | None = None,
    required_end_date: str | None = None,
    required_session_dates: tuple[str, ...] = (),
) -> AvailabilityRollup:
    """Read-only measurement adapter that keeps dashboard out of the runtime namespace."""
    return load_availability_rollup(
        root,
        required_start_date=required_start_date,
        required_end_date=required_end_date,
        required_session_dates=required_session_dates,
    )


@dataclass(frozen=True)
class CriterionResult:
    name: str
    observed: float | int | None
    threshold: str
    verdict: str
    note: str = ""

    def to_dict(self) -> dict[str, Any]:
        return {
            "name": self.name, "observed": self.observed, "threshold": self.threshold,
            "verdict": self.verdict, "note": self.note,
        }


@dataclass(frozen=True)
class PromotionReport:
    tier: str
    config_version: str
    overall: str
    n_closed: int
    n_entry_days: int
    win_count: int
    excluded_operational: int  # CLOSED 이나 alpha-제외(운영 청산·전략 신호 아님) — 판정 모집단서 제외
    excluded_incomplete: int   # alpha 적격이나 net 없음(legacy) — 판정에서 정직 제외
    criteria: tuple[CriterionResult, ...]
    measures: dict[str, Any]   # raw promotion_metrics 출력(감사·표시)

    def to_dict(self) -> dict[str, Any]:
        return {
            "tier": self.tier, "config_version": self.config_version, "overall": self.overall,
            "n_closed": self.n_closed, "n_entry_days": self.n_entry_days,
            "win_count": self.win_count, "excluded_operational": self.excluded_operational,
            "excluded_incomplete": self.excluded_incomplete,
            "criteria": [c.to_dict() for c in self.criteria], "measures": self.measures,
        }


def _gross_return_pct(t: ClosedTrade) -> float | None:
    """거래당 gross 수익률 % = realized_gross_pnl / (entry_avg_fill x closed_qty) x 100. 산출 불가=None."""
    g = gross_pnl(t)
    if g is None or t.outcome is None:
        return None
    denom = t.entry.entry_avg_fill_price_krw * t.outcome.closed_qty
    if not (isinstance(denom, (int, float)) and math.isfinite(denom) and denom > 0.0):
        return None
    r = g / denom * 100.0
    return r if math.isfinite(r) else None


def _realized_order_key(t: ClosedTrade) -> str:
    """실현(청산) 순서 키(F2) — exit_decision_ts 우선(생산 시 실현순), 부재(D0)면 entry_date 폴백."""
    o = t.outcome
    if o is not None and isinstance(o.exit_decision_ts, str) and o.exit_decision_ts:
        return o.exit_decision_ts
    return entry_date(t) or ""


def _judge(observed: float | int | None, ok: Callable[[float], bool]) -> str:
    """None ≠ PASS: 측정 불가 = INSUFFICIENT(절대 PASS 아님)·아니면 임계 비교."""
    if observed is None:
        return INSUFFICIENT
    return PASS if ok(observed) else FAIL


def _merge_integrity_counts(
    integrity: Mapping[str, object] | None,
    derived: Mapping[str, int],
) -> dict[str, object]:
    """derived count를 병합하되 caller의 invalid 값을 0으로 세탁하지 않는다."""
    merged = dict(integrity or {})
    for key, value in derived.items():
        if key not in merged:
            merged[key] = value
            continue
        prior = merged[key]
        if isinstance(prior, int) and not isinstance(prior, bool) and prior >= 0:
            merged[key] = max(prior, value)
    return merged


def build_promotion_report(
    source: str | Path | Iterable[ClosedTrade] | ClosedTradeBuildResult,
    config: PromotionThresholds = DEFAULT_TIER1,
    integrity: Mapping[str, object] | None = None,
    availability: AvailabilityRollup | None = None,
) -> PromotionReport:
    """Tier-1 승격 리포트. ``source`` = 파티션 dir 또는 이미 로드된 ClosedTrade[]. 측정·판정만."""
    if isinstance(source, (str, Path)):
        build_result, malformed = load_shadow_closed_trade_build_result_with_malformed(source)
        trades = list(build_result.trades)
        if integrity is None:
            integrity = {"tracking_status": "UNKNOWN", "malformed": malformed}
        integrity = _merge_integrity_counts(integrity, build_result.integrity_counts())
    elif isinstance(source, ClosedTradeBuildResult):
        trades = list(source.trades)
        integrity = _merge_integrity_counts(integrity, source.integrity_counts())
    else:
        trades = list(source)

    # quant-review F1: 판정 모집단 = **계약 SSOT(alpha_eligible ∧ setup)** — cohort_report 와 동일
    # (`trade_journal_cohort._eligible_pairs`). alpha_eligible = CLOSED ∧ outcome ∧ 비제외 사유
    # (:data:`ALPHA_EXCLUDED_EXIT_REASONS` 제외 — RISK_GOVERNOR_FLATTEN·NAV_BASIS_MIGRATION·
    # DATA_STALE_FORCED_EXIT·MANUAL_OVERRIDE·UNKNOWN_RECONCILED_EXIT·EVICTED_NO_STRATEGY).
    # 이 필터를 빼면 비-전략(운영) 청산이 표본·기대값을 오염해 FAIL 을 PASS 로
    # 뒤집고 표본 문턱을 패딩한다(실자본 사고). 운영 청산·setup-없음·net-없음 각각 정직 카운트.
    eligible = [t for t in trades if t.alpha_eligible and t.entry.setup_archetype]
    excluded_operational = sum(
        1 for t in trades if t.status is TradeStatus.CLOSED and not t.alpha_eligible
    )
    closed = [t for t in eligible if net_r(t) is not None]
    excluded = sum(1 for t in eligible if net_r(t) is None)  # net-없음(legacy) — alpha 적격이나 net 부재
    # quant-review F2: MDD·연속손실은 **실현(청산) 순서** 의존. exit_decision_ts 우선(생산되면 실현순),
    # 부재(D0)면 entry_date 폴백(entry 순 근사·스윙에서 MDD 과소 가능성은 exit_decision_ts 생산 시 자동
    # 교정). 사후 자산곡선 정렬은 look-ahead 아님(feature 구성이 아니라 결과 순서 판정).
    closed.sort(key=lambda t: (_realized_order_key(t), t.entry.trade_id))

    net_rs: list[float] = [v for v in (net_r(t) for t in closed) if v is not None]
    # gross%: 전 청산이 산출 가능해야 net_rs 와 1:1 정렬. 하나라도 불가면 None(cost_cushion INSUFFICIENT).
    gross_each = [_gross_return_pct(t) for t in closed]
    gross_pcts = gross_each if gross_each and all(g is not None for g in gross_each) else None

    m = promotion_metrics(net_rs, gross_return_pcts=gross_pcts)

    n = len(net_rs)
    entry_days = len({d for d in (entry_date(t) for t in closed) if d})
    win_count = sum(1 for r in net_rs if r > 0.0)
    net_expectancy = round(math.fsum(net_rs) / n, 4) if n else None

    dd_ratio = m["net_r_drawdown"]["observed_to_expected"]
    ls = m["losing_streak"]
    streak_obs, x95 = ls["observed_max_losing_streak"], ls["x95"]
    dom = m["max_positive_trade_dominance"]
    conc = m["pnl_concentration"]
    effn, hp, hn = conc["effective_positive_n"], conc["positive_hhi"], conc["negative_hhi"]
    effn_floor = (win_count / config.effn_win_divisor) if win_count else None
    cushion = m["cost_cushion"]

    # 표본/진입일 미달 = INSUFFICIENT(표본부족 ≠ FAIL — 계약). 이게 아래 sample_ok 게이트로 종합을 좌우.
    sample_ok = n >= config.min_closed_n and entry_days >= config.min_entry_days
    criteria: list[CriterionResult] = [
        CriterionResult("표본(청산 수)", n, f"≥ {config.min_closed_n}",
                        PASS if n >= config.min_closed_n else INSUFFICIENT,
                        "표본부족은 FAIL 아님"),
        CriterionResult("진입 발생일", entry_days, f"≥ {config.min_entry_days}",
                        PASS if entry_days >= config.min_entry_days else INSUFFICIENT),
        CriterionResult("net expectancy(R)", net_expectancy, f"≥ {config.min_net_expectancy_r}",
                        _judge(net_expectancy, lambda x: x >= config.min_net_expectancy_r),
                        "정렬된 net_rs raw 평균"),
        CriterionResult("MDD 배수(관측/E[MDD])",
                        None if dd_ratio is None else round(dd_ratio, 4),
                        f"≤ {config.max_mdd_ratio}",
                        _judge(dd_ratio, lambda x: x <= config.max_mdd_ratio),
                        "k 잠정·Tier1 shadow 조정 가능"),
        CriterionResult("연속손실(관측 ≤ x95)", streak_obs,
                        "≤ x95" if x95 is None else f"≤ {round(x95, 2)}",
                        INSUFFICIENT if (streak_obs is None or x95 is None)
                        else (PASS if streak_obs <= x95 else FAIL),
                        f"x95={None if x95 is None else round(x95, 2)}"),
        CriterionResult("최대 거래 편중", None if dom is None else round(dom, 4),
                        f"≤ {config.max_positive_dominance}",
                        _judge(dom, lambda x: x <= config.max_positive_dominance)),
        CriterionResult("수익 집중(effN ≥ 승/3)", None if effn is None else round(effn, 4),
                        "≥ 승거래수/3" if effn_floor is None else f"≥ {round(effn_floor, 4)}",
                        INSUFFICIENT if (effn is None or effn_floor is None)
                        else (PASS if effn >= effn_floor else FAIL)),
        CriterionResult("손실 집중(h⁻ ≤ h⁺)", None if hn is None else round(hn, 4),
                        "h⁻ ≤ h⁺" if hp is None else f"≤ h⁺={round(hp, 4)}",
                        INSUFFICIENT if (hp is None or hn is None)
                        else (PASS if hn <= hp + _HHI_TOL else FAIL),
                        "1R 고정·anti-martingale 작동 직접 증거"),
        CriterionResult("회전 cushion", None if cushion is None else round(cushion, 3),
                        f"≥ {config.min_cost_cushion}",
                        _judge(cushion, lambda x: x >= config.min_cost_cushion),
                        "gross% 미완전이면 INSUFFICIENT"),
        CriterionResult(
            "안전 가용성",
            (
                round(availability.ratio, 6)
                if availability is not None and availability.ratio is not None
                else None
            ),
            f"≥ {config.min_availability_ratio}",
            (
                INSUFFICIENT
                if availability is None or availability.ratio is None
                else (
                    PASS
                    if availability.ratio >= config.min_availability_ratio
                    else FAIL
                )
            ),
            (
                "explicit session denominator + raw stale/reconcile/order-rtt required"
                if availability is None
                else (
                    f"available={availability.available_seconds:.1f}s/"
                    f"denominator={availability.denominator_seconds}"
                )
            ),
        ),
    ]

    policy_versions = {
        trade.entry.policy_version
        for trade in closed
        if isinstance(trade.entry.policy_version, str) and trade.entry.policy_version
    }
    policy_unstamped = sum(
        1
        for trade in closed
        if not isinstance(trade.entry.policy_version, str) or not trade.entry.policy_version
    )
    policy_trial_ids = {
        trade.entry.policy_trial_id
        for trade in closed
        if isinstance(trade.entry.policy_trial_id, str) and trade.entry.policy_trial_id
    }
    policy_trial_unstamped = sum(
        1
        for trade in closed
        if not isinstance(trade.entry.policy_trial_id, str) or not trade.entry.policy_trial_id
    )
    policy_ok = (
        bool(closed)
        and len(policy_versions) == 1
        and len(policy_trial_ids) == 1
        and policy_unstamped == 0
        and policy_trial_unstamped == 0
    )
    criteria.append(CriterionResult(
        "정책 계보",
        len(policy_versions) if closed else None,
        "exactly 1 policy_version + 1 trial_id and unstamped=0",
        PASS if policy_ok else INSUFFICIENT,
        (
            f"versions={len(policy_versions)}; trials={len(policy_trial_ids)}; "
            f"unstamped={policy_unstamped}; trial_unstamped={policy_trial_unstamped}"
        ),
    ))

    llm_rows = [
        trade.entry.feature_snapshot.get("llm_selection") for trade in closed
        if isinstance(trade.entry.feature_snapshot.get("llm_selection"), dict)
    ]
    if llm_rows:
        llm_lineages: set[tuple[object, object, object]] = set()
        llm_incomplete = 0
        for row in llm_rows:
            assert isinstance(row, dict)
            lineage = (
                row.get("model"), row.get("prompt_revision"), row.get("fact_fingerprint")
            )
            if row.get("cohort") != "LLM_SELECTED" or any(
                not isinstance(value, str) or not value for value in lineage
            ):
                llm_incomplete += 1
            else:
                llm_lineages.add(lineage)
        llm_ok = len(llm_rows) == len(closed) and len(llm_lineages) == 1 and llm_incomplete == 0
        criteria.append(CriterionResult(
            "LLM 선택 계보",
            len(llm_lineages),
            "all closed stamped and exactly 1 model/prompt/fact lineage",
            PASS if llm_ok else INSUFFICIENT,
            (
                f"stamped={len(llm_rows)}/{len(closed)}; lineages={len(llm_lineages)}; "
                f"incomplete={llm_incomplete}"
            ),
        ))

    integrity_reasons: list[str] = []
    if integrity is not None:
        tracking = integrity.get("tracking_status")
        if tracking in ("UNKNOWN", "BROKEN"):
            integrity_reasons.append(f"tracking_status={tracking}")
        elif "tracking_status" in integrity and tracking != "TRACKED":
            integrity_reasons.append("tracking_status=INVALID")
        deny_tracking = integrity.get("deny_tracking_status")
        if deny_tracking in ("UNKNOWN", "BROKEN"):
            integrity_reasons.append(f"deny_tracking_status={deny_tracking}")
        elif "deny_tracking_status" in integrity and deny_tracking != "TRACKED":
            integrity_reasons.append("deny_tracking_status=INVALID")
        # 원장 write/조립 손실은 성과값을 직접 왜곡하므로 하나라도 있으면 승격 증거가 불충분하다.
        # bool은 int 하위형이므로 명시 배제(잘못된 JSON 타입을 failure 1로 오인하지 않음).
        for key in (
            "malformed",
            "emit_failure_total",
            "deny_write_failure_total",
            "skipped_trade_group_total",
            "missing_entry_snapshot_total",
            "malformed_entry_snapshot_total",
            "malformed_fill_total",
            "malformed_closed_outcome_total",
            "conflicting_event_id_total",
        ):
            if key not in integrity:
                continue
            value = integrity.get(key)
            if isinstance(value, int) and not isinstance(value, bool) and value > 0:
                integrity_reasons.append(f"{key}={value}")
            elif not (isinstance(value, int) and not isinstance(value, bool) and value == 0):
                integrity_reasons.append(f"{key}=INVALID")
    if integrity_reasons:
        criteria.append(CriterionResult(
            "측정 무결성",
            None,
            "TRACKED and all persistence/assembly loss counters=0",
            INSUFFICIENT,
            "; ".join(integrity_reasons),
        ))

    # 종합: 표본 미달이면 판정 불가(INSUFFICIENT) — 작은 표본의 다른 verdict 는 신뢰 불가라 FAIL 로
    # 승격시키지 않는다(계약 "표본부족 ≠ FAIL"). 표본 충분하면 FAIL > INSUFFICIENT > PASS.
    if not sample_ok:
        overall = INSUFFICIENT
    else:
        verdicts = {c.verdict for c in criteria}
        overall = FAIL if FAIL in verdicts else (INSUFFICIENT if INSUFFICIENT in verdicts else PASS)

    return PromotionReport(
        tier="tier1", config_version=config.version, overall=overall,
        n_closed=n, n_entry_days=entry_days, win_count=win_count,
        excluded_operational=excluded_operational, excluded_incomplete=excluded,
        criteria=tuple(criteria), measures=m,
    )


# ── Tier-2 확장점(짓지 않음·설계 노트) ────────────────────────────────────────────────────
# Tier-2(실자본 승격)는 Phase-6 게이트라 여기서 미구현. 착수 시 필요(learn/plan §표본 계약):
#   · 검정력 표본: n >= max(((z_a+z_b)sigma_R/mu_R)^2, 25gamma3^2, 30) — sigma/gamma 실측 후.
#   · cohortxregime 층화(archetype 3 x trend_state 3, 셀별 판정) + net expectancy CI 하한 > 0.
#   · Sharpe ≥ 0.4 · MDD k ≤ 1.2 · 편중 ≤ 0.40(Tier-2 값) · DSR/PBO 다중검정.
#   · Tier-2 임계는 관측 데이터 보기 前 고정(원칙 E — 커브핏 방지·Tier-1 과 달리 조정 불가).
# build_promotion_report 에 config 만 갈아끼우는 게 아니라 별도 층화·검정력 로직이 필요하므로 별 함수.

__all__ = [
    "DEFAULT_TIER1",
    "CriterionResult",
    "PromotionReport",
    "PromotionThresholds",
    "build_promotion_report",
]
