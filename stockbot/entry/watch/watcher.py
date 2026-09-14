"""Watcher — pure (candidate + PriceSnapshot) -> WatchResult mapper.

Derives a TriggerIntent from the candidate's primary playbook and the live
price relative to a playbook-specific trigger level. Three archetypes:

  BREAKOUT  price must clear a level; enter within a chase band, queue a
            pullback to the level if extended beyond it.
  RECLAIM   same shape as BREAKOUT but a tighter chase band — a vwap reclaim
            that has already run far past vwap is a chase, not a reclaim.
  PULLBACK  buy a dip toward a support/gap-fill target via a resting limit;
            queue if price sits above the band but within the chase cap.

Design grounded in V2 (entry band current*0.97..1.03, wait-zone trip at
entry_high*1.005) and a Quant review (2026-05-29): MOMENTUM_CHASE must NOT
fall back to `resistance` (would enter at the uncleared wall); VWAP_RECLAIM
gets its own tighter cap. The 1% pullback band and 1.5% reclaim cap have no
direct V2 source — flagged for paper verification (see PHASES.md). Safe
failure is always WATCH: a missing/non-finite reference level never fabricates
a trigger.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, replace
from datetime import datetime
from datetime import time as dtime
from typing import TYPE_CHECKING

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.watch.entry_confirm import candidate_is_breakout
from stockbot.entry.watch.models import Archetype, WatchResult
from stockbot.markets.kr.calendar.market_session import (
    KR_LUNCH_SUPPRESS_END,
    KR_LUNCH_SUPPRESS_START,
    is_in_kr_window,
)
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.scenario.scenario_template import chase_cap_pct_for, resolve_scenario_template
from stockbot.shared.contracts.candidate_schema import CandidateItem, KeyLevels
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.strategies.entry_gate import resolve_entry_gate
from stockbot.strategies.labels import ENTRY_STRATEGY_LABELS, EntryStrategyLabel
from stockbot.strategies.strategy_spec import derive_watcher_spec, select_primary_playbook
from stockbot.structure.level_map import select_pullback_support_zone, zone_entry_price

if TYPE_CHECKING:  # ScenarioState 런타임 참조는 함수-로컬 lazy import(순환 차단 — scenario_queue →
    # watch.models → watch.__init__ → watcher 역참조가 module-top 임포트에서 partial-init 로 깨짐).
    from stockbot.scenario.scenario_queue import ScenarioState

_RECLAIM = Archetype.RECLAIM
_PULLBACK = Archetype.PULLBACK

# 상황인지 컨텍스트(flow_V2/manage/plan.md): sector_rs_vote 가 각인하는 후행섹터
# 태그(momentum.py TAG_SECTOR_LAGGING)를 로컬 리터럴로(conviction.py _TAG_SECTOR_* 패턴 동일·import
# 결합 회피). 약섹터 = 추격 억제(IMMEDIATE→QUEUE 강등)만 — SECTOR_LEADING 은 여기서 안 읽는다
# (강섹터 완화 = 추격을 여는 위험 증가 = §0 비대칭 위반·설계 금지).
_TAG_SECTOR_LAGGING = "SECTOR_LAGGING"

# C1a(2026-07-12): 시나리오-우선 트리거 해석 (현재 계약: flow_V2/entry/plan.md).
# 후보의 2차 라벨(entry_strategy)이 아래 매핑에 있고 시나리오 진입 좌표(scenario_entry)가 유효하면, playbook
# 파생 _PLAYBOOK_SPEC 대신 **라벨이 지시하는 archetype + 시나리오 진입가**로 기존 _breakout/_pullback 핸들러를
# 구동한다(신규 시맨틱 발명 0 — trigger_ref 소스만 좌표로 주입). VWAP_RECLAIM_WAIT 는 의도적으로 부재:
# reclaim 은 라이브 vwap 소스 체인(snapshot.vwap)이 필요해 고정 좌표로 대체 불가 → 기존 경로 위임(_SCENARIO_
# DEFER). IMMEDIATE 는 breakout 기하 재사용(scenario_entry 를 피벗으로 — chase 캡·lunch 게이트 그대로 적용) —
# 생산 경로 = SCREENER_DAY_SCALP_VOLATILITY(matrix seed, A2)로 **도달 가능**(inert 아님 — safety-audit S3 정정).
# RETEST_WAIT = pullback 매핑(v1): 리테스트 진입은 "돌파 레벨로 되돌아와 홀드"를 기다려 그 레벨에 지정가 —
# 기하적으로 pullback-to-anchor 다(breakout 매핑은 INTRADAY_PULLBACK_RETEST 류의 지지 대기(지정가)를 시장가
# 추격으로 뒤집는 오분류 — safety-audit S2 적발·정정). 돌파 관측→재무장 2-phase 는 C1c. 라벨 부재/미매핑/
# 좌표 무효 → 시나리오 브랜치 skip = 현행 _PLAYBOOK_SPEC byte-보존(파리티 계약, 불변식 3).
_SCENARIO_ARCHETYPE: dict[str, Archetype] = {
    EntryStrategyLabel.SUPPORT_WAIT.value: _PULLBACK,
    EntryStrategyLabel.TRENDLINE_WAIT.value: _PULLBACK,
    EntryStrategyLabel.REVERSAL_CONFIRM_WAIT.value: _PULLBACK,
    EntryStrategyLabel.RETEST_WAIT.value: _PULLBACK,
    EntryStrategyLabel.BREAKOUT_WAIT.value: Archetype.BREAKOUT,
    EntryStrategyLabel.IMMEDIATE.value: Archetype.BREAKOUT,
}
# 기존 intraday 소스 체인에 명시적으로 위임하는 라벨(시나리오 좌표로 대체 안 함).
_SCENARIO_DEFER: frozenset[str] = frozenset({EntryStrategyLabel.VWAP_RECLAIM_WAIT.value})
# 드리프트 가드(원칙 A·미래 결합 J): 모든 EntryStrategyLabel 은 archetype 매핑에 있거나 명시적 위임
# (_SCENARIO_DEFER)돼야 한다 — 신규 라벨이 침묵 폴백하지 않도록 import-time fail-loud(entry_confirm 파티션
# 가드·labels 드리프트 가드 동형).
_uncovered_labels = set(ENTRY_STRATEGY_LABELS) - set(_SCENARIO_ARCHETYPE) - _SCENARIO_DEFER
if _uncovered_labels:
    raise RuntimeError(
        "scenario-first watcher has no entry_strategy routing for "
        f"{sorted(_uncovered_labels)} (map to an Archetype or add to _SCENARIO_DEFER)"
    )

# primary playbook -> (archetype, ordered source chain). First source that
# resolves to a finite positive level wins. No fabricated fallbacks.
# R2(2026-07-03): StrategySpec 레지스트리 파생(단일 소스) — 값은 이전 리터럴 verbatim(byte-identical).
# archetype str→enum 변환은 여기서(strategy_spec 이 watcher 를 import 하면 순환이라 소비자 쪽에서 변환).
_PLAYBOOK_SPEC: dict[str, tuple[Archetype, tuple[str, ...]]] = {
    pb: (Archetype[arch], chain) for pb, (arch, chain) in derive_watcher_spec().items()
}

_WATCH_NONE = WatchResult(
    intent=TriggerIntent.WATCH,
    limit_price=None,
    archetype=None,
    trigger_ref=None,
    ref_source="none",
)


def demote_immediate_for_conviction(watch: WatchResult, grade: str) -> WatchResult:
    """C1b(owner 승인 2026-07-12 · 현재 계약: flow_V2/entry/plan.md): conviction intent 게이트.

    강등-only(격상 금지·새 진입 경로 0): A = 무변경(IMMEDIATE 허용) · B/C = IMMEDIATE(시장가 추격)만
    금지 → QUEUE(리테스트 대기·limit=trigger_ref) 강등. 강등 목적지가 watcher 내부 chase-demote(X-2)와
    동일한 QUEUE 시맨틱이라, 하류(breakout_retest_queue 리테스트 사다리 라우팅·would_trigger·eval row)가
    기존 기계를 그대로 상속한다 — 지정가/사다리 진입(PULLBACK_LIMIT·QUEUE·ladder leg)은 등급 무관 허용.
    C 사이징 0.5x는 별도 축이 아니라 기존 grade risk_multiplier(risk_mult_c=0.5·ctx_mults 체인)가 담당
    (이원화 방지·design ②). 과열도는 grade 5축의 extension 축에 내재.

    watcher.evaluate 내부가 아닌 caller-side 순수 함수인 이유: grade 는 watcher 출력(trigger_ref 확장도)
    + activation(rvol_band)이 입력이라 watcher 후에만 계산 가능(순환 차단). order_loop 과 observe
    _dry_run_entry 가 같은 함수를 소비한다(단일 소스 parity). 무강등이면 입력 객체를 그대로 반환 —
    caller 는 identity 비교(`is not`)로 강등 여부를 판정한다(측정 provenance).
    """
    if watch.intent is not TriggerIntent.IMMEDIATE or grade == "A":
        return watch
    ref = watch.trigger_ref
    if ref is None or not math.isfinite(ref) or ref <= 0:
        # 앵커 부재(방어적 — IMMEDIATE 는 breakout/scenario 기하라 통상 trigger_ref 보유): QUEUE 는
        # limit 필수 계약이라 불가 → WATCH(관망·다음 틱 재평가). 어느 폴백도 진입을 만들지 않는다.
        return replace(watch, intent=TriggerIntent.WATCH, limit_price=None)
    # chase-demote 와 동일 형상: QUEUE limit = trigger 레벨 raw(호가 정렬은 이후 PULLBACK_LIMIT
    # 발화 틱 또는 사다리 leg 배치가 수행 — watcher QUEUE 방출과 동일 계약).
    return replace(watch, intent=TriggerIntent.QUEUE, limit_price=float(ref))


def demote_immediate_for_retest(
    watch: WatchResult,
    scenario_state: ScenarioState | None,
    strength_ok: bool,
    *,
    style: str | None,
    is_breakout_family: bool = True,
) -> WatchResult:
    """W1-C1 (flow_V2/entry/plan.md §W1-C1): C1c 리테스트 래치 상태를 emission 강등 게이트로 승격.

    **강등-only**(격상 금지·새 진입 경로 0 — demote_immediate_for_conviction 동형). SWINGxBREAKOUT
    후보가 시나리오 큐에 매핑됐고(``scenario_state is not None``) 아직 리테스트 확증 전
    (``!= TRIGGERED``)이며 강한 돌파도 아니면(``not strength_ok``), IMMEDIATE(시장가 추격)를
    QUEUE(limit=trigger_ref)로 강등한다 → 하류 breakout_retest_queue 가 리테스트 사다리(당일
    resting-limit)로 라우팅해 **발화를 조건부 보존**한다(설계 C·B안 기각). 조건부인 이유(SA-1):
    사다리 라우팅(``breakout_retest_queue``)은 ``candidate_is_breakout`` (스캔 breakout-family·X-A
    SSOT)일 때만 성립한다 — 그래서 이 게이트도 ``is_breakout_family`` 로 정렬한다. 비정렬 클래스
    (예: EVENT_DRIVEN·EVENT_CONTINUATION — watcher archetype 은 BREAKOUT 이나 candidate_types 는
    breakout-family 밖)는 강등해도 보상 사다리가 없어 발화가 순손실 → **강등 제외(IMMEDIATE 유지)**.
    유지(무변경) 조건:

      - ``not is_breakout_family``       = 스캔 breakout-family 아님 → 사다리 불성립 → 강등 제외(SA-1).
      - ``scenario_state is TRIGGERED``  = 리테스트 확증됨 → IMMEDIATE 허용(당연 발화).
      - ``strength_ok``                  = 강한 돌파(RVOL·거래대금 상위) → bypass, IMMEDIATE 허용.
      - ``scenario_state is None``       = 큐 미매핑(secondary setup / 비큐 소스) → permissive 폴백
                                           (현행 IMMEDIATE 보존·점진 도입).
      - ``style != "SWING"`` / archetype ≠ BREAKOUT / intent ≠ IMMEDIATE → 무접촉(byte-parity).

    앵커(trigger_ref) 부재/비유한/≤0 = QUEUE(limit 필수 계약) 불가 → WATCH(관망·다음 틱 재평가).
    어느 폴백도 진입을 만들지 않는다(강등-only 불변식). caller 는 identity(``is not``)로 강등 여부를
    판정한다(측정 provenance). ``is_breakout_family`` = 호출부가 ``candidate_is_breakout(candidate)``
    (entry_confirm SSOT·재구현 0)로 산출해 주입한다 — style 과 동형의 candidate 축. 두 production 호출부
    (order_loop·observe _dry_run_entry)는 **반드시 실값을 전달**한다(같은 순수 함수·같은 순서·단일 소스
    parity). default True 는 pure-fn 단위테스트 back-compat(breakout-family 후보 가정)일 뿐 — 새 호출부는
    반드시 실 family flag 를 넘겨야 한다(안 넘기면 비-family 를 잘못 강등해 발화 순손실 = SA-1 회귀).
    ``scenario_state`` 는 발주 권위가 아니라 emission **강도** 신호일 뿐 — 발주 자체는
    would_trigger/fire_gate 권위 불변(이 helper 는 intent 만 강등)."""
    from stockbot.scenario.scenario_queue import (
        ScenarioState,  # lazy: 순환 차단(module-top 주석 참조)
    )

    if watch.intent is not TriggerIntent.IMMEDIATE:
        return watch
    if style != "SWING" or watch.archetype is not Archetype.BREAKOUT:
        return watch
    if not is_breakout_family:  # SA-1: 사다리 성립 조건(candidate_is_breakout)과 정렬 — 비정렬 클래스 제외
        return watch
    if scenario_state is None or scenario_state is ScenarioState.TRIGGERED:
        return watch
    if strength_ok:
        return watch
    ref = watch.trigger_ref
    if ref is None or not math.isfinite(ref) or ref <= 0:
        # 앵커 부재(방어적): QUEUE 는 limit 필수라 불가 → WATCH. 진입을 만들지 않는다.
        return replace(watch, intent=TriggerIntent.WATCH, limit_price=None)
    # chase/conviction-demote 와 동일 형상: QUEUE limit = trigger 레벨 raw(호가 정렬은 이후 사다리 leg).
    return replace(watch, intent=TriggerIntent.QUEUE, limit_price=float(ref))


@dataclass(frozen=True)
class WatcherParams:
    """Trigger-zone constants. Not env-bound in Phase 3 (no reader yet);
    env-binding is Phase 5 alongside ActivationParams to avoid dead config.
    """

    chase_cap_pct: float = 3.0       # V2 entry_high = trigger * 1.03
    wait_buffer_pct: float = 0.5     # V2 wait-zone trips above entry_high * 1.005
    reclaim_chase_cap_pct: float = 1.5  # tighter for vwap reclaim (defer-to-paper)
    pullback_band_pct: float = 1.0   # resting-limit band around target (defer-to-paper)
    # S0D X-2 (chase-cap R:R 정규화, research/03 E3 §3): breakout-family IMMEDIATE 발화 틱에, 현재가로
    # 진입한다면의 R:R = (scenario_target - price)/(price - scenario_stop) 이 이 값 미만이면 IMMEDIATE
    # 금지 → 기존 QUEUE(리테스트) 강등. % chase cap 과 병존(둘 중 더 보수적인 쪽 우선). prior 2.0 =
    # E3 최소 R:R 합의(DAY). ⚠️ T-3 MIN_RR_DAY 와 같은 prior 이나 별개 축: chase 는 발화-틱 즉시진입
    # 판정(강등, 소프트), T-3 은 제출 게이트(hard block). target/stop None = R:R 판정 면제(% cap 만·
    # 트레일 모드 후보 허용·fail-open). shadow forward 로 조정(prior-first).
    chase_min_rr: float = 2.0
    # S0D X-2 (KR 상한가 결합, E3 §3 KR): 현재가가 오늘 상한가(limit_up_price)에서 이 % 이내면 남은
    # 상방이 없어 chase 위험 극대 → breakout IMMEDIATE 강등. prior 5% = limit_up.py NEAR 임계 정합
    # (project-marketmap-supply-zone). limit_up_price None = 판정 면제(fail-open).
    limit_up_near_pct: float = 5.0
    # S0D X-5 (점심 시간대 소프트 억제, research/03 E3 §4-2 강 합의): 점심 구간(11:30-13:00 KST) 은
    # 모멘텀 소진·저유동이라 **breakout-family**(X-A 파티션 candidate_is_breakout 재사용) IMMEDIATE
    # 신규진입을 QUEUE(리테스트)로 강등한다(chase 축과 동일 강등 메커니즘·별개 사유). **하드 차단
    # 아님** — 리테스트 resting 은 여전히 허용(소프트게이트 철학). 눌림(PULLBACK 경로 무접촉)·리클레임
    # (비 breakout-family 후보 = family 게이트로 면제)은 무영향. now 미제공(None) = 판정 면제(fail-open·
    # 기존 호출/테스트 byte-identical). env LUNCH_SUPPRESS_*·prior true·11:30/13:00 = market_session SSOT.
    lunch_suppress_enabled: bool = True
    lunch_start: dtime = KR_LUNCH_SUPPRESS_START
    lunch_end: dtime = KR_LUNCH_SUPPRESS_END
    # 슬라이스 B(상황인지 컨텍스트 §4): 후행섹터(SECTOR_LAGGING engine_vote) breakout-family IMMEDIATE
    # → QUEUE(리테스트) 강등. **soft·강등 only**(진입 생성 불가·리테스트 resting 허용) — 위험 감소
    # 방향이라 owner 비대칭 원칙 안(강섹터 격상은 구조적으로 불가 — 이 축은 demote 만 반환). candidate
    # 가 이미 운반하는 vote 직독(신규 배선·추가 콜 0·전일 RS day-anchor). env SECTOR_CHASE_DEMOTE_
    # ENABLED·prior true(prior-first)·shadow 관측으로 유지/폐기 판정.
    sector_chase_demote_enabled: bool = True
    # D-3(owner 승인): LLM 아침 섹터 프라이밍 — 약세 힌트 섹터의 breakout 추격을 개장 첫 창
    # (KR_MORNING_PRIME_*)에서만 억제(강등 only·caller 계산·env MORNING_SECTOR_CAUTION_ENABLED).
    morning_sector_caution_enabled: bool = True
    # R2(owner /loop 승인·plan_desk_report §4): chase 밴드 ATR 정규화 — 고정 % prior 를 종목 변동성
    # 비례로 스케일: eff_cap = cap x clamp(atr_pct/ref, min, max). 근거 = 패닉 ATR 7.8% 장에서 3% 밴드
    # = 0.38 ATR(정상 돌파도 강등) vs 저변동 1.5% 장에서 3% = 2 ATR(과확장 추격 허용) — 밴드를 변동성
    # 단위로 고정해야 레짐 무관 동일한 "추격 정도". 스케일 상한 2.0 = 위험 증가 bound(base 의 최대
    # 2배·R:R/dnc/상한가 강등 축은 그 위에 그대로), 하한 0.5 = 퇴화 방지. ref 3.0% = KR 정상 변동성
    # prior(shadow-tune). ATR 소스 = candidate.atr_at_scan(스캔일 완료봉 ATR14·look-ahead-safe) —
    # 부재/무효 = 기존 고정 % byte-identical(fail-open). env ATR_CHASE_*.
    atr_chase_norm_enabled: bool = True
    atr_chase_ref_pct: float = 3.0
    atr_chase_scale_min: float = 0.5
    atr_chase_scale_max: float = 2.0

    def __post_init__(self) -> None:
        # deep-review 2026-06-10 NIT(실행 실증): _pullback이 band를 chase보다 먼저 검사하므로
        # pullback_band_pct > chase_cap_pct 오설정이 resting-limit 존을 조용히 확장한다(체결
        # 거리가 멀어진 가격에 LIMIT 제출). 생성 시점 fail-loud — 주문경로 설정 footgun 차단.
        for name in (
            "chase_cap_pct", "wait_buffer_pct", "reclaim_chase_cap_pct", "pullback_band_pct",
            "chase_min_rr", "limit_up_near_pct",
        ):
            v = getattr(self, name)
            if not (isinstance(v, (int, float)) and math.isfinite(v) and v > 0):
                raise ValueError(f"WatcherParams.{name} must be positive finite, got {v!r}")
        if self.pullback_band_pct > self.chase_cap_pct:
            raise ValueError(
                f"WatcherParams.pullback_band_pct ({self.pullback_band_pct}) must not exceed "
                f"chase_cap_pct ({self.chase_cap_pct}) — a wider band silently widens the "
                "resting-limit zone past the chase cap"
            )
        # S0D X-5: 점심 창은 반개구간 [start, end) — start >= end 오설정이면 억제가 조용히
        # 무력화된다(빈 구간 = 항상 False). 억제가 켜져 있는데 창이 비면 fail-loud(footgun 차단).
        # R2: ATR 정규화 노브 검증(ref>0·0<min<=1<=max — 스케일 1.0 이 항상 표현 가능해야
        # base prior 가 "정상 변동성에서 그대로"라는 계약이 성립).
        if not (isinstance(self.atr_chase_ref_pct, (int, float))
                and math.isfinite(self.atr_chase_ref_pct) and self.atr_chase_ref_pct > 0):
            raise ValueError(
                f"WatcherParams.atr_chase_ref_pct must be positive finite, got {self.atr_chase_ref_pct!r}"
            )
        if not (0 < self.atr_chase_scale_min <= 1.0 <= self.atr_chase_scale_max):
            raise ValueError(
                "WatcherParams atr_chase scale bounds must satisfy 0 < min <= 1 <= max, got "
                f"min={self.atr_chase_scale_min!r} max={self.atr_chase_scale_max!r}"
            )
        if self.lunch_suppress_enabled and self.lunch_start >= self.lunch_end:
            raise ValueError(
                f"WatcherParams.lunch_start ({self.lunch_start}) must be earlier than "
                f"lunch_end ({self.lunch_end}) when lunch_suppress_enabled — an empty window "
                "silently disables the suppression"
            )


def atr_normalized_cap(
    cap_pct: float, *, params: WatcherParams, atr_at_scan: float | None, trigger: float,
) -> float:
    """R2: chase 밴드 % 를 종목 ATR 비례로 스케일(base x clamp(atr_pct/ref, min, max)).

    disabled/ATR 부재·무효/trigger 무효 = cap 그대로(fail-open). atr_pct = atr_at_scan/trigger x 100
    (밴드 앵커 = 트리거라 트리거 상대). 스케일 [min,max] 클램프 = 위험 증가 상한(base 2배)·퇴화 방지.
    눌림 resting band(``_pullback``)는 별개 시맨틱이라 무접촉.
    """
    if not params.atr_chase_norm_enabled:
        return cap_pct
    if (atr_at_scan is None or not math.isfinite(atr_at_scan) or atr_at_scan <= 0
            or not math.isfinite(trigger) or trigger <= 0):
        return cap_pct
    atr_pct = atr_at_scan / trigger * 100.0
    scale = min(max(atr_pct / params.atr_chase_ref_pct, params.atr_chase_scale_min),
                params.atr_chase_scale_max)
    return cap_pct * scale


def resolve_chase_cap_pct(
    *,
    params: WatcherParams,
    is_reclaim: bool,
    scan_strategy: str | None,
    primary_playbook: str | None,
    trigger: float,
    atr_at_scan: float | None,
) -> float:
    """상방 트리거 셋업의 chase 밴드 폭(%) **단일 SSOT** — 템플릿 오버라이드 + ATR 정규화.

    ``entry_high = trigger x (1 + 반환값/100)``. watcher 의 두 진입 해석 경로(playbook 파생 ·
    시나리오 라벨)와 밴드 상태기계(``scenario_queue.scenario_entry_zone`` → S10-a EntryZone)가
    **같은 폭**을 쓰도록 여기 한 곳에서만 계산한다. 이 함수가 없던 동안 밴드 상태기계는 자기 기하
    (``plan_stop < mark <= entry1``)를 따로 갖고 있었고 그것이 2026-09-04 레벨-아래 격발 250건의
    근본이다(band_advance 모듈 docstring S10-a).
    """
    tmpl = resolve_scenario_template(
        scan_strategy=scan_strategy, primary_playbook=primary_playbook,
    )
    cap = chase_cap_pct_for(
        tmpl,
        default_chase=params.chase_cap_pct,
        default_reclaim=params.reclaim_chase_cap_pct,
        is_reclaim=is_reclaim,
    )
    return atr_normalized_cap(
        cap, params=params, atr_at_scan=atr_at_scan, trigger=trigger,
    )


def _finite_pos(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def _read_source(source: str, kl: KeyLevels, snap: PriceSnapshot) -> float | None:
    if source == "snapshot.vwap":
        return _finite_pos(snap.vwap)
    if source == "key_levels.vwap":
        return _finite_pos(kl.vwap)
    return _finite_pos(getattr(kl, source, None))


def _support_zone_override(
    kl: KeyLevels, ref_source: str, trigger: float
) -> tuple[float | None, float | None]:
    """지지 confluence zone(flat)을 PULLBACK 진입 기하로 쓸지 결정 — 둘 다 충족 시만(thesis-safe):

    ① ``ref_source == "support"`` — FLAT 지지 앵커일 때만. paired thesis(playbook_levels[primary])는
       자체 정밀 단일 레벨을 유지한다(flat 집계 zone과 mismatch 금지 — M1 audit 2026-06-10).
    ② ``zone_lo <= trigger <= zone_hi`` — 앵커가 zone 안에 있을 때만. zone이 이 앵커의 지지 영역을
       실제로 대표함을 보장(zone_hi로의 점프가 무관한 다른 클러스터로 튀지 않음 — nearest_support_zone
       이 .support와 다른 클러스터일 수 있다=실측).

    충족 → (zone_lo, zone_hi): _pullback이 target=zone_hi(지지 구간 첫 터치)·stop floor=zone_lo로 전환.
    미충족 → (None, None): 단일선 verbatim 폴백(behavior 무변경).
    """
    if ref_source != "support":
        return None, None
    lo = _finite_pos(kl.support_zone_lo)
    hi = _finite_pos(kl.support_zone_hi)
    if lo is None or hi is None:
        return None, None
    if not (lo <= trigger <= hi):
        return None, None
    return lo, hi


def _resolve_trigger(
    sources: tuple[str, ...],
    paired: KeyLevels | None,
    kl: KeyLevels,
    snap: PriceSnapshot,
) -> tuple[float | None, str]:
    """Resolve the trigger level: for each source, the PAIRED levels (the engine thesis that
    emitted the candidate's primary playbook — ``playbook_levels[primary]``) win over the flat
    cross-engine merge (audit 2026-06-10 M1: the flat field is a conservative merge across ALL
    engines, so an entry priced off it can belong to a different thesis than the playbook's).
    ``ref_source`` is prefixed ``paired.`` when the paired thesis supplied the level, so reports
    show which source actually priced the trigger.

    Precedence is PER-SOURCE (stated contract, not an accident): source order is the semantic
    priority (e.g. resistance before prior_high), and within each source paired beats flat —
    so a flat level for a HIGHER-priority source outranks a paired level for a lower one.

    ``snapshot.*`` sources read the LIVE feed, not the candidate file — they can never be
    "paired" (deep-review 2026-06-10: labeling a snapshot read ``paired.snapshot.vwap`` falsely
    attributed live-feed data to the file thesis, poisoning the paired-vs-flat measurement axis).
    """
    for source in sources:
        if paired is not None and not source.startswith("snapshot."):
            level = _read_source(source, paired, snap)
            if level is not None:
                return level, f"paired.{source}"
        level = _read_source(source, kl, snap)
        if level is not None:
            return level, source
    return None, "none"


class Watcher:
    def __init__(self, params: WatcherParams | None = None) -> None:
        self._p = params or WatcherParams()

    def evaluate(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        vi_recent: bool = False,
        now: datetime | None = None,
        primary_override: str | None = None,
        sector_caution: bool = False,
    ) -> WatchResult:
        """Map (candidate, live snapshot) → WatchResult.

        ``vi_recent`` (S0D X-3 2부): the caller (order_loop / observe) passes True when the
        ViResumeTracker records a VI event within the resume-hold window for this symbol — an
        upside VI already ran the price up (E3 §4-3 rule 3), so a breakout IMMEDIATE is a chase
        and is demoted to QUEUE (retest only). The tracker is process-local state owned by the
        loop; this pure mapper only consumes the boolean so shadow==live share one function.
        Default False keeps every existing caller/test byte-identical.

        ``now`` (S0D X-5): tz-aware wall clock the caller (order_loop / observe) already computed
        for the VI tracker. Used ONLY for the lunch-window soft suppression of breakout-family
        IMMEDIATE (→ QUEUE/retest). None = suppression SKIPPED (fail-open) — keeps every existing
        caller/test byte-identical. This pure mapper reads the clock as a value (shadow==live).

        ``primary_override`` (F2 ③-b shadow 복수 setup): 지정 시 ``select_primary_playbook`` 대신 이
        playbook 으로 archetype/trigger 를 해석한다 — 한 후보의 **특정 setup(day/swing)**을 평가하기 위한
        additive 파라미터. None(기본)이면 sleeve-aware primary(order_loop 등 기존 소비자 byte-identical).
        이 순수 mapper 는 값으로만 읽어 shadow==live 를 유지한다(order_loop 소비 경로는 override 를 안 넘김).

        C1a(2026-07-12): ``primary_override`` 미지정(=primary 경로)일 때, 후보가 유효한 2차 라벨
        (``entry_strategy`` ∈ _SCENARIO_ARCHETYPE)과 시나리오 진입 좌표(``scenario_entry``)를 가지면 라벨이
        지시하는 archetype + 좌표로 트리거를 해석한다(라벨=집행 SSOT). 시나리오-less(라벨 None/미매핑/좌표 무효)는
        아래 현행 _PLAYBOOK_SPEC 경로로 byte-보존(파리티). secondary setup(primary_override 지정)은 그 setup 의
        playbook 축이라 primary 의 라벨을 쓰지 않고 기존 경로 유지."""
        # D-3(아침 섹터 프라이밍·owner 승인): caller 계산 boolean 을 per-call 인스턴스 상태로 보관 —
        # _chase_demoted(5개 위치 전달 사이트 무수정·position_manager._fc_trace 선례)가 7번째 축으로
        # 소비. per-call 리셋이라 이전 호출 누출 불가(동기 단일 스레드 루프).
        self._sector_caution = sector_caution
        if not snapshot.has_finite_price():
            return _WATCH_NONE
        if not candidate.allowed_playbooks:
            return _WATCH_NONE

        primary = (
            primary_override if primary_override is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        )
        spec = _PLAYBOOK_SPEC.get(primary) if primary is not None else None

        # C1a 시나리오-우선 해석 — primary 경로에서만(secondary setup 은 자기 playbook 축). None 이면 현행 경로.
        # 정합 게이트(Grok 교차 MAJOR-1): 시나리오 좌표는 primary playbook 기하로 산출되므로, 라벨 아키타입이
        # playbook 아키타입과 다르면 좌표에 다른 기하를 씌우는 오해석(예: SCREENER 라벨 BREAKOUT_WAIT + 눌림
        # playbook → 지지가 위 시장가 추격)이 된다 → 불일치 = 시나리오-우선 skip(현행 경로 폴백).
        if primary_override is None and spec is not None:
            scenario = self._scenario_evaluate(
                candidate, snapshot, vi_recent, now, playbook_archetype=spec[0]
            )
            if scenario is not None:
                return scenario

        if spec is None:
            return _WATCH_NONE

        archetype, sources = spec
        paired = candidate.playbook_levels.get(primary)
        trigger, ref_source = _resolve_trigger(sources, paired, candidate.key_levels, snapshot)
        if trigger is None:
            return _WATCH_NONE

        price = snapshot.price
        if archetype is _PULLBACK:
            authority_price = _finite_pos(candidate.capture_price)
            authority_atr = _finite_pos(candidate.atr_at_scan)
            if authority_price is not None and authority_atr is not None:
                selected_zone = select_pullback_support_zone(
                    candidate.key_levels,
                    paired,
                    price=authority_price,
                    daily_atr=authority_atr,
                )
                if selected_zone is not None:
                    # owner 2026-07-21 설계①: 존이 스캔 시점 현재가를 걸치면 존 상단 대기 대신 즉시(그
                    # 시점 현재가) 진입 앵커 — trade_plan.build_trade_plan 과 동일 zone_entry_price
                    # 규칙(parity, Codex MAJOR-1). authority_price 기준 판정(watcher 도 같은 SSOT 사용).
                    anchor = float(round_to_kr_tick(
                        zone_entry_price(selected_zone.hi, price=authority_price), "nearest",
                    ))
                    return self._pullback(
                        price,
                        anchor,
                        "level_map",
                        selected_zone.lo,
                        anchor,
                    )
            zone_lo, zone_hi = _support_zone_override(candidate.key_levels, ref_source, trigger)
            return self._pullback(price, trigger, ref_source, zone_lo, zone_hi)
        # ST5: SCREENER/playbook 템플릿 chase_cap 오버라이드(MEGA_NEAR·LIMIT_UP 등).
        tmpl = resolve_scenario_template(
            scan_strategy=candidate.scan_strategy, primary_playbook=primary,
        )
        cap = chase_cap_pct_for(
            tmpl,
            default_chase=self._p.chase_cap_pct,
            default_reclaim=self._p.reclaim_chase_cap_pct,
            is_reclaim=archetype is _RECLAIM,
        )
        cap = self._atr_normalized_cap(cap, candidate, trigger)  # R2: 변동성 비례 스케일
        return self._breakout(
            price, trigger, cap, archetype, ref_source, candidate, vi_recent, now
        )

    def _scenario_evaluate(
        self, candidate: CandidateItem, snapshot: PriceSnapshot,
        vi_recent: bool, now: datetime | None, *, playbook_archetype: Archetype,
    ) -> WatchResult | None:
        """C1a: entry_strategy(2차 라벨) + scenario_entry(좌표) 기반 트리거 해석. 라벨=집행 SSOT.

        None 반환 = 시나리오-우선 미적용(현행 _PLAYBOOK_SPEC 경로로 폴백 = byte-보존):
          · 라벨 부재 / _SCENARIO_ARCHETYPE 미매핑(_SCENARIO_DEFER 의 VWAP_RECLAIM_WAIT 포함) → None
          · scenario_entry 무효(None/비유한/≤0) → None
          · **라벨 아키타입 ≠ primary playbook 아키타입**(정합 게이트 — Grok 교차 MAJOR-1): 시나리오
            좌표는 playbook 기하로 산출되므로 불일치 해석은 지정가 대기→시장가 격상 류 오기하 → None

        해석(분기표 — design_C1 §C1a): PULLBACK 라벨(SUPPORT/TRENDLINE/REVERSAL_CONFIRM/**RETEST**_WAIT —
        리테스트 = 레벨 복귀 대기 지정가, safety-audit S2 정정)은 좌표를 target 으로 기존 _pullback 시맨틱
        (존 위=QUEUE/PULLBACK_LIMIT·이탈=WATCH), BREAKOUT 라벨(BREAKOUT_WAIT·IMMEDIATE)은 좌표를 피벗으로
        기존 _breakout 시맨틱(≥trigger=IMMEDIATE·chase 캡·chase-demote[R:R·상한가·VI·lunch] 그대로).
        확인신호(REVERSAL_CONFIRM_WAIT)·invalidation veto 는 호출부의 기존 entry_confirm/invalidation 게이트
        소관(중복 게이트 신설 금지, 불변식 1)."""
        label = candidate.entry_strategy
        if label is None:
            return None
        archetype = _SCENARIO_ARCHETYPE.get(label)
        if archetype is None:
            return None  # 미매핑(VWAP_RECLAIM_WAIT 등) → 기존 intraday 소스 체인 위임
        if archetype is not playbook_archetype:
            return None  # 정합 게이트: 좌표 기하(playbook)와 라벨 해석이 다르면 오기하 — 현행 경로 폴백
        trigger = _finite_pos(candidate.scenario_entry)
        if trigger is None:
            return None  # 시나리오 좌표 무효 → 현행 경로 폴백(파리티)
        price = snapshot.price
        if archetype is _PULLBACK:
            primary = select_primary_playbook(
                candidate.allowed_playbooks, style=candidate.style,
            )
            authority_price = _finite_pos(candidate.capture_price)
            authority_atr = _finite_pos(candidate.atr_at_scan)
            selected_zone = (
                select_pullback_support_zone(
                    candidate.key_levels,
                    candidate.playbook_levels.get(primary) if primary is not None else None,
                    price=authority_price,
                    daily_atr=authority_atr,
                )
                if authority_price is not None and authority_atr is not None
                else None
            )
            if selected_zone is not None:
                # owner 2026-07-21 설계①: trade_plan.build_trade_plan 이 candidate.scenario_entry 를
                # 산출할 때와 동일한 zone_entry_price 규칙(parity) — authority_price 는 non-None 검증됨.
                selected_anchor = float(round_to_kr_tick(
                    zone_entry_price(selected_zone.hi, price=authority_price), "nearest",
                ))
                if selected_anchor == trigger:
                    return self._pullback(
                        price,
                        trigger,
                        "level_map",
                        selected_zone.lo,
                        trigger,
                    )
            # 구 후보/좌표는 zone provenance가 없으므로 단일선 유지(honest fallback).
            return self._pullback(price, trigger, "scenario_entry")
        # BREAKOUT 계열: 좌표=피벗, _breakout + ST5 템플릿 chase 캡.
        primary = select_primary_playbook(
            candidate.allowed_playbooks, style=candidate.style,
        )
        tmpl = resolve_scenario_template(
            scan_strategy=candidate.scan_strategy, primary_playbook=primary,
        )
        cap = chase_cap_pct_for(
            tmpl,
            default_chase=self._p.chase_cap_pct,
            default_reclaim=self._p.reclaim_chase_cap_pct,
            is_reclaim=False,
        )
        cap = self._atr_normalized_cap(cap, candidate, trigger)  # R2: 변동성 비례 스케일
        return self._breakout(
            price, trigger, cap, archetype,
            "scenario_entry", candidate, vi_recent, now,
        )

    def _lunch_suppressed(self, now: datetime | None, candidate: CandidateItem) -> bool:
        """S0D X-5: lunch-window soft suppression — breakout-family momentum only.

        Separate axis from the chase checks (time-of-day, not price geometry) but shares the
        QUEUE-demotion outcome. Applies ONLY to breakout-family candidates (X-A partition SSOT
        ``candidate_is_breakout`` — same set X-1/M-5 use, never a second definition): the E3 §4-2
        finding is momentum fade over lunch, so a candidate whose types are **purely non-breakout**
        is NOT suppressed. NOTE(검수 MINOR 정밀화): family 게이트는 candidate_types 기반이라
        breakout 타입을 겸유한 멀티타입 후보는 reclaim 으로 라우팅돼도 억제된다(의도 — 파티션
        SSOT 유지, archetype 축 아님).

        now None / disabled → False (fail-open). Uses ``is_in_kr_window`` (market_session KST
        SSOT) so no tz code is duplicated here — the caller supplies a tz-aware instant.
        """
        if now is None or not self._p.lunch_suppress_enabled:
            return False
        if not candidate_is_breakout(candidate):
            return False
        return is_in_kr_window(now, self._p.lunch_start, self._p.lunch_end)

    def _atr_normalized_cap(
        self, cap_pct: float, candidate: CandidateItem, trigger: float,
    ) -> float:
        """R2 ATR 정규화 — 구현은 모듈 함수 :func:`atr_normalized_cap` 단일 SSOT(밴드 상태기계 공유)."""
        return atr_normalized_cap(
            cap_pct, params=self._p,
            atr_at_scan=candidate.atr_at_scan, trigger=trigger,
        )

    def _chase_demoted(
        self, price: float, candidate: CandidateItem, vi_recent: bool,
        now: datetime | None = None,
    ) -> bool:
        """S0D X-2/X-3/X-5: would an IMMEDIATE breakout be demoted to QUEUE/retest?

        Independent, more-conservative-wins checks (any True → demote):
          1. R:R 정규화 (**EntryGateProfile.chase_rr_gate=True 일 때만**): entering at ``price``
             gives rr = (target-price)/(price-stop); if below ``chase_min_rr`` demote. 돌파
             open_upside 정책은 이 축 OFF(고정 nearest-TP RR 과소 = 가짜 강등). target/stop
             None or non-finite/degenerate → check SKIPPED (fail-open, trail-mode candidate).
          2. 상한가 NEAR: price within ``limit_up_near_pct`` of today's limit_up_price → no upside
             room left. limit_up_price None → SKIPPED (fail-open).
          3. 상방 VI: ``vi_recent`` (tracker recorded a VI within the resume-hold window) → already
             ran up (E3 §4-3 rule 3).
          4. 점심 시간대 (X-5): breakout-family candidate AND ``now`` inside the lunch window
             (11:30-13:00 KST) → momentum-fade soft suppression. now None/disabled/non-breakout
             family → SKIPPED (fail-open). Distinct REASON (time, not price) but the SAME
             QUEUE(=retest) demotion outcome — retest resting stays allowed.
          5. do_not_chase_above (E2·G8, 2026-07-14): 후보별 **절대 추격 상한가**(thesis_classifier
             파생 = 돌파레벨/저항 위 버퍼). ``price > do_not_chase_above`` 면 이미 그 논지의 추격
             한도를 넘었다 → IMMEDIATE 금지 → QUEUE(리테스트) 강등. % chase 밴드(_breakout)와 별개
             **절대 가격 축**(UP 레짐 과확장 체이스 취약 보완). None/비유한 → SKIPPED(fail-open).
          6. 후행섹터 (flow_V2/manage/plan.md): candidate 의 ``SECTOR_LAGGING``
             engine_vote(sector_rs_vote 각인·전일 RS day-anchor) → 약섹터 돌파는 추격 억제. **강등
             only** — SECTOR_LEADING 은 이 체인에서 안 읽어 완화/격상(QUEUE→IMMEDIATE) 구조적 불가
             (위험 증가 = 비대칭 위반). vote 부재/disabled → SKIPPED (fail-open).
        The existing % chase cap in ``_breakout`` still applies independently (dual safety).
        """
        if vi_recent:
            return True
        if self._lunch_suppressed(now, candidate):
            return True
        if (self._p.sector_chase_demote_enabled
                and _TAG_SECTOR_LAGGING in candidate.engine_votes):
            return True
        # 7. D-3 아침 섹터 프라이밍(caller 계산: LLM 약세 힌트 섹터 ∧ 개장 첫 창 ∧ env 게이트) —
        # 강등 only(슬라이스 B 동형·강세 힌트는 미소비 = 격상 금지). False = byte-identical.
        if getattr(self, "_sector_caution", False):
            return True
        # EntryGateProfile.chase_rr_gate: 돌파 open upside 는 고정-TP R:R 로 IMMEDIATE 강등 안 함
        # (nearest target RR 과소 산출 = 가짜 강등). % chase · dnc · 상한가 · VI · 점심은 유지.
        gate = resolve_entry_gate(candidate=candidate, style=candidate.style)
        if gate.chase_rr_gate:
            target = _finite_pos(candidate.scenario_target)
            stop = _finite_pos(candidate.scenario_stop)
            if target is not None and stop is not None and price > stop and target > price:
                rr_now = (target - price) / (price - stop)
                if rr_now < self._p.chase_min_rr:
                    return True
        limit_up = _finite_pos(candidate.key_levels.limit_up_price)
        if limit_up is not None and limit_up >= price:
            # ``>=``: 상한가 정타(price==limit_up, 남은 상방 0)도 chase 강등 (검수 NIT-2).
            # ST5: 템플릿 limit_up_near_pct 오버라이드(LIMIT_UP_IMMINENT 등).
            primary = select_primary_playbook(
                candidate.allowed_playbooks, style=candidate.style,
            )
            tmpl = resolve_scenario_template(
                scan_strategy=candidate.scan_strategy, primary_playbook=primary,
            )
            near_pct = (
                float(tmpl.limit_up_near_pct)
                if tmpl.limit_up_near_pct is not None
                else self._p.limit_up_near_pct
            )
            dist_pct = (limit_up - price) / price * 100.0
            if dist_pct <= near_pct:
                return True
        # 절대 추격 상한 초과(price==dnc = 한도 정타는 허용·초과만 강등) → QUEUE(리테스트).
        dnc = _finite_pos(candidate.do_not_chase_above)
        return dnc is not None and price > dnc

    def _breakout(
        self, price: float, trigger: float, cap_pct: float,
        archetype: Archetype, ref_source: str,
        candidate: CandidateItem, vi_recent: bool,
        now: datetime | None = None,
    ) -> WatchResult:
        entry_high = trigger * (1.0 + cap_pct / 100.0)
        wait_trip = entry_high * (1.0 + self._p.wait_buffer_pct / 100.0)
        if price < trigger:
            intent, limit = TriggerIntent.WATCH, None
        elif price <= wait_trip and not self._chase_demoted(price, candidate, vi_recent, now):
            # IMMEDIATE only if within the % chase band AND not a R:R / limit-up / VI / lunch chase
            # (S0D X-2/X-3/X-5). Demotion reuses the SAME QUEUE(=retest) path the % cap uses below.
            intent, limit = TriggerIntent.IMMEDIATE, None
        else:
            intent, limit = TriggerIntent.QUEUE, trigger
        return WatchResult(
            intent=intent, limit_price=limit, archetype=archetype,
            trigger_ref=trigger, ref_source=ref_source,
        )

    def _pullback(
        self, price: float, target: float, ref_source: str,
        zone_lo: float | None = None, zone_hi: float | None = None,
    ) -> WatchResult:
        # 지지 zone이 있으면 진입 기하를 zone 상단(zone_hi = 지지 구간 첫 터치, "풀백을 지지에 매수")으로
        # 옮기고 stop floor=zone_lo를 운반한다. band/chase 메커니즘은 동일 pct로 새 anchor에 적용 →
        # observe_scheduler proximity가 trigger_ref(=anchor)+pullback_band_pct로 자동 lockstep(발산 없음).
        # zone 없으면 단일선 target verbatim(support_floor=None → sizer ATR-only stop, byte-동일).
        if zone_lo is not None and zone_hi is not None:
            anchor: float = zone_hi
            support_floor: float | None = zone_lo
            ref = f"{ref_source}.zone"
        else:
            anchor = target
            support_floor = None
            ref = ref_source
        band_high = anchor * (1.0 + self._p.pullback_band_pct / 100.0)
        chase_high = anchor * (1.0 + self._p.chase_cap_pct / 100.0)
        if price < anchor:
            intent, limit = TriggerIntent.WATCH, None
        elif price <= band_high:
            intent, limit = TriggerIntent.PULLBACK_LIMIT, anchor
        elif price <= chase_high:
            intent, limit = TriggerIntent.QUEUE, anchor
        else:
            intent, limit = TriggerIntent.WATCH, None
        return WatchResult(
            intent=intent, limit_price=limit, archetype=Archetype.PULLBACK,
            trigger_ref=anchor, ref_source=ref, support_floor=support_floor,
        )
