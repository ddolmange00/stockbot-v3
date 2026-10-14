"""TradePlan — 진입 기하(진입 앵커·구조 스톱·목표·R:R)의 L1 단일 계산 지점 (flow/13 R3-S1).

진입 기하는 스캐너(thesis_classifier(2026-10-14 삭제).derive_scenario)와 트레이더(watcher+sizer)에서 이중 계산됐고,
D3 사다리가 착수되면 세 번째 계산 지점이 생긴다 — 계산을 이 모듈 한 곳으로 모은다(불변식 ⑤: 같은
기하 계산은 한 곳). 순수·trade-inert·look-ahead-safe(레벨=ranker 산출·ATR=완료봉)·honest-None
(레벨/ATR 부재·degenerate는 날조 대신 None, 원칙 A).

의존 방향: engine/strategy → engine/shared 만. engine/ranking·engine/activation 은 import 금지
(역방향 — 그쪽이 이 모듈을 import 한다).
"""
from __future__ import annotations

import json
import math
import os
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING

from stockbot.entry.tranche_plan import TranchePlan, build_tranche_plan
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.scenario.scenario_template import (
    GAP_ENTRY_UNREACHABLE,
    GAP_STALE_BREAKOUT,
    REACH_ATR_PER_SESSION,
    REACH_MAX_FRACTION_OF_PRICE,
    REACH_SESSIONS_SWING,
    TARGET_MEASURED_MOVE_CAPPED,
    TARGET_NEAREST,
    TARGET_OPPOSITE_BAND,
    TARGET_POLICIES,
    TARGET_TRAIL,
    ScenarioTemplate,
    is_stale_breakout,
    resolve_scenario_template,
)
from stockbot.shared.contracts.candidate_schema import (
    PLAYBOOKS,
    SCENARIO_STOP_FLOOR_SOURCES,
    KeyLevels,
)
from stockbot.shared.quant.setup_geometry import apply_stop_atr_floor
from stockbot.shared.quant.slippage import DEFAULT_MAX_PARTICIPATION_PCT
from stockbot.strategies.strategy_spec import (
    SITUATION_BOUNCE_RETEST,
    SITUATION_BREAKOUT_RETEST,
    SITUATION_GAP_FILL,
    SITUATION_IMPULSE,
    SITUATION_MEAN_REVERT,
    SITUATION_PULLBACK_LADDER,
    SITUATION_SWEEP_RECLAIM,
    SITUATION_TREND_CONTINUATION,
    SITUATIONS,
    STOP_STRUCTURE_BASE_LOW,
    derive_scenario_geometry,
    resolve_horizon,
    resolve_stop_source_level,
    resolve_strategy,
)
from stockbot.structure.level_map import (
    build_level_map,
    nearest_support_zone_below,
    select_pullback_support_zone,
    zone_entry_price,
)

if TYPE_CHECKING:  # annotation 전용 — build_trade_plan 의 트레이더 경로 파라미터
    from stockbot.strategies.strategy_spec import StrategySpec

# ── 매매 시나리오 진입 geometry (Action 슬라이스, 2026-06-15 · R2 흡수 2026-07-03 · R3 이동) ─────
# 대표님 "대시보드는 실제 매매 과정을 보여줘야". 진입 geometry는 트레이더 watcher(_PLAYBOOK_SPEC)가
# 실제 트리거하는 그 축과 **동일**해야 "계획 진입가 == 트레이더가 노릴 진입가"가 성립한다(Codex MAJOR-1).
# R2(2026-07-03): watcher·이 테이블 모두 StrategySpec 레지스트리 파생(단일 소스). watcher trigger_chain
# 에서 라이브 snapshot.*(스캐너에 시세 부재)를 제거한 투영 = scenario geometry(RECLAIM은 정적
# key_levels.vwap만). 값 = (archetype 소문자 라벨[Archetype.value 정합], 진입 소스 체인[첫 유한 레벨이 진입가]).
_SCENARIO_GEOMETRY: dict[str, tuple[str, tuple[str, ...]]] = derive_scenario_geometry()
# archetype → scenario_basis(계약 화이트리스트 SCENARIO_BASES). 진입가 산출 성공 시에만 stamp.
_ARCHETYPE_BASIS: dict[str, str] = {
    "breakout": "breakout_level",
    "reclaim": "vwap_reclaim",
    "pullback": "pullback_zone",
}
# S0D Phase0 P0-2(2026-07-07): 시나리오 손절 버퍼를 실행 structure stop 버퍼와 **단일화**한다
# (이전 0.5 ≠ risk_sizer 0.4 이원화 = 감사 latent coupling). 값 = risk_sizer.DEFAULT_STOP_BUFFER_ATR
# 와 동일(0.4). 프로세스/의존 경계로 리터럴을 복제하되 test_trade_plan 의 드리프트 가드가 두 곳 동일을
# 기계 강제(engine.strategy → engine.risk import 회피). 시나리오 stop == 실행 structure stop(라운딩만
# downstream 차이)이 성립하도록 P0-3 min-floor 도 여기 미러한다.
_K_STOP_ATR = 0.4
_K_STOP_MIN_ATR = 1.0   # P0-3 min-floor(SWING) = risk_sizer.DEFAULT_STOP_MIN_ATR(드리프트 가드 강제)
# STR-3(2026-09-15): 단타 전용 완화 하한(W2-S5 style split 0.5ATR)은 단타 폐기와 함께 삭제됐다 —
# 전 셋업이 SWING 1.0 하한을 쓴다(whipsaw 방어).
# S0D Phase2 T-1(2026-07-07): 1차 목표가는 entry x (1+eps) **위** 최근접 레벨 존에서 찾는다. eps =
# _K_TARGET_MIN_DIST_ATR x ATR = 진입앵커 자기참조 배제(진입 저항 == 목표 저항 소스 충돌로 target 이
# entry 바로 위에서 잡혀 rr<1 인 감사 축3 결함 차단). prior 0.25 x ATR — 문헌 확정값 없음(§7 근접도
# 축)이라 최소 유의 거리 근사, shadow forward 로 보정(원칙 G). env TARGET_MIN_DIST_ATR 배선 판정
# (S0D 2026-07-07): 소비자 = _scenario_target 뿐 = 스캐너 경로 단독(Settings 미전파 프로세스) →
# env 로더는 dead config 라 미배선(원칙 D·LevelMapParams 동일 판정). default = SSOT·드리프트 가드
# 테스트 핀(test_level_map). 트레이더 경로 소비자 발생 시 load_watcher_params 동형으로 배선.
_K_TARGET_MIN_DIST_ATR = 0.25

# W2-S2(2026-07-17): gross RR geometry 결격 floor. stop·target 이 전부 산출됐는데 gross RR < 이 값이면
# 좌표는 유지하되 gap_reason=rr_below_floor 로 결격 강등(``scenario_matcher(2026-10-14 삭제)`` 가 그 가설을 REJECTED = honest-skip).
# **1.0 고정 = gross geometry 결격만**(RR<1 = 손익비 뒤집힌 binary 구조 결격·크립토 04_scenario §5.4).
# ⚠️ 경계 lock: SWING 3.0 등 sleeve 최소 RR 임계는 **하류 risk_engine._chk_min_rr 소관(기존)**
# 이며 시나리오 층에서 중복 구현하지 않는다(이중게이트 = §3-J latent coupling). 여기선 gross geometry
# 결격 1.0 만 판정한다.
_RR_FLOOR = 1.0

# W2-S1(2026-07-17): situation 별 TP 분기 상수.
# measured-move 투영 상한 = recent-leg 높이 x 3(전체 swing height 금지 — RR 착시 방지·크립토 04 §16.2).
_MEASURED_MOVE_LEG_MULT = 3.0
# opposite_band(mean_revert) = 진입 지지존 반대편 **저항 계열** 존(레인지 상단). level_map zones.sources
# 가 이 KeyLevels 저항 계열 필드명(build_level_map._collect 수집분)을 포함하면 그 존을 반대 밴드로 선별.
# prior_high/orb_high(intraday 전고)·pattern_target(패턴 투영)은 구조적 레인지 상단이 아니라 제외.
_RESISTANCE_SOURCES = frozenset({
    "resistance", "resistance_zone_lo", "resistance_zone_hi",
    "weekly_resistance", "ma_resistance", "fib_resistance",
    "trendline_resistance", "supply_zone_lo", "supply_zone_hi", "vp_vah",
})

# situation → target_policy override. 나머지 상황은 template.target_policy 유지(byte-identical). 이 셋만
# situation 이 지배(신규 정책 2종 + S06 러너 trail fix) — resolve_target_policy 가 공급.
_SITUATION_TARGET_OVERRIDE: dict[str, str] = {
    SITUATION_IMPULSE: TARGET_MEASURED_MOVE_CAPPED,
    SITUATION_MEAN_REVERT: TARGET_OPPOSITE_BAND,
    SITUATION_TREND_CONTINUATION: TARGET_TRAIL,
}


def resolve_target_policy(
    template: ScenarioTemplate, situation: str | None, *, horizon: str | None = None
) -> str:
    """effective target_policy = situation override(있으면) 아니면 template.target_policy (원칙 H 단일표).

    - impulse/mean_revert/trend_continuation 은 situation 이 지배(measured-move·opposite_band·trail 러너).
    - 그 외 상황(breakout_retest·pullback_ladder·bounce_retest·sweep_reclaim·gap_fill)·situation 미상 →
      template.target_policy 유지(기존 거동 byte-identical).

    ``horizon`` 은 STR-3(단타 폐기) 이후 **남겨진 계약 인자**다: 지평-구속 목표 정책
    (구 ``session_close``)이 사라져 현재 어떤 정책도 지평으로 갈리지 않으므로 값은 결과에 영향을
    주지 않는다. 인자를 지우지 않는 이유 = ``ACCUMULATE``(§7-2)가 들어오면 다시 갈릴 축이고,
    호출부(``build_trade_plan``·``playbook_coordinate_rules``)가 이미 지평을 손에 쥐고 있다."""
    override = _SITUATION_TARGET_OVERRIDE.get(situation or "")
    return override if override is not None else template.target_policy


# ── W2-5(2026-09-05) 돌파 base_low 구조 스톱 ──────────────────────────────────────────────────────
# 병: 돌파 셋업의 ``stop_source`` 는 돌파레벨(=트리거) 그 자체라 stop floor 가 진입 앵커와 겹치고,
# 그러면 ``_finish_plan`` 의 min-floor(1.0 xATR)가 **항상** 구속해 스톱이 오로지
# "진입가 - k x ATR" 이 된다 — 구조(어디까지 밀리면 이 셋업이 죽나)가 좌표에서 완전히 소거된다.
# 9/4 KR 실측(read-only probe, ``data/observe/candidates/KR_{PREMARKET,INTRADAY}_2026-09-04.json``
# 대체구조 선언 셋업 264건): 전건이 이 경로였고, 멀티TF 최근접 지지존 하단(=베이스 저점)까지의
# 깊이는 n=262 기준 p10 0.57 · 중앙값 0.86 · p90 1.40 ATR · 3.0 ATR 초과는 1건뿐이었다.
#
# 처방: floor 를 **베이스 저점**(돌파 전 눌러앉아 있던 멀티TF confluence 존 하단)으로 놓고, ATR 은
# 그 아래 **하한(widen-only)** 으로만 남긴다 — US ``UsStrategySeed`` 의 stop_anchor + ATR floor 패턴과
# 같은 형상이다. 사이저 min-floor(1.0xATR)는 **무변경**(W2-1 이 정당 사유를 문서화) — 구조가 그보다
# 얕으면 여전히 ATR 이 이긴다.
#
# 관습해 기각(§7-1): "전 셋업 동일 ATR 배수"는 ①셋업마다 죽는 자리가 다르다는 사실을 지운다
# ②9/4 데이터에서 base 깊이가 0.57~1.40 ATR 로 3배 흩어져 단일 배수로는 어느 셋업에도 맞지 않는다
# ③스톱이 구조와 무관해지면 R 이 "얼마나 틀렸나"가 아니라 "ATR 이 얼마였나"만 재게 된다.
#
#: 베이스로 인정할 최대 깊이(ATR 배수). **UNMEASURED_PRIOR** — 9/4 분포(p90 1.40)의 두 배 여유로
#: 잡은 값이지 forward 로 검증된 값이 아니다. 이보다 깊은 존은 "베이스"가 아니라 다른 구조(전 파동
#: 저점)이므로 채택하지 않고 선언된 stop_source 로 되돌린다(사유 각인).
#: 측정 계약(사전 등록·결과 보고 조정 금지) = 셋업당 청산 20건 이상 축적 시 ``mae`` p10 을 재고,
#: 2-arm(``policy_version`` 코호트 · W2-1 선례)으로 base_low arm vs ATR-only arm 의 net-R 을 비교한다.
BREAKOUT_BASE_MAX_ATR = 3.0
_ENV_BREAKOUT_BASE_MAX_ATR = "BREAKOUT_BASE_MAX_ATR"

#: floor provenance — 왜 이 값이 floor 가 됐나(honest·조용한 폴백 금지).
FLOOR_SOURCE_DECLARED = "stop_source"              # 선언된 stop_source 레벨 그대로
FLOOR_SOURCE_BASE_LOW = "base_low"                 # 베이스 저점 채택(W2-5)
FLOOR_SOURCE_BASE_LOW_ABSENT = "base_low_absent"   # 진입 앵커 아래 존 부재 → 선언값 폴백
FLOOR_SOURCE_BASE_LOW_TOO_DEEP = "base_low_too_deep"  # 깊이 상한 초과 → 선언값 폴백
FLOOR_SOURCE_BASE_LOW_NO_INPUT = "base_low_no_input"  # 앵커/ATR 부재 → 선언값 폴백
#: STR-6(2026-09-15) 눌림 경로 floor provenance — C4 존 하단 vs 셋업 선언 구조 중 **깊은 쪽**.
FLOOR_SOURCE_ZONE_LO = "pullback_zone_lo"              # 존 하단이 더 깊음(또는 선언 구조 부재)
FLOOR_SOURCE_DECLARED_DEEPER = "declared_deeper_than_zone"  # 선언 구조가 더 깊음 → 채택
FLOOR_SOURCE_DECLARED_TOO_DEEP = "declared_too_deep"   # 선언 구조가 깊이 상한 밖 → 존 하단 유지
# 앵커/ATR 부재로 **깊이를 잴 수 없어** 보수적으로 존 하단을 유지. ``declared_too_deep`` 과 다르다 —
# 그건 "재봤더니 너무 깊다"이고 이건 "못 쟀다"다(원칙 D — 미상을 판정으로 강등 금지).
FLOOR_SOURCE_DEPTH_UNMEASURABLE = "declared_depth_unmeasurable"

