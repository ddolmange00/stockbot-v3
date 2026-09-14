"""Trade-journal cohort aggregation — setup_archetype별 net-R edge 기술통계 (flow/10 ④, pure).

ClosedTrade[] → setup별 expectancy_R / SQN / profit_factor / payoff / win_rate / net_R. measure-then-
weight(원칙 G): 이 집계기는 *어느 setup이 net R로 돈 버는지 측정*만 한다 — family_scores 가중은 forward
유의성 검정(slice ⑥: stratified_test·multiple_testing 재사용)을 통과한 뒤. 소표본 과적합 차단 = shrinkage
(전체 평균으로 수축).

순수: stdlib(math)만, 상위 레이어 비의존(engine/shared/ 단방향 규칙). 입력 ClosedTrade는 contracts(같은 engine/shared/
레이어) — alpha_eligible ∧ realized_r 존재 ∧ setup_archetype 존재인 trade만 집계(미청산·risk/data/manual/
unknown 청산·R 결손·미상 setup은 alpha 랭킹을 오염하므로 제외).
"""

from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from stockbot.shared.contracts.trade_journal import ClosedTrade

_EPS = 1e-12

# shrinkage 가 "일한다"(identity 아님)고 볼 최소 prior 가중. prior 가중 = k/(n+k) 이므로
# k=0(수축 없음) → 0, n≫k(대표본) → 0 에 수렴한다. 이 하한 미만이면 shrunk ≈ raw 평균이라
# ``expectancy_r_shrunk`` 를 "shrunk(과적합 보정됨)"으로 부르는 것은 오도(CROSS_REVIEW F4 — 가짜
# 안전장치). 5% = 통계적 "유의미한 기여" 관례. 리포트 산출값이 아니라 라벨 정직화 임계.
_SHRINK_MIN_PRIOR_WEIGHT = 0.05

# --- prior-write hard gate 상수 (CROSS_REVIEW F4 — 미래 prior→랭킹 승격의 유일 관문) ---
# 소표본·단일 코호트·단일 트레이드 집중이 랭킹 prior 로 승격되어 오버피팅 오염되는 것을 차단한다.
MIN_CLOSED_N = 50  # net-R prior 신뢰에 필요한 최소 청산 표본 (n≈2 shrinkage=identity 구간 배제)
MIN_DISJOINT_COHORTS = 2  # 단일 코호트면 global==mean → shrinkage 가 구조적 identity (F4)
MAX_TOP_TRADE_SHARE = 0.30  # 단일 트레이드가 |R| 총량의 30% 이상이면 edge 가 한 표본에 인질


@dataclass(frozen=True)
class CohortStats:
    """한 setup_archetype cohort의 net-R 기술통계 (랭킹 키 = ``expectancy_r_shrunk``).

    ``sqn`` = sqrt(n)·mean(R)/std with SAMPLE std (ddof=1, n>=2, std>0 else None). Van Tharp 정본은
    N>30에서 해석하므로 소표본 SQN은 참고용(신뢰구간/유의성은 ⑥ forward 검정 책임). None = 산출 불가
    (정직): ``sqn`` n<2 또는 std=0; ``profit_factor`` 손실 표본 0(무한대 — 소표본); ``payoff_ratio``
    승/패 한쪽 표본 0. win_rate의 분모 = 전체 n(breakeven R==0은 분자 제외).

    ``setup_archetype`` = generic cohort key (직렬화 호환 위해 필드명 유지). 기본 그룹핑은
    ``t.entry.setup_archetype`` 이나 ``build_cohort_stats(key_fn=...)`` 로 임의 축(R1: strategy_id)에
    재사용된다 — 개명은 후속.
    """

    setup_archetype: str
    n: int
    win_rate: float
    expectancy_r: float
    expectancy_r_shrunk: float
    shrinkage_effective: bool
    sqn: float | None
    profit_factor: float | None
    payoff_ratio: float | None
    net_r_total: float

    def to_dict(self) -> dict:
        return {
            "setup_archetype": self.setup_archetype,
            "n": self.n,
            "win_rate": self.win_rate,
            "expectancy_r": self.expectancy_r,
            "expectancy_r_shrunk": self.expectancy_r_shrunk,
            "shrinkage_effective": self.shrinkage_effective,
            # 정직 라벨(CROSS_REVIEW F4): shrinkage 가 identity 면 ``expectancy_r_shrunk`` 는 raw
            # 평균과 같으므로 "shrunk" 로 부르지 않는다 → "raw(보정무효)". n 은 같은 dict 에 있어
            # 소표본 여부는 소비자가 판별(모듈이 SAMPLE_MIN 을 소유하지 않음 — 오판 날조 금지).
            "ranking_key_basis": "shrunk" if self.shrinkage_effective else "raw(보정무효)",
            "sqn": self.sqn,
            "profit_factor": self.profit_factor,
            "payoff_ratio": self.payoff_ratio,
            "net_r_total": self.net_r_total,
        }


