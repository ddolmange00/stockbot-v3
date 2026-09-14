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

진입 구간 기하는 archetype 이 정한다 (DK-18 S10-a · 2026-09-04 실사고)
======================================================================
``mark_in_entry_zone`` 의 ``plan_stop < mark <= band_worst`` 는 **하방 터치(눌림) 기하**다 — 위에서
내려오는 셋업은 레벨 아래 어디서 사도 계획보다 유리하므로 하한이 손절선인 것이 맞다. 그런데 이 식이
돌파(상방 트리거)에도 그대로 적용돼 **손절선~트리거 사이 전 구간이 "진입 구간"** 이 됐고, 2026-09-04
실가동에서 ``loose_fill`` 250건 **전건이 트리거 아래**(중앙 3.36% 아래)에서 TRIGGERED 됐다. 그중 231건은
같은 좌표의 ``trigger_level_break_intraday``(버퍼 0.5%)와 정면 모순이라 평균 144초 뒤 곧바로
``invalidation`` ABORT 되고 익일까지 쿨다운이 찍혔다(396470: 밴드 6530 · 마크 6360 진입 · 6370 무효).

정정: 상방 트리거 셋업의 진입 구간은 **``[트리거, 트리거x(1+chase_cap)]``** 이다 — watcher 가 이미
쓰는 기하 그대로다(``watcher._breakout``: ``price < trigger`` = WATCH · ``entry_high = trigger x
(1+cap/100)``). 밴드 상태기계가 자기 기하를 따로 갖고 있었던 것이 이원화의 실체이며, 폭·캡은
:func:`trade.entry.watch.watcher.resolve_chase_cap_pct` 단일 SSOT(템플릿 오버라이드·ATR 정규화 포함)에서
읽는다 — **새 상수 0**.

산출 = :func:`resolve_entry_zone` (순수) · 큐 어댑터 = ``scenario_queue.scenario_entry_zone``.
``decide_band_advance(entry_zone=None)`` 은 구 기하(하방 터치)로 폴백하는데, 이는 US 이식본
(``us_trade/entry/us_entry_band.py``)과의 격자 파리티 테스트가 **인자 없는 호출**로 두 판정기를
대조하기 때문이다(US 는 현행 시드 전부가 하방 터치라 상방 트리거 셀의 실 도달이 0). KR 큐 경로는
``_band_advance`` 가 **항상** 주입한다(회귀 락 = ``test_band_advance`` S10-a 절).

점 구간(best=worst): 위에서 내려와 첫 터치 = ENTER_BAND(IN_BAND), 유지·반등 이탈 시 FORCE.

**발주 0**(이 모듈은 순수 판정이며 I/O·상태를 모른다). 큐 상태 배선 =
``ScenarioQueueStore.advance_band`` — observe·order 두 루프가 같이 돌린다
(``ENTRY_BAND_ADVANCE_ENABLED`` 기본 True). 판정 결과는 진입 후보 모집단(ABORT evict)과
``demote_immediate_for_retest``(TRIGGERED = 강등 해제)를 통해 **라이브 진입에 영향**을 준다 —
구 "trade-inert / shadow first" 서술은 사실이 아니어서 2026-09-05 정정.
WAIT_BETTER 가중합 = EB-3.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