# resolver 가 값을 못 내 호출부가 지지 레벨로 폴백한 경우(setup 경로)·generic 경로의 지지 하단.
FLOOR_SOURCE_FALLBACK_SUPPORT = "fallback_support"
FLOOR_SOURCE_GENERIC_SUPPORT = "generic_support"

#: 스톱 floor provenance 어휘 전수(후보 계약 화이트리스트가 이 집합을 참조 — 리터럴 이원화 차단).
FLOOR_SOURCES: frozenset[str] = frozenset({
    FLOOR_SOURCE_DECLARED,
    FLOOR_SOURCE_BASE_LOW,
    FLOOR_SOURCE_BASE_LOW_ABSENT,
    FLOOR_SOURCE_BASE_LOW_TOO_DEEP,
    FLOOR_SOURCE_BASE_LOW_NO_INPUT,
    FLOOR_SOURCE_ZONE_LO,
    FLOOR_SOURCE_DECLARED_DEEPER,
    FLOOR_SOURCE_DECLARED_TOO_DEEP,
    FLOOR_SOURCE_DEPTH_UNMEASURABLE,
    FLOOR_SOURCE_FALLBACK_SUPPORT,
    FLOOR_SOURCE_GENERIC_SUPPORT,
})
if FLOOR_SOURCES != SCENARIO_STOP_FLOOR_SOURCES:
    raise RuntimeError(
        "FLOOR_SOURCES must equal candidate_schema.SCENARIO_STOP_FLOOR_SOURCES — provenance 어휘가 "
        "갈리면 스캐너가 쓴 값을 계약이 거부해 후보 파일 전체가 죽는다: "
        f"missing={sorted(SCENARIO_STOP_FLOOR_SOURCES - FLOOR_SOURCES)} "
        f"extra={sorted(FLOOR_SOURCES - SCENARIO_STOP_FLOOR_SOURCES)}"
    )


def breakout_base_max_atr() -> float:
    """베이스 깊이 상한(env ``BREAKOUT_BASE_MAX_ATR`` 오버라이드·비정상 값은 기본값)."""
    raw = os.getenv(_ENV_BREAKOUT_BASE_MAX_ATR)
    if raw is None or str(raw).strip() == "":
        return BREAKOUT_BASE_MAX_ATR
    try:
        v = float(raw)
    except (TypeError, ValueError):
        return BREAKOUT_BASE_MAX_ATR
    return v if (math.isfinite(v) and v > 0.0) else BREAKOUT_BASE_MAX_ATR


def resolve_structure_stop_floor(
    spec: StrategySpec | None,
    key_levels: KeyLevels,
    *,
    entry_anchor: float | None = None,
    daily_atr: float | None = None,
) -> tuple[float | None, str]:
    """이 셋업의 **스톱 floor** 와 그 provenance (W2-5 · 순수·결정론·SSOT).

    반환 = ``(floor|None, source)``. ``source`` ∈ FLOOR_SOURCE_* — 왜 그 값이 됐는지가 항상 남는다.

    규칙(원칙 H 분기표):
      1. ``spec.stop_structure`` 미선언 → 선언된 ``stop_source`` 레벨(기존 거동 byte-identical).
      2. ``base_low`` 선언인데 앵커/ATR 부재 → 선언값 폴백(``base_low_no_input``).
      3. 앵커 아래 멀티TF 지지존 없음 → 선언값 폴백(``base_low_absent``).
      4. 존 하단이 상한(:func:`breakout_base_max_atr` x ATR)보다 깊음 → 선언값 폴백(``base_low_too_deep``).
      5. 그 외 → 존 하단 = 베이스 저점.

    **plan 과 executor 가 같은 입력이면 같은 값**이어야 하므로 ``entry_anchor`` 는 두 경로 모두
    *계획 진입 앵커*(스캐너 산출 ``scenario_entry`` / plan entry)를 넘긴다 — 라이브 체결가를 넘기면
    같은 시나리오가 두 값을 갖는다(W2 감사가 지목한 1:21 괴리의 형상).
    """
    declared = resolve_stop_source_level(spec, key_levels)
    if spec is None or spec.stop_structure != STOP_STRUCTURE_BASE_LOW:
        return declared, FLOOR_SOURCE_DECLARED
    anchor = entry_anchor if _finite_pos_num(entry_anchor) else None
    atr = daily_atr if _finite_pos_num(daily_atr) else None
    if anchor is None or atr is None:
        return declared, FLOOR_SOURCE_BASE_LOW_NO_INPUT
    zone = nearest_support_zone_below(key_levels, price=float(anchor), daily_atr=float(atr))
    if zone is None:
        return declared, FLOOR_SOURCE_BASE_LOW_ABSENT
    base_lo = float(zone[0])
    if not (_finite_pos_num(base_lo) and base_lo < float(anchor)):
        return declared, FLOOR_SOURCE_BASE_LOW_ABSENT
    if (float(anchor) - base_lo) > breakout_base_max_atr() * float(atr):
        return declared, FLOOR_SOURCE_BASE_LOW_TOO_DEEP
    return base_lo, FLOOR_SOURCE_BASE_LOW


def resolve_plan_stop_floor(
    spec: StrategySpec | None,
    key_levels: KeyLevels,
    *,
    entry_anchor: float | None,
    daily_atr: float | None,
    zone_floor: float | None,
) -> tuple[float | None, str]:
    """계획 스톱 floor = C4 눌림 존 하단과 셋업 **선언 구조** 중 **깊은 쪽** (STR-6 · 순수·SSOT).

    **왜 이 함수가 생겼나**(9/15 실측): 눌림 경로는 ``select_pullback_support_zone`` 이 고른 존
    하단(``authoritative_zone_floor``)을 floor 로 썼고, 그 존은 flat ``support`` 를 ±0.125 ATR 로
    패딩한 단일 레벨 존이 **선언된 ``support_zone_lo`` 존보다 hi 가 패딩만큼 높아** 항상 tie-break 을
    이긴다(``max(hi)``). 결과: 셋업이 선언한 구조(지지존 하단 = 눌림 논지가 죽는 자리)가 좌표에서
    빠지고 스톱 거리가 ``support - 0.525 ATR`` 로 고정돼, 1.0 ATR 하한이 **항상** 구속했다 =
    "구조 스톱"이라는 이름의 ATR 스톱(``STRATEGY.md`` §4 가 STR-6 으로 지목한 바로 그 형상).

    처방: **진입 앵커는 그대로 존이 정한다**(2026-07-21 217590 실사고 수리 = 존이 현재가를 걸치면
    즉시 진입 — 그 판단은 앵커 축이고 손절 축이 아니다). 손절 floor 만 둘 중 깊은 쪽을 택한다 —
    선언 구조보다 위에서 손절되면 **논지가 아직 살아 있는데** 털리는 것이고, 깊어지면 1R 예산이
    수량을 줄인다(대표님 "SL 폭이 넓어지면 수량 줄임").

    깊이 상한: 선언 구조가 앵커에서 :func:`breakout_base_max_atr` x ATR 보다 깊으면 채택하지 않고
    존 하단을 유지한다(사유 각인) — 먼 파동 저점을 "이 셋업의 구조"로 쓰면 R 이 무의미해진다.
    앵커/ATR 부재로 상한을 못 재면 **존 하단 유지**(보수 — 상한 없이 깊은 값을 채택하지 않는다).

    반환 ``(floor|None, source)``. ``zone_floor`` None(돌파·리클레임·generic) = 기존
    :func:`resolve_structure_stop_floor` 결과 그대로(거동 불변).
    """
    declared, declared_source = resolve_structure_stop_floor(
        spec, key_levels, entry_anchor=entry_anchor, daily_atr=daily_atr,
    )
    if zone_floor is None or not _finite_pos_num(zone_floor):
        return declared, declared_source
    if declared is None or not _finite_pos_num(declared) or declared >= float(zone_floor):
        return float(zone_floor), FLOOR_SOURCE_ZONE_LO
    if not (_finite_pos_num(entry_anchor) and _finite_pos_num(daily_atr)):
        # 깊이를 못 잰 것이지 "너무 깊다"고 판정한 게 아니다 — 사유를 분리한다(측정 2-arm 오염 차단).
        return float(zone_floor), FLOOR_SOURCE_DEPTH_UNMEASURABLE
    if (float(entry_anchor) - float(declared)) > breakout_base_max_atr() * float(daily_atr):
        return float(zone_floor), FLOOR_SOURCE_DECLARED_TOO_DEEP
    return float(declared), FLOOR_SOURCE_DECLARED_DEEPER


def _finite_pos_num(x: float | None) -> bool:
    if x is None or isinstance(x, bool) or not isinstance(x, (int, float)):
        return False
    v = float(x)
    return math.isfinite(v) and v > 0.0


def _validate_playbook_template_horizon() -> None:
    """W2-3 import-time 드리프트 가드: **playbook 행** 템플릿의 ``style_hint`` == 셋업 지평.

    playbook → 템플릿 매핑(``_PLAYBOOK_TEMPLATE``)과 playbook → 전략(``STRATEGY_REGISTRY``)은 서로
    다른 손편집 테이블이라, 한쪽만 바꾸면 지평이 어긋난 조합(예: 스윙 셋업에 단타 가족)이 조용히
    태어난다. 두 테이블이 어긋나는 순간 boot fail-loud 로 잡는다(SCREENER 행 오버라이드는 이 가드
    밖이고, STR-3 단타 폐기 후 전 행이 SWING 이라 현재 어긋남은 0 이다)."""
    for pb in sorted(PLAYBOOKS):
        tmpl = resolve_scenario_template(primary_playbook=pb)
        horizon = resolve_horizon(pb)
        if tmpl.style_hint is not None and horizon is not None and tmpl.style_hint != horizon:
            raise RuntimeError(
                f"scenario template horizon drift: playbook={pb!r} template={tmpl.template_id!r} "
                f"style_hint={tmpl.style_hint!r} but strategy horizon={horizon!r}"
            )


_validate_playbook_template_horizon()


# ── STR-6(2026-09-15) 플레이북 좌표 규칙 테이블 ──────────────────────────────────────────────────
# 병: "이 셋업의 손절·목표는 어느 구조에서 나오나"가 4곳에 흩어져 있었다 — stop 레벨은
# ``StrategySpec``, 버퍼·하한은 이 모듈 상수, target 정책은 ``scenario_template`` + situation
# 오버라이드 dict, 무효화 어휘는 또 레지스트리. 그래서 ①지도·데스크가 "플레이북별 좌표 규칙"을
# 한 곳에서 읽을 수 없었고 ②새 셋업이 구조 스톱 없이 들어와도(= 좌표가 ATR 배수 1개로 퇴화) 아무도
# 안 막았다. 아래 투영은 **새 권위를 만들지 않는다** — 기존 SSOT 들을 그대로 읽어 플레이북 1행으로
# 합치고, 그 위에 전수 완전성을 import-time 으로 강제한다.
@dataclass(frozen=True)
class PlaybookCoordinateRule:
    """플레이북 1개의 좌표 규칙 1행(순수 투영·trade-inert). 값의 출처는 필드별 주석 참조."""

    playbook: str
    strategy_id: str
    archetype: str                      # breakout/reclaim/pullback (진입 앵커 기하)
    situation: str                      # SITUATIONS (목표·게이트 성격)
    horizon: str | None                 # strategy_spec.resolve_horizon (SWING · 미등록 None)
    #: 진입 앵커 소스 체인(첫 유한 레벨이 진입가) — ``StrategySpec.trigger_chain``.
    entry_anchor_sources: tuple[str, ...]
    #: 선언된 구조 스톱 레벨 필드명(``KeyLevels`` 속성) — ``StrategySpec.stop_source``.
    stop_source: str | None
    #: ``stop_source`` 가 자기 트리거 레벨일 때의 대체 구조 — ``StrategySpec.stop_structure``.
    stop_structure: str | None
    #: 구조 floor 아래로 빼는 버퍼(ATR 배수) — ``_K_STOP_ATR`` = risk_sizer.DEFAULT_STOP_BUFFER_ATR.
    stop_buffer_atr: float
    #: 스톱거리 ATR **하한**(widen-only). 구조가 이보다 얕으면 ATR 이 이긴다(구조 대체가 아니라 하한).
    stop_min_atr: float
    #: 대체 구조로 인정할 최대 깊이(ATR 배수). 없으면 None(대체 구조 미선언).
    stop_structure_max_atr: float | None
    #: 목표 정책 — ``resolve_target_policy`` (situation override → 템플릿 → 지평 강등) 결과.
    target_policy: str
    #: gross RR 결격 floor(미달 = 큐 미적재).
    rr_floor: float
    #: 이 셋업의 무효화 어휘 — ``StrategySpec.invalidation``.
    invalidation: tuple[str, ...]
    #: 템플릿 id·가족(전투 양식) 및 추격 상한 override(None = watcher 글로벌).
    template_id: str
    template_family: str
    chase_cap_pct: float | None
    #: 구조 스톱 기준선이 진입 앵커와 **분리**됐는가. False = 좌표가 ATR 배수 1개로 퇴화하는 형상.
    stop_anchor_separated: bool


