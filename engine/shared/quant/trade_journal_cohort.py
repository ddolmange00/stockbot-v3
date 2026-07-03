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

from engine.shared.contracts.trade_journal import ClosedTrade

_EPS = 1e-12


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

        # shrinkage: n+k>0 always (n>=1, k>=0)
        shrunk = (n / (n + shrinkage_k)) * mean_r + (shrinkage_k / (n + shrinkage_k)) * global_mean

        stats.append(
            CohortStats(
                setup_archetype=setup,
                n=n,
                win_rate=win_rate,
                expectancy_r=mean_r,
                expectancy_r_shrunk=shrunk,
                sqn=sqn,
                profit_factor=profit_factor,
                payoff_ratio=payoff_ratio,
                net_r_total=sum(rs),
            )
        )

    # 랭킹: shrunk expectancy 내림차순 (소표본 수축 후 net-R edge). tie → setup 이름(결정론).
    stats.sort(key=lambda s: (-s.expectancy_r_shrunk, s.setup_archetype))
    return stats


__all__ = ["CohortStats", "build_cohort_stats"]