# ── 셋업 국면 가드 도메인(DK-18 S3) ────────────────────────────────────────────
# archetype 값은 ``stockbot.entry.watch.models.Archetype`` 의 ``.value`` 문자열. 이 모듈은 순수 판정이라
# watch/queue 를 import 하지 않는다(``current_state`` 를 문자열로 받는 기존 규약과 동형).
#: 트리거를 **위로 통과**해야 진입하는 archetype — pre-touch 에서는 가격이 트리거·스톱 아래가 정상.
#: reclaim 은 watcher 상 breakout 기하를 그대로 쓴다(``watcher._breakout`` 위임 · chase cap 만 더 좁음).
UPWARD_TRIGGER_ARCHETYPES: frozenset[str] = frozenset({"breakout", "reclaim"})
#: 트리거로 **내려와** 진입하는 archetype — pre-entry 스톱 하회 = 지지 붕괴 = 셋업 실패(011070 교정).
DOWNWARD_TOUCH_ARCHETYPES: frozenset[str] = frozenset({"pullback"})
#: 상방 트리거 셋업(돌파·되찾기)이 **트리거를 실제로 충족**했음이 상태만으로 확정되는 큐 상태.
#: ``IN_BAND`` 는 (보수적으로) 여기 없다. S10-a 기하 교정 이후 KR 큐의 상방 트리거 IN_BAND 는 실제로
#: ``mark >= 트리거`` 를 뜻하지만, 이 집합을 넓히면 ①US 이식본(``us_entry_band``)과 격자 파리티가 깨지고
#: ②IN_BAND 한 틱 만에 0.5% 되밀리는 whipsaw 가 즉시 ABORT + 24h 쿨다운이 된다. IN_BAND 는 통상 1틱
#: 뒤 TRIGGERED 로 넘어가며 거기서 ``first_touch_at`` 이 각인되므로 국면 판정의 실효 손실은 그 1틱뿐이다
#: (미-ABORT 쪽 오차 비용이 더 싸다는 :func:`is_post_touch` 의 비대칭 판단과 같은 방향).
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
#: W2-4(2026-09-05) 셋업 구조 레벨 이탈 어휘(**KR 전용**). 상방 트리거 셋업의 pre-touch 에서는 억제
#: 대상이다 — 돌파·되찾기를 기다리는 동안 가격이 베이스/레인지 하단 아래에 있는 것은 "구조가 깨졌다"가
#: 아니라 아직 트리거에 닿지도 않은 정상 대기다. 경유(``first_touch_at``) 후에는 유효(그 자리를 지켜야
#: 셋업이 산다). 하방 터치(눌림)는 억제하지 않는다 — 사려던 지지존 하단이 무너지면 pre-entry 라도 그
#: 논지는 이미 죽었고, 이 토큰의 기준선은 진입 앵커보다 **아래**임이 구조로 보증된다
#: (``strategy_spec._validate_structure_break_declarations``).
#:
#: ⚠️ 이 집합을 :func:`evaluate_setup_phase_guard` 안에 넣지 **않는다**: 그 함수는 US 이식본
#: (``stockbot.entry.us_entry_band``)과 전 격자 byte-parity 가 회귀 락으로 강제돼 있고
#: (``tests/unit/test_us_entry_band.py::TestKrBandParity``), US 시드 어휘에는 이 토큰이 없다.
#: 적용 지점 = KR 어댑터 ``scenario_queue.scenario_phase_guard`` 하나(호출부 전수가 그것만 부른다).
STRUCTURE_BREAK_TOKENS: frozenset[str] = frozenset({"structure_break_intraday"})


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


def _finite_pos(x: float | None) -> float | None:
    if x is None or not isinstance(x, (int, float)) or isinstance(x, bool):
        return None
    v = float(x)
    return v if math.isfinite(v) and v > 0.0 else None


# ── 진입 구간 기하(DK-18 S10-a) ──────────────────────────────────────────────
#: 하방 터치(눌림) 구간 = ``plan_stop < mark <= band_worst`` — 레벨 아래는 계획보다 유리.
ZONE_DOWNWARD_TOUCH = "downward_touch"
#: 상방 트리거(돌파·되찾기) 구간 = ``트리거 <= mark <= 트리거x(1+chase_cap)`` — 레벨 아래는 **미도달**.
ZONE_UPWARD_TRIGGER = "upward_trigger"
#: 구간을 산출할 수 없을 때(캡 무효·기하 위반) 호출부가 쓰는 **점 구간** 폴백 = ``mark == 레벨`` 만 진입.
#: 구 하방 기하로 되돌리지 않기 위한 자리다 — 폭을 모른다고 "레벨 아래 전 구간"을 열면 그것이 결함이다.
ZONE_POINT_FALLBACK = "point_fallback"