def playbook_coordinate_rules() -> dict[str, PlaybookCoordinateRule]:
    """playbook → 좌표 규칙 1행 (기존 SSOT 투영·재선언 0).

    ``breakout_base_max_atr()`` 는 env 를 읽으므로 **호출 시점**에 재평가한다(모듈 상수로 동결하면
    env 오버라이드가 표에만 반영되지 않아 표와 실제 좌표가 갈린다).
    """
    rules: dict[str, PlaybookCoordinateRule] = {}
    for pb in sorted(PLAYBOOKS):
        spec = resolve_strategy(pb)
        if spec is None:  # 레지스트리 커버 가드(_BY_PLAYBOOK == PLAYBOOKS)가 이미 막지만 방어.
            continue
        tmpl = resolve_scenario_template(primary_playbook=pb)
        horizon = resolve_horizon(spec=spec)
        anchored = (
            spec.stop_source is not None
            and spec.stop_source in {
                src.rsplit(".", 1)[-1] for src in spec.trigger_chain
            }
        )
        rules[pb] = PlaybookCoordinateRule(
            playbook=pb,
            strategy_id=spec.strategy_id,
            archetype=spec.archetype.lower(),
            situation=spec.situation,
            horizon=horizon,
            entry_anchor_sources=spec.trigger_chain,
            stop_source=spec.stop_source,
            stop_structure=spec.stop_structure,
            stop_buffer_atr=_K_STOP_ATR,
            stop_min_atr=_K_STOP_MIN_ATR,
            stop_structure_max_atr=(
                breakout_base_max_atr() if spec.stop_structure is not None else None
            ),
            target_policy=resolve_target_policy(tmpl, spec.situation, horizon=horizon),
            rr_floor=_RR_FLOOR,
            invalidation=spec.invalidation,
            template_id=tmpl.template_id,
            template_family=tmpl.family,
            chase_cap_pct=tmpl.chase_cap_pct,
            stop_anchor_separated=(spec.stop_source is not None
                                   and (not anchored or spec.stop_structure is not None)),
        )
    return rules


#: 무효화 어휘 중 **구조·레벨 이탈**을 표현하는 토큰(= "이 자리가 깨지면 논지 사망"). 셋업마다 어느
#: 레벨을 보는지는 다르지만(구조존/트리거/VWAP), 하나는 반드시 있어야 한다 — 전부 없으면 그 셋업은
#: 가격 구조로는 죽지 않고 거래량·섹터 같은 2차 신호로만 죽는다.
_STRUCTURAL_INVALIDATION_TOKENS = frozenset({
    "structure_break_intraday", "trigger_level_break_intraday", "vwap_loss_intraday",
    "support_break_intraday",
})


def _validate_swing_coordinate_completeness() -> None:
    """STR-6 import-time 완전성 가드 — **스윙 셋업**의 좌표가 구조에서 나오는가.

    ``STRATEGY.md`` §3-2b 가 유지하는 행(= ``resolve_horizon`` 이 SWING 인 셋업)마다 다음을 강제한다:

      ① ``stop_source`` 선언(없으면 tier-ATR 배수 단독 = 구조 소거)
      ② 구조 기준선이 **진입 앵커와 분리**(``stop_source`` 가 자기 트리거 레벨이면 ``stop_structure``
         필수) — 겹치면 하류 min-floor 가 항상 구속해 "구조 스톱"이 실질 ATR 스톱이 된다
      ③ 목표 정책이 어휘 안
      ④ 무효화 어휘에 구조·레벨 이탈 토큰 1개 이상

    STR-3(2026-09-15) 단타 4행 삭제 후 출하 레지스트리의 전 셋업이 SWING 지평이므로 이 가드는
    **전 playbook 을 덮는다**(스코프 = PLAYBOOKS ∩ SWING = PLAYBOOKS). 미등록 playbook(horizon=None)은
    ``_BY_PLAYBOOK == PLAYBOOKS`` 가드가 먼저 막는다.
    """
    failures: list[str] = []
    for pb, rule in sorted(playbook_coordinate_rules().items()):
        if rule.horizon != "SWING":
            continue
        if rule.stop_source is None:
            failures.append(f"{pb}: no stop_source (tier-ATR only)")
        elif not rule.stop_anchor_separated:
            failures.append(
                f"{pb}: stop_source {rule.stop_source!r} is its own entry anchor "
                f"(trigger_chain={rule.entry_anchor_sources}) and no stop_structure is declared"
            )
        if rule.target_policy not in TARGET_POLICIES:
            failures.append(f"{pb}: unknown target_policy {rule.target_policy!r}")
        if not (set(rule.invalidation) & _STRUCTURAL_INVALIDATION_TOKENS):
            failures.append(
                f"{pb}: invalidation {rule.invalidation} has no structural-break token "
                f"(one of {sorted(_STRUCTURAL_INVALIDATION_TOKENS)})"
            )
    if failures:
        raise RuntimeError(
            "STR-6 swing coordinate completeness violated: " + " | ".join(failures)
        )


_validate_swing_coordinate_completeness()


@dataclass(frozen=True)
class TradePlan:
    """동결된 진입 계획(진입 앵커·구조 스톱·목표·R:R·근거). 전부 trade-inert·honest-None.

    단일 진입 앵커 계획만 운반한다. 사다리(TranchePlan)는 build_ladder_plan/build_retest_ladder_plan
    이 별도로 조립하고(트레이더/shadow 소비), 후보 시점 사다리 좌표는 CandidateItem.ladder_leg{1,2}
    (S0D S2)가 운반한다 — TradePlan 에 legs 를 얹지 않는다(소비자 0 = 과추상화 금지·원칙 D).
    """

    entry_anchor: float | None
    plan_stop: float | None
    target: float | None
    rr: float | None
    basis: str | None
    # STR-6: 이 계획의 스톱 floor 가 **어디서 왔나**(∈ FLOOR_SOURCES·floor None 이면 None). 계획과
    # 집행이 같은 값을 쓰는지, '선언 구조'와 '존 하단' 중 무엇이 스톱을 정했는지를 원장에서 읽는
    # 측정 2-arm 키다. 구 코드는 이 값을 지역변수(_floor_source)로 버렸다.
    stop_floor_source: str | None = None
    # S3 SL4·D3-6(2026-07-11): 좌표 미산출 사유(honest-None). entry/stop/target 중 None 이 있으면 왜
    # None 인지 스탬프(∈ candidate_schema.SCENARIO_GAP_REASONS). 전부 산출되면 None. "빈칸 무설명" 제거
    # 하되 좌표는 날조하지 않는다. default None = 기존 구성 지점 하위호환(6번째 필드 옵셔널).
    gap_reason: str | None = None


def _coord_gap_reason(
    entry: float | None, stop: float | None, target: float | None
) -> str | None:
    """진입가가 산출된 뒤 stop/target 좌표 부재 사유(SCENARIO_GAP_REASONS). entry None 은 여기서
    판정하지 않는다(entry 미산출 사유는 호출부가 분기별로 스탬프). 우선순위: 스톱 부재 > 신고가 트레일
    (스톱이 R 분모라 더 치명적). 전부 산출 → None."""
    if entry is None:
        return None
    if stop is None:
        return "no_stop_level"
    if target is None:
        return "trail_mode"  # 진입·스톱 산출·위 저항 부재(신고가) = 목표 honest-None
    return None


def _first_finite(*vals: float | None) -> float | None:
    for v in vals:
        if v is not None and v == v and v not in (float("inf"), float("-inf")) and v > 0:
            return v
    return None


def _read_kl_source(source: str, kl: KeyLevels) -> float | None:
    """진입 소스명(watcher 어휘)을 KeyLevels 속성으로 읽는다. 'key_levels.vwap'→kl.vwap, 그 외는
    동명 속성(orb_high/resistance/prior_high/support/premarket_low). snapshot.* 소스는 호출 전 제외됨."""
    name = source.removeprefix("key_levels.")
    return _first_finite(getattr(kl, name, None))


def resolve_scenario_trigger(
    primary_playbook: str | None, flat_kl: KeyLevels, paired_kl: KeyLevels | None
) -> tuple[float | None, str | None, float | None]:
    """진입 앵커를 트레이더 watcher(_resolve_trigger + _support_zone_override)와 **동일하게** 도출
    (Codex MAJOR-1). 반환=(entry, archetype, support_floor). 프로세스 경계라 watcher를 import 못 해
    로직을 미러하고 드리프트 가드 테스트로 일관성을 강제한다.

    ① 소스 체인 per-source로 paired(playbook_levels[primary]) > flat 우선(watcher.py:172, M1 audit).
    ② PULLBACK이고 FLAT support 앵커가 지지 zone 안이면(zone_lo<=trigger<=zone_hi) 앵커를 zone_hi로,
       stop floor를 zone_lo로 전환(watcher._pullback zone override). 그 외엔 단일선 verbatim.
    snapshot.* 라이브 소스는 _SCENARIO_GEOMETRY에서 이미 제외(스캐너는 시세 없음)."""
    geo = _SCENARIO_GEOMETRY.get(primary_playbook or "")
    if geo is None:
        return None, None, None
    archetype, sources = geo
    trigger: float | None = None
    ref_source = "none"
    ref_levels = flat_kl
    for src in sources:
        if paired_kl is not None:
            lvl = _read_kl_source(src, paired_kl)
            if lvl is not None:
                trigger, ref_source = lvl, f"paired.{src}"
                ref_levels = paired_kl
                break
        lvl = _read_kl_source(src, flat_kl)
        if lvl is not None:
            trigger, ref_source = lvl, src
            break
    if trigger is None:
        return None, archetype, None
    # PULLBACK zone override: trigger 를 제공한 같은 레벨 네임스페이스(flat/paired)의 support zone이
    # 권위다. paired support 를 택하고 flat zone 을 보거나 단일선을 그대로 쓰면 setup별 좌표가 갈라진다.
    if archetype == "pullback" and ref_source.removeprefix("paired.") == "support":
        lo = _first_finite(ref_levels.support_zone_lo)
        hi = _first_finite(ref_levels.support_zone_hi)
        if lo is not None and hi is not None and lo <= trigger <= hi:
            return hi, archetype, lo  # 앵커=zone_hi, stop floor=zone_lo
    return trigger, archetype, None


def _target_eps(daily_atr: float | None) -> float:
    """진입앵커 자기참조 배제 마진 = _K_TARGET_MIN_DIST_ATR x ATR(ATR 부재/비유한 → 0·strict-above)."""
    return (
        _K_TARGET_MIN_DIST_ATR * daily_atr
        if daily_atr is not None and math.isfinite(daily_atr) and daily_atr > 0
        else 0.0
    )


def _finalize_target(
    target: float, entry: float, hard_ceiling: float | None
) -> float | None:
    """목표 후보 → hard_ceiling(KR ±30%) 클램프 + 호가 정렬(보수 down). entry 이하면 honest None."""
    if hard_ceiling is not None and target > hard_ceiling:
        target = hard_ceiling  # 상한가 위 목표는 도달 불가(날조 차단)
    target = float(round_to_kr_tick(target, "down"))  # 호가 정렬(보수적 — 도달 가능 목표)
    return target if target > entry else None


def _scenario_target(kl: KeyLevels, entry: float, daily_atr: float | None) -> float | None:
    """1차 목표가 = 멀티TF 레벨 맵(L-6)에서 entry x (1+eps) **위** 최근접 존의 하단(보수).

    T-1 재설계(감사 축3): 이전엔 archetype 별 고정 저항 소스(돌파=resistance_zone_hi/supply/prior_high,
    눌림=resistance/*_zone_lo)에서 "entry 초과 최솟값"을 골랐다 — 돌파 진입앵커 == 저항이라 target 이
    entry 바로 위에서 잡혀 19/24 가 rr<1 또는 None 이었다(소스 충돌). 이제 전 소스(주봉 저항·VA·매물대·
    measured-move·피보 확장·이평·전고 등)를 build_level_map 으로 confluence 병합한 뒤, **진입앵커 자기
    참조를 배제**(zone.lo > entry + eps·eps = _K_TARGET_MIN_DIST_ATR x ATR)한 최근접 존의 lo 를 목표로.
    archetype 분기 없음(단일 경로 — 진입앵커만 archetype 이 결정하고 목표는 맵이 결정).

    위에 아무 존도 없음 = **트레일 모드**(신고가·저항 부재의 정직 표현) → None(결함 아님·docstring 명시).
    hard_ceiling(limit_up_price·KR ±30%) 위 목표는 도달 불가 → 클램프. 호가 정렬(보수적 down).
    ATR 부재/비유한 → eps 0(자기참조만 strict-above 로 배제)."""
    lmap = build_level_map(kl, price=entry, daily_atr=daily_atr if daily_atr is not None else 0.0)
    floor = entry + _target_eps(daily_atr)
    # entry+eps 위 존들의 lo(보수 — 존 하단 도달로 목표 성립). zones 는 strength 정렬이라 lo 로 재선별.
    above = [z.lo for z in lmap.zones if z.lo > floor]
    if not above:
        return None  # 트레일 모드(위에 저항 없음 = 신고가 — honest None)
    return _finalize_target(min(above), entry, lmap.hard_ceiling)


def _recent_leg_height(kl: KeyLevels) -> float | None:
    """measured-move 캡용 recent-leg(최근 스윙 lo→hi 1-leg) 높이. **전용 measured-move-leg primitive 는
    스키마에 없어**(pattern_target 은 이미 투영된 목표), 계약 승인대로 최근 스윙 lo→hi 로 정의한다:
    lo = intraday_swing_low(진입 TF 최근 confirmed swing-low) 우선·부재 시 prior_low, hi = prior_high.
    finite>0·hi>lo 만 유효(honest None). 완료봉 유래(look-ahead-safe)."""
    lo = _first_finite(
        getattr(kl, "intraday_swing_low", None), getattr(kl, "prior_low", None)
    )
    hi = _first_finite(getattr(kl, "prior_high", None))
    if lo is None or hi is None or hi <= lo:
        return None
    return hi - lo