def _mean(xs: Sequence[float]) -> float:
    return sum(xs) / len(xs)


def _conviction_grade(t: ClosedTrade) -> str | None:
    """진입 동결 feature_snapshot 의 graded conviction 등급(P2 스탬프). 부재/비정형 = None(honest)."""
    conv = t.entry.feature_snapshot.get("conviction")
    if isinstance(conv, dict):
        g = conv.get("grade")
        if isinstance(g, str) and g:
            return g
    return None


def _eligible_pairs(
    trades: Sequence[ClosedTrade],
    *,
    by_grade: bool = False,
    key_fn: Callable[[ClosedTrade], str | None] | None = None,
) -> list[tuple[str, float]]:
    """(cohort key, realized_r) — alpha 랭킹에 쓸 수 있는 trade만 (오염 trade 제외).

    ``by_grade``(P2-5): key = "<setup>|grade=<G>" 복합 축(등급별 net-R 단조성 A>B>C 조정 체크포인트
    — flow/13 S00 research 02 §3). 등급 스탬프 없는 trade 는 grade 축에서 제외(부재 날조 금지).

    ``key_fn``(R1): 그룹 키 추출을 파라미터화. None(기본)=현행 ``setup_archetype``(+by_grade) 축이라
    기존 콜사이트 byte-identical. key None(예: strategy_id 부재 구 레코드)인 trade 는 setup None 과 동일하게
    honest-skip(부재 날조 금지). ``key_fn`` 과 ``by_grade`` 동시 지정 금지(축 모순)."""
    if by_grade and key_fn is not None:
        # R1 검수 S3-3: 문서 계약을 코드로 강제 — 동시 지정 시 key_fn이 by_grade를 조용히
        # 무시하는 silent-drop 차단(fail-loud).
        raise ValueError("by_grade and key_fn are mutually exclusive cohort axes")
    out: list[tuple[str, float]] = []
    for t in trades:
        if not t.alpha_eligible:  # CLOSED ∧ outcome ∧ 비제외 사유 (ClosedTrade.alpha_eligible)
            continue
        if key_fn is not None:
            setup = key_fn(t)
            if not setup:  # None/빈 문자열 = 미상 축(예: 구 레코드 strategy_id=None) → skip
                continue
        else:
            setup = t.entry.setup_archetype
            if not setup:  # None/빈 문자열 = 미상 setup → 랭킹 무의미
                continue
            if by_grade:
                grade = _conviction_grade(t)
                if grade is None:
                    continue
                setup = f"{setup}|grade={grade}"
        pnl = t.outcome.pnl if t.outcome is not None else None
        r = pnl.realized_r_multiple if pnl is not None else None
        # bool 제외(True가 1.0으로 오염), 비numeric 제외(str이 isfinite를 크래시), 비유한/결손 제외 —
        # 손상 한 trade가 cohort 전체를 오염/크래시하지 않게 per-trade skip (날조 금지, Codex MAJOR).
        if isinstance(r, bool) or not isinstance(r, (int, float)) or not math.isfinite(r):
            continue
        out.append((setup, float(r)))
    return out


