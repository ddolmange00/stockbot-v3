"""Graded conviction — 결정론 3축 점수 → A/B/C 등급 + 리스크 배수 (flow/13 S00 P2-1 · STR-17).

**prior-first**([[feedback-kill-measure-first-20260702]]): 등급 임계·배수는 문헌 prior
(`flow/13_strategies/S00_common/research/02`: Qullamaggie envelope 0.25~1%·실무 스프레드 2~4배·
이산 등급이 소표본 캘리브레이션에서 연속 점수보다 강건)로 즉시 배선하고, shadow cohort 의
등급별 net-R 단조성(A>B>C·등급 n>=30)으로 조정한다. 단조성 붕괴 = 입력 재설계 신호.

설계 계약:
- **결정론 점수 규칙만** — 연속 confidence/ML 금지(V2 Conviction AUC 0.49 사고·research 02 §3).
- **신호 부재 = 0점**(honest-absent — 부재를 벌점으로 날조 금지, P0-2 와 동일 철학).
- **등급 = 사이즈 tier, 차단 아님**(크립토 P1a 교훈: 절대 cutoff 차단 = 스케일 미스매치 시 전건
  0-fill). C급 = scout floor(0.5x)로 진입해 표본을 계속 생산(死의 나선 차단·research 01).
- 이 모듈은 **등급 축만** 소유한다. 사이징 곱수 체인(vol·regime·overheat·rr·dd·streak)은
  STR-14 로 ``shared/quant/risk_sizer.final_size_multiplier`` 단일 함수가 소유한다.
- **셋업 질 재료는 플레이북 점수 한 곳에서만 센다**(safety-audit S2 이중계상): 구 6축의
  ①confluence(지지 두께)·③종목 추세·⑤섹터 RS 는 셋 다 ``playbook_score`` 채점 축의 재료
  (지지상태/지지두께·추세·주도력·섹터RS)와 같은 사실이었다. 같은 사실을 두 번 더하면 점수가
  부풀어 A 등급이 남발되고(A>=3 을 셋업 질 하나로 채울 수 있었다) 등급→사이징 배수가 그만큼
  과대해진다. 이제 셋업 질은 ``playbook_tier`` 하나로 들어오고, 나머지는 **그 채점이 보지 않는
  독립 사실**만 남긴다: 진입 시점 수급(rvol)과 진입 자리의 추격 여부(extension).
- 순수 함수 — order_loop 과 shadow(observe)가 **같은 함수**를 소비(parity 단일 소스·미러 금지).
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.entry.activation.rvol_band import RvolBand
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.quant.candidate_grade import playbook_score_cut
from stockbot.strategies.strategy_spec import resolve_strategy, select_primary_playbook


@dataclass(frozen=True)
class ConvictionParams:
    """등급 임계·배수 (전부 env 노출 — prior, shadow 조정 대상).

    ``grade_a_min``/``grade_b_min`` = 3축 합산 점수 경계(A >= a_min > B >= b_min > C).
    만점 = playbook_tier 2 + rvol 1 = **3** 이므로 A 는 "플레이북 점수 상위 tier + rvol 확인 +
    추격 아님"을 동시에 만족해야 한다(구 6축은 셋업 질만으로 A 가 났다).
    ``risk_mult_*`` = 등급→리스크 배수(research 02 prior: A=1.5/B=1.0/C=0.5 — base risk 0.5% 기준
    0.75/0.5/0.25% = Qullamaggie envelope 내). 단조 A>=B>=C 를 boot 에서 강제(역전=구성 오류)."""

    grade_a_min: int = 3
    grade_b_min: int = 1
    risk_mult_a: float = 1.5
    risk_mult_b: float = 1.0
    risk_mult_c: float = 0.5
    # 플레이북 점수 tier 경계. 하단은 등급 커널의 적중 컷(``playbook_score_cut()``)과 **같은 값**을
    # 읽으므로 여기 없고, 상단만 파라미터다: 컷의 중간(50)과 만점(100) 사이 75 = "이 셋업 기준
    # 상위권". 발명한 비율이라 **미검증 prior ``[U]``** 이며 재교정은 ``PLAN.md`` MEA-12 소관이다.
    playbook_tier2_min: float = 75.0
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
        if not (math.isfinite(self.extension_penalty_min_pct)
                and self.extension_penalty_min_pct > 0):
            raise ValueError(
                "extension_penalty_min_pct must be finite > 0, got "
                f"{self.extension_penalty_min_pct!r}"
            )
        if not (math.isfinite(self.playbook_tier2_min)
                and 0.0 <= self.playbook_tier2_min <= 100.0):
            raise ValueError(
                f"playbook_tier2_min must be a finite 0~100 score, got "
                f"{self.playbook_tier2_min!r}"
            )
        if self.playbook_tier2_min < playbook_score_cut():
            # tier2 가 tier1 컷보다 낮으면 등급이 뒤집힌다(점수가 낮을수록 높은 tier).
            raise ValueError(
                f"playbook_tier2_min({self.playbook_tier2_min}) must be >= "
                f"playbook_score_cut({playbook_score_cut()})"
            )


@dataclass(frozen=True)
class ConvictionGrade:
    """등급 판정 결과 — ``inputs`` = 축별 점수 분해(측정 스탬프·조정 근거 데이터).

    축 기여 범위: ``playbook_tier`` 0/+1/+2 · ``rvol`` 0/+1 · ``extension`` 0/-1.
    """

    grade: str              # "A" / "B" / "C"
    score: int
    risk_multiplier: float
    inputs: dict[str, int]  # 축 이름 -> 그 축의 점수 기여


def grade_entry(
    candidate: CandidateItem,
    *,
    entry_price: float,
    trigger_level: float | None,
    rvol_band: str | None,
    params: ConvictionParams | None = None,
) -> ConvictionGrade:
    """3축 결정론 점수 → 등급(**종목 셋업 질만** — 시장 레짐은 사이징 최종배수
    ``shared/quant/risk_sizer.final_size_multiplier`` 가 전담, grade 축과 이중계상 금지).

    ① ``playbook_tier`` — 셋업 질 **단일 창구**(STR-17 ``candidate.playbook_score``):
       컷(``playbook_score_cut()``) 미만 0 · 컷 이상 +1 · ``playbook_tier2_min``(75 ``[U]``) 이상
       +2. 점수 부재(채점 가능한 플레이북 없음·구파일)는 **0점**(honest-absent — 결측을 벌점으로
       날조하지 않는다).
    ② ``rvol`` — activation ``rvol_band`` 가 CONFIRMED 면 +1. 진입 **시점 수급**이라 후보 파일을
       채점한 플레이북 점수가 보지 못한 사실이다(스캔 시점 ≠ 진입 시점).
    ③ ``extension`` — 진입가가 트리거 레벨 대비 ``extension_penalty_min_pct`` 를 넘게 벌어졌으면
       -1(추격). 진입 **자리**의 사실이고 후보 채점 축이 아니다. 보너스(+1)는 두지 않는다 —
       "정확한 자리"는 플레이북 점수의 근접 축이 이미 센다.

    구 6축(confluence·trend·sector 포함)에서 셋을 뺀 이유는 모듈 도크스트링 참조: 셋 다
    ``playbook_score`` 채점 축의 재료와 같은 사실이라 같은 셋업 질이 두 번 계상됐다.

    플레이북 점수가 사이징에 닿는 경로는 등급 → ``risk_multiplier`` → ``final_size_multiplier`` 의
    ``grade_mult`` 하나뿐이다(별도 곱수 금지 — §3-4 레짐 이중계상 금지와 같은 규율).
    """
    p = params or ConvictionParams()
    inputs: dict[str, int] = {}

    # ① 셋업 질 단일 창구 — 플레이북 점수 tier(0 / +1 / +2).
    pb_score = candidate.playbook_score
    tier = 0
    if pb_score is not None and math.isfinite(pb_score):
        if pb_score >= p.playbook_tier2_min:
            tier = 2
        elif pb_score >= playbook_score_cut():
            tier = 1
    inputs["playbook_tier"] = tier

    # ② 진입 시점 수급(스캔 시점 채점이 보지 못한 사실).
    inputs["rvol"] = 1 if rvol_band == RvolBand.CONFIRMED.value else 0

    # ③ 진입 자리 — 추격이면 -1. 보너스는 없다(근접은 플레이북 점수 축 소관).
    ext = 0
    if (
        trigger_level is not None
        and math.isfinite(trigger_level)
        and trigger_level > 0
        and math.isfinite(entry_price)
    ):
        ext_pct = (entry_price - trigger_level) / trigger_level * 100.0
        if ext_pct > p.extension_penalty_min_pct:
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
        playbook_tier2_min=settings.get_float(
            "CONVICTION_PLAYBOOK_TIER2_MIN", d.playbook_tier2_min
        ),
        extension_penalty_min_pct=settings.get_float(
            "CONVICTION_EXT_PENALTY_MIN_PCT", d.extension_penalty_min_pct
        ),
    )