def _measured_move_capped_target(
    kl: KeyLevels, entry: float, daily_atr: float | None
) -> float | None:
    """impulse 목표 = measured-move 투영(recent-leg 높이x3)과 nearest 구조존 중 **보수(가까운 쪽)**.

    투영 = entry + recent-legx3(전체 swing height 금지 = RR 착시 차단·크립토 04 §16.2). 이 투영이 있으면
    ①위 구조 존이 없을 때(신고가·open air)는 순수 트레일(None) 대신 이 measured-move 목표를 주고 ②위
    구조 존이 있으면 그 nearest 존과 min(가까운 쪽) = 먼 저항으로 RR 부풀리지 않게 캡한다. recent-leg 부재
    (측정 불능) → nearest-only(honest·기존 최근접 저항). 둘 다 부재 → None(트레일 모드 동형).
    ※ pattern_target 은 이미 build_level_map 존에 수집돼 nearest 에 반영되므로 여기서 별도 소비하지 않는다
    (이중 계상 = dead 분기 회피). hard_ceiling 클램프·호가 정렬은 공통(_finalize_target)."""
    lmap = build_level_map(kl, price=entry, daily_atr=daily_atr if daily_atr is not None else 0.0)
    floor = entry + _target_eps(daily_atr)
    above = [z.lo for z in lmap.zones if z.lo > floor]
    nearest = min(above) if above else None
    leg = _recent_leg_height(kl)
    proj = entry + _MEASURED_MOVE_LEG_MULT * leg if leg is not None else None  # recent-legx3 투영
    cands = [c for c in (proj, nearest) if c is not None and c > entry]
    if not cands:
        return None
    return _finalize_target(min(cands), entry, lmap.hard_ceiling)  # 보수 = 가까운 쪽


def _opposite_band_target(
    kl: KeyLevels, entry: float, daily_atr: float | None
) -> float | None:
    """mean_revert 목표 = 진입 지지존 반대편 **저항 계열** 존(레인지 상단)의 하단(보수). level_map zones
    중 entry 위 저항 계열(_RESISTANCE_SOURCES) 존 최근접 lo. 저항 계열 존 부재 시 nearest 임의 존으로
    폴백(honest — 반대 밴드가 구조적으로 잡히지 않으면 최근접 저항 근사). entry 위 존 전무 → None(트레일)."""
    lmap = build_level_map(kl, price=entry, daily_atr=daily_atr if daily_atr is not None else 0.0)
    floor = entry + _target_eps(daily_atr)
    above = [z for z in lmap.zones if z.lo > floor]
    if not above:
        return None  # 위에 존 전무 = 반대 밴드 부재(honest None)
    resist = [z.lo for z in above if any(s in _RESISTANCE_SOURCES for s in z.sources)]
    raw = min(resist) if resist else min(z.lo for z in above)  # 저항 계열 우선·부재 시 nearest 폴백
    return _finalize_target(raw, entry, lmap.hard_ceiling)


def _resolve_scenario_target(
    kl: KeyLevels, entry: float, daily_atr: float | None, target_policy: str
) -> float | None:
    """target_policy 별 1차 목표가 분기(원칙 H 단일표). trail=None·measured_move_capped·opposite_band=
    situation 신규 정책·그 외(nearest_resistance/session_close)=기존 최근접 저항 존(byte-identical)."""
    if target_policy == TARGET_TRAIL:
        return None  # 고정 TP 미산출(돌파 open upside·트레일)
    if target_policy == TARGET_MEASURED_MOVE_CAPPED:
        return _measured_move_capped_target(kl, entry, daily_atr)
    if target_policy == TARGET_OPPOSITE_BAND:
        return _opposite_band_target(kl, entry, daily_atr)
    return _scenario_target(kl, entry, daily_atr)  # nearest_resistance / session_close


def _finish_plan(
    kl: KeyLevels,
    entry: float,
    floor: float | None,
    daily_atr: float | None,
    basis: str,
    *,
    target_policy: str = TARGET_NEAREST,
    min_stop_atr: float = _K_STOP_MIN_ATR,
    floor_source: str | None = None,
) -> TradePlan:
    """진입 앵커·스톱 floor 가 확정된 뒤 stop/target/rr 을 계산해 TradePlan 을 완성(순수·honest-None).

    setup 경로(build_trade_plan)와 generic 경로(structure_generic)가 **동일** stop 산식을 공유한다
    (이원화 방지·원칙 D). 스톱 = floor - _K_STOP_ATR x ATR(P0-3 min-floor·round-down·저가주
    degenerate 가드). ``min_stop_atr`` = min-floor 하한 배수(전 셋업 _K_STOP_MIN_ATR=1.0 — STR-3 단타
    폐기로 style split 삭제).

    **ST2/W2-S1 target_policy** (_resolve_scenario_target 단일표):
    - ``nearest_resistance``: 멀티TF 최근접 저항(기존 _scenario_target).
    - ``trail``: 고정 목표가 없음(open upside 돌파 — nearest-TP RR 왜곡 제거). target=None·
      gap trail_mode. EntryGateProfile.open_upside 와 정합.
    - ``measured_move_capped`` (impulse): measured-move 투영(recent-legx3 캡)·nearest 보수.
    - ``opposite_band`` (mean_revert): 반대 밴드(레인지 상단 저항존).
    rr = (target-entry)/(entry-stop), round-to-0.0 은 honest None."""
    stop: float | None = None
    if floor is not None and daily_atr is not None and math.isfinite(daily_atr) and daily_atr > 0:
        raw_stop = floor - _K_STOP_ATR * daily_atr
        # P0-3 min-floor(risk_sizer structure 경로 미러): 최소거리 = min_stop_atr*ATR 보장(과타이트
        # whipsaw 방지). 배경(safety-audit S2·2026-07-15): 돌파류는 진입앵커 == stop_source(둘 다
        # resistance)라 floor==entry 가 되는데, 그때 하한이 없으면 스캐너가 0.4ATR 초타이트 stop 을
        # 표시하고 실행기(risk_sizer min-floor)와 파리티가 깨진다.
        # **W2-5(2026-09-05): 조건 없이 전 입력에 적용한다.** 종전 `if floor <= entry` 가드는
        # floor > entry 인 입력을 면제했는데, 그 케이스는 드문 병리가 아니라 **호가 격자 라운딩의
        # 정상 산물**이다 — 진입 앵커는 ``round_to_kr_tick(nearest)`` 로 격자에 맞춰지고 stop_source
        # 레벨은 원값이라 floor 가 앵커보다 반 틱 위로 올라선다. 9/4 KR 실측(``data/observe/candidates/
        # KR_{PREMARKET,INTRADAY}_2026-09-04.json`` · 대체구조 선언 셋업 264건): **76건(28.8%)이 이
        # 형상**이었고 그 계획 스톱 거리는 0.32~0.99 ATR(p10 0.40)로 하한 미만이었다. 하한은 **넓히기만**
        # 하므로 정상 입력(floor <= entry)의 값은 byte-identical 이다.
        # W2-7(2026-09-06): 하한 규칙 자체는 시장·셋업 무관이라 공용 커널이 소유한다
        # (``stockbot.shared.quant.setup_geometry.apply_stop_atr_floor`` — US ``build_us_scenario``·
        # 사이저와 **한 구현**). 연산 순서까지 동일해 값은 byte-identical 이다.
        raw_stop = apply_stop_atr_floor(
            entry=entry, stop=raw_stop, atr=daily_atr, min_stop_atr=min_stop_atr,
        ).stop
        # 저가주+큰 ATR 이면 후보가 <=0 — round_to_kr_tick 는 양수만 받으므로 사전 가드(honest None,
        # 한 후보의 degenerate 가 파일 전체 write 를 죽이지 않게 — S01 Q0 에서 노출된 잠재 결함).
        if raw_stop > 0.0:
            stop_candidate = float(round_to_kr_tick(raw_stop, "down"))
            if 0.0 < stop_candidate < entry:
                stop = stop_candidate

    # ST2/W2-S1: target_policy 별 분기(trail=None·measured_move·opposite_band·nearest).
    target = _resolve_scenario_target(kl, entry, daily_atr, target_policy)

    rr: float | None = None
    if stop is not None and target is not None and entry > stop and target > entry:
        rr = round((target - entry) / (entry - stop), 2)
        # 실전 사고(2026-07-06 16:10 measurement 스캔 사망): 미세 RR(<0.005)이 round 로 0.0 이 되면
        # candidate_schema _opt_pos_number(positive finite)가 파일 전체 write 를 죽인다. degenerate
        # 기하 = honest None — 위 raw_stop<=0 가드와 동일 계급(한 후보가 파일 전체를 못 죽인다).
        if rr <= 0.0:
            rr = None

    # W2-S2(2026-07-17): gross RR geometry 결격 강등. stop·target 이 전부 산출돼 rr 이 나왔는데 gross
    # RR < _RR_FLOOR(=1.0)이면 좌표는 그대로 두되 gap_reason=rr_below_floor 로 결격 스탬프한다 —
    # ``scenario_matcher(2026-10-14 삭제)`` 가 이 사유로 그 가설을 REJECTED(honest-skip)로 둔다. trail(target None → rr None)은
    # rr is None 이라 자연 면제(판정 자체 불성립). measured_move_capped/opposite_band/nearest 는 판정
    # 대상. style 임계는 하류 risk 소관(위 _RR_FLOOR 경계 lock 주석 참조).
    gap_reason = _coord_gap_reason(entry, stop, target)
    if gap_reason is None and rr is not None and rr < _RR_FLOOR:
        gap_reason = "rr_below_floor"
    return TradePlan(
        entry, stop, target, rr, basis,
        # floor 가 스톱을 만들지 못했으면 provenance 도 없다(값 없는 사유를 싣지 않는다).
        stop_floor_source=floor_source if stop is not None else None,
        gap_reason=gap_reason,
    )