@dataclass(frozen=True)
class EntryZone:
    """이 셋업이 "지금 사도 되는" 가격 구간(순수 좌표 · 발주 0).

    ``lo_inclusive`` 가 kind 별로 갈리는 이유: 하방 터치의 하한은 **손절선**이라 그 값 자체는 진입이
    아니라 무효(``mark <= plan_stop`` = ABORT 축)이므로 열린 구간이고, 상방 트리거의 하한은
    **트리거 레벨**이라 그 값에 닿는 순간이 곧 돌파 성립이므로 닫힌 구간이다.
    """

    lo: float
    hi: float
    lo_inclusive: bool
    kind: str

    def __post_init__(self) -> None:
        if not (math.isfinite(self.lo) and self.lo > 0.0):
            raise ValueError(f"EntryZone.lo must be finite > 0, got {self.lo!r}")
        if not (math.isfinite(self.hi) and self.hi > 0.0):
            raise ValueError(f"EntryZone.hi must be finite > 0, got {self.hi!r}")
        if self.lo > self.hi:
            raise ValueError(f"EntryZone requires lo <= hi, got lo={self.lo} hi={self.hi}")
        if self.kind not in (ZONE_DOWNWARD_TOUCH, ZONE_UPWARD_TRIGGER, ZONE_POINT_FALLBACK):
            raise ValueError(f"EntryZone.kind unknown: {self.kind!r}")

    def contains(self, mark: float | None) -> bool:
        m = _finite_pos(mark)
        if m is None:
            return False
        if m > self.hi:
            return False
        return m >= self.lo if self.lo_inclusive else m > self.lo


def resolve_entry_zone(
    *,
    archetype: str | None,
    band_best: float,
    band_worst: float,
    plan_stop: float,
    chase_cap_pct: float | None = None,
) -> EntryZone | None:
    """archetype 이 정하는 진입 구간(S10-a SSOT). 기하 위반/좌표 부재 → ``None``.

    - 상방 트리거(돌파·되찾기) = ``[band_worst, band_worst x (1+chase_cap_pct/100)]``.
      하한이 ``band_worst`` 인 이유: ``band_worst`` = ``entry1`` = 트리거 레벨이고
      (``invalidation.scenario_trigger_ref`` 와 **같은 좌표 SSOT**), 돌파 셋업에서 레벨 아래는
      "더 유리한 자리"가 아니라 **논지 미성립**이다. 상한(chase cap)은 새 prior 가 아니라
      ``watcher._breakout`` 의 ``entry_high`` 그대로 — 캡 해소는
      :func:`trade.entry.watch.watcher.resolve_chase_cap_pct` 가 소유한다.
    - 하방 터치(눌림)·archetype 미상 = ``(plan_stop, band_worst]`` (구 거동 verbatim).
    - 상방 트리거인데 ``chase_cap_pct`` 가 없거나 무효면 **하방 기하로 강등하지 않고** ``None``
      을 돌려준다 — 캡 부재를 "레벨 아래 전 구간 허용"으로 강등하는 것이 바로 이 결함이었다.

    ⚠️ ``None`` 을 그대로 :func:`decide_band_advance` 의 ``entry_zone`` 으로 넘기면 **구 하방 기하로
    폴백**한다(그 인자의 ``None`` 은 "US 파리티용 구 거동"을 뜻한다). 호출부는 ``None`` 을 받으면
    :data:`ZONE_POINT_FALLBACK` 점 구간으로 좁혀야 한다 — ``scenario_queue._band_advance`` 가 그렇게
    한다(사유 로그 ``scenario_entry_zone_unresolved``).
    """
    lo = _finite_pos(plan_stop)
    worst = _finite_pos(band_worst)
    best = _finite_pos(band_best)
    if lo is None or worst is None or best is None:
        return None
    if not (lo < best <= worst):
        return None
    arch = "" if archetype is None else str(archetype).strip().lower()
    if arch in UPWARD_TRIGGER_ARCHETYPES:
        cap = chase_cap_pct
        if cap is None or isinstance(cap, bool) or not isinstance(cap, (int, float)):
            return None
        capf = float(cap)
        if not (math.isfinite(capf) and capf > 0.0):
            return None
        return EntryZone(
            lo=worst, hi=worst * (1.0 + capf / 100.0),
            lo_inclusive=True, kind=ZONE_UPWARD_TRIGGER,
        )
    return EntryZone(
        lo=lo, hi=worst, lo_inclusive=False, kind=ZONE_DOWNWARD_TOUCH,
    )


