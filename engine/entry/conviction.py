"""Graded conviction — 결정론 5축 점수 → A/B/C 등급 + 리스크 배수 (flow/13 S00 P2-1).

**prior-first**([[feedback-kill-measure-first-20260702]]): 등급 임계·배수는 문헌 prior
(`flow/13_strategies/S00_common/research/02`: Qullamaggie envelope 0.25~1%·실무 스프레드 2~4배·
이산 등급이 소표본 캘리브레이션에서 연속 점수보다 강건)로 즉시 배선하고, shadow cohort 의
등급별 net-R 단조성(A>B>C·등급 n>=30)으로 조정한다. 단조성 붕괴 = 입력 재설계 신호.

설계 계약:
- **결정론 점수 규칙만** — 연속 confidence/ML 금지(V2 Conviction AUC 0.49 사고·research 02 §3).
- **신호 부재 = 0점**(honest-absent — 부재를 벌점으로 날조 금지, P0-2 와 동일 철학).
- **등급 = 사이즈 tier, 차단 아님**(크립토 P1a 교훈: 절대 cutoff 차단 = 스케일 미스매치 시 전건
  0-fill). C급 = scout floor(0.5x)로 진입해 표본을 계속 생산(死의 나선 차단·research 01).
- 순수 함수 — order_loop 과 shadow(observe)가 **같은 함수**를 소비(parity 단일 소스·미러 금지).
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from engine.activation.activation.rvol_band import RvolBand
from engine.shared.contracts.candidate_schema import CandidateItem
from engine.strategy.strategy_spec import resolve_strategy

# 종목 추세 태그(trend_state_engine·adapters/cohort.py votes 리터럴과 정합 — 드리프트 가드 테스트).
_TAG_TREND_UP = "STOCK_TREND_UPTREND"
_TAG_TREND_DOWN = "STOCK_TREND_DOWNTREND"


@dataclass(frozen=True)
class ConvictionParams:
    """등급 임계·배수 (전부 env 노출 — prior, shadow 조정 대상).

    ``grade_a_min``/``grade_b_min`` = 5축 합산 점수 경계(A >= a_min > B >= b_min > C).
    ``risk_mult_*`` = 등급→리스크 배수(research 02 prior: A=1.5/B=1.0/C=0.5 — base risk 0.5% 기준
    0.75/0.5/0.25% = Qullamaggie envelope 내). 단조 A>=B>=C 를 boot 에서 강제(역전=구성 오류)."""

    grade_a_min: int = 3
    grade_b_min: int = 1
    risk_mult_a: float = 1.5
    risk_mult_b: float = 1.0
    risk_mult_c: float = 0.5
    confluence_min_count: int = 2        # 지지 zone 에 겹친 독립 지지 수 >= 이면 +1
    extension_bonus_max_pct: float = 1.0   # 트리거 레벨 대비 확장 <= 1% = 정확한 자리 +1
    extension_penalty_min_pct: float = 2.5  # > 2.5% = 추격 -1 (O'Neil 5%·chase 3% 안쪽 보수)

    def __post_init__(self) -> None:
        if self.grade_a_min <= self.grade_b_min:
            raise ValueError(
                f"grade_a_min({self.grade_a_min}) must be > grade_b_min({self.grade_b_min})"
            )
        for name, val in (
            ("risk_mult_a", self.risk_mult_a),
            ("risk_mult_b", self.risk_mult_b),
            ("risk_mult_c", self.risk_mult_c),
        ):
            if not (math.isfinite(val) and val > 0):
                raise ValueError(f"ConvictionParams.{name} must be finite > 0, got {val!r}")
        if not (self.risk_mult_a >= self.risk_mult_b >= self.risk_mult_c):
            raise ValueError(
                "risk multipliers must be monotone A >= B >= C, got "
                f"{self.risk_mult_a}/{self.risk_mult_b}/{self.risk_mult_c}"
            )
        if not (
            math.isfinite(self.extension_bonus_max_pct)
            and math.isfinite(self.extension_penalty_min_pct)
            and self.extension_penalty_min_pct > self.extension_bonus_max_pct
        ):
            raise ValueError(
                "extension bands must satisfy penalty_min > bonus_max, got "
                f"{self.extension_penalty_min_pct} <= {self.extension_bonus_max_pct}"
            )


@dataclass(frozen=True)
class ConvictionGrade:
    """등급 판정 결과 — ``inputs`` = 축별 점수 분해(측정 스탬프·조정 근거 데이터)."""

    grade: str              # "A" / "B" / "C"
    score: int
    risk_multiplier: float
    inputs: dict[str, int]  # 축 이름 -> 그 축의 점수 기여(-1/0/+1)


def grade_entry(
    candidate: CandidateItem,
    *,
    entry_price: float,
    trigger_level: float | None,
    rvol_band: str | None,
    kospi_regime_state: str | None,
    params: ConvictionParams | None = None,
) -> ConvictionGrade:
    """5축 결정론 점수 → 등급. 전 입력이 이미 계산되는 실존 신호(원칙 A — plan §P2-1 표):

    ①레벨 confluence(``key_levels.support_zone_count``) ②rvol 밴드(activation ``rvol_band``)
    ③종목 추세(``engine_votes`` STOCK_TREND_*) ④확장도(진입가 vs 트리거 레벨 %) ⑤레짐 정합
    (kospi 3-state x StrategySpec.archetype — research 04 F1: BEAR 에서 돌파 기대값 부호 반전).
    RECLAIM x 레짐은 문헌 근거 부재 → 0(정직·shadow 측정 후 재설계). 부재 신호 = 0점.
    """
    p = params or ConvictionParams()
    inputs: dict[str, int] = {}

    szc = candidate.key_levels.support_zone_count
    inputs["confluence"] = 1 if (szc is not None and szc >= p.confluence_min_count) else 0

    inputs["rvol"] = 1 if rvol_band == RvolBand.CONFIRMED.value else 0

    votes = set(candidate.engine_votes)
    if _TAG_TREND_UP in votes:
        inputs["trend"] = 1
    elif _TAG_TREND_DOWN in votes:
        inputs["trend"] = -1
    else:
        inputs["trend"] = 0

    ext = 0
    if (
        trigger_level is not None
        and math.isfinite(trigger_level)
        and trigger_level > 0
        and math.isfinite(entry_price)
    ):
        ext_pct = (entry_price - trigger_level) / trigger_level * 100.0
        if ext_pct <= p.extension_bonus_max_pct:
            ext = 1
        elif ext_pct > p.extension_penalty_min_pct:
            ext = -1
    inputs["extension"] = ext

    regime = 0
    spec = resolve_strategy(candidate.allowed_playbooks[0]) if candidate.allowed_playbooks else None
    if spec is not None and kospi_regime_state is not None:
        if spec.archetype == "BREAKOUT":
            if kospi_regime_state == "bull":
                regime = 1
            elif kospi_regime_state == "bear":
                regime = -1
        elif spec.archetype == "PULLBACK" and kospi_regime_state == "bear":
            regime = 1
    inputs["regime"] = regime

    score = sum(inputs.values())
    if score >= p.grade_a_min:
        grade = "A"
    elif score >= p.grade_b_min:
        grade = "B"
    else:
        grade = "C"
    # 전략별 배수 오버라이드(StrategySpec.grade_risk_mult·S01~ 트랙에서 설정) — 없으면 공통 prior.
    common = {"A": p.risk_mult_a, "B": p.risk_mult_b, "C": p.risk_mult_c}
    override = spec.grade_risk_mult if spec is not None and spec.grade_risk_mult else None
    mult = (override or common).get(grade, common[grade])
    return ConvictionGrade(grade=grade, score=score, risk_multiplier=mult, inputs=inputs)


def load_conviction_params(settings) -> ConvictionParams:
    """env → ConvictionParams (전 필드 노출·하드코딩 금지 flow/00 §5). boot fail-loud(__post_init__)."""
    d = ConvictionParams()
    return ConvictionParams(
        grade_a_min=settings.get_int("CONVICTION_GRADE_A_MIN", d.grade_a_min),
        grade_b_min=settings.get_int("CONVICTION_GRADE_B_MIN", d.grade_b_min),
        risk_mult_a=settings.get_float("GRADE_RISK_MULT_A", d.risk_mult_a),
        risk_mult_b=settings.get_float("GRADE_RISK_MULT_B", d.risk_mult_b),
        risk_mult_c=settings.get_float("GRADE_RISK_MULT_C", d.risk_mult_c),
        confluence_min_count=settings.get_int("CONVICTION_CONFLUENCE_MIN", d.confluence_min_count),
        extension_bonus_max_pct=settings.get_float(
            "CONVICTION_EXT_BONUS_MAX_PCT", d.extension_bonus_max_pct
        ),
        extension_penalty_min_pct=settings.get_float(
            "CONVICTION_EXT_PENALTY_MIN_PCT", d.extension_penalty_min_pct
        ),
    )