def build_trade_plan(
    primary_playbook: str | None,
    kl: KeyLevels,
    paired_kl: KeyLevels | None = None,
    daily_atr: float | None = None,
    *,
    price: float | None = None,
    spec: StrategySpec | None = None,
    prefer_stop_source: bool = False,
    scan_strategy: str | None = None,
    preserve_entry_anchor: bool = False,
) -> TradePlan:
    """진입 전 매매 계획(진입 앵커·구조 스톱·목표·R:R·근거)을 후보 레벨 + daily ATR로 결정론 도출.

    진입 geometry는 watcher와 동일 resolver(resolve_scenario_trigger: paired 우선·zone override)라
    '계획 진입가 == 트레이더가 노릴 진입가'. trade-inert·look-ahead-safe(레벨=ranker 산출·ATR=완료봉)·
    honest-None(레벨/ATR 부재·degenerate는 날조 대신 None).

    스톱 = 지지 하단 - _K_STOP_ATR x ATR(스캐너 경로 verbatim). ``prefer_stop_source=True`` (트레이더
    경로)면 D0 구조 스톱(spec.stop_source → key_levels 레벨)이 존재할 때 그 값을 floor 로 우선 사용하고,
    없으면 스캐너와 동일 폴백.

    ``price`` (S0D S3 + SL4 D3-6, generic 탈종속·상위 N 시나리오 보장): 셋업-독립 generic 지지-눌림
    시나리오를 산출한다 — 멀티TF 레벨 맵(build_level_map)의 price 아래 최근접 지지 존 상단(hi)을 진입
    앵커, 그 하단(lo)을 스톱 floor 로. basis=``structure_generic``. **두 경로가 generic 을 탄다**: ①archetype
    없는 후보(playbook None·미등록) ②archetype 있으나 진입 레벨 부재 후보(SL4 — 종전 전 None 이었으나 상위
    N 빈칸 해소를 위해 강등 산출). archetype+진입 레벨이 정상인 후보는 generic 을 타지 않는다(setup 경로
    scenario_* byte-identical — override 규칙 S2 불변). **price=None(기본)이면 generic 산출 값은 전 None**
    (기존 값 byte-identical — gap_reason 만 additive). generic 경로도 stop/target/rr 은 setup 경로와 **동일
    _finish_plan** 산식(이원화 0). 좌표 미산출 시 gap_reason(SCENARIO_GAP_REASONS)을 정직 스탬프(honest-None).

    ``preserve_entry_anchor=True``는 장중 scenario rescue 전용이다. 이미 영속된 entry를 바꾸지 않고 fresh
    swing으로 stop만 복구해야 하므로 C4 최근접-zone 재선택을 끈다. 일반 scan/watcher 경로는 기본 False다.
    """
    entry_raw, archetype, support_floor = resolve_scenario_trigger(primary_playbook, kl, paired_kl)
    if archetype is None:
        # 케이스①: playbook(archetype) 자체가 없음(playbook None·미등록) → generic 지지-눌림(price 주어졌
        # 으면 산출·아니면 honest-None + gap_reason). price 는 스캐너 경로에서 항상 bar.close(완료봉·look-
        # ahead-safe) 이므로 상위 N 후보 대부분 generic 산출. 값은 기존과 byte-identical(gap_reason 만 추가).
        return _build_generic_plan(kl, price, daily_atr)
    if entry_raw is None:
        # 케이스②(SL4·D3-6): archetype 있으나 진입 레벨 부재. 종전엔 전 None 이었으나(상위 N 시나리오 빈칸),
        # 이제 generic 지지-눌림으로 강등 산출한다(상위 N 보장 — 산출 가능하면 산출·불가하면 gap_reason).
        # generic 도 지지 존 부재면 honest-None + "no_entry_level"(진입 레벨도 generic 지지도 없음이 루트).
        # basis=structure_generic 이 강등을 정직 표기(breakout basis 로 위장 안 함). 스캐너 경로 유일 소비
        # (트레이더 경로 prefer_stop_source 는 라이브 호출부 0) — price=None 이면 값 byte-identical(전 None).
        return _build_generic_plan(
            kl, price, daily_atr,
            price_none_reason="no_entry_level", no_zone_reason="no_entry_level",
        )
    authoritative_zone_floor: float | None = None
    if (
        not preserve_entry_anchor
        and archetype == "pullback"
        and price is not None
        and math.isfinite(price)
        and price > 0
        and daily_atr is not None
        and math.isfinite(daily_atr)
        and daily_atr > 0
    ):
        selected_zone = select_pullback_support_zone(
            kl,
            paired_kl,
            price=price,
            daily_atr=daily_atr if daily_atr is not None else 0.0,
        )
        if selected_zone is not None:
            # owner 2026-07-21 설계①: 존이 현재가를 걸치면(zone_entry_price) 존 상단 대기 대신 즉시(현재가)
            # 진입 — 217590 실사고(support -0.8% 존이 ATR 병합으로 현재가를 걸쳐 "at"이 되자 below-only
            # 필터가 이를 버리고 -72% 단일선 존을 채택해 entry_unreachable 로 시나리오가 통째로 소멸).
            entry_raw = zone_entry_price(selected_zone.hi, price=price)
            support_floor = selected_zone.lo
            authoritative_zone_floor = selected_zone.lo
    entry = float(round_to_kr_tick(entry_raw, "nearest"))
    # 통합검수 F-2(2026-07-06·latent): entry_raw<0.5 면 nearest 라운딩이 0.0 — stop/target 은
    # post-round 양수 가드가 기존재하나 entry 는 무가드였다(scenario_entry positive-finite 스키마와
    # 충돌 = 16:10 사고 동일 기전). 실가격 유래 레벨로는 도달 불가(KRX 최소 호가 1원)·방어심층.
    if entry <= 0.0:
        return TradePlan(None, None, None, None, None, gap_reason="degenerate_entry")
    basis = _ARCHETYPE_BASIS[archetype]

    _spec = spec if spec is not None else (
        resolve_strategy(primary_playbook) if primary_playbook else None
    )
    # ST1/ST5: scan_strategy(SCREENER 우선) + playbook → 템플릿(목표·stale 임계 오버라이드).
    tmpl = resolve_scenario_template(
        scan_strategy=scan_strategy, primary_playbook=primary_playbook,
    )
    # ST4: 돌파 계열만 — 현재가가 진입 레벨보다 임계 초과로 위면 "이미 달린 뒤 깊은 대기" 가짜 시나리오
    # → 좌표 전 None + stale_breakout(큐 미적재·표시 honest). 눌림/리클레임은 price>entry 가 정상 대기.
    # 임계 = 스윙 10% prior · ST5 template stale_pct_swing 오버라이드.
    # price 부재 → 판정 skip(fail-open).
    if (
        archetype == "breakout"
        and price is not None
        and is_stale_breakout(price, entry, template=tmpl)
    ):
        return TradePlan(
            None, None, None, None, None, gap_reason=GAP_STALE_BREAKOUT,
        )
    # SH-3.1a(ST4 의 자매): 아래-대기 진입 앵커가 도달성 지평(ATR x TTL 세션) 밖 = "폭락 대기" 가짜
    # 시나리오(011070: 현재가 592k·support 앵커 340k) → 좌표 전 None + entry_unreachable(큐 미적재·
    # 워치리스트 라우팅). archetype 분기 없음 — 조건은 기하(entry<price·깊이)뿐이며 돌파 계열은 위
    # stale 게이트(5~10%)가 항상 먼저 걸려 실질 눌림/리클레임/지지 대기 전용. price/ATR 부재 → skip.
    if _entry_unreachable(price, entry, daily_atr):
        return TradePlan(
            None, None, None, None, None, gap_reason=GAP_ENTRY_UNREACHABLE,
        )

    # 손절 = 전략별 구조 floor(resolve_structure_stop_floor: stop_structure 대체 구조 → stop_source)
    # - K x ATR. 전략마다 시나리오가 달라야 한다(owner 2026-07-15
    # "고정 SL 통일 금지"): 돌파=resistance 재이탈·눌림=support_zone_lo 를 spec 이 선언하고
    # resolve_stop_source_level 이 candidate.key_levels 에서 뽑는다 — **스캐너 표시 시나리오 stop 도
    # 실행(order_loop/observe_loop resolve_stop_source_level)과 동일 소스**로 정렬(표시-실행 §3-J
    # 이원화 해소). spec 부재/stop_source 부재만 support 폴백.
    # W2-5: 셋업이 대체 구조(base_low)를 선언했으면 그 값 — 아니면 선언된 stop_source.
    # STR-6: 눌림 C4 존이 선택됐으면 그 존 하단과 선언 구조 중 **깊은 쪽**(진입 앵커는 존이 소유·
    # 손절 축만 깊은 쪽). 앵커는 **계획 진입 앵커**(entry) — executor 도 같은 앵커를 넘겨 parity 유지.
    floor, floor_source = resolve_plan_stop_floor(
        _spec, kl, entry_anchor=entry, daily_atr=daily_atr,
        zone_floor=authoritative_zone_floor,
    )
    if floor is None:
        floor = support_floor if support_floor is not None else _first_finite(
            kl.support_zone_lo, kl.support
        )
        floor_source = FLOOR_SOURCE_FALLBACK_SUPPORT if floor is not None else None
    # ST2/W2-S1: effective target_policy = situation override(impulse/mean_revert/trend_continuation)
    # 아니면 template.target_policy. situation 은 _spec 에서 해석
    # (미등록/부재 → None → 템플릿 유지 byte-identical).
    situation = _spec.situation if _spec is not None else None
    # W2-3: 지평 1축(표시·계약). 템플릿 style_hint 는 권위가 아니다.
    horizon = resolve_horizon(spec=_spec)
    return _finish_plan(
        kl, entry, floor, daily_atr, basis,
        target_policy=resolve_target_policy(tmpl, situation, horizon=horizon),
        min_stop_atr=_K_STOP_MIN_ATR,
        floor_source=floor_source,
    )


def _entry_unreachable(
    price: float | None, entry: float, daily_atr: float | None
) -> bool:
    """아래-대기 진입(entry < price)이 도달성 지평 밖인가 (SH-3.1a — stale_breakout 자매 게이트).

    지평 = min(REACH_ATR_PER_SESSION x daily_atr x TTL 거래일, REACH_MAX_FRACTION_OF_PRICE x price) —
    ATR 항은 종목 변동성 적응(스윙 5거래일 = scenario_queue TTL 미러), 가격 상한 항은
    급등주 ATR 부풀림(당일 실측 14~21%) 하에서도 "도달하면 논지가 파괴되는 깊이"를 차단하는 보수 상한.
    ATR 부재·비유한·<=0 → ATR 항 생략(가격 상한만 적용). price 부재 → False(판정 skip·fail-open).
    entry >= price(돌파 대기)는 이 게이트 무관(그쪽은 is_stale_breakout 소관)."""
    if price is None or not math.isfinite(price) or price <= 0.0:
        return False
    gap = price - entry
    if gap <= 0.0:
        return False
    horizon = REACH_MAX_FRACTION_OF_PRICE * price
    if daily_atr is not None and math.isfinite(daily_atr) and daily_atr > 0.0:
        horizon = min(
            horizon, REACH_ATR_PER_SESSION * daily_atr * REACH_SESSIONS_SWING
        )
    return gap > horizon


def _build_generic_plan(
    kl: KeyLevels,
    price: float | None,
    daily_atr: float | None,
    *,
    price_none_reason: str = "no_setup_no_price",
    no_zone_reason: str = "no_support_zone",
) -> TradePlan:
    """셋업-독립 generic 지지-눌림 시나리오(S0D S3·SL4·honest-None). 두 진입점이 공유한다:
    ① playbook(archetype) 없는 후보(기본 사유), ② archetype 있으나 진입 레벨 부재 후보(build_trade_plan 이
    두 사유 모두 "no_entry_level" 로 라우팅·SL4 상위 N 보장 — 진입 레벨도 generic 지지도 없음이 루트 사유).

    price 유효 시 nearest_support_zone_below(멀티TF 레벨 맵) 로 price 아래 최근접 지지 존 (lo, hi) 을 뽑아
    진입 앵커=hi(지지 상단 리테스트)·스톱 floor=lo 로 _finish_plan 산식(setup 경로와 동일)을 태운다. 지지
    존 부재·degenerate → 전 None(honest·좌표 날조 0) + gap_reason 스탬프. basis=structure_generic.

    gap_reason(SL4·D3-6): entry 미산출 시 사유를 정직 스탬프 — price 미제공 → ``price_none_reason``, 지지
    존 부재 → ``no_zone_reason``, degenerate → "degenerate_entry". entry 산출되면 _finish_plan 이
    stop/target 좌표 사유(no_stop_level/trail_mode)를 스탬프.

    price=None 이면 전 시나리오 None(기존 값 byte-identical — 값은 불변, gap_reason 만 additive).
    daily_atr None 은 nearest_support_zone_below/_scenario_target 에 0.0 으로 전달(build_level_map tol 0
    = 정확 동가만 병합)."""
    if price is None:
        return TradePlan(None, None, None, None, None, gap_reason=price_none_reason)
    atr_for_map = daily_atr if daily_atr is not None else 0.0
    zone = nearest_support_zone_below(kl, price=price, daily_atr=atr_for_map, include_at=True)
    if zone is None:  # price 아래/걸침 지지 존 부재 → generic 미산출(honest)
        return TradePlan(None, None, None, None, None, gap_reason=no_zone_reason)
    lo, hi = zone
    # owner 2026-07-21 설계①: 존이 현재가를 걸치면 즉시(현재가) 진입(zone_entry_price) — pullback 셋업
    # 경로와 동일 규칙(이원화 0, C4/C5 SSOT 공유).
    entry = float(round_to_kr_tick(zone_entry_price(hi, price=price), "nearest"))
    if entry <= 0.0:
        return TradePlan(None, None, None, None, None, gap_reason="degenerate_entry")
    # SH-3.1a: 최근접 지지 존이 도달성 지평 밖(예: 039030 capture 317k → 최근접 존 142k = -55%)이면
    # "폭락 대기" 좌표를 만들지 않는다(honest-None). generic 은 셋업 미상 → 스윙 지평 적용.
    if _entry_unreachable(price, entry, daily_atr):
        return TradePlan(None, None, None, None, None, gap_reason=GAP_ENTRY_UNREACHABLE)
    return _finish_plan(
        kl, entry, lo, daily_atr, "structure_generic",
        floor_source=FLOOR_SOURCE_GENERIC_SUPPORT if lo is not None else None,
    )


# ── S0D 동적 사다리 leg 배치 (구조-앵커 + ATR 폴백 + 되돌림 통계 캘리브레이션) ──────────────────────
# owner: 사다리 leg 좌표를 픽스로 박지 말고 종목마다 구조·변동성 조건부로 동적 판단(feedback-pro-trader-
# dynamic-20260707). 이 순수 배치 함수가 그 좌표를 산출하고, 조립 함수(build_ladder_plan/build_retest_
# ladder_plan)가 placement 로 opt-in 소비한다. 불변식(가격 strict 내림차순·수량 비증가·plan_stop<모든
# leg·1R 캡)은 여전히 build_tranche_plan 이 최종 재검증(placement 를 강제 통과시키지 않음).
#
# k1/k2 = anchor 아래 ATR 폴백 배수(구조 레벨 부재/과심 시 leg 좌표의 하한). k1<k2 로 leg1(얕은 되돌림)
# 이 leg2 보다 위. 값은 이론 prior 이며 shadow forward 로 보정(원칙 G·하드코딩 단정 아님).
_LADDER_K1_ATR = 0.5    # leg1 ATR 폴백 배수 【이론 prior — Alvarez B급·미재검. 얕은 되돌림 선호(Grimes 정성)】
_LADDER_K2_ATR = 1.0    # leg2 ATR 폴백 배수 【미검증 prior】
# C4a(owner 승인 2026-07-12·3rd tranche): leg3 깊이 상한 배수 — leg3 는 **구조-only**(3번째 구조 레벨이
# 실재하고 anchor-k3xATR 이내일 때만 채택·ATR 단독 폴백 없음 = 구조 근거 없는 깊은 rung 좌표 날조 금지,
# 원칙 A). 0.5/1.0/1.5 등차 진행 【이론 prior — shadow forward 보정】.
_LADDER_K3_ATR = 1.5
# owner 2026-07-21 설계⑤: leg1-leg2 간격이 너무 좁으면(구조가 촘촘히 붙어있어 두 좌표가 사실상 같은
# 가격대) 2-leg 분할은 각 leg 를 얇게 쪼갠 채 같은 값에 겹쳐 거는 것과 다름없다 — 이럴 땐 2차를
# 생략하고 1차가 전체 리스크 예산을 받는다(owner: "A 로 가고 1차 비중 키워"). 임계는 ATR 비율(변동성
# 적응) — 가장 얕은 leg1 ATR 폴백 배수(k1=0.5)의 절반: 이보다 좁으면 leg2 가 leg1 의 ATR 폴백 오차
# 범위 안이라 별개 진입가로서 의미가 없다고 본다 【이론 prior — shadow forward 로 보정, 원칙 G】.
# build_ladder_plan/build_retest_ladder_plan 이 최종(placement 유무 무관) leg1-leg2 간격에 이 임계를
# 적용해 미달 시 사다리 자체를 None 으로 불성립시킨다 — 호출부(consider_plan_entry/order_loop)의 단일
# 진입 폴백(consider_entry/rt.sizer.size_long)은 risk_per_trade_pct 전액을 그대로 쓰므로(사다리처럼
# 50/50 분할하지 않음 — 코드 추적 확인 완료) 1차가 자동으로 예산 전체를 받는다.
_LADDER_MIN_GAP_ATR = 0.25  # LADDER_MIN_GAP_ATR — leg1-leg2 최소 간격(ATR 배수). 미달 시 2차 생략(단일 leg1 전액).
# 임펄스가 있으면 leg2 를 중앙 되돌림 대(median) 지향으로 더 깊게 당긴다(하향 클램프만).
_LADDER_RETRACE_MID = 0.59  # 중앙 되돌림 비율 【실증 — Bulkowski n=1,956·중앙 되돌림 59%】
# 대기 취소가(invalidation) = swing_hi - frac x (swing_hi - swing_lo). 임펄스 67% 초과 되돌림 = 셋업 무효.
_LADDER_RETRACE_INVALID = 0.67  # 【실증 — Bulkowski 67% 스톱 = 2/3 생존·62% 피보를 이 용도로 명시 기각】