class BandAction(StrEnum):
    """1-tick band 판정 결과(상태 전이는 소비자가 맵)."""

    NONE = "none"              # 유지 (WAIT_BETTER 포함)
    ENTER_BAND = "enter_band"  # → IN_BAND
    FORCE = "force"            # → TRIGGERED (FORCE_FILL 경로 · 발주 후보는 러너)
    LOOSE_FILL = "loose_fill"  # → TRIGGERED (EB-3: score < thr · 지표 전무 포함)
    ABORT = "abort"            # → ABORTED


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
    entry_zone: EntryZone | None = None,
) -> tuple[BandAction, str | None]:
    """Band 1-tick 순수 판정 → (action, reason).

    우선순위(원칙 H):
      1. invalidation_hit 또는 (국면 가드 통과한) mark ≤ plan_stop → ABORT (FORCE보다 앞)
      2. IN_BAND ∧ mark ≥ 구간 상한 ∧ force_at_edge → FORCE (WAIT 점수 무관 · D1 — 밴드 경유 후 이탈만)
      3. WATCH/APPROACH ∧ 구간 안(미 edge) → ENTER_BAND
      4. IN_BAND ∧ 구간 안 ∧ wait_policy:
           wait_better → NONE · loose_fill → LOOSE_FILL (EB-3)
         wait_policy None → NONE (하위호환·대기)
      5. 그 외 → NONE

    ``current_state`` 는 문자열(ScenarioState.value) — 이 모듈은 queue import 0.
    ``wait_policy`` = WaitBetterPolicy | None (타입 object 로 순환 import 회피).
    ``phase_guard`` = :func:`evaluate_setup_phase_guard` 결과. 미주입(None) = 기존 거동(스톱 하회 항상
    ABORT) — 레코드를 가진 호출부는 반드시 주입한다(DK-18 S3 모듈 docstring 참조).
    ``entry_zone`` = :func:`resolve_entry_zone` 결과(S10-a). **미주입(None) = 하방 터치 기하 폴백**
    (``plan_stop < mark ≤ band_worst``·구 거동) — 이 폴백은 US 이식본 격자 파리티 전용이며 KR 큐
    경로(``scenario_queue._band_advance``)는 archetype 별 구간을 항상 주입한다. 구간 상한이 곧
    edge(FORCE 기준)이므로 상방 트리거는 chase cap 밖에서 시장가 강제되지 않는다.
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

    # S10-a: 구간(및 그 상한 = edge)의 권위는 archetype 이 정한 EntryZone. 미주입이면 구 하방 터치
    # 기하(band_worst 가 상한)로 폴백한다 — 폴백 사유는 docstring 참조.
    edge_ref = entry_zone.hi if entry_zone is not None else band_worst
    at_edge = mark_at_or_beyond_edge(
        m, band_worst=edge_ref, force_at_edge=force_at_edge,
    )
    in_zone = (
        entry_zone.contains(m)
        if entry_zone is not None
        else mark_in_entry_zone(
            m, band_best=band_best, band_worst=band_worst, plan_stop=plan_stop,
        )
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
            from stockbot.entry.wait_better import evaluate_wait_better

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
    "STRUCTURE_BREAK_TOKENS",
    "TRIGGER_DIRECTION_TOKENS",
    "UPWARD_TOUCH_STATES",
    "UPWARD_TRIGGER_ARCHETYPES",
    "ZONE_DOWNWARD_TOUCH",
    "ZONE_POINT_FALLBACK",
    "ZONE_UPWARD_TRIGGER",
    "BandAction",
    "EntryZone",
    "SetupPhaseGuard",
    "decide_band_advance",
    "evaluate_setup_phase_guard",
    "is_post_touch",
    "mark_at_or_beyond_edge",
    "mark_in_entry_zone",
    "resolve_entry_zone",
    "touch_states_for",
]
