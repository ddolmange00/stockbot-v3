"""EB-2 Band 상태기계 — 순수 판정 (IN_BAND / FORCE / ABORT).

현재 설계 계약 = ``flow_V2/strategy/plan.md``과 ``flow_V2/entry/plan.md``.
owner 잠금: band_worst 도달 = **FORCE_FILL**(WAIT true여도). invalidation = **ABORT**(FORCE 아님).

롱 규약 (EB-1 EntryBand 동형)
============================
``plan_stop < best ≤ worst``. 마지노선 = ``worst`` (높은 가격).
- 진입 구간: ``plan_stop < mark ≤ worst`` (best 아래도 더 유리 → 구간 안 취급)
- edge FORCE: ``mark ≥ worst`` — **IN_BAND 에서만**(2026-07-21 방향성 교정). 눌림·지지대기 시나리오는
  가격이 밴드 **위**에서 시작하는 게 정상 상태라, WATCH/APPROACH 의 ``mark ≥ worst`` 는 "이탈 직전"이
  아니라 "아직 미도달"이다. 실사고: 마크 배선 첫날(07-20) 눌림 5건 전건이 첫 마크에 즉시 강제
  TRIGGERED(011070: 43% 아래 밴드가 74% 위 가격에 격발). 밴드를 경유(IN_BAND)한 뒤 위로 이탈하려는
  순간만 FORCE 가 성립한다.
- 가격 무효: ``mark ≤ plan_stop`` 또는 ``invalidation_hit`` — 단 **셋업 국면 가드**(DK-18 S3,
  :func:`evaluate_setup_phase_guard`)를 통과할 때만. 위 edge FORCE 교정의 **대칭 결함**이 무효화 축에
  남아 있었다(아래 참조).

셋업 국면 가드 (DK-18 S3 · 2026-09-03 실사고)
============================================
2026-09-03 프리마켓 리플레이: 적재 154건 중 **103건(66.9%)이 첫 마크 1패스에 ABORT**(pre-entry
``price_below_scenario_stop`` 48 + band ``trigger_level_break_intraday`` 55) — **전건 breakout
archetype 이고 전건 pre-touch(WATCH)** 였다. 원인은 "돌파 셋업이 아직 트리거를 넘지 않은 상태"를
"손절/무효화"로 읽은 것이다:

- 돌파(breakout)·되찾기(reclaim)는 **가격이 트리거 레벨 아래에서 위로 올라오는** 셋업이라, 계획
  손절(트리거 바로 아래)보다 현재가가 **낮은 것이 정상 대기 상태**다(000370: mark 8,580 / entry
  8,980 / stop 8,790). "스톱 하회"는 **밴드를 실제로 경유한 뒤(post-touch)** 에만 손절을 뜻한다.
- 같은 이유로 ``trigger_level_break_*`` 는 **넘은 적 없는 레벨의 이탈**이라 pre-touch 에서 정의되지
  않는다(failed breakout 은 돌파 성립 후에만 존재).
- 반대로 눌림(pullback)은 위에서 지지로 **내려오는** 셋업이므로 pre-entry 스톱 하회 = 지지 붕괴 =
  셋업 실패다 → **유지**(011070 교정 보존).

판정 SSOT = :func:`evaluate_setup_phase_guard` 하나이며 밴드 패스·pre-entry 재판정·리테스트 래치가
전부 이것을 소비한다(이원화 0).

점 구간(best=worst): 위에서 내려와 첫 터치 = ENTER_BAND(IN_BAND), 유지·반등 이탈 시 FORCE.

**trade-inert**: 큐 상태 배선은 ``ScenarioQueueStore.advance_band`` (flag·shadow first).
WAIT_BETTER 가중합 = EB-3. 발주 0.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

# ── 셋업 국면 가드 도메인(DK-18 S3) ────────────────────────────────────────────
# archetype 값은 ``trade.entry.watch.models.Archetype`` 의 ``.value`` 문자열. 이 모듈은 순수 판정이라
# watch/queue 를 import 하지 않는다(``current_state`` 를 문자열로 받는 기존 규약과 동형).
#: 트리거를 **위로 통과**해야 진입하는 archetype — pre-touch 에서는 가격이 트리거·스톱 아래가 정상.
#: reclaim 은 watcher 상 breakout 기하를 그대로 쓴다(``watcher._breakout`` 위임 · chase cap 만 더 좁음).
UPWARD_TRIGGER_ARCHETYPES: frozenset[str] = frozenset({"breakout", "reclaim"})
#: 트리거로 **내려와** 진입하는 archetype — pre-entry 스톱 하회 = 지지 붕괴 = 셋업 실패(011070 교정).
DOWNWARD_TOUCH_ARCHETYPES: frozenset[str] = frozenset({"pullback"})
#: 상방 트리거 셋업(돌파·되찾기)이 **트리거를 실제로 충족**했음이 상태만으로 확정되는 큐 상태.
#: ``IN_BAND`` 는 여기 없다 — 돌파 밴드는 ``plan_stop < mark ≤ entry1`` 이라 "트리거 **아래**에서 무장"이
#: IN_BAND 다(FORCE at edge = ``mark ≥ entry1`` 이 곧 돌파 성립). IN_BAND 를 경유로 치면 돌파를 아직
#: 안 한 종목이 post-touch 로 승격돼 같은 오발화가 한 단계 뒤에서 재현된다.
UPWARD_TOUCH_STATES: frozenset[str] = frozenset({"TRIGGERED", "RETEST_ARMED"})
#: 하방 터치 셋업(눌림)의 경유 = 진입 존 도달(IN_BAND) 이후 전부.
DOWNWARD_TOUCH_STATES: frozenset[str] = frozenset({"IN_BAND", "TRIGGERED", "RETEST_ARMED"})
#: archetype 미상일 때의 폴백(기존 거동 = 셋 다 경유로 간주).
POST_TOUCH_STATES: frozenset[str] = DOWNWARD_TOUCH_STATES
#: "트리거 레벨을 아래로 이탈" 어휘 — 상방 트리거 셋업의 pre-touch 에서는 평가 불가(정의 부재).
TRIGGER_DIRECTION_TOKENS: frozenset[str] = frozenset(
    {"trigger_level_break_intraday", "trigger_level_break_close"}
)
#: reclaim 의 트리거 레벨은 vwap 이라 ``vwap_loss_*`` 는 그 archetype 에서 트리거 이탈과 **같은 토큰**이다
#: (vwap 아래에 있는 것이 reclaim 대기의 정의). breakout/pullback 에서는 독립 구조 축이라 억제하지 않는다.
RECLAIM_TRIGGER_TOKENS: frozenset[str] = frozenset({"vwap_loss_intraday", "vwap_loss_close"})


@dataclass(frozen=True)
class SetupPhaseGuard:
    """셋업 국면(pre-touch / post-touch) × archetype 이 결정하는 무효화 적용 범위.

    ``suppressed_conditions`` = 이 국면에서 **평가 자체가 성립하지 않는** 무효화 토큰(침묵 드롭이
    아니라 :class:`~trade.entry.watch.invalidation.InvalidationStatus.SKIPPED` 로 사유가 표면화된다).
    """

    archetype: str
    post_touch: bool
    stop_breach_aborts: bool
    suppressed_conditions: frozenset[str]
    reason: str


def touch_states_for(archetype: str | None) -> frozenset[str]:
    """이 archetype 에서 "트리거를 실제로 충족했다"를 뜻하는 큐 상태 집합(경유 각인·판정 공통 SSOT)."""
    arch = "" if archetype is None else str(archetype).strip().lower()
    return UPWARD_TOUCH_STATES if arch in UPWARD_TRIGGER_ARCHETYPES else DOWNWARD_TOUCH_STATES


def is_post_touch(
    current_state: str,
    first_touch_at: str | None = None,
    archetype: str | None = None,
) -> bool:
    """이 레코드가 진입 트리거를 **실제로 충족한 적이 있는가**.

    ``first_touch_at`` = 큐가 첫 충족 시각을 각인한 필드(``ScenarioRecord.first_touch_at``). 구 레코드는
    이 필드가 없으므로 상태로 폴백한다(:func:`touch_states_for`).

    폴백 방향에 대한 판단(2026-09-03): pre-position 레코드는 **포지션이 없다**(``fired_legs`` 가 비어야
    하는 것이 ``ScenarioRecord`` 불변식) — 즉 이 국면의 ABORT 는 자본을 지키는 손절이 아니라 감시 행을
    지우는 행위다. 그래서 오차 비용이 비대칭이다: 오-ABORT 는 실제 진입 기회를 없애고(9/3 154건 중
    103건), 미-ABORT 는 기껏해야 다음 틱까지 감시 행이 남을 뿐이며 TTL 이 어차피 만료시킨다. 따라서
    "모르면 경유로 친다"가 아니라 **archetype 이 정의하는 충족 상태에서만** 경유로 친다.
    """
    if first_touch_at is not None and str(first_touch_at).strip():
        return True
    return str(current_state) in touch_states_for(archetype)


def evaluate_setup_phase_guard(
    *,
    archetype: str | None,
    current_state: str,
    first_touch_at: str | None = None,
) -> SetupPhaseGuard:
    """DK-18 S3 분기표 SSOT — 국면×archetype 별 스톱 하회·트리거 이탈 적용 여부.

    ``archetype=None``(미상) 은 **기존 거동 유지**(전부 적용) — 국면을 모르는 호출부에서 보호를
    조용히 약화시키지 않는다. 호출부가 좌표 주인(레코드)을 갖고 있으면 반드시 넘겨야 한다.
    """
    arch = "" if archetype is None else str(archetype).strip().lower()
    touched = is_post_touch(current_state, first_touch_at, arch)
    if touched:
        # 밴드를 경유한 뒤에는 archetype 무관하게 계획 손절·failed breakout 이 전부 유효하다.
        return SetupPhaseGuard(arch, True, True, frozenset(), "post_touch")
    if arch in UPWARD_TRIGGER_ARCHETYPES:
        suppressed = set(TRIGGER_DIRECTION_TOKENS)
        if arch == "reclaim":
            suppressed |= RECLAIM_TRIGGER_TOKENS
        return SetupPhaseGuard(
            arch, False, False, frozenset(suppressed), "pre_touch_upward_trigger",
        )
    if arch in DOWNWARD_TOUCH_ARCHETYPES:
        return SetupPhaseGuard(arch, False, True, frozenset(), "pre_touch_downward_touch")
    # 미상/미래 archetype = 보수(기존 거동). 새 archetype 이 생기면 위 두 집합에 명시 등재해야 한다.
    return SetupPhaseGuard(arch, False, True, frozenset(), "unknown_archetype")


class BandAction(StrEnum):
    """1-tick band 판정 결과(상태 전이는 소비자가 맵)."""

    NONE = "none"              # 유지 (WAIT_BETTER 포함)
    ENTER_BAND = "enter_band"  # → IN_BAND
    FORCE = "force"            # → TRIGGERED (FORCE_FILL 경로 · 발주 후보는 러너)
    LOOSE_FILL = "loose_fill"  # → TRIGGERED (EB-3: score < thr · 지표 전무 포함)
    ABORT = "abort"            # → ABORTED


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
    """롱 진입 구간: ``plan_stop < mark ≤ band_worst`` (best 아래 포함=더 유리).

    band_best 는 표시·지정가 앵커용; 구간 포함 판정은 stop~worst. 기하 위반/부재 → False."""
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
    """롱 마지노선: ``mark ≥ band_worst``. ``force_at_edge=False`` 면 항상 False(강제 off)."""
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
    force_at_edge: bool = True,
    wait_features: dict | None = None,
    wait_policy: object | None = None,
    phase_guard: SetupPhaseGuard | None = None,
) -> tuple[BandAction, str | None]:
    """Band 1-tick 순수 판정 → (action, reason).

    우선순위(원칙 H):
      1. invalidation_hit 또는 (국면 가드 통과한) mark ≤ plan_stop → ABORT (FORCE보다 앞)
      2. IN_BAND ∧ mark ≥ worst ∧ force_at_edge → FORCE (WAIT 점수 무관 · D1 — 밴드 경유 후 이탈만)
      3. WATCH/APPROACH ∧ 구간 안(미 edge) → ENTER_BAND
      4. IN_BAND ∧ 구간 안 ∧ wait_policy:
           wait_better → NONE · loose_fill → LOOSE_FILL (EB-3)
         wait_policy None → NONE (하위호환·대기)
      5. 그 외 → NONE

    ``current_state`` 는 문자열(ScenarioState.value) — 이 모듈은 queue import 0.
    ``wait_policy`` = WaitBetterPolicy | None (타입 object 로 순환 import 회피).
    ``phase_guard`` = :func:`evaluate_setup_phase_guard` 결과. 미주입(None) = 기존 거동(스톱 하회 항상
    ABORT) — 레코드를 가진 호출부는 반드시 주입한다(DK-18 S3 모듈 docstring 참조).
    """
    st = str(current_state)
    # 1) HARD invalidation
    if invalidation_hit:
        if st in ("WATCH", "APPROACH", "IN_BAND", "TRIGGERED", "RETEST_ARMED"):
            return BandAction.ABORT, "invalidation"
        return BandAction.NONE, None

    m = _finite_pos(mark)
    stop = _finite_pos(plan_stop)
    # DK-18 S3: 상방 트리거 셋업의 pre-touch 스톱 하회는 손절이 아니라 **정상 대기 상태**다.
    stop_breach_aborts = phase_guard is None or phase_guard.stop_breach_aborts
    if stop_breach_aborts and m is not None and stop is not None and m <= stop:
        if st in ("WATCH", "APPROACH", "IN_BAND", "TRIGGERED", "RETEST_ARMED"):
            return BandAction.ABORT, "price_stop"
        return BandAction.NONE, None

    if m is None:
        return BandAction.NONE, None

    at_edge = mark_at_or_beyond_edge(
        m, band_worst=band_worst, force_at_edge=force_at_edge,
    )
    in_zone = mark_in_entry_zone(
        m, band_best=band_best, band_worst=band_worst, plan_stop=plan_stop,
    )

    # 2) FORCE at edge (D1) — WAIT 점수 무관. IN_BAND 한정: 밴드 아래(눌림 대기)에서 가격이 밴드 위에
    # 있는 것은 "미도달"이지 "이탈"이 아니다 — WATCH/APPROACH 격발은 011070 실사고(모듈 docstring).
    if at_edge and st == "IN_BAND":
        return BandAction.FORCE, "force_at_edge"

    # 3) enter band
    if in_zone and st in ("WATCH", "APPROACH"):
        return BandAction.ENTER_BAND, "enter_band"

    # 4) IN_BAND: EB-3 WaitBetter 가중합 (policy 없으면 하위호환 stay)
    if st == "IN_BAND" and in_zone:
        if wait_policy is not None:
            from trade.entry.wait_better import evaluate_wait_better

            res = evaluate_wait_better(wait_features, wait_policy)  # type: ignore[arg-type]
            if res.wait_better:
                return BandAction.NONE, "wait_better"
            return BandAction.LOOSE_FILL, "loose_fill"
        return BandAction.NONE, None

    return BandAction.NONE, None


__all__ = [
    "DOWNWARD_TOUCH_ARCHETYPES",
    "DOWNWARD_TOUCH_STATES",
    "POST_TOUCH_STATES",
    "RECLAIM_TRIGGER_TOKENS",
    "TRIGGER_DIRECTION_TOKENS",
    "UPWARD_TOUCH_STATES",
    "UPWARD_TRIGGER_ARCHETYPES",
    "BandAction",
    "SetupPhaseGuard",
    "decide_band_advance",
    "evaluate_setup_phase_guard",
    "is_post_touch",
    "mark_at_or_beyond_edge",
    "mark_in_entry_zone",
    "touch_states_for",
]