# ── W2-S4(2026-07-17) 자본 2층: situation 별 사다리 leg 분배 prior + split_reason ──────────────────────
# 크립토 04_scenario Goal §6.2 정수 — 상황유형이 leg1:leg2 분배를 정하고 왜 그 비율인지 split_reason 을
# 기록한다. 이 표는 **상대 frac 만** 공급하고, 최종 qty·1R 총예산·notional cap·레버는 risk 층 단독
# (build_tranche_plan 최종 게이트가 불변 재검증) — frac 은 예산 내 분배로만 소비된다. 값 = 전부 이론
# prior(shadow forward 로 보정·원칙 G, 하드코딩 단정 아님·env SITUATION_LEG_SPLIT 로 오버라이드 튜닝).
#
# ⚠️ anti-martingale red-line(비증가 qty·architecture.md 포지션 규칙 4 "손실 중 물타기 금지")이 최종
# 게이트다: leg2_frac > leg1_frac 인 prior(pullback_ladder 45:55 = 깊은 leg 를 더 실음 = 물타기)는
# resolve_leg_split 이 leg2 를 leg1 로 clamp 하고 split_reason 에 원 prior + clamp 를 기록한다(제약이
# prior 를 이긴다 — 리스크 정책은 결정하지 않고 red-line 제약만 집행). 따라서 반환 frac 은 항상
# leg2<=leg1(비증가)이고 build_tranche_plan 게이트는 절대 martingale weights 를 받지 않는다.
_SITUATION_LEG_SPLIT: dict[str, tuple[float, float]] = {
    SITUATION_BREAKOUT_RETEST: (55.0, 45.0),      # 돌파 리테스트 = 1차(얕은 리테스트) 우선
    SITUATION_PULLBACK_LADDER: (45.0, 55.0),      # 눌림 사다리 prior(깊은 leg 선호) — anti-martingale clamp 대상
    SITUATION_IMPULSE: (90.0, 10.0),              # 임펄스 추격 = 1차 집중(추격 진입은 즉발 위주)
    SITUATION_TREND_CONTINUATION: (60.0, 40.0),   # 추세 지속 러너 = 1차 우선
    SITUATION_MEAN_REVERT: (50.0, 50.0),          # 평균회귀 = 균등
    SITUATION_SWEEP_RECLAIM: (50.0, 50.0),        # sweep 리클레임 = 균등
    SITUATION_BOUNCE_RETEST: (50.0, 50.0),        # 레벨 반등 리테스트 = 균등
    SITUATION_GAP_FILL: (50.0, 50.0),             # 갭 채움/지속 = 균등
}
# situation 부재/prior 미정의 → 균등 분배(현행 파리티 유지). 조립 함수는 이 사유일 때 caller 전달
# weights(TRANCHE_SPLIT)를 그대로 쓴다 = byte-identical.
SPLIT_DEFAULT_EVEN = "default_even"


def has_minimum_leg_gap(
    leg1: float,
    leg2: float,
    atr: float | None,
    *,
    min_gap_atr: float = _LADDER_MIN_GAP_ATR,
) -> bool:
    """Whether two entry legs are distinct enough to justify split risk capital.

    This is the shared volatility-scaled rule used by scan hypotheses and executable
    ladder builders.  Missing/invalid ATR is honest-``False``: without a volatility
    scale the system cannot claim that two nearby prices are independent entries.
    """
    return bool(
        math.isfinite(leg1)
        and math.isfinite(leg2)
        and atr is not None
        and math.isfinite(atr)
        and atr > 0.0
        and math.isfinite(min_gap_atr)
        and min_gap_atr >= 0.0
        and leg1 > leg2 > 0.0
        and leg1 - leg2 >= min_gap_atr * atr
    )


def resolve_leg_split(
    situation: str | None,
    *,
    overrides: Mapping[str, tuple[float, float]] | None = None,
) -> tuple[float, float, str]:
    """situation → (leg1_frac, leg2_frac, split_reason) 를 단일 precedence 로 결정(순수·honest).

    prior 표(``_SITUATION_LEG_SPLIT`` 또는 ``overrides``=env)에서 situation 별 leg1:leg2 상대 비율을
    뽑는다. situation 부재/미등록/prior 손상(비유한·≤0) → 균등 (0.5, 0.5, ``SPLIT_DEFAULT_EVEN``) =
    현행 파리티. anti-martingale red-line(위 표 주석): leg2_frac > leg1_frac(물타기) prior 는 leg2 를
    leg1 로 하향 clamp 하고 split_reason 에 원 prior + ``anti_martingale_clamped`` 를 기록한다. 반환
    frac 은 항상 leg2<=leg1(비증가) — build_tranche_plan 게이트가 절대 martingale weights 를 받지 않는다."""
    table = overrides if overrides is not None else _SITUATION_LEG_SPLIT
    prior = table.get(situation or "")
    if prior is None:
        return 0.5, 0.5, SPLIT_DEFAULT_EVEN
    l1, l2 = float(prior[0]), float(prior[1])
    if not (math.isfinite(l1) and math.isfinite(l2) and l1 > 0.0 and l2 > 0.0):
        return 0.5, 0.5, SPLIT_DEFAULT_EVEN  # 손상 prior → 균등 폴백(honest·날조 0)
    raw = f"situation={situation} prior {l1:g}:{l2:g}"
    if l2 > l1:  # martingale prior → anti-martingale clamp(leg2<=leg1)
        return l1, l1, f"{raw} anti_martingale_clamped"
    return l1, l2, raw


def parse_situation_leg_split(
    raw: str | None,
) -> dict[str, tuple[float, float]] | None:
    """env ``SITUATION_LEG_SPLIT`` (JSON ``{"impulse":[90,10],...}``) → situation 오버라이드 표. None/빈값
    → None(모듈 기본표 ``_SITUATION_LEG_SPLIT`` 사용). ``parse_tranche_split`` 동형 fail-loud: JSON 파싱
    실패·키가 SITUATIONS 밖·값이 (w1,w2) 2개 양수 아님 → ValueError(env 오타가 조용히 삼켜지지 않게).
    비증가 여부는 검증하지 않는다 — resolve_leg_split 이 martingale prior 를 clamp 처리하기 때문(정책층 튜닝
    자유·red-line 은 하류 집행). 상대 frac 만 유효하므로 합=1 강제 없음(build_tranche_plan 이 base 로 정규화)."""
    if raw is None or not str(raw).strip():
        return None
    try:
        parsed = json.loads(str(raw))
    except (ValueError, TypeError) as exc:
        raise ValueError(f"SITUATION_LEG_SPLIT must be JSON object, got {raw!r}") from exc
    if not isinstance(parsed, dict):
        raise ValueError(f"SITUATION_LEG_SPLIT must be a JSON object, got {raw!r}")
    out: dict[str, tuple[float, float]] = {}
    for key, val in parsed.items():
        if key not in SITUATIONS:
            raise ValueError(f"SITUATION_LEG_SPLIT unknown situation {key!r}")
        if not (isinstance(val, (list, tuple)) and len(val) == 2):
            raise ValueError(f"SITUATION_LEG_SPLIT[{key!r}] must be [w1, w2], got {val!r}")
        try:
            w1, w2 = float(val[0]), float(val[1])
        except (ValueError, TypeError) as exc:
            raise ValueError(
                f"SITUATION_LEG_SPLIT[{key!r}] weights must be numbers, got {val!r}"
            ) from exc
        if not (math.isfinite(w1) and math.isfinite(w2) and w1 > 0.0 and w2 > 0.0):
            raise ValueError(f"SITUATION_LEG_SPLIT[{key!r}] weights must be finite > 0, got {val!r}")
        out[key] = (w1, w2)
    return out or None


@dataclass(frozen=True)
class LadderPlacement:
    """동적으로 배치된 2-leg 사다리 좌표(순수·trade-inert·honest). leg1 > leg2 > invalidation(있으면).

    소스 라벨(provenance): leg{1,2}_source ∈ {"structure","atr","retrace_band"} = 각 leg 가 구조 레벨/
    ATR 폴백/되돌림 밴드 중 무엇으로 확정됐는지(shadow 가 소스별 예측력 측정). ttl_hint_sec = 시간
    만료 힌트(단타=세션 내·스윙=10~30일 【Bulkowski throwback 30일】) — **집행은 이 스코프 밖**, 소비자
    (후속 배선)가 소비하는 힌트만 운반. invalidation_price = 대기 취소가(임펄스 있을 때만·없으면 None)."""

    leg1: float
    leg2: float
    invalidation_price: float | None
    ttl_hint_sec: int | None
    leg1_source: str
    leg2_source: str
    # C4a(2026-07-12): 3차 leg — 구조-only(3번째 구조 레벨 실재 ∧ anchor-k3xATR 이내 ∧ 순서/invalidation
    # 정합일 때만·아니면 None=2-leg). additive 기본값 = 기존 생성자·소비자 무변경(하위호환).
    leg3: float | None = None
    leg3_source: str | None = None
    # W2-S4(2026-07-17) 자본 2층: situation 별 leg 분배 prior(leg1:leg2 상대 frac·비증가 clamp 완료) +
    # 기록 사유. 조립 함수(build_ladder_plan 계열)가 split_reason != default_even 일 때 균등 대신 이 frac 을
    # build_tranche_plan weights 로 소비한다(단 1R 예산·anti-martingale·notional cap 최종 게이트는
    # build_tranche_plan 이 불변 재검증 — frac 은 예산 내 분배만). default(situation 부재)=균등 0.5/0.5 +
    # "default_even" → 조립 함수가 caller 전달 weights 그대로(현행 파리티·byte-identical). additive 기본값 =
    # 기존 생성자(테스트 팩토리 등)·소비자 무변경(하위호환).
    leg1_frac: float = 0.5
    leg2_frac: float = 0.5
    split_reason: str = SPLIT_DEFAULT_EVEN


# ── enter2 / leg2 단일 resolver (W2-S3 · finding A-1: intake·ladder 이원 산출 통합, §7-8③) ──────────
# leg2(2차 진입 / 사다리 깊은 leg) 소스 provenance 라벨. 두 산출 경로 — scenario_matcher(2026-10-14 삭제)._legs
# (match-set leg2)·place_dynamic_ladder(shadow/trader 사다리) — 가 이 단일 순수 resolver 를
# 공유해 데이터-소스 이원화(§7-8③ data-source fork)를 제거한다: precedence 를 한 곳에서 명문화한다.
# 라벨 어휘는 LadderPlacement.leg{1,2}_source 와 동일(드리프트 0).
LEG2_SRC_STRUCTURE = "structure"        # anchor 아래 구조 레벨(우선)
LEG2_SRC_RETRACE_BAND = "retrace_band"  # 임펄스 중앙 되돌림(0.59)으로 base 를 더 깊게(deepening cap)
LEG2_SRC_RANGE_FRAC = "range_frac"      # (stop, entry1) 유효 range 동적 분할(intake 폴백)
LEG2_SRC_ATR = "atr"                    # anchor - k2*ATR 폴백(place 폴백)


def resolve_leg2(
    *,
    structure: float | None,
    atr_floor: float | None = None,
    retrace_band: float | None = None,
    range_frac_px: float | None = None,
    lower: float | None = None,
    upper: float | None = None,
) -> tuple[float, str] | None:
    """leg2 좌표 + 채택 소스를 단일 precedence 로 결정(순수·honest-None·§7-8③ data-source fork 해소).

    precedence(**구조 > retrace_band > range_frac > ATR**):
      base = 구조 레벨(유효·shallow) > ATR 폴백(``atr_floor``) > range_frac 폴백(``range_frac_px``).
      그 위에 ``retrace_band``(임펄스 중앙 되돌림)가 base 보다 **깊으면**(strict-below) base 를 하향
      클램프한다(deepening cap — place_dynamic_ladder 의 기존 '중앙 되돌림으로 더 깊게' 거동 보존).
      구조는 ``atr_floor`` 가 주어졌을 때만 shallow-gate 한다(구조가 ATR floor 보다 깊으면 ATR 폴백 채택
      = 얕은 쪽 선호). ``atr_floor`` 부재(intake 경로)면 구조가 유효하면 무조건 base.

    ``lower``/``upper`` (intake 유효 range 가드): 주어지면 구조·range_frac 후보를 ``lower < v < upper``
    로 per-candidate 게이트한다(구조가 range 밖이면 range_frac 로 강등·honest-None). place 는 bounds
    미주입 — leg1>leg2>0·invalidation 최종 게이트를 호출부가 소유한다(byte-identical). ``atr_floor`` 는
    raw 유한값(부호 무관)으로 취급해 <=0 도 그대로 반환한다(place 의 ``leg1>leg2>0`` 최종 게이트가 걸러
    현행 거동 유지).

    두 호출부의 소스 집합이 겹치지 않아(intake = structure + range_frac · place = structure + atr +
    retrace_band) precedence 의 비-공존 항 순서는 결과에 영향이 없다 — **어느 경로도 값이 바뀌지 않는다
    (파리티 유지)**. 반환 = (leg2, source) 또는 None(후보 전무)."""
    def _bounded(v: float) -> bool:
        return (lower is None or lower < v) and (upper is None or v < upper)

    s = _first_finite(structure)          # 구조 후보(유한>0)
    if s is not None and not _bounded(s):
        s = None
    rf = _first_finite(range_frac_px)     # range_frac 후보(유한>0)
    if rf is not None and not _bounded(rf):
        rf = None
    # atr_floor = raw 유한값(부호 무관) — place 는 leg1>leg2>0 로 <=0 을 최종 게이트(byte-identical).
    af = atr_floor if (atr_floor is not None and math.isfinite(atr_floor)) else None

    if s is not None and (af is None or s >= af):
        base, src = s, LEG2_SRC_STRUCTURE
    elif af is not None:
        base, src = af, LEG2_SRC_ATR
    elif rf is not None:
        base, src = rf, LEG2_SRC_RANGE_FRAC
    else:
        return None
    # retrace_band deepening cap: base 보다 깊을 때만 하향(위로 끌어올리지 않음).
    if retrace_band is not None and math.isfinite(retrace_band) and retrace_band < base:
        base, src = retrace_band, LEG2_SRC_RETRACE_BAND
    return base, src


