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

from trade.entry.activation.rvol_band import RvolBand
from trade.shared.contracts.candidate_schema import CandidateItem
from trade.strategy.strategy_spec import resolve_strategy, select_primary_playbook

# 종목 추세 태그(trend_state_engine·adapters/cohort.py votes 리터럴과 정합 — 드리프트 가드 테스트).
_TAG_TREND_UP = "STOCK_TREND_UPTREND"
_TAG_TREND_DOWN = "STOCK_TREND_DOWNTREND"
# I3(2026-07-14) 강섹터x승자 축 — sector_rs_vote 가 각인하는 SECTOR_LEADING/LAGGING(momentum.py:17-20)
# 를 로컬 리터럴로(trend 태그 패턴 동일·import 결합 회피). 선도섹터=+1·후행섹터=-1(O'Neil "선도그룹의
# 선도주"·Asness-Moskowitz-Pedersen 2013 섹터로테이션 — sector_rs.py docstring 근거). 부재=0(honest).
_TAG_SECTOR_LEADING = "SECTOR_LEADING"
_TAG_SECTOR_LAGGING = "SECTOR_LAGGING"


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
    params: ConvictionParams | None = None,
) -> ConvictionGrade:
    """5축 결정론 점수 → 등급(**종목 셋업 질만** — 시장 레짐은 P3 컨텍스트 연속 배수가 전담,
    grade 축과 이중계상 금지). 전 입력이 이미 계산되는 실존 신호(원칙 A — plan §P2-1 표):

    ①레벨 confluence(``key_levels.support_zone_count``) ②rvol 밴드(activation ``rvol_band``)
    ③종목 추세(``engine_votes`` STOCK_TREND_*) ④확장도(진입가 vs 트리거 레벨 %) ⑤강섹터(``engine_votes``
    SECTOR_LEADING/LAGGING — I3 강섹터x승자·grade_a_min 이 애초 5축 기준이라 이 축이 설계 완성). 부재 신호 = 0점.

    ⚠️§3-J latent: activation ``SectorAlignmentCondition``(conditions.py:181)이 sector_score 를 소비하나
    현재 placeholder(None/50)로 inert. 향후 sector_score 실배선 시 이 conviction 축과 이중계상 위험 →
    그 때 SectorAlignment 를 soft 강등/제거(entry P3 판정). 섹터=종목의 횡단면 속성(어느 섹터·그 섹터 강세)
    이라 '종목 셋업 질' 계약 정합(시장-wide 레짐 아님·이중계상 없음).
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

    # ⑤강섹터x승자(I3): 선도섹터=+1·후행섹터=-1·미분류=0. sector_rs_vote 가 각인(SECTOR_LEADING/LAGGING
    # 상호배타). 종목 셋업 질(횡단면 섹터강세)이라 grade 축 정합·레짐 이중계상 아님(위 docstring §3-J).
    if _TAG_SECTOR_LEADING in votes:
        inputs["sector"] = 1
    elif _TAG_SECTOR_LAGGING in votes:
        inputs["sector"] = -1
    else:
        inputs["sector"] = 0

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

    _primary_pb = select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
    spec = resolve_strategy(_primary_pb) if _primary_pb else None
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


@dataclass(frozen=True)
class ContextMultParams:
    """P3 컨텍스트 소프트 배수 — 시장 환경 → 사이징 연속 스케일(하드 게이트 금지·research 04 §⑦).

    vol-targeting(학술 최강·Barroso-Santa-Clara: 12% 상수 타깃): mult = target/realized,
    clamp [vol_lo, vol_hi]. 레짐x전략: BEAR x BREAKOUT 0.6(0.5~0.7 중앙)·SIDEWAYS x BREAKOUT 0.8·
    그 외 1.0 — 감쇠 하한 0.5(0 금지: 전 레짐 shadow 표본 생산 유지). 최종 체인
    clamp [chain_lo, chain_hi] = [0.25, 2.0](크립토 executor 패턴·research 01). 전부 env prior."""

    vol_target_annual_pct: float = 12.0
    vol_mult_lo: float = 0.5
    vol_mult_hi: float = 1.5
    regime_mult_bear_breakout: float = 0.6
    regime_mult_sideways_breakout: float = 0.8
    chain_clamp_lo: float = 0.25
    chain_clamp_hi: float = 2.0

    def __post_init__(self) -> None:
        for name, val in (
            ("vol_target_annual_pct", self.vol_target_annual_pct),
            ("vol_mult_lo", self.vol_mult_lo), ("vol_mult_hi", self.vol_mult_hi),
            ("regime_mult_bear_breakout", self.regime_mult_bear_breakout),
            ("regime_mult_sideways_breakout", self.regime_mult_sideways_breakout),
            ("chain_clamp_lo", self.chain_clamp_lo), ("chain_clamp_hi", self.chain_clamp_hi),
        ):
            if not (math.isfinite(val) and val > 0):
                raise ValueError(f"ContextMultParams.{name} must be finite > 0, got {val!r}")
        if self.vol_mult_lo > self.vol_mult_hi or self.chain_clamp_lo > self.chain_clamp_hi:
            raise ValueError("ContextMultParams clamp bounds inverted")
        # research 04 하한: 레짐 감쇠는 0.5 밑으로 못 내려간다(하드 게이트化 금지·표본 보존) —
        # bear/sideways 양쪽 모두(deep-review r1: sideways floor 미검증 적출).
        for name, val in (
            ("regime_mult_bear_breakout", self.regime_mult_bear_breakout),
            ("regime_mult_sideways_breakout", self.regime_mult_sideways_breakout),
        ):
            if val < 0.5 - 1e-9:
                raise ValueError(f"{name} must be >= 0.5 (soft-only floor)")


@dataclass(frozen=True)
class ContextMultipliers:
    """컨텍스트 배수 분해(측정 스탬프) + 최종 체인 결과."""

    vol_mult: float
    regime_mult: float
    final_multiplier: float  # clamp(grade x vol x regime)

    def to_meta(self) -> dict[str, float]:
        return {
            "vol_mult": self.vol_mult,
            "regime_mult": self.regime_mult,
            "final_multiplier": self.final_multiplier,
        }


def context_multipliers(
    grade: ConvictionGrade,
    *,
    playbook: str | None,
    kospi_regime_state: str | None,
    realized_vol_annual_pct: float | None,
    params: ContextMultParams | None = None,
) -> ContextMultipliers:
    """grade 배수 x vol-targeting x 레짐x전략 → 최종 사이징 배수(클램프). 신호 부재 = 1.0(중립·honest).

    레짐 축은 여기 **한 곳만**(grade 4축과 이중계상 금지). RECLAIM x 레짐 = 1.0(문헌 근거 부재·정직).
    """
    p = params or ContextMultParams()
    vol_mult = 1.0
    if (
        realized_vol_annual_pct is not None
        and math.isfinite(realized_vol_annual_pct)
        and realized_vol_annual_pct > 0
    ):
        vol_mult = min(max(p.vol_target_annual_pct / realized_vol_annual_pct, p.vol_mult_lo), p.vol_mult_hi)
    regime_mult = 1.0
    spec = resolve_strategy(playbook) if playbook else None
    if spec is not None and spec.archetype == "BREAKOUT":
        if kospi_regime_state == "bear":
            regime_mult = p.regime_mult_bear_breakout
        elif kospi_regime_state == "sideways":
            regime_mult = p.regime_mult_sideways_breakout
    final = min(max(grade.risk_multiplier * vol_mult * regime_mult, p.chain_clamp_lo), p.chain_clamp_hi)
    return ContextMultipliers(vol_mult=vol_mult, regime_mult=regime_mult, final_multiplier=final)


def load_context_mult_params(settings) -> ContextMultParams:
    """env → ContextMultParams(전부 prior·shadow 조정 대상). boot fail-loud."""
    d = ContextMultParams()
    return ContextMultParams(
        vol_target_annual_pct=settings.get_float("VOL_TARGET_ANNUAL_PCT", d.vol_target_annual_pct),
        vol_mult_lo=settings.get_float("VOL_MULT_LO", d.vol_mult_lo),
        vol_mult_hi=settings.get_float("VOL_MULT_HI", d.vol_mult_hi),
        regime_mult_bear_breakout=settings.get_float(
            "REGIME_MULT_BEAR_BREAKOUT", d.regime_mult_bear_breakout
        ),
        regime_mult_sideways_breakout=settings.get_float(
            "REGIME_MULT_SIDEWAYS_BREAKOUT", d.regime_mult_sideways_breakout
        ),
        chain_clamp_lo=settings.get_float("SIZING_MULT_CLAMP_LO", d.chain_clamp_lo),
        chain_clamp_hi=settings.get_float("SIZING_MULT_CLAMP_HI", d.chain_clamp_hi),
    )
