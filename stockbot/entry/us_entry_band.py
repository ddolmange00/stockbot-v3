"""DK-18 S6-①: 미장 진입 밴드 상태기계 — **순수 판정**(즉시 / 대기 / 밴드진입 / 무효).

왜 이 파일이 존재하나(중복이 아니라 경계 강제)
==============================================
판정 로직의 1차 출처는 국장 코어다:

  - ``trade/entry/band_advance.py``  (BandAction · 진입 구간 · edge FORCE · 셋업 국면 가드)
  - ``trade/entry/wait_better.py``   (WaitBetterPolicy 가중합 · 신호 id 어휘 · score_level_gap)

``us_trade`` 는 ``trade.entry`` 를 import 할 수 없다(``tests/unit/test_us_layer_boundary.py:24-39``
— 금지 prefix ``trade.entry``). 그래서 **값과 판정을 이식**하고 출처를 각인하며, 드리프트는 KR 원본을
직접 읽어 대조하는 테스트가 잠근다(``tests/unit/test_us_entry_band.py::TestKrBandParity`` —
``us_shadow_book`` 의 ``TestManageParity`` 와 같은 관례). **새 상수·새 어휘 발명 금지**: 여기 있는
집합·enum 값·신호 id·정책 형상은 전부 KR 에서 온 것이고, KR 이 바뀌면 그 테스트가 먼저 깨진다.

스톱 하회 축만은 이식하지 않고 **공유 커널을 그대로 호출**한다
(``trade.shared.quant.limit_reaper.decide_plan_invalidation``) — 같은 판정이 이미 US 계획 무효화
reap 의 SSOT 라서, 여기서 ``mark <= stop`` 을 다시 쓰면 한 프로세스 안에 stop 판정이 둘이 된다.

US 고유 규약(KR 과 다른 두 지점 — 근거 필수)
==========================================
① ``force_at_edge`` 기본 **False**. KR 은 밴드를 경유한 뒤 위로 이탈하는 순간 시장가로 강제 체결한다
   (지정가 큐가 아니라 상태 큐라 이탈 = 기회 소멸). US 계획은 **resting limit 계약**이라(us_scenario
   모듈 docstring "limit-only: 1차도 resting limit … 추격 금지") 가격이 밴드 위로 올라가도 지정가는
   그대로 남고, 되돌아오면 계획가에 체결된다 — 이탈이 기회 소멸이 아니다. 반대로 FORCE 를 켜면
   사이징 앵커(leg1)보다 **비싼** 시장가 매수가 되어 계획 1R 이 희석된다. 그래서 US 는 끄고, 인자는
   KR 파리티를 위해 남긴다(호출자가 명시로만 켤 수 있다).
② WAIT 는 **marketable leg 에만** 의미가 있다. 지정가가 진짜로 위→아래 관통 대기 중이면
   (``UsPendingLeg.seen_above``) 체결가는 이미 계획가로 확정이라 "더 좋은 자리"가 존재하지 않는다.
   이 규율은 순수 함수를 비틀지 않고 **정책 선택**으로 강제한다 — 호출부가 그 경우
   :data:`US_WAIT_OFF`(``enabled=False``)를 넘기면 KR ``evaluate_wait_better`` 가 그대로
   ``loose_fill`` 을 돌려준다(KR 의미 그대로·분기 추가 0).

밴드 좌표(US)
=============
``band_worst`` = leg1 지정가(= 사이징 앵커 = 지불 상한) · ``band_best`` = leg2 지정가(계획이 스스로
선언한 "더 좋은 자리"). 단일 leg 계획은 ``band_best == band_worst`` 점 구간이라 개선 여지 0 =
대기 근거 0 이다(KR ``resolve_leg_band`` 의 best=None → 점 구간 규약 동형). **새 prior 를 만들지
않는다** — 밴드 폭은 이미 시드가 ``leg2_depth_range`` 로 선언한 값이다.

trade-inert: 이 모듈은 I/O·상태를 모른다(발주 0). 상태 전이·영속·원장은 ``us_shadow_book`` 소관.
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from stockbot.shared.quant.limit_reaper import decide_plan_invalidation

# ── 셋업 국면 가드 도메인 — KR band_advance.py:48-71 이식(값 verbatim) ────────────────────
#: 트리거를 **위로 통과**해야 진입하는 archetype — pre-touch 에서는 가격이 트리거·스톱 아래가 정상.
UPWARD_TRIGGER_ARCHETYPES: frozenset[str] = frozenset({"breakout", "reclaim"})
#: 트리거로 **내려와** 진입하는 archetype — pre-entry 스톱 하회 = 지지 붕괴 = 셋업 실패.
DOWNWARD_TOUCH_ARCHETYPES: frozenset[str] = frozenset({"pullback"})
#: 상방 트리거 셋업이 트리거를 실제 충족했음이 상태만으로 확정되는 상태(``IN_BAND`` 는 여기 없다).
UPWARD_TOUCH_STATES: frozenset[str] = frozenset({"TRIGGERED", "RETEST_ARMED"})
#: 하방 터치 셋업의 경유 = 진입 존 도달(IN_BAND) 이후 전부.
DOWNWARD_TOUCH_STATES: frozenset[str] = frozenset({"IN_BAND", "TRIGGERED", "RETEST_ARMED"})
POST_TOUCH_STATES: frozenset[str] = DOWNWARD_TOUCH_STATES
#: "트리거 레벨을 아래로 이탈" 어휘 — 상방 트리거 셋업의 pre-touch 에서는 평가 불가(정의 부재).
TRIGGER_DIRECTION_TOKENS: frozenset[str] = frozenset(
    {"trigger_level_break_intraday", "trigger_level_break_close"}
)
RECLAIM_TRIGGER_TOKENS: frozenset[str] = frozenset({"vwap_loss_intraday", "vwap_loss_close"})

# ── US 밴드 상태 어휘(KR ScenarioState 값의 부분집합 — 신조어 0) ────────────────────────
#: 아직 진입 구간 위(지정가 미도달). 등록 직후 기본값.
US_BAND_WATCH = "WATCH"
#: 진입 구간 안(``plan_stop < mark <= band_worst``).
US_BAND_IN_BAND = "IN_BAND"
#: 이 계획의 leg 가 하나라도 체결됨(계획 소비).
US_BAND_TRIGGERED = "TRIGGERED"
#: 계획 사망(스톱 관통 또는 시드 무효화 토큰 발화) — pending 은 reap 된다.
US_BAND_ABORTED = "ABORTED"
US_BAND_STATES: frozenset[str] = frozenset(
    {US_BAND_WATCH, US_BAND_IN_BAND, US_BAND_TRIGGERED, US_BAND_ABORTED}
)


@dataclass(frozen=True)
class UsSetupPhaseGuard:
    """셋업 국면(pre-touch / post-touch) x archetype 이 결정하는 무효화 적용 범위.

    KR :class:`trade.entry.band_advance.SetupPhaseGuard` 이식 — 필드·의미 동일.
    """

    archetype: str
    post_touch: bool
    stop_breach_aborts: bool
    suppressed_conditions: frozenset[str]
    reason: str


def touch_states_for(archetype: str | None) -> frozenset[str]:
    """이 archetype 에서 "트리거를 실제로 충족했다"를 뜻하는 상태 집합(KR 동형)."""
    arch = "" if archetype is None else str(archetype).strip().lower()
    return UPWARD_TOUCH_STATES if arch in UPWARD_TRIGGER_ARCHETYPES else DOWNWARD_TOUCH_STATES


def is_post_touch(
    current_state: str,
    first_touch_at: str | None = None,
    archetype: str | None = None,
) -> bool:
    """이 계획이 진입 트리거를 **실제로 충족한 적이 있는가**(KR band_advance.is_post_touch 이식)."""
    if first_touch_at is not None and str(first_touch_at).strip():
        return True
    return str(current_state) in touch_states_for(archetype)


def evaluate_setup_phase_guard(
    *,
    archetype: str | None,
    current_state: str,
    first_touch_at: str | None = None,
) -> UsSetupPhaseGuard:
    """국면 x archetype 별 스톱 하회·트리거 이탈 적용 여부(KR 분기표 SSOT 이식).

    ``archetype=None``(미상) = 기존 거동 유지(전부 적용) — 국면을 모르는 호출부에서 보호를 조용히
    약화시키지 않는다.

    **US 프로덕션 도달 가능 셀**(2026-09-03 실측): 현행 시드 3종은 전부 하방 터치다 —
    ``us_scenario.build_us_scenario`` 의 leg1 = ``capture_price - leg1_offset_range x R1`` 이고
    ``leg1_offset_range >= 0`` 이 강제되므로(us_catalog ``__post_init__``) 지정가는 항상 관측가
    이하, 즉 "가격이 위에서 내려와 터치"다. 상방 트리거(breakout/reclaim) 셀은 KR 파리티를 위해
    보존하며(미래 ORB/PEAD 시드), 시드가 그것을 선언하려면 geometry 부터 바꿔야 한다 —
    ``UsStrategySeed.__post_init__`` 이 기하와 어긋난 선언을 fail-loud 로 막는다.
    """
    arch = "" if archetype is None else str(archetype).strip().lower()
    touched = is_post_touch(current_state, first_touch_at, arch)
    if touched:
        return UsSetupPhaseGuard(arch, True, True, frozenset(), "post_touch")
    if arch in UPWARD_TRIGGER_ARCHETYPES:
        suppressed = set(TRIGGER_DIRECTION_TOKENS)
        if arch == "reclaim":
            suppressed |= RECLAIM_TRIGGER_TOKENS
        return UsSetupPhaseGuard(
            arch, False, False, frozenset(suppressed), "pre_touch_upward_trigger",
        )
    if arch in DOWNWARD_TOUCH_ARCHETYPES:
        return UsSetupPhaseGuard(arch, False, True, frozenset(), "pre_touch_downward_touch")
    return UsSetupPhaseGuard(arch, False, True, frozenset(), "unknown_archetype")


class UsBandAction(StrEnum):
    """1-tick band 판정 결과. 값은 KR :class:`stockbot.entry.band_advance.BandAction` verbatim."""

    NONE = "none"              # 유지 (WAIT 포함)
    ENTER_BAND = "enter_band"  # → IN_BAND
    FORCE = "force"            # → 즉시 체결(US 는 force_at_edge=False 기본이라 미사용)
    LOOSE_FILL = "loose_fill"  # → 지금 체결 허용(score < thr · 정책 off · 지표 전무)
    ABORT = "abort"            # → ABORTED


# ── WaitBetter 신호 id 어휘 — KR wait_better.py:21-39 이식(값 verbatim) ──────────────────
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


@dataclass(frozen=True)
class UsWaitPolicy:
    """WAIT 정책 1개(순수 선언). KR :class:`stockbot.entry.wait_better.WaitBetterPolicy` 이식."""

    family: str
    signal_ids: tuple[str, ...]
    weights: tuple[float, ...]
    thr: float
    enabled: bool = True

    def __post_init__(self) -> None:
        if not self.family.strip():
            raise ValueError("UsWaitPolicy.family must be non-empty")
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
class UsWaitResult:
    """:func:`evaluate_wait_better` 출력. KR ``WaitBetterResult`` 이식."""

    score: float
    wait_better: bool
    loose_fill: bool
    thr: float
    family: str
    contributions: tuple[tuple[str, float, float], ...]


def _clamp01(x: float) -> float:
    if x <= 0.0:
        return 0.0
    if x >= 1.0:
        return 1.0
    return x


def _signal_value(features: Mapping[str, Any], signal_id: str) -> float:
    """결측/비유한/범위외 → 0 기여. 유한 [0,1] 로 클램프(KR 동형)."""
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
    policy: UsWaitPolicy,
) -> UsWaitResult:
    """가중 합 WAIT 판정(순수). KR ``evaluate_wait_better`` 이식 — 산식·결측 규약 동일.

    score = Σ w_i * s_i (s_i∈[0,1], 결측=0) · WAIT ⇔ enabled ∧ score >= thr.
    지표 전무(전 축 0) → score=0 → thr>0 이면 loose_fill. AND 다단 없음.
    """
    feat = features or {}
    if not policy.enabled:
        return UsWaitResult(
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
    return UsWaitResult(
        score=score,
        wait_better=wait,
        loose_fill=not wait,
        thr=policy.thr,
        family=policy.family,
        contributions=tuple(contribs),
    )


def score_level_gap(
    mark: float | None,
    ideal_level: float | None,
    *,
    eps_frac: float = 0.003,
) -> float | None:
    """이상 레벨과 거리 > ε 이면 대기 힌트(미도달). 가까우면 0. KR ``score_level_gap`` 이식."""
    if mark is None or ideal_level is None:
        return None
    if not (math.isfinite(mark) and math.isfinite(ideal_level) and ideal_level > 0 and mark > 0):
        return None
    if not (math.isfinite(eps_frac) and eps_frac > 0):
        raise ValueError(f"eps_frac must be > 0, got {eps_frac!r}")
    dist = abs(mark - ideal_level) / ideal_level
    if dist <= eps_frac:
        return 0.0
    return _clamp01((dist - eps_frac) / eps_frac)


# ── US 정책 인스턴스 ─────────────────────────────────────────────────────────────────
#: 정책명 = 시드 선언 어휘(us_catalog ``UsStrategySeed.wait_policy``).
US_WAIT_POLICY_OFF = "OFF"
US_WAIT_POLICY_LEVEL_GAP_V1 = "LEVEL_GAP_V1"
US_WAIT_POLICIES: frozenset[str] = frozenset({US_WAIT_POLICY_OFF, US_WAIT_POLICY_LEVEL_GAP_V1})

#: WAIT 비활성(KR ``_POLICY_SCALP`` 형상 — enabled=False → 항상 loose fill).
US_WAIT_OFF = UsWaitPolicy(
    family=US_WAIT_POLICY_OFF, signal_ids=(), weights=(), thr=1.0, enabled=False,
)
#: US 가 실제로 계산할 수 있는 단 하나의 축(WB-LEVEL-GAP)만 쓰는 최소판.
#: 왜 한 축인가: shadow 폴은 ``last`` 하나만 본다 — RVOL/HOLD_N/RETEST_TOUCH/SPREAD 는 생산자가
#: 없어 전부 결측(=0 기여)이 되고, 그것들을 정책에 넣으면 "가중합"이 실제로는 0 을 더하는 장식이
#: 되면서 WAIT 가 조용히 꺼진다(결측이 정상으로 강등되는 §D 위반). 축이 생기면 그때 등재한다.
#: thr=0.5 + ``score_level_gap`` 의 [ε, 2ε] 선형 램프 ⇒ 실효 임계 = 1.5ε (아래 eps 산식이 이
#: 1.5 배를 되돌려 env 값이 곧 "ATR 배수 임계"가 되게 한다 — :func:`level_gap_eps_frac`).
US_WAIT_LEVEL_GAP_V1 = UsWaitPolicy(
    family=US_WAIT_POLICY_LEVEL_GAP_V1,
    signal_ids=(WB_LEVEL_GAP,),
    weights=(1.0,),
    thr=0.5,
    enabled=True,
)

#: 대기 임계 prior(ATR 배수) — "이 배수 이상 개선 여지가 남았을 때만 기다린다".
#: 0.3 근거: 계획 스톱거리 하한이 0.5 ATR 이므로(``us_scenario.DEFAULT_US_MIN_STOP_ATR``) 그 절반
#: 이하의 개선을 노리고 진입을 미루는 것은 노이즈를 좇는 것이다. **측정 후 조정**(env
#: ``US_SHADOW_BAND_WAIT_GAP_ATR``) — 사전 prior 이지 최적값 주장이 아니다.
DEFAULT_US_BAND_WAIT_GAP_ATR = 0.3
#: 대기 상한 틱 수 prior. 6 = 폴 10초(``US_SHADOW_POLL_SEC``) x 6 ≈ 1분. 근거: 계획은 하루짜리
#: 좌표인데 무기한 대기는 "진입 0"과 구분되지 않는다 — 상한을 두면 대기의 최악값이 1분 지연으로
#: 묶인다. **측정 후 조정**(env ``US_SHADOW_BAND_WAIT_MAX_TICKS`` · 0 = 대기 비활성).
DEFAULT_US_BAND_WAIT_MAX_TICKS = 6
# 실측 각인(2026-09-02 후보 25건 read-only 재생 · 일봉 O/H/L/C 4틱 · 두 순서 모두):
#   계획 7건(전부 S02) 중 밴드 진입 6 · 대기 발화 **1건(EIX)** · 무효 0.
#   EIX 는 시가 56.78 의 marketable 체결을 미루고, 되돌림 뒤 계획가 56.97 에 체결됐다
#   (= 계획 R 기준 정확히 baseline. 대기가 손해를 낸 것이 아니라 **계획보다 유리했던 즉시체결
#   windfall 을 포기**한 것이다. 스톱거리 6.67 대비 0.19 = 2.8%R). 표본 1건은 방향 판정 근거가
#   못 되며(prior 조정 금지), 나머지 6건은 계획이 단일 leg 이라 점 구간 = 대기가 구조적으로
#   성립하지 않았다 — 대기의 실제 노출면은 S4 ATR rung 하한이 2차를 얼마나 살리느냐에 종속된다.
#   다음 측정: shadow 표본이 쌓이면 대기 발화 건의 체결가 - 즉시 체결 반사실 가격 분포를 본다.
def level_gap_eps_frac(
    *, band_best: float | None, atr: float | None, gap_atr: float,
) -> tuple[float, str] | None:
    """WB-LEVEL-GAP 의 ε(가격 비율)와 산출 축 라벨. **ATR 이 없으면 None**(대기 불성립).

    ``score_level_gap`` 은 dist∈[ε,2ε] 를 [0,1] 로 선형 사상하고 정책 thr 은 0.5 이므로 실효 임계는
    ``1.5ε`` 다. 그래서 ε = (gap_atr/1.5) x ATR/band_best 로 잡아 **env 값 자체가 ATR 배수 임계**가
    되게 한다(두 숫자를 설명해야 하는 간접 지시 제거).

    ATR 부재(구 후보·생산 실패)에 가격 % 폴백을 두지 **않는** 이유: "얼마나 개선되면 기다릴 값어치가
    있나"는 그 종목의 노이즈 폭으로만 정의된다. 고정 0.3% 를 쓰면 저변동 종목에서는 항상 대기,
    고변동 종목에서는 절대 대기가 되어 정책이 종목 특성의 함수로 조용히 뒤집힌다 — 결측을 임의
    상수로 강등하지 않고 **대기를 성립시키지 않는 것**(= 구 거동인 즉시 체결)이 정직하다.
    """
    if not (math.isfinite(gap_atr) and gap_atr > 0.0):
        raise ValueError(f"gap_atr must be finite > 0, got {gap_atr!r}")
    if (
        band_best is None
        or atr is None
        or not math.isfinite(band_best)
        or band_best <= 0.0
        or not math.isfinite(atr)
        or atr <= 0.0
    ):
        return None
    return (gap_atr / 1.5) * atr / band_best, "atr"


def _finite_pos(x: float | None) -> float | None:
    if x is None or not isinstance(x, (int, float)) or isinstance(x, bool):
        return None
    v = float(x)
    return v if math.isfinite(v) and v > 0.0 else None


def mark_in_entry_zone(
    mark: float | None,
    *,
    band_best: float,
    band_worst: float,
    plan_stop: float,
) -> bool:
    """롱 진입 구간: ``plan_stop < mark <= band_worst``. KR ``mark_in_entry_zone`` 이식."""
    m = _finite_pos(mark)
    lo = _finite_pos(plan_stop)
    worst = _finite_pos(band_worst)
    best = _finite_pos(band_best)
    if m is None or lo is None or worst is None or best is None:
        return False
    if not (lo < best <= worst):
        return False
    return lo < m <= worst


def mark_at_or_beyond_edge(
    mark: float | None,
    *,
    band_worst: float,
    force_at_edge: bool = True,
) -> bool:
    """롱 마지노선: ``mark >= band_worst``. KR ``mark_at_or_beyond_edge`` 이식."""
    if not force_at_edge:
        return False
    m = _finite_pos(mark)
    worst = _finite_pos(band_worst)
    if m is None or worst is None:
        return False
    return m >= worst


def decide_band_advance(
    *,
    current_state: str,
    mark: float | None,
    band_best: float,
    band_worst: float,
    plan_stop: float,
    invalidation_hit: bool = False,
    force_at_edge: bool = False,
    wait_features: dict | None = None,
    wait_policy: UsWaitPolicy | None = None,
    phase_guard: UsSetupPhaseGuard | None = None,
) -> tuple[UsBandAction, str | None]:
    """Band 1-tick 순수 판정 → (action, reason). KR ``decide_band_advance`` 이식.

    우선순위(원칙 H):
      1. invalidation_hit 또는 (국면 가드 통과한) mark <= plan_stop → ABORT (FORCE 보다 앞)
      2. IN_BAND ∧ mark >= worst ∧ force_at_edge → FORCE (US 기본 off — 모듈 docstring ①)
      3. WATCH ∧ 구간 안(미 edge) → ENTER_BAND
      4. IN_BAND ∧ 구간 안 ∧ wait_policy: wait → NONE("wait_better") · 아니면 LOOSE_FILL
      5. 그 외 → NONE

    ``force_at_edge`` 기본값만 KR(True)과 다르다 — 근거는 모듈 docstring ①(US resting limit 계약).
    스톱 하회 판정은 공유 커널 ``decide_plan_invalidation`` 을 호출한다(US 계획 무효화 reap 과 같은
    1지점 — KR 의 인라인 ``m <= stop`` 과 의미 동일하고 파리티 테스트가 잠근다).
    """
    st = str(current_state)
    live_states = (US_BAND_WATCH, US_BAND_IN_BAND, US_BAND_TRIGGERED, "APPROACH", "RETEST_ARMED")
    # 1) HARD invalidation
    if invalidation_hit:
        if st in live_states:
            return UsBandAction.ABORT, "invalidation"
        return UsBandAction.NONE, None

    m = _finite_pos(mark)
    stop_breach_aborts = phase_guard is None or phase_guard.stop_breach_aborts
    if (
        stop_breach_aborts
        and m is not None
        and decide_plan_invalidation(plan_stop=plan_stop, reference_price=m).should_reap
    ):
        if st in live_states:
            return UsBandAction.ABORT, "price_stop"
        return UsBandAction.NONE, None

    if m is None:
        return UsBandAction.NONE, None

    at_edge = mark_at_or_beyond_edge(
        m, band_worst=band_worst, force_at_edge=force_at_edge,
    )
    in_zone = mark_in_entry_zone(
        m, band_best=band_best, band_worst=band_worst, plan_stop=plan_stop,
    )

    # 2) FORCE at edge — IN_BAND 한정(밴드 아래 대기에서 밴드 위 가격은 "미도달"이지 "이탈"이 아니다).
    if at_edge and st == US_BAND_IN_BAND:
        return UsBandAction.FORCE, "force_at_edge"

    # 3) enter band
    if in_zone and st in (US_BAND_WATCH, "APPROACH"):
        return UsBandAction.ENTER_BAND, "enter_band"

    # 4) IN_BAND: WaitBetter 가중합 (policy 없으면 하위호환 stay)
    if st == US_BAND_IN_BAND and in_zone:
        if wait_policy is not None:
            res = evaluate_wait_better(wait_features, wait_policy)
            if res.wait_better:
                return UsBandAction.NONE, "wait_better"
            return UsBandAction.LOOSE_FILL, "loose_fill"
        return UsBandAction.NONE, None

    return UsBandAction.NONE, None


# ── 전이 관측 원장(KR ``band_transitions`` 자매) ─────────────────────────────────────
US_BAND_TRANSITION_SCHEMA_VERSION = "us_band_transition.v1"
#: 파일 stem — ``append_dated_jsonl`` 이 ``us_band_transitions-<date>.jsonl`` 로 라우팅한다.
#: KR 자매 = ``stockbot.shared.paths.BAND_TRANSITION_LOG_FILENAME``("band_transitions.jsonl") ·
#: 위치 규약도 동일(mode 파티션 log_dir — US shadow = ``data/us/ledger/counterfactual``).
#: US 원장은 KR 과 물리 분리이므로 stem 에 ``us_`` 를 붙여 파일명만으로 시장이 구분되게 한다.
US_BAND_TRANSITION_STEM = "us_band_transitions"

#: 전이 1건이 뜻한 **행동 의도**(owner 어휘 "즉시 / 대기 / 무효" + 밴드 활성).
INTENT_IMMEDIATE = "IMMEDIATE"      # 시장가 진입(지정가가 이미 marketable) — 관측가 체결
INTENT_ENTER_BAND = "ENTER_BAND"    # 밴드 내 지정가 활성 — touch 시 계획가 체결
INTENT_WAIT = "WAIT"                # 대기 유지(더 좋은 자리) — 이번 틱 체결 없음
INTENT_ABORT = "ABORT"              # 무효(스톱 관통·시드 무효화 토큰) — 계획 사망
INTENT_WATCH = "WATCH"              # 구간 밖 — 판정 없음(상태 복귀 각인용)
US_BAND_INTENTS: frozenset[str] = frozenset(
    {INTENT_IMMEDIATE, INTENT_ENTER_BAND, INTENT_WAIT, INTENT_ABORT, INTENT_WATCH}
)


@dataclass(frozen=True)
class UsBandTransitionRecord:
    """밴드 전이 1건의 관측 레코드(순수·trade-inert).

    필드명은 KR :class:`trade.entry.scenario_queue.BandTransitionRecord` 를 따른다(같은 축을 두
    시장이 다른 이름으로 부르면 사후 대조가 불가능하다). 값 대응 중 설명이 필요한 것:

      - ``scenario_id`` = US 계획 identity = ``plan_id``(``<date>_<symbol>_<strategy_id>``).
      - ``style``       = 지평 슬리브(``us_catalog.seed_sleeve``) — KR 의 DAY/SWING 축과 같은 어휘.
      - ``entry1``      = leg1 지정가(= ``band_worst``) · ``entry2`` = leg2 지정가(= ``band_best``).
      - ``entry1_best`` = 항상 None — US leg1 은 **점 지정가**이고 밴드 폭은 leg2 가 준다.

    KR 에 있고 여기 **없는** 필드와 사유(날조 대신 부재): ``zone_lo``/``zone_hi``(US 시나리오에 zone
    좌표 없음) · ``cooldown_until``(US 재적재 차단은 쿨다운이 아니라 ``consumed_plan_ids`` 원장) ·
    ``scan_strategy``/``entry_strategy``(US 는 2단 라벨 없음 — 시드 하나가 스캔·진입을 겸한다) ·
    ``origin``/``coord_source``(US 좌표 경로는 후보파일 1개뿐).

    US 고유 축: ``intent``(즉시/대기/밴드/무효) · ``wait_score``/``wait_ticks``(왜 기다렸나) ·
    ``invalidation_unsupported``(시드 전제에는 있으나 **데이터가 없어 평가 못 하는** 토큰 — 침묵
    누락 금지).
    """

    at_utc: str
    trading_date: str
    scenario_id: str
    symbol: str
    playbook: str
    style: str | None
    archetype: str
    from_state: str
    to_state: str
    reason: str | None
    intent: str
    mark: float | None
    band_best: float | None
    band_worst: float | None
    entry1: float
    entry2: float | None
    stop: float
    target: float
    strategy_id: str
    wait_score: float | None
    wait_ticks: int
    wait_eps_basis: str | None
    invalidation_tokens: tuple[str, ...]
    invalidation_fired: tuple[str, ...]
    invalidation_unsupported: tuple[str, ...]
    entry1_best: float | None = None
    comparison_arm: str | None = None

    def __post_init__(self) -> None:
        if self.intent not in US_BAND_INTENTS:
            raise ValueError(f"unknown band intent {self.intent!r}")
        if self.to_state not in US_BAND_STATES:
            raise ValueError(f"unknown band state {self.to_state!r}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": US_BAND_TRANSITION_SCHEMA_VERSION,
            "at_utc": self.at_utc,
            "market": "US",
            "trading_date": self.trading_date,
            "scenario_id": self.scenario_id,
            "symbol": self.symbol,
            "playbook": self.playbook,
            "style": self.style,
            "archetype": self.archetype,
            "from_state": self.from_state,
            "to_state": self.to_state,
            "reason": self.reason,
            "intent": self.intent,
            "mark": self.mark,
            "band_best": self.band_best,
            "band_worst": self.band_worst,
            "entry1": self.entry1,
            "entry1_best": self.entry1_best,
            "entry2": self.entry2,
            "stop": self.stop,
            "target": self.target,
            "strategy_id": self.strategy_id,
            "wait_score": self.wait_score,
            "wait_ticks": self.wait_ticks,
            "wait_eps_basis": self.wait_eps_basis,
            "invalidation_tokens": list(self.invalidation_tokens),
            "invalidation_fired": list(self.invalidation_fired),
            "invalidation_unsupported": list(self.invalidation_unsupported),
            "comparison_arm": self.comparison_arm,
        }


__all__ = [
    "DEFAULT_US_BAND_WAIT_GAP_ATR",
    "DEFAULT_US_BAND_WAIT_MAX_TICKS",
    "DOWNWARD_TOUCH_ARCHETYPES",
    "DOWNWARD_TOUCH_STATES",
    "INTENT_ABORT",
    "INTENT_ENTER_BAND",
    "INTENT_IMMEDIATE",
    "INTENT_WAIT",
    "INTENT_WATCH",
    "KNOWN_WB_SIGNALS",
    "POST_TOUCH_STATES",
    "RECLAIM_TRIGGER_TOKENS",
    "TRIGGER_DIRECTION_TOKENS",
    "UPWARD_TOUCH_STATES",
    "UPWARD_TRIGGER_ARCHETYPES",
    "US_BAND_ABORTED",
    "US_BAND_INTENTS",
    "US_BAND_IN_BAND",
    "US_BAND_STATES",
    "US_BAND_TRANSITION_SCHEMA_VERSION",
    "US_BAND_TRANSITION_STEM",
    "US_BAND_TRIGGERED",
    "US_BAND_WATCH",
    "US_WAIT_LEVEL_GAP_V1",
    "US_WAIT_OFF",
    "US_WAIT_POLICIES",
    "US_WAIT_POLICY_LEVEL_GAP_V1",
    "US_WAIT_POLICY_OFF",
    "WB_ATR_EXT",
    "WB_HOLD_N",
    "WB_LEVEL_GAP",
    "WB_RETEST_TOUCH",
    "WB_RVOL_DECAY",
    "WB_SPREAD",
    "WB_TIME_MIN",
    "UsBandAction",
    "UsBandTransitionRecord",
    "UsSetupPhaseGuard",
    "UsWaitPolicy",
    "UsWaitResult",
    "decide_band_advance",
    "evaluate_setup_phase_guard",
    "evaluate_wait_better",
    "is_post_touch",
    "level_gap_eps_frac",
    "mark_at_or_beyond_edge",
    "mark_in_entry_zone",
    "score_level_gap",
    "touch_states_for",
    "wait_policy_by_name",
]


def wait_policy_by_name(name: str | None) -> UsWaitPolicy:
    """시드 선언 정책명 → 정책 인스턴스. 미상/None → OFF(보수 — 모르는 이름으로 대기하지 않는다)."""
    if name == US_WAIT_POLICY_LEVEL_GAP_V1:
        return US_WAIT_LEVEL_GAP_V1
    return US_WAIT_OFF