def place_dynamic_ladder(
    *,
    anchor: float | None,
    structures_below: Sequence[float],
    atr: float | None,
    impulse: tuple[float, float] | None = None,
    ttl_hint_sec: int | None = None,
    k1: float = _LADDER_K1_ATR,
    k2: float = _LADDER_K2_ATR,
    k3: float = _LADDER_K3_ATR,
    retrace_mid: float = _LADDER_RETRACE_MID,
    retrace_invalid_frac: float = _LADDER_RETRACE_INVALID,
    situation: str | None = None,
    leg_split: Mapping[str, tuple[float, float]] | None = None,
    min_gap_atr: float = _LADDER_MIN_GAP_ATR,
) -> LadderPlacement | None:
    """anchor 아래 2-leg 사다리 좌표를 종목별 구조·변동성 조건부로 배치(순수·honest-None).

    leg1 = max(anchor 아래 최근접 구조 레벨, anchor - k1 x ATR) — 구조 우선·얕은 되돌림 선호.
    leg2 = max(anchor 아래 2번째 구조 레벨, anchor - k2 x ATR), 임펄스 있으면 중앙 되돌림가로 하향 클램프.
    invalidation = swing_hi - retrace_invalid_frac x (swing_hi - swing_lo) (임펄스 있을 때만·없으면 None).

    honest-None(날조 금지·원칙 A): anchor/ATR 비유한·<=0 → None. 구조 0개 **AND** 임펄스 None(배치 근거
    전무) → None. 순서(leg1 > leg2 > invalidation) 불성립 → None(사다리 불성립·불변식은 build_tranche_plan
    이 최종 게이트). ``min_gap_atr``(owner 2026-07-21 설계⑤) 미달(leg1-leg2 < min_gap_atr x ATR)도 None
    — 간격이 이 정도로 좁으면 2차는 1차의 복제일 뿐이라 사다리를 불성립시켜 호출부가 단일 진입(전체
    리스크 예산)으로 폴백하게 한다. tick 정렬은 하지 않는다 — 정렬은 **좌표를 확정하는 호출부**가
    소유한다(``build_ladder_plan`` 계열 · match-set = ``scenario_matcher(2026-10-14 삭제)._legs``). ⚠️ 여기서 정렬하면
    위 ``has_minimum_leg_gap`` 판정 입력이 바뀌어 사다리 성립 여부가 달라진다(= 기하 변경)이라 정렬을
    이 층으로 올리지 않는다. W2-6 (2026-09-06): 스캔 경로는 조립 함수를 거치지 않고 이 raw 좌표를 후보
    파일에 그대로 각인했으므로(``candidate_writer``), 그 좌표를 **시나리오 좌표로 확정하던**
    후보→시나리오 변환이 정렬 소유자였다(2026-10-14 삭제).

    rvol 은 시그니처에서 제외한다(2026-07-07 결정): 이번 순수 기하 슬라이스에서 rvol→leg 좌표 조정의
    이론적 근거(어떤 rvol 이면 leg 를 얼마나)가 조사에서 확정되지 않았다 — dead 파라미터를 남기지 않는다
    (원칙 D). rvol 조건부 배치는 이론 확정 후 후속 슬라이스에서 파라미터로 추가한다.

    ``situation`` / ``leg_split`` (W2-S4 자본 2층·opt-in): situation 별 leg 분배 prior(resolve_leg_split)
    를 leg{1,2}_frac·split_reason 으로 stamp 한다(좌표는 무변경 — 분배는 조립 함수가 qty 로 소비). None
    (기본)이면 균등 0.5/0.5 + ``default_even`` = 현행 파리티(byte-identical). ``leg_split`` = env 오버라이드
    표(parse_situation_leg_split). anti-martingale clamp·1R 최종 게이트는 resolve_leg_split·build_tranche_plan
    소관(여기선 stamp 만)."""
    leg1_frac, leg2_frac, split_reason = resolve_leg_split(situation, overrides=leg_split)
    a = _first_finite(anchor)
    if a is None:
        return None
    if atr is None or not math.isfinite(atr) or atr <= 0.0:
        return None

    # anchor 아래 구조 레벨만 채택(finite>0·< anchor)·내림차순(최근접부터). anchor 이상/비유한 필터.
    below = sorted(
        (
            float(s)
            for s in structures_below
            if _first_finite(s) is not None and float(s) < a
        ),
        reverse=True,
    )
    if not below and impulse is None:
        return None  # 배치 근거 전무 — ATR 만으로 임의 leg 날조 금지

    # ── leg1: 최근접 구조 vs ATR 폴백(max = 얕은 쪽 선호) ─────────────────────────────────────
    atr_floor1 = a - k1 * atr
    struct1 = below[0] if below else None
    if struct1 is not None and struct1 >= atr_floor1:
        leg1, leg1_source = struct1, "structure"
    else:
        leg1, leg1_source = atr_floor1, "atr"

    # ── 임펄스 되돌림 밴드·대기 취소가 선(先)계산 — leg2 deepening cap 입력(resolve_leg2). ──────────
    retrace_band: float | None = None
    invalidation: float | None = None
    if impulse is not None:
        swing_hi, swing_lo = impulse
        if (
            _first_finite(swing_hi) is not None
            and _first_finite(swing_lo) is not None
            and swing_hi > swing_lo
        ):
            span = swing_hi - swing_lo
            # 중앙 되돌림가(median) — leg2 를 더 깊게 하향(위로 끌어올리지 않음·deepening cap).
            retrace_band = swing_hi - retrace_mid * span
            invalidation = swing_hi - retrace_invalid_frac * span

    # ── leg2: 단일 resolver(구조 > retrace_band > ATR·§7-8③ A-1). range_frac 은 intake 전용(place 부재).
    # bounds 미주입 — base=max(struct,atr)+retrace deepening 을 resolve_leg2 가 재현(byte-identical);
    # <=0·순서는 아래 leg1>leg2>0·invalidation 최종 게이트가 소유(현행 거동 보존).
    atr_floor2 = a - k2 * atr
    struct2 = below[1] if len(below) >= 2 else None
    resolved2 = resolve_leg2(
        structure=struct2, atr_floor=atr_floor2, retrace_band=retrace_band,
    )
    if resolved2 is None:  # atr_floor2 는 항상 유한이라 실무상 미도달(방어적 honest-None).
        return None
    leg2, leg2_source = resolved2

    # ── 순서 기계 보장: leg1 > leg2 > invalidation > 0 아니면 None(사다리 불성립·honest) ─────────
    if not (leg1 > leg2 > 0.0):
        return None
    if invalidation is not None and not (0.0 < invalidation < leg2):
        return None  # 대기 취소가가 leg2 이상 = 즉시 무효 = 셋업 불성립
    # owner 2026-07-21 설계⑤: leg1-leg2 간격이 min_gap_atr x ATR 미달이면 2차가 1차의 복제일 뿐 —
    # 사다리 자체를 불성립시켜 호출부가 단일 진입(전체 예산)으로 폴백하게 한다.
    if not has_minimum_leg_gap(leg1, leg2, atr, min_gap_atr=min_gap_atr):
        return None

    # ── leg3 (C4a·구조-only): 3번째 구조 레벨이 실재하고 ①깊이 상한(anchor - k3xATR) 이내 ②leg2 보다
    # 아래(strict) ③invalidation 과 비충돌(invalidation 은 leg3 보다도 아래여야 — Bulkowski 실증 축이
    # 이론-prior rung 보다 우선이라 충돌 시 leg3 를 버린다·2-leg 폴백)일 때만. ATR 단독 폴백 없음
    # (구조 근거 없는 깊은 물타기 좌표 날조 금지 — leg1/leg2 와 달리 deepest rung 은 구조 필수).
    leg3: float | None = None
    leg3_source: str | None = None
    struct3 = below[2] if len(below) >= 3 else None
    if struct3 is not None:
        atr_floor3 = a - k3 * atr
        if struct3 >= atr_floor3 and leg2 > struct3 > 0.0 and (
            invalidation is None or invalidation < struct3
        ):
            leg3, leg3_source = struct3, "structure"

    return LadderPlacement(
        leg1=leg1,
        leg2=leg2,
        invalidation_price=invalidation,
        ttl_hint_sec=ttl_hint_sec,
        leg1_source=leg1_source,
        leg2_source=leg2_source,
        leg3=leg3,
        leg3_source=leg3_source,
        leg1_frac=leg1_frac,
        leg2_frac=leg2_frac,
        split_reason=split_reason,
    )


def _three_leg_weights(weights: tuple[float, ...] | None) -> tuple[float, ...] | None:
    """2-leg 배분 weights 를 3-leg 로 확장(C4a 단일 지점). None(균등)은 None 그대로. len==2 면 마지막
    값을 복제해 (w1, w2, w2) — 비율 비증가(anti-martingale) 보존·env 신설 없이 기존 TRANCHE_SPLIT prior
    승계(50/50 → 균등 1/3, build_tranche_plan 이 base 스칼라로 정규화하므로 절대값 무의미·비율만 유효).
    len==3 이미 제공이면 그대로(장래 3-leg 전용 배분 주입 허용). 그 외 길이는 build_tranche_plan 의
    len(weights)!=n 가드가 honest-None 처리(여기서 조용히 고치지 않음)."""
    if weights is None or len(weights) == 3:
        return weights
    if len(weights) == 2:
        return (weights[0], weights[1], weights[1])
    return weights


def _try_three_leg_plan(
    *,
    plan_id: str,
    symbol: str,
    leg1: float,
    leg2: float,
    placement: LadderPlacement,
    daily_atr: float,
    structure_buffer_atr: float,
    total_risk_budget_krw: float,
    account_equity: float,
    created_at_utc: str,
    weights: tuple[float, ...] | None,
    max_position_pct: float,
    avg_daily_turnover_krw: float | None,
    max_participation_pct: float,
) -> TranchePlan | None:
    """C4a: placement.leg3(구조-only)가 있을 때 3-leg 계획을 시도(두 조립 함수 공유 — 이원화 0).

    plan_stop = leg3 - buffer x ATR(스톱은 항상 **최심 leg** 아래 — 2-leg 의 leg2-buffer 규약 일반화).
    None 반환 = 3-leg 불성립 → 호출부는 2-leg(스톱 = leg2-buffer)로 폴백한다. 불성립 사유:
      ① leg3 tick 정렬 후 leg2 와 붕괴(strict 내림 위반) ② plan_stop 비양수 ③ build_tranche_plan
      거절/tail drop(<1주 → 3번째 rung 미자금). ③에서 2-leg 폴백으로 다시 짓는 이유: 미자금 leg3 기준
      깊은 스톱을 2-leg 에 남기면 "예산 없는 rung 이 스톱만 깊게 만드는" 부정직 계획이 된다 — 스톱은
      실제 자금 배정된 최심 rung 아래여야 한다."""
    if placement.leg3 is None:
        return None
    leg3 = float(round_to_kr_tick(placement.leg3, "down"))
    if not (leg2 > leg3 > 0.0):
        return None  # tick 붕괴/역전 — 3-leg 불성립
    plan_stop3 = leg3 - structure_buffer_atr * daily_atr
    if not (0.0 < plan_stop3 < leg3):
        return None
    plan = build_tranche_plan(
        plan_id=plan_id,
        symbol=symbol,
        ladder_prices=(leg1, leg2, leg3),
        plan_stop=plan_stop3,
        total_risk_budget_krw=total_risk_budget_krw,
        account_equity=account_equity,
        created_at_utc=created_at_utc,
        max_position_pct=max_position_pct,
        weights=_three_leg_weights(weights),
        first_is_immediate=False,  # 사다리 leg 전부 resting PULLBACK_LIMIT(2-leg 조립과 동일 규약)
        # 참여율 상한: 3-leg 총 notional 기준. 상한이 leg 을 지우면 None → 호출부 2-leg 폴백.
        avg_daily_turnover_krw=avg_daily_turnover_krw,
        max_participation_pct=max_participation_pct,
    )
    # tail drop(<1주)으로 3-leg 가 못 서면 None → 호출부 2-leg 폴백(스톱 재도출). 정확히 3 leg 일 때만 채택.
    if plan is None or len(plan.legs) != 3:
        return None
    return plan


def _weights_from_split(
    placement: LadderPlacement | None, fallback: tuple[float, ...] | None,
) -> tuple[float, ...] | None:
    """W2-S4 자본 2층: placement 이 situation 분배 prior 를 실으면(split_reason != default_even)
    (leg1_frac, leg2_frac) 를 build_tranche_plan weights 로 채택, 아니면 ``fallback``(caller 전달
    TRANCHE_SPLIT) 유지(현행 파리티·byte-identical). frac 은 resolve_leg_split 이 이미 비증가 clamp 했으므로
    anti-martingale 게이트 위반 불가. 3-leg 는 호출부(_try_three_leg_plan)의 _three_leg_weights 가 이
    2-tuple 의 leg2 frac 을 leg3 로 승계(비증가 보존). ``fallback`` 이 None(caller 균등 의도)이어도 situation
    prior 가 있으면 prior 우선(2층 배분이 발동)."""
    if placement is None or placement.split_reason == SPLIT_DEFAULT_EVEN:
        return fallback
    return (placement.leg1_frac, placement.leg2_frac)


