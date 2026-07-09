"""LooseEntry — "널널한 1차 진입" 결정 (owner 2026-07-09 · AB-0009 진입모드 매트릭스 완성).

owner 철학([[feedback-us-priority-aggressive-20260709]]·[[feedback-dynamic-entry-exit-20260703]]):
1차는 완벽점(정확한 돌파 트리거)을 기다리지 말고 **편하게 작은 트랜치를 현재가 근처에서 즉시** 담그고,
구조 레벨은 계획된 2차/3차 추가로. 이 모듈은 그 "진입모드"를 결정하는 **순수 함수**다 —
``entry_decider``(TriggerIntent→EntryAction 매퍼)·``conviction.grade_entry``(4축 등급)와 동형으로
시세 피드 없이 완전 단위테스트 가능. 실제 배선(order_loop 의 WATCH 드롭 지점 override·1/3 트랜치·
나머지 ladder 추가·shadow parity)은 이 결정을 **소비**하는 슬라이스2가 담당한다.

진입모드 매트릭스 (conviction 등급 x 과열 x archetype):

  grade∈{A,B} ∧ ¬과열(extension≥0) ∧ breakout ∧ 현재가가 트리거 아래 근접밴드 내
      → LOOSE_IMMEDIATE (현재가 즉시·트랜치 = first_tranche_fraction[1/3])
  grade∈{A,B} ∧ 과열(extension<0)
      → 해당 없음(loose=False) — 추격 금지, 기존 WAIT_PULLBACK/QUEUE 경로 유지(watcher chase-demote)
  그 외(grade C·비돌파·트리거 미근접)
      → 해당 없음(loose=False) — 기존 WAIT_TRIGGER 거동 유지

불변식(보존): 총 리스크 1R 고정(1차 1/3 R + 계획 추가 2/3 R)·anti-martingale(사전계획 사다리이지
충동 물타기 아님)·SL 상향만·구조 손절. 이 모듈은 **결정만** 하고 사이징/사다리/스톱은 건드리지 않는다.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field


@dataclass(frozen=True)
class LooseEntryParams:
    """env prior(하드코딩 금지·flow/00 §5). 기본 enabled=False → 미배선과 byte-identical."""

    # env LOOSE_ENTRY_ENABLED — 기본 off(shadow 검증 후 on·거동보존).
    enabled: bool = False
    # owner 2026-07-09: A+B 등급까지 널널한 1차 허용(C=작전주 의심 등은 트리거 대기).
    eligible_grades: frozenset[str] = field(default_factory=lambda: frozenset({"A", "B"}))
    # owner 2026-07-09: 1차 트랜치 = 총량의 1/3(작게 담그고 2차·3차로 채움).
    first_tranche_fraction: float = 1.0 / 3.0
    # 현재가가 트리거 아래 이 % 이내여야 loose(근접 gate) — 너무 먼(임박하지 않은) 돌파는 계속 대기.
    # prior: 3% (돌파 임박 밴드). env LOOSE_ENTRY_PROXIMITY_PCT 로 shadow 조정.
    proximity_band_pct: float = 3.0

    def __post_init__(self) -> None:
        if not (math.isfinite(self.first_tranche_fraction) and 0.0 < self.first_tranche_fraction <= 1.0):
            raise ValueError(
                f"first_tranche_fraction must be finite in (0, 1], got {self.first_tranche_fraction!r}"
            )
        if not (math.isfinite(self.proximity_band_pct) and self.proximity_band_pct > 0):
            raise ValueError(
                f"proximity_band_pct must be finite > 0, got {self.proximity_band_pct!r}"
            )
        if not self.eligible_grades:
            raise ValueError("eligible_grades must be non-empty")


@dataclass(frozen=True)
class LooseEntryDecision:
    """진입모드 결정 결과(측정 스탬프용 reason 포함)."""

    loose: bool               # True → WATCH 를 IMMEDIATE(작은 1차)로 전환
    tranche_fraction: float   # loose 면 first_tranche_fraction, 아니면 1.0(전량·기존 거동)
    reason: str

    def to_meta(self) -> dict[str, object]:
        return {
            "loose": self.loose,
            "tranche_fraction": self.tranche_fraction,
            "reason": self.reason,
        }


def _not_loose(reason: str) -> LooseEntryDecision:
    return LooseEntryDecision(loose=False, tranche_fraction=1.0, reason=reason)


def decide_loose_entry(
    *,
    grade: str,
    extension_input: int,
    is_breakout_family: bool,
    price: float,
    trigger: float,
    params: LooseEntryParams,
) -> LooseEntryDecision:
    """WATCH(돌파 대기·현재가 < 트리거) 후보를 널널한 1차 즉시 진입으로 전환할지 결정(순수).

    입력:
      grade            = ConvictionGrade.grade ("A"/"B"/"C") — 현재가 기준으로 grade_entry 산출.
      extension_input  = ConvictionGrade.inputs["extension"] (-1 과열 / 0 중립 / +1 비과열).
      is_breakout_family = 이 setup 의 archetype 이 돌파 계열(BREAKOUT/RECLAIM)인가(caller 판정).
      price / trigger  = 현재가 / 돌파 트리거 레벨(watcher trigger_ref).
    반환: loose=True 면 caller 가 IMMEDIATE + qty*tranche_fraction 으로 진입, 나머지는 사다리.
    fail-safe: 어느 조건이라도 미충족/비유한이면 loose=False(=기존 WATCH 거동 유지·byte-identical).
    """
    if not params.enabled:
        return _not_loose("disabled")
    if not is_breakout_family:
        # 비돌파(순수 눌림)는 이미 지지선 대기가 정상 — 이 슬라이스 대상 아님.
        return _not_loose("not_breakout_family")
    if grade not in params.eligible_grades:
        return _not_loose(f"grade_ineligible:{grade}")
    if extension_input < 0:
        # 과열(진입가가 트리거 위로 penalty 임계 초과) → 추격 금지, 눌림 대기 유지.
        return _not_loose("extended")
    if not (math.isfinite(price) and math.isfinite(trigger) and price > 0 and trigger > 0):
        return _not_loose("non_finite_levels")
    if not price < trigger:
        # 현재가가 이미 트리거 이상 = 돌파 발생 → 기존 IMMEDIATE/QUEUE 경로가 처리(이 override 불필요).
        return _not_loose("already_triggered")
    band_lo = trigger * (1.0 - params.proximity_band_pct / 100.0)
    if price < band_lo:
        # 트리거에서 너무 멀다(돌파 임박 아님) → 계속 대기.
        return _not_loose("below_proximity_band")
    return LooseEntryDecision(
        loose=True,
        tranche_fraction=params.first_tranche_fraction,
        reason="loose_immediate",
    )


def load_loose_entry_params(settings) -> LooseEntryParams:
    """env → LooseEntryParams(전 필드 노출·flow/00 §5). boot fail-loud(__post_init__)."""
    d = LooseEntryParams()
    return LooseEntryParams(
        enabled=settings.get_bool("LOOSE_ENTRY_ENABLED", d.enabled),
        first_tranche_fraction=settings.get_float(
            "LOOSE_ENTRY_FIRST_TRANCHE_FRACTION", d.first_tranche_fraction
        ),
        proximity_band_pct=settings.get_float(
            "LOOSE_ENTRY_PROXIMITY_PCT", d.proximity_band_pct
        ),
    )
