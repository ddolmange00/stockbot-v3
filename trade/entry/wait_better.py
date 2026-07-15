"""EB-3 WaitBetter — 가중 합 순수 함수 + family 신호 세트 (trade-inert).

설계 SSOT = ``flow_V2/strategy/plan_entry_band_invalidation.md`` §2-4·§2-5·§5-5·D5.
- 합성 = **가중 합** (AND 다단 금지)
- 결측 신호 = **0 기여** (축 skip, 전체 fail 아님)
- 지표 전무 → score=0 → **loose fill** (WAIT 아님)
- thr 유함 prior (0.35~0.5) — shadow/실체결 튜닝
- invalidation 은 WAIT 가중합 **밖** HARD (이 모듈 미포함)

edge FORCE = band_advance (EB-2) 가 우선. 이 모듈은 IN_BAND 안 WAIT vs LOOSE 만.
발주 0.
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Any

# ── 신호 id (하드코딩 산재 금지) ─────────────────────────────────────────────
WB_RVOL_DECAY = "WB-RVOL-DECAY"
WB_ATR_EXT = "WB-ATR-EXT"
WB_LEVEL_GAP = "WB-LEVEL-GAP"
WB_HOLD_N = "WB-HOLD-N"
WB_SPREAD = "WB-SPREAD"
WB_TIME_MIN = "WB-TIME-MIN"
WB_RETEST_TOUCH = "WB-RETEST-TOUCH"

KNOWN_WB_SIGNALS: frozenset[str] = frozenset(
    {
        WB_RVOL_DECAY,
        WB_ATR_EXT,
        WB_LEVEL_GAP,
        WB_HOLD_N,
        WB_SPREAD,
        WB_TIME_MIN,
        WB_RETEST_TOUCH,
    }
)

# family 키 = ScenarioTemplate.family 어휘와 정합(시나리오 템플릿 SSOT).
FAMILY_SUPPORT = "FIXED_SUPPORT"
FAMILY_RETEST = "RETEST"
FAMILY_OPEN = "OPEN_UPSIDE"
FAMILY_ORB = "ORB"
FAMILY_RECLAIM = "RECLAIM"
FAMILY_SCALP = "IMMEDIATE_SCALP"
FAMILY_EVENT = "EVENT"
FAMILY_DEFAULT = "DEFAULT_CONSERVATIVE"

__all__ = [
    "KNOWN_WB_SIGNALS",
    "WB_ATR_EXT",
    "WB_HOLD_N",
    "WB_LEVEL_GAP",
    "WB_RETEST_TOUCH",
    "WB_RVOL_DECAY",
    "WB_SPREAD",
    "WB_TIME_MIN",
    "WaitBetterPolicy",
    "WaitBetterResult",
    "evaluate_wait_better",
    "policy_for_family",
    "score_atr_ext",
    "score_level_gap",
    "score_rvol_decay",
    "score_time_min",
]


@dataclass(frozen=True)
class WaitBetterPolicy:
    """family 1개의 WAIT 정책(순수 선언).

    ``signal_ids`` / ``weights`` 동일 길이·비음수. thr ∈ [0, ∞) — 보통 [0,1] 스케일
    (weights 합≈1 권장). enabled=False → 항상 loose fill (SCALP/EVENT prior).
    """

    family: str
    signal_ids: tuple[str, ...]
    weights: tuple[float, ...]
    thr: float
    enabled: bool = True

    def __post_init__(self) -> None:
        if not self.family.strip():
            raise ValueError("WaitBetterPolicy.family must be non-empty")
        if len(self.signal_ids) != len(self.weights):
            raise ValueError(
                f"signal_ids/weights length mismatch: {len(self.signal_ids)} vs {len(self.weights)}"
            )
        for sid in self.signal_ids:
            if sid not in KNOWN_WB_SIGNALS:
                raise ValueError(f"unknown wait signal id: {sid!r}")
        for w in self.weights:
            if not (math.isfinite(w) and w >= 0.0):
                raise ValueError(f"weight must be finite >= 0, got {w!r}")
        if not (math.isfinite(self.thr) and self.thr >= 0.0):
            raise ValueError(f"thr must be finite >= 0, got {self.thr!r}")


@dataclass(frozen=True)
class WaitBetterResult:
    """evaluate_wait_better 출력.

    ``wait_better`` True = 구간 안 대기 힌트(미체결 유지).
    ``loose_fill`` True = score < thr (또는 정책 off / 지표 전무 score=0) → 느슨 체결 허용.
    둘은 상호 배타(enabled 정책 기준). invalidation 은 상위 HARD.
    """

    score: float
    wait_better: bool
    loose_fill: bool
    thr: float
    family: str
    contributions: tuple[tuple[str, float, float], ...]  # (id, s_i, w_i*s_i)


def _clamp01(x: float) -> float:
    if x <= 0.0:
        return 0.0
    if x >= 1.0:
        return 1.0
    return x


def _signal_value(features: Mapping[str, Any], signal_id: str) -> float:
    """결측/비유한/범위외 → 0 기여. 유한 [0,1] 로 클램프."""
    if signal_id not in features:
        return 0.0
    v = features[signal_id]
    if v is None or isinstance(v, bool) or not isinstance(v, (int, float)):
        return 0.0
    f = float(v)
    if not math.isfinite(f):
        return 0.0
    return _clamp01(f)


def evaluate_wait_better(
    features: Mapping[str, Any] | None,
    policy: WaitBetterPolicy,
) -> WaitBetterResult:
    """가중 합 WAIT 판정(순수).

    score = Σ w_i * s_i  (s_i∈[0,1], 결측=0).
    WAIT ⇔ enabled ∧ score ≥ thr.
    지표 전무(전 축 0) → score=0 → thr>0 이면 loose_fill.
    AND 다단 없음. features None = 전부 결측.
    """
    feat = features or {}
    if not policy.enabled:
        return WaitBetterResult(
            score=0.0,
            wait_better=False,
            loose_fill=True,
            thr=policy.thr,
            family=policy.family,
            contributions=(),
        )
    contribs: list[tuple[str, float, float]] = []
    score = 0.0
    for sid, w in zip(policy.signal_ids, policy.weights, strict=True):
        s = _signal_value(feat, sid)
        c = w * s
        score += c
        contribs.append((sid, s, c))
    wait = score >= policy.thr
    return WaitBetterResult(
        score=score,
        wait_better=wait,
        loose_fill=not wait,
        thr=policy.thr,
        family=policy.family,
        contributions=tuple(contribs),
    )


# ── 선택적 원시→[0,1] 스케일러 (소비자 편의 · 정책과 분리) ───────────────────
def score_rvol_decay(
    rvol_now: float | None,
    rvol_peak: float | None,
    *,
    k: float = 0.7,
) -> float | None:
    """rvol_now < rvol_peak*k 이면 1.0 방향(감속=대기 힌트). 부재 → None."""
    if rvol_now is None or rvol_peak is None:
        return None
    if not (math.isfinite(rvol_now) and math.isfinite(rvol_peak) and rvol_peak > 0):
        return None
    if not (math.isfinite(k) and 0.0 < k <= 1.0):
        raise ValueError(f"k must be in (0,1], got {k!r}")
    # peak 대비 낮을수록 1.0
    ratio = rvol_now / rvol_peak
    if ratio >= 1.0:
        return 0.0
    if ratio <= k:
        return 1.0
    # k..1 선형 감소
    return _clamp01((1.0 - ratio) / (1.0 - k))


def score_level_gap(
    mark: float | None,
    ideal_level: float | None,
    *,
    eps_frac: float = 0.003,
) -> float | None:
    """이상 레벨과 거리 > ε 이면 대기 힌트(미도달). 가까우면 0."""
    if mark is None or ideal_level is None:
        return None
    if not (math.isfinite(mark) and math.isfinite(ideal_level) and ideal_level > 0 and mark > 0):
        return None
    if not (math.isfinite(eps_frac) and eps_frac > 0):
        raise ValueError(f"eps_frac must be > 0, got {eps_frac!r}")
    dist = abs(mark - ideal_level) / ideal_level
    if dist <= eps_frac:
        return 0.0
    # 2ε 이상이면 1.0
    return _clamp01((dist - eps_frac) / eps_frac)


def score_atr_ext(
    mark: float | None,
    level: float | None,
    atr: float | None,
    *,
    thr_atr: float = 1.0,
) -> float | None:
    """(mark-level)/ATR 이 thr 미만이면 대기(과신전 아님). thr 이상이면 0."""
    if mark is None or level is None or atr is None:
        return None
    if not all(math.isfinite(x) for x in (mark, level, atr)) or atr <= 0:
        return None
    if not (math.isfinite(thr_atr) and thr_atr > 0):
        raise ValueError(f"thr_atr must be > 0, got {thr_atr!r}")
    ext = abs(mark - level) / atr
    if ext >= thr_atr:
        return 0.0
    return _clamp01(1.0 - ext / thr_atr)


def score_time_min(
    t_in_band_sec: float | None,
    *,
    t0_sec: float = 30.0,
) -> float | None:
    """band 체류 ≥ t0 이면 1.0(최소 관측 충족=대기 약화… design: 약한 가중 시간).

    설계상 TIME 은 약한 대기 힌트 — 체류가 짧을수록 WAIT 기여↑(즉발 완화).
    t < t0 → 1.0, t ≥ 2*t0 → 0.0.
    """
    if t_in_band_sec is None or not math.isfinite(t_in_band_sec) or t_in_band_sec < 0:
        return None
    if not (math.isfinite(t0_sec) and t0_sec > 0):
        raise ValueError(f"t0_sec must be > 0, got {t0_sec!r}")
    if t_in_band_sec <= 0:
        return 1.0
    if t_in_band_sec >= 2.0 * t0_sec:
        return 0.0
    if t_in_band_sec <= t0_sec:
        return 1.0
    return _clamp01(1.0 - (t_in_band_sec - t0_sec) / t0_sec)


# ── family prior (D5 가중합 · thr 유함 · shadow 튜닝) ────────────────────────
# weights 합 ≈ 1.0 · thr 0.35~0.50.
_POLICY_SUPPORT = WaitBetterPolicy(
    family=FAMILY_SUPPORT,
    signal_ids=(WB_LEVEL_GAP, WB_RVOL_DECAY, WB_TIME_MIN),
    weights=(0.50, 0.30, 0.20),
    thr=0.35,  # 유함
    enabled=True,
)
_POLICY_RETEST = WaitBetterPolicy(
    family=FAMILY_RETEST,
    signal_ids=(WB_RETEST_TOUCH, WB_HOLD_N, WB_LEVEL_GAP),
    weights=(0.45, 0.30, 0.25),
    thr=0.45,
    enabled=True,
)
_POLICY_OPEN = WaitBetterPolicy(
    family=FAMILY_OPEN,
    signal_ids=(WB_RVOL_DECAY, WB_ATR_EXT),
    weights=(0.55, 0.45),
    thr=0.35,  # 짧고 유함
    enabled=True,
)
_POLICY_ORB = WaitBetterPolicy(
    family=FAMILY_ORB,
    signal_ids=(WB_RETEST_TOUCH, WB_RVOL_DECAY, WB_HOLD_N),
    weights=(0.40, 0.35, 0.25),
    thr=0.40,
    enabled=True,
)
_POLICY_RECLAIM = WaitBetterPolicy(
    family=FAMILY_RECLAIM,
    signal_ids=(WB_LEVEL_GAP, WB_HOLD_N),
    weights=(0.55, 0.45),
    thr=0.40,
    enabled=True,
)
_POLICY_SCALP = WaitBetterPolicy(
    family=FAMILY_SCALP,
    signal_ids=(),
    weights=(),
    thr=1.0,
    enabled=False,  # WAIT off → loose fill
)
_POLICY_EVENT = WaitBetterPolicy(
    family=FAMILY_EVENT,
    signal_ids=(WB_TIME_MIN,),
    weights=(1.0,),
    thr=0.50,
    enabled=True,  # 짧음·시간 위주
)
_POLICY_DEFAULT = WaitBetterPolicy(
    family=FAMILY_DEFAULT,
    signal_ids=(WB_LEVEL_GAP, WB_RVOL_DECAY),
    weights=(0.60, 0.40),
    thr=0.40,
    enabled=True,
)

_FAMILY_POLICIES: dict[str, WaitBetterPolicy] = {
    FAMILY_SUPPORT: _POLICY_SUPPORT,
    FAMILY_RETEST: _POLICY_RETEST,
    FAMILY_OPEN: _POLICY_OPEN,
    FAMILY_ORB: _POLICY_ORB,
    FAMILY_RECLAIM: _POLICY_RECLAIM,
    FAMILY_SCALP: _POLICY_SCALP,
    FAMILY_EVENT: _POLICY_EVENT,
    FAMILY_DEFAULT: _POLICY_DEFAULT,
}


def policy_for_family(family: str | None) -> WaitBetterPolicy:
    """family → WaitBetterPolicy. 미상/None → DEFAULT_CONSERVATIVE."""
    if family is None or not str(family).strip():
        return _POLICY_DEFAULT
    return _FAMILY_POLICIES.get(str(family), _POLICY_DEFAULT)