def build_ladder_plan(
    *,
    plan_id: str,
    symbol: str,
    zone_hi: float | None,
    zone_lo: float | None,
    daily_atr: float | None,
    structure_buffer_atr: float,
    total_risk_budget_krw: float,
    account_equity: float,
    created_at_utc: str,
    weights: tuple[float, ...] | None,
    max_position_pct: float = 20.0,
    placement: LadderPlacement | None = None,
    min_gap_atr: float = _LADDER_MIN_GAP_ATR,
    avg_daily_turnover_krw: float | None = None,
    max_participation_pct: float = DEFAULT_MAX_PARTICIPATION_PCT,
) -> TranchePlan | None:
    """눌림 2-leg 사다리(D3·shadow)를 L1 에서 조립. legs = [1차 zone_hi(anchor·resting PULLBACK_LIMIT),
    2차 zone_lo(PULLBACK_LIMIT)]·qty 배분 = ``weights``(TRANCHE_SPLIT 50/50·비증가)·plan_stop =
    zone_lo - ``structure_buffer_atr`` x ATR(D0 와 동일 버퍼). TranchePlan 조립·불변식(내림차순·
    비증가·plan_stop<모든 leg·1R budget·notional cap)은 기존 ``build_tranche_plan`` 에 위임(기계 강제
    재사용). zone/ATR 부재·degenerate(zone_hi<=zone_lo·plan_stop<=0)·자금 부족 → None(honest·날조 0).

    ``placement`` (opt-in, S0D 동적 배치): 제공 시 leg 좌표를 ``placement.leg{1,2}`` 로 대체하고
    plan_stop 을 그 leg2 아래(buffer x ATR)로 재도출한다(고정 zone_hi/zone_lo 좌표 대신 종목별 동적
    배치). **None(기본)이면 현행 좌표 그대로**(byte-identical — 실배선 전 안전). 불변식은 어느 경로든
    ``build_tranche_plan`` 이 최종 재검증(placement 를 강제 통과시키지 않는다).
    ``placement.leg3`` (C4a·구조-only) 존재 시 3-leg 를 시도한다 — 성립하면 plan_stop 은 leg3 아래
    (buffer x ATR)로 내려가고, 불성립(tick 붕괴·3번째 rung 미자금)이면 2-leg 로 폴백(스톱 = leg2 기준
    재도출·leg3 None 경로는 byte-동형). 상세 = ``_try_three_leg_plan``.

    ``min_gap_atr``(owner 2026-07-21 설계⑤): 정렬된 leg1-leg2 간격이 이 ATR 배수 미달이면(placement
    유무 무관 — 고정 zone_hi/zone_lo 경로도 재검증) 2차는 1차의 복제일 뿐이라 사다리 자체를 불성립
    시킨다(None) — 호출부(consider_plan_entry/order_loop)는 단일 진입으로 폴백하고, 그 경로는
    risk_per_trade_pct 전액을 그대로 쓰므로(50/50 분할 없음 — 코드 추적 확인) 1차가 예산 전체를 받는다.

    ``avg_daily_turnover_krw``/``max_participation_pct`` (2026-09-07): 참여율 상한 — 사다리 **총**
    notional 을 단일 진입과 같은 %x ADV 로 묶는다(비례 축소·레그 비율 보존, 축소가 leg 을 지우면
    계획 전체 무진입). 상세·ADV 결손 규약 = ``build_tranche_plan``.

    round_to_kr_tick(down): leg 가격을 KR 호가단위로 정렬(shadow 체결가/앵커 일치·watcher 앵커=zone_hi
    와 동형). plan_stop 은 정렬 안 함(스톱은 R 분모·<leg 검증만 필요)."""
    lo = _first_finite(zone_lo)
    hi = _first_finite(zone_hi)
    if lo is None or hi is None or hi <= lo:
        return None
    if daily_atr is None or not math.isfinite(daily_atr) or daily_atr <= 0:
        return None
    if not (math.isfinite(structure_buffer_atr) and structure_buffer_atr > 0):
        return None
    if placement is None:
        leg1 = float(round_to_kr_tick(hi, "down"))
        leg2 = float(round_to_kr_tick(lo, "down"))
        plan_stop = lo - structure_buffer_atr * daily_atr
    else:
        # 동적 배치: placement leg 좌표로 대체·plan_stop 은 실 leg2 아래로 재도출(buffer 의미 보존).
        leg1 = float(round_to_kr_tick(placement.leg1, "down"))
        leg2 = float(round_to_kr_tick(placement.leg2, "down"))
        plan_stop = leg2 - structure_buffer_atr * daily_atr
    # 정렬 후 두 leg 가 같은 tick 으로 붕괴하면 사다리 불성립(strictly-descending 위반) → None.
    if not (leg1 > leg2 > 0.0) or not (0.0 < plan_stop < leg2):
        return None
    # owner 2026-07-21 설계⑤: 최종(정렬 후) 간격이 미달이면 2차 생략 — 사다리 불성립(단일 진입 폴백).
    if not has_minimum_leg_gap(leg1, leg2, daily_atr, min_gap_atr=min_gap_atr):
        return None
    # W2-S4 자본 2층: placement 이 situation 분배 prior 를 실으면 그 frac 을 weights 로, 아니면 caller 전달
    # weights 유지(파리티). anti-martingale·1R 최종 게이트는 build_tranche_plan 이 불변 재검증.
    eff_weights = _weights_from_split(placement, weights)
    # C4a: placement.leg3(구조-only) 존재 시 3-leg 시도 — 성립하면 채택, 불성립(tick 붕괴·미자금 tail)이면
    # 아래 2-leg 로 폴백(leg3 None 경로는 이 분기 자체를 안 타 byte-동형).
    if placement is not None and placement.leg3 is not None:
        plan3 = _try_three_leg_plan(
            plan_id=plan_id, symbol=symbol, leg1=leg1, leg2=leg2, placement=placement,
            daily_atr=daily_atr, structure_buffer_atr=structure_buffer_atr,
            total_risk_budget_krw=total_risk_budget_krw, account_equity=account_equity,
            created_at_utc=created_at_utc, weights=eff_weights, max_position_pct=max_position_pct,
            avg_daily_turnover_krw=avg_daily_turnover_krw,
            max_participation_pct=max_participation_pct,
        )
        if plan3 is not None:
            return plan3
    return build_tranche_plan(
        plan_id=plan_id,
        symbol=symbol,
        ladder_prices=(leg1, leg2),
        plan_stop=plan_stop,
        total_risk_budget_krw=total_risk_budget_krw,
        account_equity=account_equity,
        created_at_utc=created_at_utc,
        max_position_pct=max_position_pct,
        weights=eff_weights,
        # 참여율 상한(단일 진입 사이저와 같은 %·같은 primitive) — 사다리 **총** notional 이 분자다.
        # None/NaN = ADV 미가용 → 상한 미적용 + participation_pct=NaN 스탬프(조용한 강등 금지).
        avg_daily_turnover_krw=avg_daily_turnover_krw,
        max_participation_pct=max_participation_pct,
        # 눌림 사다리: leg1(zone_hi)도 resting PULLBACK_LIMIT — 관측가가 zone_hi 로 풀백해야 체결
        # (IMMEDIATE 아님). 단일 PULLBACK 경로가 anchor(=zone_hi)에 resting 하던 것을 그대로 대체.
        first_is_immediate=False,
    )


def build_retest_ladder_plan(
    *,
    plan_id: str,
    symbol: str,
    breakout_trigger: float | None,
    support_zone_hi: float | None,
    support_zone_lo: float | None,
    daily_atr: float | None,
    structure_buffer_atr: float,
    total_risk_budget_krw: float,
    account_equity: float,
    created_at_utc: str,
    weights: tuple[float, ...] | None,
    max_position_pct: float = 20.0,
    placement: LadderPlacement | None = None,
    min_gap_atr: float = _LADDER_MIN_GAP_ATR,
    avg_daily_turnover_krw: float | None = None,
    max_participation_pct: float = DEFAULT_MAX_PARTICIPATION_PCT,
) -> TranchePlan | None:
    """M-5 돌파-리테스트 2-leg 하방 사다리(shadow). breakout-family 후보가 X-2 chase-강등으로 QUEUE(리테스트
    대기)에 들어갔을 때, 단일 진입 대신 사전 확정 하방 사다리를 배치한다(E3 §2-3 계획된 눌림 사다리 프로토콜).

    legs = [1차 breakout_trigger(돌파선 리테스트가), 2차 support_zone_hi(지지 존 상단)] — 둘 다 resting
    PULLBACK_LIMIT(first_is_immediate=False). plan_stop = support_zone_lo - structure_buffer_atrxATR = P0
    구조 스톱(지지 존 아래·눌림 사다리와 동일 버퍼). 세 좌표(trigger > zone_hi > zone_lo)가 strictly 내림차순
    이어야 사다리가 성립한다 — 아니면(돌파선이 지지 아래·존 붕괴·자금 부족) None(honest·단일 QUEUE 유지).

    ``placement`` (opt-in, S0D 동적 배치): 제공 시 leg 좌표를 ``placement.leg{1,2}`` 로 대체하고 plan_stop
    을 그 leg2 아래(buffer x ATR)로 재도출한다. Mesfin 2026 반증 흡수 — 리테스트에서 trigger 바로 밑
    얕은 leg 는 지수 실증 실패(19.3% 승률)이라 trigger-앵커 고정을 구조 레벨 기반 동적 배치로 대체할 수
    있게 한다. **None(기본)이면 현행 좌표(trigger/support_zone_hi) 그대로**(byte-identical). 불변식은
    어느 경로든 ``build_tranche_plan`` 이 최종 재검증. ``placement.leg3`` (C4a) 존재 시 3-leg 시도 —
    눌림 사다리와 동일 공유 헬퍼(``_try_three_leg_plan``)·불성립이면 2-leg 폴백.

    조립·불변식(가격 strict 내림차순·수량 non-increasing·단일 plan_stop<모든 leg·총합≤1R·notional cap)은
    ``build_tranche_plan`` 에 위임(눌림 사다리와 동일 기계 강제 재사용 — anti-martingale·1R 캡 SSOT).

    ``min_gap_atr``(owner 2026-07-21 설계⑤): 눌림 사다리와 동일 규율 — 정렬된 leg1-leg2 간격 미달이면
    사다리 자체를 불성립(None)시켜 리테스트 대기(단일 QUEUE)로 폴백한다.

    ``avg_daily_turnover_krw``/``max_participation_pct``: 눌림 사다리와 동일한 참여율 상한(총 notional
    기준 비례 축소·상세 = ``build_tranche_plan``).

    round_to_kr_tick(down): leg 가격을 KR 호가단위로 정렬(shadow 체결가/앵커 일치·눌림 사다리와 동형).
    plan_stop 은 정렬 안 함(R 분모·<leg 검증만)."""
    trig = _first_finite(breakout_trigger)
    hi = _first_finite(support_zone_hi)
    lo = _first_finite(support_zone_lo)
    if trig is None or hi is None or lo is None:
        return None
    # 세 좌표 pre-tick 순서: 돌파선 > 지지 상단 > 지지 하단(리테스트는 돌파선 아래로 눌려 지지에서 받힘).
    if not (trig > hi > lo):
        return None
    if daily_atr is None or not math.isfinite(daily_atr) or daily_atr <= 0:
        return None
    if not (math.isfinite(structure_buffer_atr) and structure_buffer_atr > 0):
        return None
    if placement is None:
        leg1 = float(round_to_kr_tick(trig, "down"))
        leg2 = float(round_to_kr_tick(hi, "down"))
        plan_stop = lo - structure_buffer_atr * daily_atr
    else:
        # 동적 배치: placement leg 좌표로 대체·plan_stop 은 실 leg2 아래로 재도출(buffer 의미 보존).
        leg1 = float(round_to_kr_tick(placement.leg1, "down"))
        leg2 = float(round_to_kr_tick(placement.leg2, "down"))
        plan_stop = leg2 - structure_buffer_atr * daily_atr
    # 정렬 후 두 leg 가 같은 tick 으로 붕괴하면 사다리 불성립(strictly-descending 위반) → None.
    if not (leg1 > leg2 > 0.0) or not (0.0 < plan_stop < leg2):
        return None
    # owner 2026-07-21 설계⑤: 최종(정렬 후) 간격이 미달이면 2차 생략 — 사다리 불성립(단일 폴백).
    if not has_minimum_leg_gap(leg1, leg2, daily_atr, min_gap_atr=min_gap_atr):
        return None
    # W2-S4 자본 2층: placement situation 분배 prior 를 weights 로(없으면 caller 전달 유지·파리티).
    eff_weights = _weights_from_split(placement, weights)
    # C4a: placement.leg3 존재 시 3-leg 시도(눌림 사다리와 동일 공유 헬퍼 — 불성립이면 2-leg 폴백).
    if placement is not None and placement.leg3 is not None:
        plan3 = _try_three_leg_plan(
            plan_id=plan_id, symbol=symbol, leg1=leg1, leg2=leg2, placement=placement,
            daily_atr=daily_atr, structure_buffer_atr=structure_buffer_atr,
            total_risk_budget_krw=total_risk_budget_krw, account_equity=account_equity,
            created_at_utc=created_at_utc, weights=eff_weights, max_position_pct=max_position_pct,
            avg_daily_turnover_krw=avg_daily_turnover_krw,
            max_participation_pct=max_participation_pct,
        )
        if plan3 is not None:
            return plan3
    return build_tranche_plan(
        plan_id=plan_id,
        symbol=symbol,
        ladder_prices=(leg1, leg2),
        plan_stop=plan_stop,
        total_risk_budget_krw=total_risk_budget_krw,
        account_equity=account_equity,
        created_at_utc=created_at_utc,
        max_position_pct=max_position_pct,
        weights=eff_weights,
        # 참여율 상한(단일 진입 사이저와 같은 %·같은 primitive) — 사다리 **총** notional 이 분자다.
        # None/NaN = ADV 미가용 → 상한 미적용 + participation_pct=NaN 스탬프(조용한 강등 금지).
        avg_daily_turnover_krw=avg_daily_turnover_krw,
        max_participation_pct=max_participation_pct,
        first_is_immediate=False,  # 리테스트: leg1(돌파선)도 관측가 풀백 시 체결(즉시진입 아님).
    )
