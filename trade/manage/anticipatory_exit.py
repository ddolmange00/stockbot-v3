"""선제 손절 판정 — 구조(지지) 붕괴 확정 시 실제 스톱 도달 前 미리 청산 (flow/13 S0D-D1, 2026-07-03).

**대표님 지시 [[feedback-dynamic-entry-exit-20260703]]**: "손절선에 무조건 닿을 하락 시그널이면
그냥 손절쳐버리거나". 구조 스톱(D0)은 구조 레벨 - 버퍼에 있다. 가격이 **구조 레벨(지지)을 확정
이탈**하면 스톱(그 아래)은 사실상 도달 확정 → 버퍼 구간을 기다리지 않고 선제 청산(슬리피지·추가
하락 회피).

**반대 증거 정직 반영(research S0D-01)**: 조기청산은 승자를 절단한다는 실증이 있다. 그래서
①**지속 이탈**(연속 K 관측 < 구조 레벨 — 틱 꼬리·stop-hunt·VI 단발 흡수) ②**거래량**(rvol ≥ 임계
— 무거래량 표류 하락 제외) **둘 다** 충족해야 발화. 그리고 발화 여부가 EV 를 실제로 개선했는지는
cohort(ANTICIPATORY_STOP net-R vs PROTECTIVE_STOP_HIT net-R)가 판정한다 — 성과 주장 아님.

**설계 결정(2026-07-03 구현 세션·Fable 스펙 대비 수정)**: Fable 스펙의 3번째 게이트(방어 실패
≥N회 oscillation)는 **깨끗한 일방 붕괴**(support 관통 후 지속 하락 = 가장 명백한 "무조건 닿을"
신호)를 oscillation 부재로 놓치는 blind spot 이 있었다. → gate 1(지속 이탈)이 이미 "확정" 역할을
하므로 **2 core gate**(지속+거래량)로 확정. oscillation(breach_count)은 gating 아닌 **측정**으로만
기록(향후 cohort 분석용). 이로써 일방 붕괴·whipsaw 거부 둘 다 옳게 처리.

**정직 한계**: 폴링 데이터(분봉·체결틱 없음)라 "종가 확정 이탈"을 "연속 K 폴 관측가 < 구조 레벨"로
근사한다(웹소켓 트랙 후 정밀화). 순수 판정 — 상태 전이만·부작용 0. structure_lo/rvol None 이면 HOLD.
"""
from __future__ import annotations

import math
from dataclasses import dataclass


@dataclass(frozen=True)
class AnticipatoryParams:
    """선제 손절 게이트 임계(전부 shadow cohort 조정 대상·prior)."""

    enabled: bool = True          # env ANTICIPATORY_EXIT_ENABLED(기본 true — 격리는 env로만)
    confirm_polls: int = 3        # 연속 관측가 < 구조 레벨 (종가확정 프록시·틱 꼬리 거부)
    rvol_min: float = 1.5         # 이탈 시 rvol 게이트(무거래량 표류 하락 제외)

    def __post_init__(self) -> None:
        if self.confirm_polls < 1:
            raise ValueError(f"confirm_polls must be >= 1, got {self.confirm_polls}")
        if not (math.isfinite(self.rvol_min) and self.rvol_min > 0):
            raise ValueError(f"rvol_min must be finite > 0, got {self.rvol_min!r}")


@dataclass(frozen=True)
class AnticipatoryState:
    """포지션별 선제손절 상태(shadow 영속·live 는 ledger 전이). 재시작 시 conservative 재축적."""

    below_streak: int = 0         # 연속 breach 관측 수(지속 이탈 게이트)
    breach_count: int = 0         # 총 breach(above→below 전이) 횟수 — 측정용(gating 아님)
    was_below: bool = False       # 직전 관측이 구조 레벨 아래였나(전이 판정)

    def to_dict(self) -> dict[str, object]:
        return {
            "below_streak": self.below_streak,
            "breach_count": self.breach_count,
            "was_below": self.was_below,
        }

    @classmethod
    def from_dict(cls, d: dict | None) -> AnticipatoryState:
        if not d:
            return cls()
        return cls(
            below_streak=int(d.get("below_streak", 0)),
            breach_count=int(d.get("breach_count", 0)),
            was_below=bool(d.get("was_below", False)),
        )


def evaluate_anticipatory_exit(
    state: AnticipatoryState,
    *,
    price: float,
    structure_lo: float | None,
    raw_rvol: float | None,
    params: AnticipatoryParams,
) -> tuple[bool, AnticipatoryState, str]:
    """선제 손절 판정. 반환 = (should_exit, 갱신된 state, reason).

    상태 전이(관측 1건):
      price < structure_lo → below_streak+1, (직전 above 였으면 breach_count+1), was_below=True
      price >= structure_lo → below_streak=0, was_below=False (지지 방어 — 카운터 리셋)
    EXIT(2 core gate·전부 AND): below_streak >= confirm_polls ∧ rvol >= rvol_min.
    미적용(HOLD·state 무변경): enabled False / structure_lo None·비유한·<=0 / price 비유한.
    rvol None·비유한(피드 결손): 거래량 게이트 불가 → HOLD(보수적·이탈 카운트는 유지)."""
    if not params.enabled:
        return False, state, "disabled"
    if structure_lo is None or not math.isfinite(structure_lo) or structure_lo <= 0:
        return False, state, "no_structure_level"
    if not math.isfinite(price) or price <= 0:
        return False, state, "invalid_price"

    if price < structure_lo:
        new = AnticipatoryState(
            below_streak=state.below_streak + 1,
            breach_count=state.breach_count + (0 if state.was_below else 1),
            was_below=True,
        )
    else:
        # 지지 방어(관측가가 구조 레벨 이상 회복) → 지속-이탈 카운터 리셋. breach_count(측정)는 보존.
        new = AnticipatoryState(
            below_streak=0, breach_count=state.breach_count, was_below=False,
        )

    if new.below_streak < params.confirm_polls:
        return False, new, "breach_not_sustained"
    if raw_rvol is None or not math.isfinite(raw_rvol):
        return False, new, "rvol_unavailable"  # 거래량 미확인 → 보수적 HOLD
    if raw_rvol < params.rvol_min:
        return False, new, "rvol_below_min"
    return True, new, "anticipatory_stop"


def load_anticipatory_params(settings) -> AnticipatoryParams:
    """ANTICIPATORY_* env → AnticipatoryParams (O-7 SAME-env 공유 로더 — 파싱 유일 지점)."""
    d = AnticipatoryParams()
    return AnticipatoryParams(
        enabled=settings.get_bool("ANTICIPATORY_EXIT_ENABLED", d.enabled),
        confirm_polls=settings.get_int("ANTICIPATORY_CONFIRM_POLLS", d.confirm_polls),
        rvol_min=settings.get_float("ANTICIPATORY_RVOL_MIN", d.rvol_min),
    )