def build_cohort_stats(
    trades: Sequence[ClosedTrade],
    *,
    shrinkage_k: float = 10.0,
    by_grade: bool = False,
    key_fn: Callable[[ClosedTrade], str | None] | None = None,
) -> list[CohortStats]:
    """ClosedTrade[] → cohort key별 CohortStats, ``expectancy_r_shrunk`` 내림차순 랭킹.

    그룹 키 = ``key_fn``(R1·기본 None → ``t.entry.setup_archetype``[+``by_grade``]). ``key_fn`` 지정 시
    임의 축(strategy_id 등)으로 재사용 — 기본은 byte-identical.

    ``shrinkage_k`` = Stein/Bayesian 수축 강도(표본 n이 k일 때 cohort 평균과 global 평균을 50:50 혼합).
    소표본 cohort의 극단 expectancy를 global mean으로 끌어당겨 과적합을 막는다(원칙 G). k=0 → 수축 없음.
    Raises on non-finite/negative ``shrinkage_k`` (house style). 빈 eligible 입력 → ``[]``.
    """
    if (
        isinstance(shrinkage_k, bool)
        or not isinstance(shrinkage_k, (int, float))
        or not (math.isfinite(shrinkage_k) and shrinkage_k >= 0)
    ):
        raise ValueError(f"shrinkage_k must be a finite number >= 0, got {shrinkage_k!r}")
    pairs = _eligible_pairs(trades, by_grade=by_grade, key_fn=key_fn)
    if not pairs:
        return []

    global_mean = _mean([r for _, r in pairs])
    groups: dict[str, list[float]] = {}
    for setup, r in pairs:
        groups.setdefault(setup, []).append(r)

    stats: list[CohortStats] = []
    for setup, rs in groups.items():
        n = len(rs)
        wins = [r for r in rs if r > 0.0]
        losses = [r for r in rs if r < 0.0]
        mean_r = _mean(rs)
        win_rate = len(wins) / n  # breakeven(R==0)은 분자 제외, 분모는 전체 n

        if n >= 2:
            var = sum((r - mean_r) ** 2 for r in rs) / (n - 1)  # sample variance (ddof=1)
            std = math.sqrt(var)
            sqn: float | None = math.sqrt(n) * mean_r / std if std > _EPS else None
        else:
            sqn = None

        sum_loss = abs(sum(losses))
        profit_factor = sum(wins) / sum_loss if sum_loss > _EPS else None  # loss 0 → None(무한대 정직)
        payoff_ratio = (_mean(wins) / abs(_mean(losses))) if wins and losses else None

        # shrinkage: n+k>0 always (n>=1, k>=0). shrunk 산출식은 원형 유지(랭킹 키 float 불변).
        shrunk = (n / (n + shrinkage_k)) * mean_r + (shrinkage_k / (n + shrinkage_k)) * global_mean

        # shrinkage_effective(CROSS_REVIEW F4): shrinkage 가 실제로 raw 평균을 움직였는가.
        # ①prior 가중이 하한 미만(k=0·대표본 n≫k)이거나 ②global==mean(단일 코호트 → shrunk==mean,
        # n≈2 실배포 identity)이면 identity → False. 둘 다 통과해야만 "shrunk" 로 정직 표기 가능.
        prior_weight = shrinkage_k / (n + shrinkage_k)  # k=0 → 0; n≫k → →0
        shrinkage_effective = (
            prior_weight >= _SHRINK_MIN_PRIOR_WEIGHT and abs(shrunk - mean_r) > _EPS
        )

        stats.append(
            CohortStats(
                setup_archetype=setup,
                n=n,
                win_rate=win_rate,
                expectancy_r=mean_r,
                expectancy_r_shrunk=shrunk,
                shrinkage_effective=shrinkage_effective,
                sqn=sqn,
                profit_factor=profit_factor,
                payoff_ratio=payoff_ratio,
                net_r_total=sum(rs),
            )
        )

    # 랭킹: shrunk expectancy 내림차순 (소표본 수축 후 net-R edge). tie → setup 이름(결정론).
    stats.sort(key=lambda s: (-s.expectancy_r_shrunk, s.setup_archetype))
    return stats


@dataclass(frozen=True)
class PriorWriteGateResult:
    """prior→랭킹 승격 hard gate 결과. ``passed`` 만이 승격 허용 조건 (3조건 AND).

    ``top_trade_share`` = max(|R|) / Σ|R| — 단일 트레이드의 |R| 총량 대비 집중도(절대 크기 기준·분모
    항상 양수). None = eligible 표본 0(집중도 판정 불가 → 승격 불가). ``reasons`` = 실패 조건별 사유
    (통과 시 빈 tuple). 각 ``*_ok`` 는 개별 조건 통과 여부(진단용·부분 통과 노출).
    """

    passed: bool
    n_closed: int
    n_closed_ok: bool
    cohort_count: int
    disjoint_cohorts_ok: bool
    top_trade_share: float | None
    top_trade_share_ok: bool
    reasons: tuple[str, ...]

    def to_dict(self) -> dict:
        return {
            "passed": self.passed,
            "n_closed": self.n_closed,
            "n_closed_ok": self.n_closed_ok,
            "cohort_count": self.cohort_count,
            "disjoint_cohorts_ok": self.disjoint_cohorts_ok,
            "top_trade_share": self.top_trade_share,
            "top_trade_share_ok": self.top_trade_share_ok,
            "reasons": list(self.reasons),
        }


def prior_write_gate(
    trades: Sequence[ClosedTrade],
    *,
    key_fn: Callable[[ClosedTrade], str | None] | None = None,
) -> PriorWriteGateResult:
    """cohort net-R prior 를 랭킹에 승격해도 되는지 판정하는 hard gate — **미래 승격 경로의 유일 관문**.

    3조건 AND 로만 PASS: ①``n_closed >= MIN_CLOSED_N``(소표본에서 shrinkage 가 identity 로 퇴화하는
    구간 배제) ②``cohort_count >= MIN_DISJOINT_COHORTS``(단일 코호트면 global==mean → shrinkage 구조적
    identity·수축할 대상 없음) ③``top_trade_share < MAX_TOP_TRADE_SHARE``(단일 트레이드가 edge 를
    인질로 잡는 과적합 차단). 각 조건 실패 사유를 ``reasons`` 에 개별 기록한다.

    eligible 표본은 :func:`_eligible_pairs`(랭킹과 동일 자격 규칙 — alpha_eligible ∧ realized_r ∧ cohort
    key)로 확정해 **승격 대상과 동일 모집단**을 잰다. ``key_fn`` = 승격 코호트 축(기본 None →
    ``setup_archetype``; strategy_id 축 승격 시 그 key_fn 주입).

    ⚠️ **CROSS_REVIEW 순서 함정(F4)**: 이 게이트가 PASS 해도 그것만으로 prior→랭킹 자동 환류를 열지
    않는다. **이 게이트 + live 잔차 캘리브레이션 파이프라인(owner 승인)이 함께 가동되기 전까지 학습
    환류를 닫아 둔다** — 소표본 shrunk 값이 "보정됨"으로 오도되어 승격되는 것이 F4 의 정확한 위험이다.
    현재 소비자 0(승격 경로 물리 단절)은 의도된 상태이며, 이 함수는 그 관문의 **계약 앵커**다.
    """
    pairs = _eligible_pairs(trades, key_fn=key_fn)
    n_closed = len(pairs)
    cohort_count = len({k for k, _ in pairs})

    if not pairs:
        top_trade_share: float | None = None
    else:
        abs_rs = [abs(r) for _, r in pairs]
        total_abs = sum(abs_rs)
        # 전 트레이드 R==0 → |R| 총량 0 → 집중 없음(0.0)·div-by-zero 회피(정직: 지배 트레이드 부재).
        top_trade_share = max(abs_rs) / total_abs if total_abs > _EPS else 0.0

    n_closed_ok = n_closed >= MIN_CLOSED_N
    disjoint_cohorts_ok = cohort_count >= MIN_DISJOINT_COHORTS
    # top_trade_share None(표본 0) = 판정 불가 → 자동 실패 (승격은 증거 있을 때만).
    top_trade_share_ok = top_trade_share is not None and top_trade_share < MAX_TOP_TRADE_SHARE

    reasons: list[str] = []
    if not n_closed_ok:
        reasons.append(f"n_closed={n_closed} < MIN_CLOSED_N={MIN_CLOSED_N}")
    if not disjoint_cohorts_ok:
        reasons.append(
            f"disjoint_cohorts={cohort_count} < MIN_DISJOINT_COHORTS={MIN_DISJOINT_COHORTS}"
        )
    if not top_trade_share_ok:
        if top_trade_share is None:
            reasons.append("top_trade_share=undefined (no eligible trades)")
        else:
            reasons.append(
                f"top_trade_share={top_trade_share:.4f} >= MAX_TOP_TRADE_SHARE={MAX_TOP_TRADE_SHARE}"
            )

    return PriorWriteGateResult(
        passed=n_closed_ok and disjoint_cohorts_ok and top_trade_share_ok,
        n_closed=n_closed,
        n_closed_ok=n_closed_ok,
        cohort_count=cohort_count,
        disjoint_cohorts_ok=disjoint_cohorts_ok,
        top_trade_share=top_trade_share,
        top_trade_share_ok=top_trade_share_ok,
        reasons=tuple(reasons),
    )


__all__ = [
    "MAX_TOP_TRADE_SHARE",
    "MIN_CLOSED_N",
    "MIN_DISJOINT_COHORTS",
    "CohortStats",
    "PriorWriteGateResult",
    "build_cohort_stats",
    "prior_write_gate",
]
