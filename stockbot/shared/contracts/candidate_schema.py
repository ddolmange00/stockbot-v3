"""V3 candidate.v1 contract.

This file is the single source of truth for the JSON file that
v3_discord writes and v3_trader reads.

FORBIDDEN fields: action, buy, sell, order_side, trade_eligible.
The candidate file is a "watch contract", not a buy signal.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field, replace
from datetime import datetime
from typing import Any

from stockbot.shared.contracts.instrument_evidence import (
    CandidateEvidence,
    EvidenceContractError,
    ScanRunEvidence,
    parse_candidate_evidence,
    parse_scan_run_evidence,
)
from stockbot.shared.contracts.scenario_match import (
    ScenarioMatchContractError,
    ScenarioMatchSet,
    parse_scenario_match_set,
)
from stockbot.shared.contracts.strategy_catalog import derive_playbook_order
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

SCHEMA_VERSION = "candidate.v1"

MARKETS = frozenset({"US", "KR", "CRYPTO"})
# 후보의 소속 보드(거래소 세부시장) — KR universe 는 KOSPI/KOSDAQ 두 보드에서 페치되므로(krx_bar_
# provider._MARKET_MAP), 각 종목이 어느 보드 소속인지를 사실값으로 스탬프한다. 트레이더가 board별
# 시장 레짐(KOSPI vs KOSDAQ 지수)으로 conviction 소프트 배수를 라우팅하는 축(안 B). additive-optional
# (구파일/US/CRYPTO → None) · trade-inert(진입 게이트 아님·소프트 사이징 입력) · 화이트리스트 검증.
BOARDS = frozenset({"KOSPI", "KOSDAQ"})
SCAN_MODES = frozenset({"PREMARKET", "INTRADAY", "CLOSE"})
DATA_STATUSES = frozenset({"OK", "WARN", "STALE", "CORRUPT"})

CANDIDATE_TYPES = frozenset({
    "SWING_BREAKOUT",
    "SWING_PULLBACK",
    "SWING_TREND",
    "EVENT_DRIVEN",
    "GAP_FOLLOW",
})

# STR-3(2026-09-15 대표님 "삭제로 가") 단타 폐기 잔재. 생산자(candidate_type_classifier)는 더 이상
# emit하지 않지만 이미 기록된 후보파일(data/observe/candidates/KR_INTRADAY_*.json)이 들고 있다.
# 화이트리스트에서 하드 제거하면 그 파일이 CandidateSchemaError -> 파일 reader 가 당일 파일을
# schema_violation 으로 통째 무시 + 측정 reader 가 "손상"으로 오라벨하므로,
# DEPRECATED_ACTIVATION_CONDITIONS 와 같은 규율로 **파싱 시 strip + 카운트 로그**한다.
# strip 이라 재-stamp 돼도 자동 무력 = "다시 박히면 안 됨"과 정합. 진짜 미등록 토큰은 fail-loud.
DEPRECATED_CANDIDATE_TYPES = frozenset({
    "INTRADAY_ORB",
    "INTRADAY_VWAP",
    "INTRADAY_MOMENTUM",
})

# Canonical candidate-type ORDER (F 등록부 항목 'F13-c'): the classifier assigns MULTIPLE types to one
# bar (multi-type), and 3 consumers read candidate_types[0] as the "primary" type (observe activation
# candidate_type · observe scheduler family · order_loop label). Historically [0] followed the
# classifier's incidental CODE order; this tuple makes the primary a DECLARED priority — homolog of
# PLAYBOOK_ORDER (swing → event/gap last). Every CANDIDATE_TYPES member MUST appear
# here (import-guard below) so the primary-type sort is TOTAL (a new type silently missing would sort
# unpredictably). ⚠️ This is a deterministic enumeration order, NOT a measured priority (원칙 G) —
# the forward edge of the ordering itself is a separate measurement.
CANDIDATE_TYPE_ORDER: tuple[str, ...] = (
    "SWING_BREAKOUT",
    "SWING_PULLBACK",
    "SWING_TREND",
    "GAP_FOLLOW",
    "EVENT_DRIVEN",
)
if frozenset(CANDIDATE_TYPE_ORDER) != CANDIDATE_TYPES:
    raise RuntimeError(
        "CANDIDATE_TYPE_ORDER must cover every CANDIDATE_TYPES member "
        "(primary-type sort must be total): "
        f"missing={sorted(CANDIDATE_TYPES - frozenset(CANDIDATE_TYPE_ORDER))} "
        f"extra={sorted(frozenset(CANDIDATE_TYPE_ORDER) - CANDIDATE_TYPES)}"
    )

# Canonical playbook ORDER (review 2026-06-10 MAJOR: allowed_playbooks가 vote 순서로
# 쌓여 watcher의 primary(=[0])가 엔진 등록 순서에 의존 — 같은 두 vote를 뒤집으면
# PULLBACK_LIMIT@support vs WATCH로 라이브 진입 여부가 갈렸다). 이 tuple이 결정론 계약의
# 단일 출처: ranker가 allowed_playbooks를 이 순서로 정렬한다. ⚠️ 이 순서는 "측정된 우선순위
# (알파)"가 아니라 스키마 enumeration 순서를 고정한 결정론 장치다(원칙 G — 측정 전 가중 금지;
# 우선순위 자체의 forward edge는 별도 측정 대상).
# 배선 ①(2026-07-07): 이 tuple 은 이제 strategy_catalog 에서 파생된다(전략 1개 추가 = 카탈로그 1행 →
# vocabulary 자동 재파생). 값·순서는 파생 이전 리터럴과 byte-identical(test_strategy_catalog 가 박제).
PLAYBOOK_ORDER: tuple[str, ...] = derive_playbook_order()
PLAYBOOKS = frozenset(PLAYBOOK_ORDER)

# 폐기된 단타 플레이북(STR-3) — DEPRECATED_CANDIDATE_TYPES 와 같은 이유·같은 규율.
# 이 토큰들은 카탈로그에서 삭제됐지만 기록된 후보파일의 allowed_playbooks·playbook_levels 키에
# 남아 있다. 파싱 시 strip 하며, 전부 strip 되어 비면 primary playbook 이 없는 후보 1건이 될 뿐
# 파일 통째 reject 는 아니다(그 후보를 ``no_primary_playbook`` 으로 건너뛰던 후보→시나리오 변환은
# 2026-10-14 삭제).
DEPRECATED_PLAYBOOKS = frozenset({
    "INTRADAY_ORB",
    "INTRADAY_VWAP_RECLAIM",
    "INTRADAY_MOMENTUM_CHASE",
    "INTRADAY_PULLBACK_RETEST",
})

ACTIVATION_CONDITIONS = frozenset({
    "spread_ok",
    "rvol_confirm",
    "vwap_control",
    "sector_alignment",
    "pre_range_hold",
    "orb_hold",
    "level_respect",
    "catalyst_confirm",
})

# 2026-06-15 섀도우 기본거래 전환: 시장 regime은 진입 GATE가 아니다. 이 두 토큰은 영구 폐기된 regime
# 게이트의 잔재 — 신선 후보엔 더 이상 emit되지 않지만, in-flight/legacy 후보파일이 아직 들고 있을 수
# 있다. 화이트리스트에서 하드 제거하면 그런 파일이 CandidateSchemaError -> 스캔 전체 reject -> 진입
# PAUSE가 되어 "기본 거래" 지시와 충돌하므로, 파싱 시점에 **조용히 strip**(아래 count는 로그로 표면화)
# 한다. strip이라 재-stamp돼도 자동 무력화 = "다시 박히면 안 됨"과 정합. 진짜 미등록 토큰은 fail-loud.
DEPRECATED_ACTIVATION_CONDITIONS = frozenset({
    "kospi_trend_ok",
    "market_regime_ok",
})

RISK_FLAGS = frozenset({
    "earnings_imminent",
    "halt_history",
    "thin_float",
    "low_liquidity",
    "wide_spread",
    "data_gap",
    "high_short_interest",
    "sector_weak",
    "market_regime_bearish",
    # DART block 등급 공시(상폐/횡령/감사거절/부도/거래정지) — fundamentals.disclosure_vote 생산,
    # RiskEngine DISCLOSURE_RISK hard block 소비.
    "disclosure_block",
})

# ── 매매 논리 레이어 어휘 (2026-06-14 대표님 "후보 → Thesis/Action") ─────────────────────────
# 후보를 "왜 감시·어디서 진입·무엇이면 무효"로 올리는 trade-inert 계약 메타의 화이트리스트.
# ⚠️ 전부 LABEL/계약이지 SCORE 아님 — 랭킹·사이징에 영향 없음(원칙 G). 트레이더는 알려진 값만
# 소비(드리프트·오타 방지). 초기 어휘이며 매매 철학에 따라 확장 가능(대표님 승인 2026-06-14).
# 지평(horizon) 어휘 — ``STRATEGY.md`` §7: SWING(구조 스탑·1일~수주) · ACCUMULATE(모아가기·수개월).
# 단타(DAY) 는 STR-3(2026-09-15 대표님 "삭제로 가")으로 폐기됐다. ACCUMULATE 는 §7-2 지평 태그이며
# 스캐너 생산자는 아직 없다(편입 경로 = 포트폴리오 원장 · 배선 = PLAN STR-2).
STYLES = frozenset({"SWING", "ACCUMULATE"})
# 폐기된 지평 토큰 — DEPRECATED_CANDIDATE_TYPES 와 같은 이유·같은 규율(파싱 시 strip + 카운트 로그).
DEPRECATED_STYLES = frozenset({"DAY"})
# Multi-Sleeve Book (2026-06-23): the *sleeve* dimension — 자본 버킷 축.
# ⚠️ NOT the same axis as STYLE. STYLE 은 셋업 지평(위), SLEEVE 는 원장 자본 버킷이다
# (``portfolio_ledger.SLEEVE_CAPITAL_BUCKET`` 이 CORE vs SATELLITE 분리를 소유). 스캐너는
# ``thesis_classifier(2026-10-14 삭제)._derive_eligible_sleeves`` 로 SWING 만 산출한다(단타 폐기 후 DAY 생산자 0 ·
# CORE 편입은 포트폴리오 원장 경로). ``DAY`` 는 원장·US 시드 어휘에 아직 남아 있고 지평 태그로의
# 통합은 PLAN STR-2 소관이다(이 어휘를 지우는 것이 그 작업의 본체).
SLEEVES = frozenset({"DAY", "SWING", "CORE"})
THESIS_TYPES = frozenset({
    "pullback_to_support_long",
    "breakout_momentum_long",
    "oversold_reversion_long",
    "sector_strength_long",
    "supply_accumulation_long",
    "gap_continuation_long",
    "range_breakout_long",
    "trend_follow_long",
    "event_catalyst_long",
})
# 트레이더가 진입 대기 중 평가할 무효 조건(슬라이스 2 평가기가 소비). 트레이더에 종가(close)가
# 없으므로(PriceSnapshot 장중가만) *_break_close는 장중 근사로만 평가 가능 → 정직화를 위해
# *_intraday를 정본으로 둔다(S2-a, 대표님 결정 2026-06-15). *_break_close는 하위호환 deprecated
# (구파일 파싱 유지)이고 classifier는 *_intraday를 스탬프한다. regime_flip_bearish는 트레이더
# 평가에서 제외(소프트게이트 정책 보존, 커밋 b1bbb73)되나 frozenset엔 하위호환으로 잔존(평가기 SKIP).
INVALIDATION_CONDITIONS = frozenset({
    # 정본(트레이더 장중 평가) — *_intraday
    "support_break_intraday",
    "trigger_level_break_intraday",
    "vwap_loss_intraday",
    # W2-4(2026-09-05) **셋업 자신의 무효화 레벨** 이탈. support_break_intraday 가 flat ``key_levels.
    # support`` 를 보는 것과 달리, 이 토큰의 기준선은 그 셋업이 선언한 구조 스톱 레벨
    # (``strategy_spec.stop_source`` / W2-5 ``stop_structure``)이다 — ORB 는 레인지 하단, 눌림은
    # 지지존 하단, 돌파는 베이스 저점. "어느 레벨을 보나"가 셋업마다 달라야 한다는 것이 W2-4 의 요지고,
    # 종전에는 그 축이 thesis 키라 셋업과 무관한 한 레벨을 전 셋업이 공유했다.
    "structure_break_intraday",
    # deprecated(하위호환, 옛 '종가' 의미였으나 트레이더는 장중 근사로 평가) — *_break_close
    "zone_break_close",
    "support_break_close",
    "trigger_level_break_close",
    "vwap_loss_close",
    # 데이터/상태 조건
    "sector_rs_break",
    "rvol_collapse",
    "time_stop_expired",
    "regime_flip_bearish",
})
# 기대 시나리오(슬라이스 4 Zone Learning이 "실제로 그 경로였나"를 forward 측정·검증).
EXPECTED_PATHS = frozenset({
    "pullback_to_support_rebound",
    "breakout_extension",
    "gap_fill_continue",
    "reclaim_continuation",
    "range_break_expansion",
    "oversold_snapback",
})
# W2 thesis 상태머신 라벨(scanner-private store → 계약으로 트레이더에 전달).
THESIS_STATES = frozenset({"WATCHING", "READY", "RETIRED"})
# 매매 시나리오 진입 근거(Action 슬라이스, 2026-06-15 대표님 "대시보드는 실제 매매 과정을 보여줘야").
# 스캐너가 진입 geometry(돌파/VWAP리클레임/풀백 — watcher _PLAYBOOK_SPEC와 동일 축)에서 도출한
# scenario_entry의 산식 근거 라벨. 3 archetype 1:1. scenario_entry가 실제 산출됐을 때만 stamp(honest).
SCENARIO_BASES = frozenset({
    "breakout_level",   # 돌파형 — 저항/ORB/전고 돌파 기준가
    "pullback_zone",    # 눌림형 — 지지(구간) 되돌림 매수가
    "vwap_reclaim",     # VWAP 리클레임 — VWAP 회복 기준가(스캐너는 정적 key_levels.vwap)
    # S0D S3(2026-07-08): playbook(archetype) 없는 후보의 셋업-독립 generic 지지-눌림 시나리오.
    # 진입 = 멀티TF 레벨 맵(build_level_map)의 현재가 아래 최근접 지지 존 상단. 봇 진입 신호 아님
    # (allowed_playbooks 없으면 watcher _WATCH_NONE 격리 유지) — 참고/가시성 계획 산출.
    "structure_generic",
})
# STR-6 스톱 floor provenance 어휘(계약 화이트리스트). 값의 **생산자·의미 SSOT** 는
# ``scenario.trade_plan`` 의 ``FLOOR_SOURCE_*`` 상수이고, 그 모듈이 import 시점에 자기 집합과 이
# 화이트리스트가 같은지 가드한다(계약층은 상위 레이어를 import 하지 않는다 — 의존 방향 단방향).
SCENARIO_STOP_FLOOR_SOURCES = frozenset({
    "stop_source",                 # 셋업이 선언한 stop_source 레벨 그대로
    "base_low",                    # 대체 구조(베이스 저점) 채택
    "base_low_absent",             # 앵커 아래 존 부재 → 선언값 폴백
    "base_low_too_deep",           # 대체 구조가 깊이 상한 밖 → 선언값 폴백
    "base_low_no_input",           # 앵커/ATR 부재 → 선언값 폴백
    "pullback_zone_lo",            # 눌림 존 하단이 더 깊음(또는 선언 구조 부재)
    "declared_deeper_than_zone",   # 선언 구조가 존 하단보다 깊어 채택
    "declared_too_deep",           # 선언 구조가 깊이 상한 밖 → 존 하단 유지
    "declared_depth_unmeasurable",  # 앵커/ATR 부재로 깊이 판정 불가 → 존 하단 유지(보수)
    "fallback_support",            # resolver 무산출 → 호출부 지지 레벨 폴백
    "generic_support",             # 셋업 없는 generic 경로의 지지 하단
})
# 시나리오 좌표 미산출 사유 라벨(S3 SL4·D3-6, 2026-07-11). scenario_entry/stop/target 이 None 일 때
# **왜 None 인지**를 정직하게 스탬프한다 — "빈칸 무설명"을 제거하되 좌표를 날조하지 않는다(honest-None
# 정신 유지·원칙 A). 불변식: scenario_entry None ⟺ gap_reason ∈ 진입 미산출 5종
# {no_setup_no_price·no_support_zone·no_entry_level·degenerate_entry·stale_breakout}. entry 산출됐으나
# stop/target 만 부재면 no_stop_level / trail_mode(신고가·저항 부재). W2-S2(2026-07-17): 좌표 전부
# 산출됐어도 gross RR<1 이면 rr_below_floor(기하 결격 — 좌표는 유효하나 큐 미적재). 결격 없이 전부
# 산출되면 None. scanner-side·trade-inert.
SCENARIO_GAP_REASONS = frozenset({
    "no_setup_no_price",   # playbook(archetype) 없음 ∧ 현재가 미제공 → generic 미산출
    "no_support_zone",     # generic 경로에서 현재가 아래 지지 존 부재(멀티TF 레벨 맵)
    "no_entry_level",      # archetype 있으나 진입 레벨 부재 ∧ generic 지지 존도 부재
    "degenerate_entry",    # 진입가 라운딩 결과 ≤0(저가주·비유한 레벨) → 도달 불가
    "stale_breakout",      # ST4: 돌파 진입 레벨이 이미 한참 아래(가짜 깊은 대기) → 좌표 폐기
    "entry_unreachable",   # SH-3.1a: 아래-대기 진입이 도달성 지평(ATR x TTL 세션) 밖(폭락 대기 위장)
                           #          → 좌표 폐기·워치리스트 라우팅(진입 못 한 좋은 주식 추적소)
    "no_stop_level",       # 진입가 산출됐으나 구조 스톱 좌표/ATR 부재
    "trail_mode",          # 진입·스톱 산출됐으나 위 저항 부재(신고가 트레일 — 목표 honest-None)
    "rr_below_floor",      # W2-S2: 좌표 전부 산출됐으나 gross RR<1(손익비 뒤집힘 = 기하 결격·큐 미적재)
    "evidence_conflict",   # W3-5: 매물대 접근이 돌파·유지 양쪽 모두 강한 binary 증거(coinflip) → 선별 deny
                           #       (좌표 유효·큐 미적재·관측 원장 기록 — 검열 방지). 라우팅=approach_router.
})

# 접근 성격 라우팅 4분류(W3-5·매물대=전장). approach_router 가 ApproachFacts + engine_votes(OBI·overhead
# supply bucket) 조합 등급으로 도출하는 라벨 — CandidateItem.approach_route 의 화이트리스트. BREAK_LEAN/
# HOLD_LEAN = 진입 family 재정렬(돌파 우세/유지 우세)·CONFLICT = evidence_conflict deny·NEUTRAL = 무변경.
# ⚠️ LABEL/provenance 이지 SCORE 아님(원칙 G·trade-inert 표시·측정 소비). 어휘 SSOT = 여기(strategy 소비).
APPROACH_ROUTE_BREAK_LEAN = "BREAK_LEAN"
APPROACH_ROUTE_HOLD_LEAN = "HOLD_LEAN"
APPROACH_ROUTE_NEUTRAL = "NEUTRAL"
APPROACH_ROUTE_CONFLICT = "CONFLICT"
APPROACH_ROUTES = frozenset({
    APPROACH_ROUTE_BREAK_LEAN,
    APPROACH_ROUTE_HOLD_LEAN,
    APPROACH_ROUTE_NEUTRAL,
    APPROACH_ROUTE_CONFLICT,
})
# 사다리 leg 소스 라벨(S0D S2, 2026-07-08): place_dynamic_ladder.LadderPlacement.leg2_source 와 동일
# 어휘(각 leg 가 구조 레벨/ATR 폴백/되돌림 밴드 중 무엇으로 확정됐는지). scanner-side·trade-inert.
LADDER_LEG_SOURCES = frozenset({"structure", "atr", "retrace_band"})

_FORBIDDEN_FIELDS = frozenset({
    "action", "buy", "sell", "order_side", "trade_eligible",
    "entry_signal", "buy_signal", "order_type",
})


class CandidateSchemaError(ValueError):
    pass


@dataclass(frozen=True)
class KeyLevels:
    prior_high: float | None = None
    prior_low: float | None = None
    premarket_high: float | None = None
    premarket_low: float | None = None
    support: float | None = None
    resistance: float | None = None
    vwap: float | None = None
    orb_high: float | None = None
    orb_low: float | None = None
    # S01(flow/13, 2026-07-03): orb_high/low = **5분** 오프닝 레인지(트리거 SSOT — Zarattini+KAIS2022
    # KR 1차 수렴 prior). 15분 레인지는 아래 *_15m 측정 레벨로 병행 스탬프(층화 비교·트리거 미사용).
    orb_high_15m: float | None = None
    orb_low_15m: float | None = None
    # S3 지지 confluence ZONE (지지선 '선'이 아니라 '구간'): [lo, hi] 범위 + 한 가격대에 겹친 독립
    # 지지 수(count). 단일 지지선 = lo==hi인 degenerate zone(level_confluence가 이미 lo==hi 허용)이라
    # zone은 '선'의 일반화다. additive-optional: 셋 다 None = zone 부재(구파일·비-confluence 후보
    # byte-동일). scalar .support는 미변경(독립 계산 — zone은 더 넓은 좌표 집합 클러스터). count는
    # confluence 강도 측정축(LEVEL_CONFLUENCE_n과 동일). scanner-side·trade-inert(진입 소비는
    # watcher/sizer 별도 슬라이스). 2026-06-13 대표님 지시.
    support_zone_lo: float | None = None
    support_zone_hi: float | None = None
    support_zone_count: int | None = None
    # A-2-6 resistance(break-above) confluence ZONE: 여러 specialist/차트패턴이 emit한 돌파 기준
    # (box_top·pivot·neckline·52w high·flag_upper…)이 한 가격대에 겹친 구간 [lo, hi] + 독립 count.
    # support_zone 동형 additive-optional(셋 다 None = 부재, 구파일 byte-동일).
    # confluence_count↑ → 돌파 후 follow-through↑ 인지는 forward verdict로만 확정. trade-inert.
    resistance_zone_lo: float | None = None
    resistance_zone_hi: float | None = None
    resistance_zone_count: int | None = None
    # 매물대(overhead supply / daily-OHLCV imputed VAP, 2026-06-15): 현재가 위 거래량이 쌓인 매물
    # 천장 [lo, hi] + strength(zone 거래량 / 윈도우 총거래량 ∈ (0,1]). resistance_zone(구조적 레벨
    # confluence·volume 무관)과 **별개 측정축 = 거래량 질량**. additive-optional(셋 다 None = 부재,
    # 구파일 byte-동일). count(int)가 아닌 **strength(float)** — 매물대 본질은 '겹친 레벨 수'가 아니라
    # '거래량 두께'(원칙 A: 의미 차이를 타입으로 표면화). scanner-side·trade-inert(진입 소비는
    # 별 슬라이스)·family={}. overhead_supply.py 디텍터 산출.
    supply_zone_lo: float | None = None
    supply_zone_hi: float | None = None
    supply_zone_strength: float | None = None
    # 상한가(KR ±30% 하드 천장, 2026-06-15): limit_up_price = 오늘 상한가(prior_close x1.30 호가내림·원).
    # 매물대(소프트 거래량 천장)와 별개 하드 가격 천장. additive-optional(None=부재, 구파일 byte-동일).
    # ⚠️ 거리(% 남은 상방)는 KeyLevels에 안 둔다 — 상한가 마감(price==limit_up)이면 dist==0인데 ranker
    # _merge_level이 value<=0 key를 드롭해 계약이 깨짐(Codex MAJOR). 거리는 버킷 태그(LIMIT_UP_NEAR/MID/FAR)
    # 가 측정 담당이고 단일 가격(항상>0)만 stamp. scanner-side·trade-inert(do_not_chase cap 소비는 별 슬라이스)·
    # family={}. limit_up.py 디텍터 산출.
    limit_up_price: float | None = None
    # 직전 완료세션 종가(L-7 정적 VI, 2026-07-07): prior_close = 상한가(±30%)·정적 VI(±10%) 공통 base.
    # 상한가는 tick-내림 손실이 있어 base 역산 불가(probe 실측: limit_up/1.30 역산 worst ~4틱·49%
    # tick-mismatch → honest 미역산 판정) → base 원본을 별도 운반 → L-6 병합기가 정적 VI 상방 트리거가
    # (prior_close x1.10)를 hard_ceiling 동류 별도 안내 레벨(vi_static_up)로 정확 산출. limit_up_engine
    # 이 유일 producer(항상>0·ranker first-writer). additive-optional(None=부재, 구파일 byte-동일)·
    # scanner-side·trade-inert(zone 아님·판정 무영향). L-7.
    prior_close: float | None = None
    # 멀티TF 레벨(L-1~L-3, 2026-07-07 검수 F1): 주봉 스윙/MA/피보나치 지지·저항 — plain
    # support/resistance 와 **격리된 네임스페이스**(supply_zone 선례 동형 additive-optional).
    # plain 키로 내면 ranker min/max 병합이 kl.support/resistance 를 움직여 level_respect activation
    # arming·support_break 무효화 veto 임계가 침묵 변경된다(F1 CONFIRMED — min-merge 라 주봉 원거리
    # swing-low 가 intraday support 를 덮어 veto 약화) → 네임스페이스로 trade-inert 실화. 이 필드들은
    # L-6 멀티TF 병합기가 의도적으로 소비할 원료이며 그 전까지 어떤 판정에도 안 들어간다. None=부재
    # (구파일 byte-동일). 각 소스의 support/resistance 는 독립 optional(한쪽만 산출 = honest 부분 방출).
    weekly_support: float | None = None
    weekly_resistance: float | None = None
    ma_support: float | None = None
    ma_resistance: float | None = None
    fib_support: float | None = None
    fib_resistance: float | None = None
    # 빗각(대각) 추세선 지지/저항(L-8, 2026-07-12 B1): 동측 swing 피벗 쌍으로 세운 유효 추세선
    # (≥3 터치·무관통)의 as-of 투영 레벨 — stockbot/structure 최초 빗각 좌표(수평 producer 만 있던 이원화
    # 해소). weekly/ma/fib 와 동일 **네임스페이스 격리** additive-optional(None=부재·구파일 byte-동일).
    # plain support/resistance 와 절대 혼합 금지(검수 F1) — L-6 병합기(build_level_map)가 소비할
    # 원료이며 그 전까지 어떤 판정에도 안 들어간다(trade-inert). 각 방향 독립 optional(부분 방출 합법).
    trendline_support: float | None = None
    trendline_resistance: float | None = None
    # 진입TF 구조 스탑 원료(S-U1, 2026-07-14 plan_stop_placement): 정규세션 분봉 detect_swings 로 뽑은
    # 현재가 아래 최근접 confirmed swing-low. 일봉 swing-low(-16~-37%)가 아니라 진입 TF 구조(-2~-9%)로
    # 스탑을 잡기 위한 입력 — owner 지적 -44% 스탑의 근본(스탑 TF ≠ 진입 TF) 해소용. weekly/fib/trendline
    # 과 동일 **네임스페이스 격리** additive-optional(None=부재·구파일 byte-동일) — plain support 와 절대
    # 혼합 금지(min-merge 침묵 오염 방지·검수 F1). S-U1 은 생산자만(trade-inert); 소비(stop_source 배선)는
    # S-U2. look-ahead-safe(detect_swings causal·완료봉·trailing active leg 미방출).
    intraday_swing_low: float | None = None
    # catalyst age(초, 2026-07-06 S08): 스캔 시점 확정 최신 뉴스 기사의 나이(now - latest_pub_date).
    # news_velocity enrich 가 stamp → 트레이더 signals_assembler 가 소싱 → activation catalyst_confirm
    # 게이트(age ≤ 세션 윈도우)가 평가. 가격 레벨이 아닌 **지속시간**(원칙 A: 의미 차이를 필드로) —
    # non-negative(0=스캔순간 기사). additive-optional(None=부재, 구파일 byte-동일). scan-time static
    # (트레이더 평가 시점의 라이브 나이 아님 — activation_policy 정적 신호 계약과 정합).
    catalyst_age_sec: float | None = None
    # 차트패턴 measured-move 목표가(L-4, 2026-07-07): 돌파형 차트패턴(flag/pennant·cup&handle·triangle·
    # box·double_bottom·inverse_h&s·triple_bottom)의 "패턴 형성 폭을 돌파점에서 투영"한 1차 목표가
    # (research/03 E2 §3-2 공식). 여러 패턴 동시 발화 시 ranker 가 **min**(현재가 위 최근접 목표=보수)로
    # 병합 — plain support/resistance 와 **격리된 네임스페이스**(멀티TF 레벨 L-1~L-3 선례 동형·검수 F1).
    # plain 키가 아니므로 level_respect activation arming·support_break veto 무접촉(trade-inert). 이 필드는
    # T-1/T-2 익절 목표 산출기가 의도적으로 소비할 원료이며 그 전까지 어떤 판정에도 안 들어간다. 확정봉
    # geometry 만(look-ahead-safe·detector 규율 상속)·목표 > 돌파점이 아니면 무방출(None=부재, 구파일
    # byte-동일). finite>0. chart_patterns/breakout_volume 어댑터가 detector geometry 로 산출.
    pattern_target: float | None = None
    # Volume Profile 정식 Value Area(L-5, 2026-07-07): 완료 일봉 imputed-VAP 분포의 시장 프로파일
    # POC(최대 거래량 가격)·VAH/VAL(총거래량 70% 가치 영역 상/하단, research/03 E1 §3). 매물대
    # supply_zone_*(현재가 위 nearest 거래량 천장)와 **별개 축** = 전체 분포의 정적 가치 S/R. 각 필드
    # 단일 생산자(overhead_supply_engine)라 ranker first-wins 병합(방향 무등재)·plain S/R 무접촉
    # (trade-inert). T-1 target 소스가 의도적으로 소비할 원료. additive-optional(셋 다 None=부재, 구파일
    # byte-동일)·finite>0·look-ahead-safe(완료봉 히스토그램). 한쪽만 있을 순 없다(같은 계산 산출).
    vp_poc: float | None = None
    vp_vah: float | None = None
    vp_val: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {k: v for k, v in self.__dict__.items() if v is not None}


@dataclass(frozen=True)
class EngineFamilyScores:
    liquidity: float = 0.0
    volume: float = 0.0
    trend: float = 0.0
    level: float = 0.0
    event: float = 0.0
    regime: float = 0.0
    risk: float = 0.0
    playbook: float = 0.0

    def to_dict(self) -> dict[str, float]:
        return {
            "liquidity": self.liquidity,
            "volume": self.volume,
            "trend": self.trend,
            "level": self.level,
            "event": self.event,
            "regime": self.regime,
            "risk": self.risk,
            "playbook": self.playbook,
        }


@dataclass(frozen=True)
class ApproachFacts:
    """레벨 접근 성격 raw facts(W3-4 · A-6 재료의 절반) — 매물대=전장 라우팅(돌파 vs 유지, W3-5 strategy
    소유)의 입력이 될 **사실만** observe 가 산출한다. 판정 라벨 금지("돌파 우세" 같은 결론은 strategy 가
    소비 — 이원화 경계). 이미 engine_votes 에 실린 성격 태그는 여기 재스탬프하지 않는다(중복=이원화):
    obi 방향(OBI_BID_HEAVY/OBI_ASK_HEAVY)·overhead_supply bucket(OVERHEAD_SUPPLY_HEAVY/LIGHT/CLEAR)은
    engine_votes 로 이미 운반되므로 이 블록엔 후보에 부재하던 **numeric raw fact 만** 담는다.

    - ``rvol``: 일봉 상대거래량(volume / avg_volume_20). BarData.rvol 사실값 — 조립 시점 항상 가용(무효는
      None). engine_votes 의 rvol_confirm/rvol_collapse 는 *질적 태그*라 이 numeric 은 별개(중복 아님).
    - ``buy_strength_pct``: 분봉 체결강도(up_volume / total_volume x 100, 0-100). intraday_measurement 의
      raw_factors 를 재사용(재fetch 0) — **INTRADAY 프로파일 + intraday_top_n 게이팅**이라 상위 소수만
      non-None(honest-None·프로파일 게이팅 그대로). execution_strength_vote 의 질적 태그와 별개 numeric.
    - ``nearest_level_dist_atr``: capture price 에서 최근접 구조 레벨(plain support/resistance)까지 거리를
      atr(진입-일 완료봉 ATR14)로 나눈 값 ≥ 0. 최근접 선택은 pre-derive 편의(scenario_rr 선례) — 방향(위/
      아래)은 소비자가 key_levels.support/resistance 로 판독. atr 무효 또는 두 레벨 모두 부재 → None.

    전부 additive-optional(셋 다 None = ``to_dict`` 부재 = 구파일 byte-동일)·trade-inert(family_scores·
    랭킹·사이징·진입 게이트 무영향 — 원칙 G: 사실 스탬프이지 가중 아님).
    """
    rvol: float | None = None
    buy_strength_pct: float | None = None
    nearest_level_dist_atr: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {k: v for k, v in self.__dict__.items() if v is not None}


# ── 후보 결정론 등급(DK-18 S7(b) "꿀종목 선별층") ─────────────────────────────
GRADES: frozenset[str] = frozenset({"A", "B", "C"})
# 등급 근거의 성격. 지금은 **측정 전 prior** 하나뿐이다 — forward edge 로 검증된 뒤에야 다른
# basis 를 추가한다(그 전에 "VALIDATED" 류 어휘를 만들지 않는다·원칙 G).
GRADE_BASIS_UNMEASURED_PRIOR = "UNMEASURED_PRIOR"
GRADE_BASES: frozenset[str] = frozenset({GRADE_BASIS_UNMEASURED_PRIOR})


@dataclass(frozen=True)
class GradeMeasurementContract:
    """등급의 **사전 등록 판정 계약**(결과를 보기 전에 고정 — 원칙 E).

    SC-2 core 스크린 forward 계약과 동형이다: primary = +21 거래일 · ``NEXT_OPEN_TO_CLOSE`` 기준가
    · 등급 간 rank-IC(Spearman) · **월 단위 독립 관측 12개** 축적 후 mean IC 의 |t| >= 2. 그 전에는
    어떤 방향도 결론이 아니다. 이 값들을 후보 파일에 **같이 실어야** 나중에 지표를 갈아타는 사후
    선택 편의가 원천 차단된다(계약이 데이터와 함께 동결된다). 정산기는 후속 슬라이스 소유.
    ``basis`` 리터럴의 SSOT 대조 = ``trade.learn.measurement.core_screen_forward.
    BASIS_NEXT_OPEN_TO_CLOSE``(드리프트 가드 = test_candidate_schema).
    """

    metric: str = "rank_ic_spearman"
    horizon_days: int = 21
    basis: str = "NEXT_OPEN_TO_CLOSE"
    observation_unit: str = "MONTH"
    min_observations: int = 12
    min_abs_t: float = 2.0
    #: 이 등급을 만든 **규칙 식별자**(축 수 + A/B 컷 + 플레이북 점수 컷). 생산자 =
    #: ``shared.quant.candidate_grade.grade_rule_version``. 컷은 env 로 재교정 가능하므로 판정 시점
    #: 값을 계약에 동결해야 정산기가 서로 다른 규칙의 관측을 한 표본으로 섞지 않는다. 빈 문자열 =
    #: 규칙 스탬프 이전 파일(정산기는 그 관측을 **미상**으로 다루고 0 으로 강등하지 않는다).
    rule_version: str = ""

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)


# 위 계약의 **대조군 팔**(라벨 = 실제 계산과 일치). 지수 대비가 아니라 **같은 스캔 파일의 태그 없는
# 또래**다 — 시장 지수를 대조로 쓰면 그날 시장 전체의 방향이 태그의 edge 로 둔갑한다.
# 계약과 같은 자리에 두는 이유(DK-18 S11-f): 이 라벨을 쓰는 정산기(KR
# ``stockbot.learning.measurement.candidate_grade_forward``)와 생산자(US
# ``stockbot.markets.us.sources.us_factor_provider``)가 **다른 계층**이라, learn 계층에 두면 US 는
# 계층 경계상 import 하지 못해 리터럴 사본이 생긴다. 구 경로는 re-export 로 계속 동작한다.
CONTROL_SAME_SCAN_PEERS = "SAME_SCAN_NON_TAGGED_PEERS"


@dataclass(frozen=True)
class CandidateGrade:
    """후보 5축 confluence 등급(A/B/C) + 커버리지 + 판정 계약. **trade-inert**.

    랭킹·사이징·진입 게이트에 일절 들어가지 않는다(측정 없는 가중 금지) — 표시와 forward 측정
    등재 전용이다. ``axes_missing`` 은 "못 잰 축"이며 0 점 축이 아니다: 결측을 0 으로 강등하면
    데이터 결손 종목이 조용히 C 로 밀려 측정 실패가 후보 품질로 둔갑한다(원칙 D). 등급 산출
    등급 산출 SSOT = 커널 ``trade.shared.quant.candidate_grade.compute_candidate_grade``
    (KR 어휘 주입 어댑터 = ``trade.strategy.ranking.candidate_ranker.compute_candidate_grade`` ·
    US = ``us_trade.observe.us_scan``).
    """

    grade: str
    axes_hit: tuple = ()
    axes_missing: tuple = ()
    basis: str = GRADE_BASIS_UNMEASURED_PRIOR
    measurement_contract: GradeMeasurementContract = field(
        default_factory=GradeMeasurementContract
    )

    def to_dict(self) -> dict[str, Any]:
        return {
            "grade": self.grade,
            "axes_hit": list(self.axes_hit),
            "axes_missing": list(self.axes_missing),
            "basis": self.basis,
            "measurement_contract": self.measurement_contract.to_dict(),
        }


@dataclass(frozen=True)
class CandidateItem:
    symbol: str
    rank: int
    context_score: float
    intraday_potential_score: float
    swing_context_score: float
    candidate_types: tuple
    allowed_playbooks: tuple
    key_levels: KeyLevels
    activation_required: tuple
    risk_flags: tuple
    engine_votes: tuple
    # Playbook-paired levels (audit 2026-06-10 M1): which engine THESIS each level belongs to.
    # The flat ``key_levels`` is a cross-engine merge — multiple specialists emit the same key
    # (e.g. support) for different theses, so a consumer entering off the flat field cannot know
    # which thesis priced it. ``playbook_levels[playbook]`` carries the levels emitted by the
    # vote(s) that emitted that playbook; the trader's watcher prefers the paired levels for the
    # candidate's primary playbook and falls back to the flat merge. Keys MUST be a subset of
    # ``allowed_playbooks``. Optional (older files parse to {}).
    playbook_levels: dict = field(default_factory=dict)
    # 시가총액(KRW, 사실값) — audit 2026-06-10 M4: 트레이더 사이징/activation tier가 전종목
    # "large" 고정이던 근본 원인 = 계약에 시총 부재. 스캐너가 KRX 스냅샷의 시총을 그대로 스탬프
    # (파생 라벨 아님 — tier 분류는 트레이더 정책). Optional: 구파일/시총 미제공 소스는 None →
    # 트레이더는 tier "unknown"으로 각 소비처의 보수 폴백을 탄다.
    market_cap_krw: float | None = None
    # 시가총액(USD, 사실값) — U3c/P-U3-3: 미장 스캐너가 NASDAQ 스크리너 스냅샷의 시총을 그대로 스탬프.
    # market_cap_krw와 별 축(통화-명시 = KRW/USD 혼동·의미오염 원천차단, research §5-E). 미장 sector-RS
    # cap-weighting의 소스이자 향후 시총-버킷 유동성/사이징 게이트 입력. Optional: KR/구파일/미제공 소스는
    # None → to_dict 생략(byte 불변). 파생 라벨 아님(tier 분류는 소비처 정책).
    market_cap_usd: float | None = None
    # 섹터 라벨(사실값 · DK-18 S4 후속): 스캐너가 소속 섹터를 그대로 스탬프한다(파생 판정 아님 —
    # 집중도 캡·섹터 분산 같은 소비 정책은 소비처 소유). US 는 NASDAQ 스크리너의 12섹터 라벨
    # (``stockbot.markets.us.sources.us_sector_provider.UsSectorRow.sector``)이고 KR 은 현재 생산자가
    # 없어 항상 None 이다(빈 문자열·"UNKNOWN" 날조 금지 — 모르면 None). 어휘가 소스별 union 이라
    # enum-lock 하지 않고 opaque string 으로만 검증한다(scan_profile/scan_strategy 선례).
    # additive-optional: 부재 → None, to_dict 가 키를 생략하므로 구파일 byte-동일. trade-inert
    # (랭킹·사이징·진입 게이트 무영향 — 계획 계층의 섹터 캡이 이 라벨을 읽는 유일한 소비처다).
    sector: str | None = None
    # ATR stamp(2026-07-14·측정 정합·F2): 스캔 시점 진입-일 완료봉 ATR14(bar.atr_14). 라이브는 진입
    # 시점 재산출하나 **오프라인 EV 하네스(manage_resim_replay)가 실행 stop(structure_floor - 0.4·ATR)을
    # 재현**하려면 스캔 시점 ATR 이 필요(미영속 시 scenario_stop 직독=daily-scale 오모델·F2). measurement
    # + R2(2026-07-19) chase 밴드 ATR 정규화 소비(watcher._atr_normalized_cap — 스캔일 완료봉이라
    # look-ahead-safe·부재=고정 % 폴백). 사이징은 여전히 라이브 자체 ATR. additive-optional(None=구파일 byte-동일).
    atr_at_scan: float | None = None
    # 만료 시각(ISO8601) — CandidateFile 루트의 expires_at을 LOADER가 per-item에 부착한다(C1).
    # 트레이더 order_tick이 per-tick 만료 후보를 진입서 제외하는 데 쓴다(부팅 스냅샷 고정 → 만료
    # 스캔으로 진입하던 갭 차단). 파일 JSON엔 per-item 없음(루트 expires_at가 SSOT) → to_dict 미포함.
    expires_at: str | None = None
    # 포착시점 가격/거래량(DASH-2b 관찰 가시성) — 스캐너가 스캔 순간 bar의 close/volume을 그대로 스탬프
    # (사실값·관찰 메타데이터, 매매 지시 아님 → 계약 위반 아님). 대시보드가 "포착 때 얼마였고 지금 얼마"를
    # 보여주는 데 쓴다. Optional: 부재 → None(구파일/미제공 하위호환). 트레이더 로직은 사용 안 함(trade-inert).
    capture_price: float | None = None
    capture_volume: int | None = None
    # 매매 논리 레이어(슬라이스 1, 2026-06-14 대표님 "후보를 매매 논리로"). 후보를 "왜 감시하고
    # 어디서 진입하고 무엇이면 무효인가"로 올리는 trade-inert 계약 메타. 전부 optional·하위호환
    # (구파일 byte-동일)·랭킹/사이징 무영향(원칙 G: 분류·계약이지 가중 아님). watch_zone은
    # key_levels.support_zone_*, trigger는 activation_required를 재활용하므로 새 필드는 thesis 의미·
    # 무효화·추격캡·thesis 전달에 한정. 채우는 주체 = 슬라이스 1b thesis_classifier(2026-10-14 삭제)(결정론 도출).
    thesis_type: str | None = None           # THESIS_TYPES — 왜 이 종목인가(의미 분류)
    style: str | None = None                 # STYLES — SWING | ACCUMULATE (셋업 지평)
    # Multi-Sleeve Book (2026-06-23): 후보가 적격인 sleeve 집합. style과 별 축 —
    # candidate_types의 union으로 도출(collapse 안 함)이라 같은 종목이 두 sleeve 모두 적격일 수 있음
    # (공존 §3-b). trade-inert·optional·하위호환(빈 tuple도 to_dict 생략). trader-side 실소비는
    # Phase 3(order-path) — 현재는 후보→트레이더 계약 메타(style/thesis가 그렇게 추가된 선례와 동형).
    eligible_sleeves: tuple = ()             # SLEEVES — 이 후보를 다룰 수 있는 sleeve(들)
    invalidation: tuple = ()                 # INVALIDATION_CONDITIONS — 무효 조건(트레이더 평가)
    expected_path: str | None = None         # EXPECTED_PATHS — 기대 시나리오(슬라이스4 측정 검증)
    do_not_chase_above: float | None = None  # 후보별 절대 추격 상한가(watcher % 캡 보강)
    thesis_text: str | None = None           # W2 build_thesis_text — 왜 감시하는가(트레이더 전달)
    thesis_state: str | None = None          # THESIS_STATES — WATCHING|READY|RETIRED(W2 성숙도)
    thesis_days_tracked: int | None = None   # 며칠째 추적(W1)
    # 매매 시나리오(Action 슬라이스, 2026-06-15): "진입 전에 짠 계획"을 스캐너가 산출해 박는다 →
    # 대시보드는 읽기만(대표님 "대시보드는 실제 매매 과정을 보여줘야"). 진입 geometry는 watcher
    # _PLAYBOOK_SPEC와 동일 축(돌파/리클레임/풀백)에서 도출 = "계획 진입가 == 트레이더가 노릴 진입가".
    # ⚠️ KeyLevels 아님 — 시나리오 가격은 평면 필드(KeyLevels는 ranker가 value<=0 키를 드롭). 전부
    # optional·하위호환·trade-inert(랭킹/사이징 무영향, 원칙 G: 측정 통과 후에만 트레이더 소비).
    scenario_entry: float | None = None      # 계획 진입가(원, KR 호가 정렬)
    scenario_stop: float | None = None       # 계획 손절가(지지 하단 - ATR 버퍼)
    scenario_target: float | None = None     # 1차 목표가(구조 저항·상한가 클램프, '고정 TP 아님')
    scenario_rr: float | None = None         # 셋업 R:R = (target-entry)/(entry-stop)
    scenario_basis: str | None = None        # SCENARIO_BASES — 진입가 산식 근거
    # STR-6: 계획 스톱의 **floor provenance**(∈ trade_plan.FLOOR_SOURCES). 같은 셋업의 스톱이 '선언
    # 구조'에서 왔는지 '눌림 존 하단'에서 왔는지, 아니면 폴백이었는지를 원장에서 읽는 측정 2-arm 키.
    # scenario_stop 이 산출됐을 때만 스탬프(honest). additive-optional·하위호환(구파일 → None).
    scenario_stop_floor_source: str | None = None
    # 시나리오 좌표 미산출 사유(S3 SL4·D3-6, 2026-07-11 — 상위 N 후보 시나리오 보장 통점 e). scenario_
    # entry/stop/target 이 None 일 때 그 사유를 정직 스탬프(∈ SCENARIO_GAP_REASONS·"빈칸 무설명" 제거).
    # 전부 산출되면 None. additive-optional·하위호환(구파일 → None·to_dict 부재 시 키 생략)·trade-inert.
    scenario_gap_reason: str | None = None    # SCENARIO_GAP_REASONS — 좌표 미산출 사유(honest-None)
    # ST6(2026-07-15): ScenarioTemplate.template_id (T01~T12·T00). 스캔/playbook → 전투 양식 provenance.
    # opaque string·additive-optional(구파일 → None)·trade-inert(표시·관측; 거동은 resolve 재해석).
    scenario_template_id: str | None = None
    # 동적 2-leg 사다리 좌표(S0D S2, 2026-07-08): 후보 시점에 place_dynamic_ladder(트레이더/shadow 와
    # **동일 순수함수**)로 산출한 1차/2차 계획 진입가 = "구조·변동성 조건부 계획된 물타기 좌표"의 가시성.
    # scenario_entry(단일 앵커)와 별 축 — 사다리는 2점 배치. leg1 > leg2(strict 내림차순·place_dynamic_
    # ladder 불변식). additive-optional(셋 다 None = 사다리 미산출·구파일 byte-동일)·trade-inert(진입은
    # 여전히 트레이더가 candidate.key_levels 로 재산출 = 이 필드는 참고/대시보드 표시용). impulse=None
    # 강제(스캔 시점 당일 임펄스 부재) → invalidation 은 항상 None 이라 필드로 안 실음(honest).
    ladder_leg1: float | None = None         # 1차 계획 진입가(얕은 되돌림·구조/ATR)
    ladder_leg2: float | None = None         # 2차 계획 진입가(깊은 되돌림)
    ladder_leg_source: str | None = None     # LADDER_LEG_SOURCES — leg2 확정 소스(structure/atr/retrace_band)
    # 소속 보드(BOARDS: KOSPI|KOSDAQ) — 스캐너가 universe 페치 보드를 사실값으로 스탬프(board별 시장
    # 레짐 라우팅 축·안 B). additive-optional(구파일/US/CRYPTO → None = 하위호환·byte-동일)·trade-inert
    # (진입 게이트 아님 — 소프트 사이징 배수 라우팅 입력). None/미상 = 트레이더가 KOSPI 레짐 폴백(현 거동).
    board: str | None = None
    # 2단 전략 라벨(S3 SL1a, 2026-07-11 owner 지시 — 후보 표시의 1차 계약). ① scan_strategy = 1차 스캔
    # 전략(어떤 검색식/엔진 조합이 이 후보를 뽑았나 provenance) · scan_strategies = 전체(primary 는 [0]) ②
    # entry_strategy = 2차 진입 대기 상태(EntryStrategyLabel). 도출 = stockbot.strategies.labels(순수·결정론).
    # ⚠️ 전부 LABEL(표시·매트릭스 키 전용)이지 SCORE/지시 아님 — 랭킹·사이징·진입 게이트 무영향(원칙 G·
    # trade-inert). additive-optional 하위호환(구파일 → None/() · to_dict 가 부재 시 키 생략 = byte-동일).
    # 어휘는 provenance union(SCREENER_*/playbook/candidate_type · EntryStrategyLabel)이라 opaque string 으로
    # 검증(scan_profile 선례 — 스캐너-측 enum 에 계약을 결합하지 않음). 트레이더는 이 값들로 분기하지 않는다.
    scan_strategy: str | None = None         # 1차 primary 스캔 전략 라벨(provenance)
    scan_strategies: tuple = ()              # 전체 스캔 전략(SCREENER_* + playbook 또는 coarse type)
    entry_strategy: str | None = None        # 2차 진입 대기 상태(EntryStrategyLabel — v0 은 SL1b 매트릭스가 교체)
    # 접근 성격 raw facts(W3-4 · A-6 재료 절반): 매물대 전장 라우팅(돌파 vs 유지·W3-5 strategy 소유)의 입력.
    # observe = 사실만(판정 라벨 없음)·이미 engine_votes 에 실린 obi 방향/overhead bucket 은 재스탬프 안 함.
    # 전부 None(=to_dict 부재)이면 구파일 byte-동일. trade-inert(랭킹/사이징/진입 무영향). 상세=ApproachFacts.
    approach_facts: ApproachFacts = field(default_factory=ApproachFacts)
    # 매물대 접근 라우팅 4분류(W3-5·∈ APPROACH_ROUTES): approach_router 가 ApproachFacts + engine_votes 조합
    # 등급으로 도출한 라벨(BREAK_LEAN/HOLD_LEAN/NEUTRAL/CONFLICT). 근거 조합은 approach_facts+engine_votes 로
    # 결정론 재구성 가능(이원화 회피 — 여기엔 4분류만 스탬프). 소비: 대시보드/측정 provenance + CONFLICT 는
    # scenario_gap_reason=evidence_conflict 로 큐 미적재(선별 deny). additive-optional(None=구파일 byte-동일).
    approach_route: str | None = None
    # 후보 결정론 등급(S7(b) 꿀종목 선별층): 5축 confluence A/B/C + 커버리지 + 사전 등록 판정
    # 계약. **랭킹/사이징/진입 무소비**(측정 없는 가중 금지) — 표시·측정 등재 전용이다.
    # additive-optional(None = 구파일/미산출 → to_dict 키 생략 = byte-동일).
    candidate_grade: CandidateGrade | None = None
    # engine family 8 축 — **KR 경로 폐기**(STR-17, 2026-09-15). KR 은 전 엔진이
    # ``family_scores={}`` 를 emit 해 이 블록이 후보 파일에서 **항상 0.0 8 개**였고 랭킹·사이징·
    # 진입 어디도 읽지 않았다(R5 §5-1 부재 1) → 집계기(구 ``ranking.family_score_aggregator``)를
    # 삭제하고 KR 랭커는 더는 채우지 않는다. 그 자리는 ``playbook_score``/``score_breakdown`` 이
    # 대신한다. **US 는 계속 채운다** — ``us_scout`` 의 6 신호 횡단면 percentile 이 실값이라
    # 빈 방출이 아니다(``strategies.us_candidate_writer``). 기본값(전 축 0.0)이면 ``to_dict`` 가
    # 키를 생략하므로 KR 파일엔 빈 방출이 없고, 구파일의 비-0 값은 왕복 보존된다.
    engine_family_scores: EngineFamilyScores = field(default_factory=EngineFamilyScores)
    # ── 플레이북별 채점(STR-17, 2026-09-15) ─────────────────────────────────────────────
    # ``playbook_score`` = 이 후보의 **primary 진입권한 playbook** 기준 점수(0~100). 셋업마다
    # 다른 축으로 채점되며(``strategy_spec.StrategySpec.score_axes`` 선언 → ``ranking.
    # playbook_score.score_playbook`` 채점) 소비자는 셋이다: ①랭킹 정렬키의 절반
    # (``candidate_ranker._selection_scores``) ②등급 커널의 PLAYBOOK_SCORE 축 ③**사이징** —
    # 진입 등급 ``conviction.grade_entry`` 의 ``playbook_tier`` 축(0/+1/+2)이 이 값을 읽고 그
    # 등급이 ``risk_multiplier`` → ``final_size_multiplier`` 로 주문 크기를 정한다. None = 채점 가능한 playbook 이 없었다(진입권한 미부여 등) = 결측이며 0 이
    # 아니다. ``score_breakdown`` = 그 점수의 **근거 분해**(축·가중·점수·상태) — 어느 축이
    # 왜 빠졌는지(``absent_data`` vs ``absent_producer``)가 여기에 남아야 DAT 원장이 결손을
    # 추적한다. 둘 다 additive-optional(None = to_dict 키 생략 = 구파일 byte-동일).
    playbook_score: float | None = None
    score_breakdown: dict | None = None
    # Research identity (RD-1): 사람이 보는 후보와 향후 자동매매가 같은 정본을 참조하게 하는
    # additive-optional 블록. UI가 rank/ID/revision을 재생성하지 않는다. 구파일은 None.
    candidate_evidence: CandidateEvidence | None = None
    scenario_match_set: ScenarioMatchSet | None = None

    def to_dict(self) -> dict[str, Any]:
        out = {
            "symbol": self.symbol,
            "rank": self.rank,
            "context_score": self.context_score,
            "intraday_potential_score": self.intraday_potential_score,
            "swing_context_score": self.swing_context_score,
            "candidate_types": list(self.candidate_types),
            "allowed_playbooks": list(self.allowed_playbooks),
            "key_levels": self.key_levels.to_dict(),
            "activation_required": list(self.activation_required),
            "risk_flags": list(self.risk_flags),
            "engine_votes": list(self.engine_votes),
        }
        # engine family 8 축(폐기 경로·STR-17): 전 축 0.0 = 미산출이라 키 자체를 생략한다.
        # 구파일에서 읽어들인 비-0 값만 왕복 보존된다(판독 하위호환).
        _efs = self.engine_family_scores.to_dict()
        if any(v for v in _efs.values()):
            out["engine_family_scores"] = _efs
        if self.playbook_levels:  # omitted when empty (older-file byte stability)
            out["playbook_levels"] = {
                pb: kl.to_dict() for pb, kl in sorted(self.playbook_levels.items())
            }
        if self.market_cap_krw is not None:  # omitted when absent (older-file byte stability)
            out["market_cap_krw"] = self.market_cap_krw
        if self.market_cap_usd is not None:  # omitted when absent (KR/older-file byte stability)
            out["market_cap_usd"] = self.market_cap_usd
        if self.atr_at_scan is not None:  # F2 measurement stamp — omitted when absent (byte stability)
            out["atr_at_scan"] = self.atr_at_scan
        if self.sector is not None:  # omitted when absent (KR/older-file byte stability)
            out["sector"] = self.sector
        if self.capture_price is not None:  # DASH-2b: omitted when absent (older-file byte stability)
            out["capture_price"] = self.capture_price
        if self.capture_volume is not None:
            out["capture_volume"] = self.capture_volume
        # 매매 논리 메타: 부재 시 키 생략(구파일 byte-동일). invalidation은 빈 tuple도 생략.
        if self.thesis_type is not None:
            out["thesis_type"] = self.thesis_type
        if self.style is not None:
            out["style"] = self.style
        if self.eligible_sleeves:  # omit when empty (older-file byte stability)
            out["eligible_sleeves"] = list(self.eligible_sleeves)
        if self.invalidation:
            out["invalidation"] = list(self.invalidation)
        if self.expected_path is not None:
            out["expected_path"] = self.expected_path
        if self.do_not_chase_above is not None:
            out["do_not_chase_above"] = self.do_not_chase_above
        if self.thesis_text is not None:
            out["thesis_text"] = self.thesis_text
        if self.thesis_state is not None:
            out["thesis_state"] = self.thesis_state
        if self.thesis_days_tracked is not None:
            out["thesis_days_tracked"] = self.thesis_days_tracked
        # 시나리오: 부재 시 키 생략(구파일 byte-동일).
        if self.scenario_entry is not None:
            out["scenario_entry"] = self.scenario_entry
        if self.scenario_stop is not None:
            out["scenario_stop"] = self.scenario_stop
        if self.scenario_target is not None:
            out["scenario_target"] = self.scenario_target
        if self.scenario_rr is not None:
            out["scenario_rr"] = self.scenario_rr
        if self.scenario_basis is not None:
            out["scenario_basis"] = self.scenario_basis
        if self.scenario_stop_floor_source is not None:
            out["scenario_stop_floor_source"] = self.scenario_stop_floor_source
        if self.scenario_gap_reason is not None:
            out["scenario_gap_reason"] = self.scenario_gap_reason
        if self.scenario_template_id is not None:
            out["scenario_template_id"] = self.scenario_template_id
        # 사다리 좌표(S0D S2): 부재 시 키 생략(구파일 byte-동일).
        if self.ladder_leg1 is not None:
            out["ladder_leg1"] = self.ladder_leg1
        if self.ladder_leg2 is not None:
            out["ladder_leg2"] = self.ladder_leg2
        if self.ladder_leg_source is not None:
            out["ladder_leg_source"] = self.ladder_leg_source
        # 보드(board별 레짐 라우팅 축): 부재 시 키 생략(구파일 byte-동일).
        if self.board is not None:
            out["board"] = self.board
        # 2단 전략 라벨(S3 SL1a): 부재 시 키 생략(구파일 byte-동일). scan_strategies 는 빈 tuple 도 생략.
        if self.scan_strategy is not None:
            out["scan_strategy"] = self.scan_strategy
        if self.scan_strategies:
            out["scan_strategies"] = list(self.scan_strategies)
        if self.entry_strategy is not None:
            out["entry_strategy"] = self.entry_strategy
        # 접근 성격 raw facts(W3-4): 셋 다 None 이면 블록 생략(구파일 byte-동일).
        af = self.approach_facts.to_dict()
        if af:
            out["approach_facts"] = af
        # 접근 라우팅 4분류(W3-5): None(NEUTRAL 미판정 포함) 이면 키 생략(구파일 byte-동일).
        if self.approach_route is not None:
            out["approach_route"] = self.approach_route
        # 후보 등급(S7(b)): 부재 시 키 생략(구파일 byte-동일).
        if self.candidate_grade is not None:
            out["candidate_grade"] = self.candidate_grade.to_dict()
        # 플레이북 채점(STR-17): 부재 시 키 생략(구파일 byte-동일).
        if self.playbook_score is not None:
            out["playbook_score"] = self.playbook_score
        if self.score_breakdown is not None:
            out["score_breakdown"] = self.score_breakdown
        if self.candidate_evidence is not None:
            out["candidate_evidence"] = self.candidate_evidence.to_dict()
        if self.scenario_match_set is not None:
            out["scenario_match_set"] = self.scenario_match_set.to_dict()
        return out


@dataclass(frozen=True)
class DataQuality:
    status: str
    provider: str
    stale_symbols: tuple = field(default_factory=tuple)

    def to_dict(self) -> dict[str, Any]:
        return {
            "status": self.status,
            "provider": self.provider,
            "stale_symbols": list(self.stale_symbols),
        }


@dataclass(frozen=True)
class Provenance:
    """Origin metadata for a candidate file — traceability, not trade logic.

    run_id ties producer logs, this file, and consumer logs together so a bad
    file can be traced to the exact run that produced it.
    """
    run_id: str
    generator: str
    git_sha: str | None = None
    host: str | None = None
    # RG-M1 (2026-06-11): scan-time market regime/breadth label (e.g. market_breadth health). A
    # FILE-LEVEL cohort axis for Track2 regime stratify — NOT a per-candidate signal (per-stock
    # promotion of a market-wide value would misread a regime as a per-stock edge). Optional →
    # absent on older files. Lives in provenance because it's observability metadata, not trade logic.
    market_regime: str | None = None
    # flow/03 (2026-06-20): scan-level MarketContext superset (dict, MarketContext.to_dict()).
    # ★ market_regime(str) 은 RG-M1 breadth_cohort 가 직접 읽으므로 무변경 — market_context 는
    # 그 옆에 병존하는 신규 optional dict. 결손/구파일 → None (to_dict 가 None 을 생략하므로
    # market_context 미설정 시 provenance dict 가 종전과 byte 동일 = byte-identity 보존).
    market_context: dict[str, Any] | None = None
    # W2(2026-07-18): 봇이 이 스캔에서 **실제 참조한** 뉴스 기사 요약(후보별 최신 1건·촉매/뉴스/테마
    # 태그 붙은 후보 한정·상위 N). 대시보드 "주요 뉴스"의 유일한 원천 — 표면이 따로 뉴스를 만들지
    # 않는다(surface=코어 투영 red line). 항목 = {symbol, rank, title, published_at, tags}.
    # None/부재 = 뉴스 provider 미배선/무참조(구파일 byte-identity 보존 — to_dict 가 None 생략).
    news_digest: list[dict[str, Any]] | None = None
    # W11-A(2026-09-06): 이 스캔의 **선별 후보**에 붙은 발행처 자기분류 사건유형(SEC Form 8-K Item
    # 코드 · US 전용). ``news_digest`` 와 같은 자리·같은 성격이다 — 후보별 사실이지만 랭킹·점수에
    # 들어가지 않는 관측 축이라 행이 아니라 파일 레벨에 산다(가중 0 · 방향 정보 없음: Item 2.02 는
    # "실적을 냈다"이지 "좋았다"가 아니다). 값 = {rows, note, analysis_unit, decision_weight,
    # index_generated_at_utc, blank_reason}. None/부재 = 색인 미주입(구파일 byte-identity 보존).
    sec_8k_event: dict[str, Any] | None = None

    def to_dict(self) -> dict[str, Any]:
        return {k: v for k, v in self.__dict__.items() if v is not None}


@dataclass(frozen=True)
class CandidateFile:
    """Root document written by v3_discord, read by v3_trader.

    Invariant: no field carries a directional trade instruction.
    """
    schema_version: str
    trading_date: str
    market: str
    scan_mode: str
    created_at_utc: str
    expires_at: str
    data_quality: DataQuality
    candidates: tuple
    provenance: Provenance | None = None
    # ScanProfile identity (SCAN-2). scan_mode is the legacy candidate.v1 enum
    # (PREMARKET/INTRADAY/CLOSE) and is NOT unique across profiles — NXT_PRE folds to
    # PREMARKET, NXT_AFTER to CLOSE. scan_profile carries the fine-grained producing
    # profile (e.g. "premarket_daily", "nxt_after") so consumers (Track2 cohorts,
    # verdict, /scan) can distinguish two profiles that share a scan_mode. Optional /
    # backward-compatible: files written before SCAN-2 (and on-demand /scan paths that
    # don't set a profile) simply omit it. It is an opaque provenance/identity tag — the
    # trader does NOT branch on it — so it is validated as a string, not enum-locked
    # (keeps this contract decoupled from the scanner-side ScanProfile enum).
    scan_profile: str | None = None
    # RD-1 scan 실행 정본. 기존 candidate.v1 소비자를 깨지 않는 optional 확장이다.
    scan_run_evidence: ScanRunEvidence | None = None

    def to_dict(self) -> dict[str, Any]:
        doc: dict[str, Any] = {
            "schema_version": self.schema_version,
            "trading_date": self.trading_date,
            "market": self.market,
            "scan_mode": self.scan_mode,
            "created_at_utc": self.created_at_utc,
            "expires_at": self.expires_at,
            "data_quality": self.data_quality.to_dict(),
            "candidates": [c.to_dict() for c in self.candidates],
        }
        if self.scan_profile is not None:
            doc["scan_profile"] = self.scan_profile
        if self.provenance is not None:
            doc["provenance"] = self.provenance.to_dict()
        if self.scan_run_evidence is not None:
            doc["scan_run_evidence"] = self.scan_run_evidence.to_dict()
        return doc


# ---------------------------------------------------------------------------
# Parsing / validation
# ---------------------------------------------------------------------------

def parse_candidate_file(raw: dict[str, Any]) -> CandidateFile:
    """Validate and parse a raw dict into CandidateFile.

    Raises CandidateSchemaError on the first violation found.
    """
    if not isinstance(raw, dict):
        raise CandidateSchemaError("root must be a JSON object")

    _check_forbidden_fields(raw)

    schema_version = _req_str(raw, "schema_version")
    if schema_version != SCHEMA_VERSION:
        raise CandidateSchemaError(
            f"schema_version must be {SCHEMA_VERSION!r}, got {schema_version!r}"
        )

    trading_date = _req_str(raw, "trading_date")
    _validate_date(trading_date)

    market = _req_enum(raw, "market", MARKETS)
    scan_mode = _req_enum(raw, "scan_mode", SCAN_MODES)

    created_at_utc = _req_str(raw, "created_at_utc")
    _validate_iso_datetime(created_at_utc, "created_at_utc")

    expires_at = _req_str(raw, "expires_at")
    _validate_iso_datetime(expires_at, "expires_at")

    dq_raw = raw.get("data_quality")
    if not isinstance(dq_raw, dict):
        raise CandidateSchemaError("data_quality must be an object")
    data_quality = _parse_data_quality(dq_raw)

    raw_candidates = raw.get("candidates")
    if not isinstance(raw_candidates, list):
        raise CandidateSchemaError("candidates must be a list")

    candidates = tuple(_parse_candidate_item(c, i) for i, c in enumerate(raw_candidates))

    provenance = _parse_provenance(raw.get("provenance"))

    # Optional ScanProfile identity (SCAN-2). Absent on pre-SCAN-2 / on-demand files.
    # Opaque string tag (not enum-locked); a non-string present value is a producer bug.
    scan_profile_raw = raw.get("scan_profile")
    if scan_profile_raw is not None and not isinstance(scan_profile_raw, str):
        raise CandidateSchemaError("scan_profile must be a string when present")

    scan_run_evidence: ScanRunEvidence | None = None
    if raw.get("scan_run_evidence") is not None:
        try:
            scan_run_evidence = parse_scan_run_evidence(raw["scan_run_evidence"])
        except EvidenceContractError as exc:
            raise CandidateSchemaError(f"scan_run_evidence invalid: {exc}") from exc
        if scan_run_evidence.scan_run_id != (provenance.run_id if provenance else None):
            raise CandidateSchemaError("scan_run_evidence.scan_run_id must match provenance.run_id")

    return CandidateFile(
        schema_version=schema_version,
        trading_date=trading_date,
        market=market,
        scan_mode=scan_mode,
        created_at_utc=created_at_utc,
        expires_at=expires_at,
        data_quality=data_quality,
        candidates=candidates,
        provenance=provenance,
        scan_profile=scan_profile_raw,
        scan_run_evidence=scan_run_evidence,
    )


def parse_candidate_item(raw: dict[str, Any]) -> CandidateItem:
    """단일 후보 dict → :class:`CandidateItem` (시나리오 큐의 opaque candidate_view 역직렬화용).

    파일 경계(:func:`parse_candidate_file`)가 아니라 crash-only 시나리오 큐(``scenario_queue.json``)가
    임베드한 candidate_view 를 되살린다. 파일 포맷은 per-item ``expires_at`` 를 생략하지만(루트가 SSOT),
    큐는 per-tick 만료 드롭(order/observe 루프)을 위해 candidate_view 에 ``expires_at`` 를 실어 나르므로
    여기서 함께 복원한다(내부 큐 포맷 — 파일 byte-안정성과 무관). ``_parse_candidate_item`` 재사용(이원화 0).
    """
    if not isinstance(raw, dict):
        raise CandidateSchemaError("candidate item must be a JSON object")
    item = _parse_candidate_item(raw, 0)
    exp = raw.get("expires_at")
    if exp is not None:
        if not isinstance(exp, str):
            raise CandidateSchemaError("candidate expires_at must be a string when present")
        item = replace(item, expires_at=exp)
    return item


def _parse_provenance(raw: Any) -> Provenance | None:
    """Parse optional provenance block. Absent → None (backward compatible).

    Lenient: provenance is observability metadata, so a malformed block must
    not block ingestion of an otherwise-valid file — it is dropped instead.
    """
    if not isinstance(raw, dict):
        return None
    run_id = raw.get("run_id")
    generator = raw.get("generator")
    if not isinstance(run_id, str) or not isinstance(generator, str):
        return None
    git_sha = raw.get("git_sha")
    host = raw.get("host")
    market_regime = raw.get("market_regime")
    market_context = raw.get("market_context")
    news_digest = raw.get("news_digest")
    sec_8k_event = raw.get("sec_8k_event")
    return Provenance(
        run_id=run_id,
        generator=generator,
        git_sha=git_sha if isinstance(git_sha, str) else None,
        host=host if isinstance(host, str) else None,
        market_regime=market_regime if isinstance(market_regime, str) else None,
        market_context=market_context if isinstance(market_context, dict) else None,
        news_digest=news_digest if isinstance(news_digest, list) else None,
        sec_8k_event=sec_8k_event if isinstance(sec_8k_event, dict) else None,
    )


def _parse_data_quality(raw: dict[str, Any]) -> DataQuality:
    status = _req_enum(raw, "status", DATA_STATUSES)
    provider = _req_str(raw, "provider")
    stale_raw = raw.get("stale_symbols", [])
    if not isinstance(stale_raw, list):
        raise CandidateSchemaError("data_quality.stale_symbols must be a list")
    stale = tuple(str(s) for s in stale_raw)
    return DataQuality(status=status, provider=provider, stale_symbols=stale)


def _parse_candidate_item(raw: dict[str, Any], idx: int) -> CandidateItem:
    _check_forbidden_fields(raw, prefix=f"candidates[{idx}]")

    symbol = _req_str(raw, "symbol", prefix=f"candidates[{idx}]")
    if symbol != symbol.strip():
        # symbol은 identity 키(보유/중복/만료 비교 전부 문자열 동등) — ' NVDA'≠'NVDA' silent 불일치
        # 차단(review 2026-06-10 MINOR: canonical 강제, 조용한 strip 보정 아님=fail-loud).
        raise CandidateSchemaError(
            f"candidates[{idx}].symbol must not have surrounding whitespace: {symbol!r}"
        )
    rank = _req_positive_int(raw, "rank", prefix=f"candidates[{idx}]")
    context_score = _req_score(raw, "context_score", prefix=f"candidates[{idx}]")
    intraday_score = _req_score(raw, "intraday_potential_score", prefix=f"candidates[{idx}]")
    swing_score = _req_score(raw, "swing_context_score", prefix=f"candidates[{idx}]")

    ct_raw = raw.get("candidate_types", [])
    if not isinstance(ct_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].candidate_types must be list")
    ct_kept: list[str] = []
    ct_stripped: list[str] = []
    for ct in ct_raw:
        if ct in DEPRECATED_CANDIDATE_TYPES:
            ct_stripped.append(ct)  # 폐기된 단타 타입 — drop(재-stamp돼도 무력)
            continue
        if ct not in CANDIDATE_TYPES:
            raise CandidateSchemaError(
                f"candidates[{idx}].candidate_types unknown value {ct!r}"
            )
        ct_kept.append(ct)
    if ct_stripped:
        # 원칙 D: silent strip 금지 — 무엇을 몇 개 떨궜는지 표면화(legacy 파일 유입 관찰).
        log.info(
            "candidate_types_deprecated_stripped",
            extra={"index": idx, "stripped": ct_stripped, "count": len(ct_stripped)},
        )
    candidate_types = tuple(ct_kept)

    efs_raw = raw.get("engine_family_scores", {})
    if not isinstance(efs_raw, dict):
        raise CandidateSchemaError(f"candidates[{idx}].engine_family_scores must be object")
    engine_family_scores = _parse_family_scores(efs_raw, idx)

    pb_raw = raw.get("allowed_playbooks", [])
    if not isinstance(pb_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].allowed_playbooks must be list")
    pb_kept: list[str] = []
    pb_stripped: list[str] = []
    for pb in pb_raw:
        if pb in DEPRECATED_PLAYBOOKS:
            pb_stripped.append(pb)  # 폐기된 단타 플레이북 — drop
            continue
        if pb not in PLAYBOOKS:
            raise CandidateSchemaError(
                f"candidates[{idx}].allowed_playbooks unknown value {pb!r}"
            )
        pb_kept.append(pb)
    if pb_stripped:
        log.info(
            "allowed_playbooks_deprecated_stripped",
            extra={"index": idx, "stripped": pb_stripped, "count": len(pb_stripped)},
        )
    allowed_playbooks = tuple(pb_kept)

    kl_raw = raw.get("key_levels", {})
    if not isinstance(kl_raw, dict):
        raise CandidateSchemaError(f"candidates[{idx}].key_levels must be object")
    key_levels = _parse_key_levels(kl_raw, idx)

    pl_raw = raw.get("playbook_levels", {})
    if not isinstance(pl_raw, dict):
        raise CandidateSchemaError(f"candidates[{idx}].playbook_levels must be object")
    playbook_levels: dict[str, KeyLevels] = {}
    for pb_key, pb_levels in pl_raw.items():
        if pb_key in DEPRECATED_PLAYBOOKS:
            continue  # allowed_playbooks 에서 strip 된 짝 — 좌표도 함께 drop
        if pb_key not in PLAYBOOKS:
            raise CandidateSchemaError(
                f"candidates[{idx}].playbook_levels unknown playbook {pb_key!r}"
            )
        if pb_key not in allowed_playbooks:
            raise CandidateSchemaError(
                f"candidates[{idx}].playbook_levels key {pb_key!r} not in allowed_playbooks"
            )
        if not isinstance(pb_levels, dict):
            raise CandidateSchemaError(
                f"candidates[{idx}].playbook_levels.{pb_key} must be object"
            )
        playbook_levels[pb_key] = _parse_key_levels(pb_levels, idx)

    act_raw = raw.get("activation_required", [])
    if not isinstance(act_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].activation_required must be list")
    kept: list[str] = []
    stripped: list[str] = []
    for ac in act_raw:
        if ac in DEPRECATED_ACTIVATION_CONDITIONS:
            stripped.append(ac)  # 폐기된 regime 게이트 토큰 — 조용히 drop(재-stamp돼도 무력)
            continue
        if ac not in ACTIVATION_CONDITIONS:
            raise CandidateSchemaError(
                f"candidates[{idx}].activation_required unknown value {ac!r}"
            )
        kept.append(ac)
    if stripped:
        # 원칙 D: silent strip 금지 — 무엇을 몇 개 떨궜는지 표면화(legacy 파일이 흘러드는지 관찰).
        log.info(
            "activation_required_deprecated_stripped",
            extra={"index": idx, "stripped": stripped, "count": len(stripped)},
        )
    activation_required = tuple(kept)

    rf_raw = raw.get("risk_flags", [])
    if not isinstance(rf_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].risk_flags must be list")
    for rf in rf_raw:
        if rf not in RISK_FLAGS:
            raise CandidateSchemaError(
                f"candidates[{idx}].risk_flags unknown value {rf!r}"
            )
    risk_flags = tuple(rf_raw)

    ev_raw = raw.get("engine_votes", [])
    if not isinstance(ev_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].engine_votes must be list")
    engine_votes = tuple(ev_raw)

    # 시가총액(optional, M4): 부재 → None(구파일 하위호환). 존재하면 양수 유한 숫자 강제 —
    # writer가 무효값을 emit하지 않는 계약이므로 위반은 fail-loud(조용한 None 강등 금지, 원칙 A).
    mc_raw = raw.get("market_cap_krw")
    market_cap_krw: float | None = None
    if mc_raw is not None:
        if not isinstance(mc_raw, (int, float)) or isinstance(mc_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].market_cap_krw must be number")
        mc_val = float(mc_raw)
        if not math.isfinite(mc_val) or mc_val <= 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].market_cap_krw must be positive finite, got {mc_raw!r}"
            )
        market_cap_krw = mc_val

    # 시가총액 USD(optional, U3c/P-U3-3): 부재 → None(KR/구파일 하위호환). 존재하면 양수 유한 강제
    # (writer가 무효값 미emit — 위반은 fail-loud, 조용한 None 강등 금지, 원칙 A).
    mcu_raw = raw.get("market_cap_usd")
    market_cap_usd: float | None = None
    if mcu_raw is not None:
        if not isinstance(mcu_raw, (int, float)) or isinstance(mcu_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].market_cap_usd must be number")
        mcu_val = float(mcu_raw)
        if not math.isfinite(mcu_val) or mcu_val <= 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].market_cap_usd must be positive finite, got {mcu_raw!r}"
            )
        market_cap_usd = mcu_val

    # ATR stamp(optional, F2 측정): 부재 → None(구파일 하위호환). 존재하면 유한 양수 강제(writer 가
    # 무효값 미emit·원칙 A). measurement 전용(진입 무영향).
    atr_raw = raw.get("atr_at_scan")
    atr_at_scan: float | None = None
    if atr_raw is not None:
        if not isinstance(atr_raw, (int, float)) or isinstance(atr_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].atr_at_scan must be number")
        atr_val = float(atr_raw)
        if not math.isfinite(atr_val) or atr_val <= 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].atr_at_scan must be positive finite, got {atr_raw!r}"
            )
        atr_at_scan = atr_val

    # 섹터 라벨(DK-18 S4 후속): 부재 → None(KR/구파일 하위호환). 존재하면 **비어 있지 않은** 문자열만
    # 허용한다 — 빈 문자열은 "섹터를 모른다"의 다른 표기인데 그대로 통과시키면 소비처(섹터 집중도 캡)가
    # "" 를 하나의 실재 섹터 버킷으로 세어 서로 무관한 종목들을 같은 캡에 묶는다(조용한 의미오염).
    # 어휘는 enum-lock 하지 않는다(scan_profile 선례 — 소스별 라벨 union 에 계약을 결합하지 않음).
    sector = raw.get("sector")
    if sector is not None:
        if not isinstance(sector, str):
            raise CandidateSchemaError(f"candidates[{idx}].sector must be a string when present")
        if not sector.strip():
            raise CandidateSchemaError(
                f"candidates[{idx}].sector must be non-empty when present (omit the key instead)"
            )

    # 포착시점 가격/거래량(optional, DASH-2b): 부재 → None(하위호환). 존재하면 유한 양수 강제(관찰
    # 메타데이터지만 무효값 silent None 강등 금지, 원칙 A). 거래량은 정수.
    capture_price: float | None = None
    cp_raw = raw.get("capture_price")
    if cp_raw is not None:
        if not isinstance(cp_raw, (int, float)) or isinstance(cp_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].capture_price must be number")
        cp_val = float(cp_raw)
        if not math.isfinite(cp_val) or cp_val <= 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].capture_price must be positive finite, got {cp_raw!r}"
            )
        capture_price = cp_val
    capture_volume: int | None = None
    cv_raw = raw.get("capture_volume")
    if cv_raw is not None:
        if not isinstance(cv_raw, int) or isinstance(cv_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].capture_volume must be an integer")
        if cv_raw < 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].capture_volume must be >= 0, got {cv_raw!r}"
            )
        capture_volume = cv_raw

    # 매매 논리 메타(슬라이스 1): optional·하위호환·화이트리스트 검증·무효값 fail-loud(원칙 A).
    thesis_type = _opt_enum(raw.get("thesis_type"), THESIS_TYPES, "thesis_type", idx)
    style_raw = raw.get("style")
    if style_raw in DEPRECATED_STYLES:
        log.info(
            "style_deprecated_stripped",
            extra={"index": idx, "stripped": [style_raw], "count": 1},
        )
        style = None
    else:
        style = _opt_enum(style_raw, STYLES, "style", idx)
    es_raw = raw.get("eligible_sleeves", [])
    if not isinstance(es_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].eligible_sleeves must be list")
    for sv in es_raw:
        if sv not in SLEEVES:
            raise CandidateSchemaError(f"candidates[{idx}].eligible_sleeves unknown value {sv!r}")
    # 집합 계약(set of sleeves): 중복은 fail-loud(프로듀서 _derive_eligible_sleeves는 sorted-unique만
    # emit → 중복은 손편집/손상 파일 → 인접 unknown-value 거부와 동일 규율로 정직 차단, 조용한 dedup 금지).
    if len(set(es_raw)) != len(es_raw):
        raise CandidateSchemaError(f"candidates[{idx}].eligible_sleeves has duplicates: {es_raw!r}")
    eligible_sleeves = tuple(es_raw)
    expected_path = _opt_enum(raw.get("expected_path"), EXPECTED_PATHS, "expected_path", idx)
    thesis_state = _opt_enum(raw.get("thesis_state"), THESIS_STATES, "thesis_state", idx)
    inv_raw = raw.get("invalidation", [])
    if not isinstance(inv_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].invalidation must be list")
    for iv in inv_raw:
        if iv not in INVALIDATION_CONDITIONS:
            raise CandidateSchemaError(f"candidates[{idx}].invalidation unknown value {iv!r}")
    invalidation = tuple(inv_raw)
    do_not_chase_above: float | None = None
    dnc_raw = raw.get("do_not_chase_above")
    if dnc_raw is not None:
        if not isinstance(dnc_raw, (int, float)) or isinstance(dnc_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].do_not_chase_above must be number")
        dnc_val = float(dnc_raw)
        if not math.isfinite(dnc_val) or dnc_val <= 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].do_not_chase_above must be positive finite, got {dnc_raw!r}"
            )
        do_not_chase_above = dnc_val
    thesis_text = raw.get("thesis_text")
    if thesis_text is not None and not isinstance(thesis_text, str):
        raise CandidateSchemaError(f"candidates[{idx}].thesis_text must be a string")
    thesis_days_tracked: int | None = None
    tdt_raw = raw.get("thesis_days_tracked")
    if tdt_raw is not None:
        if not isinstance(tdt_raw, int) or isinstance(tdt_raw, bool):
            raise CandidateSchemaError(f"candidates[{idx}].thesis_days_tracked must be an integer")
        if tdt_raw < 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].thesis_days_tracked must be >= 0, got {tdt_raw!r}"
            )
        thesis_days_tracked = tdt_raw

    # 시나리오(Action 슬라이스): 가격 4종은 양수 유한 optional, basis는 화이트리스트.
    scenario_entry = _opt_pos_number(raw.get("scenario_entry"), "scenario_entry", idx)
    scenario_stop = _opt_pos_number(raw.get("scenario_stop"), "scenario_stop", idx)
    scenario_target = _opt_pos_number(raw.get("scenario_target"), "scenario_target", idx)
    scenario_rr = _opt_pos_number(raw.get("scenario_rr"), "scenario_rr", idx)
    scenario_basis = _opt_enum(raw.get("scenario_basis"), SCENARIO_BASES, "scenario_basis", idx)
    scenario_stop_floor_source = _opt_enum(
        raw.get("scenario_stop_floor_source"), SCENARIO_STOP_FLOOR_SOURCES,
        "scenario_stop_floor_source", idx
    )
    scenario_gap_reason = _opt_enum(
        raw.get("scenario_gap_reason"), SCENARIO_GAP_REASONS, "scenario_gap_reason", idx
    )
    scenario_template_id = raw.get("scenario_template_id")
    if scenario_template_id is not None and not isinstance(scenario_template_id, str):
        raise CandidateSchemaError(
            f"candidates[{idx}].scenario_template_id must be a string when present"
        )
    # 사다리 좌표(S0D S2): 가격 2종 양수 유한 optional, source 는 화이트리스트.
    ladder_leg1 = _opt_pos_number(raw.get("ladder_leg1"), "ladder_leg1", idx)
    ladder_leg2 = _opt_pos_number(raw.get("ladder_leg2"), "ladder_leg2", idx)
    ladder_leg_source = _opt_enum(
        raw.get("ladder_leg_source"), LADDER_LEG_SOURCES, "ladder_leg_source", idx
    )
    # 보드(board별 레짐 라우팅 축): optional·화이트리스트(KOSPI|KOSDAQ)·fail-loud(원칙 A·드리프트 차단).
    board = _opt_enum(raw.get("board"), BOARDS, "board", idx)

    # 2단 전략 라벨(S3 SL1a): opaque string 검증(scan_profile 선례 — 어휘가 provenance union 이라 enum-lock
    # 하지 않음. 스캐너-측 SCREENER_*/playbook/EntryStrategyLabel 에 계약을 결합하지 않는다). 존재 시 문자열
    # 타입만 강제(무효 타입 fail-loud·원칙 A). 부재 → None/()(구파일 하위호환). trade-inert 표시 메타.
    scan_strategy = raw.get("scan_strategy")
    if scan_strategy is not None and not isinstance(scan_strategy, str):
        raise CandidateSchemaError(f"candidates[{idx}].scan_strategy must be a string when present")
    ss_raw = raw.get("scan_strategies", [])
    if not isinstance(ss_raw, list):
        raise CandidateSchemaError(f"candidates[{idx}].scan_strategies must be list")
    for s in ss_raw:
        if not isinstance(s, str):
            raise CandidateSchemaError(f"candidates[{idx}].scan_strategies must be strings, got {s!r}")
    scan_strategies = tuple(ss_raw)
    entry_strategy = raw.get("entry_strategy")
    if entry_strategy is not None and not isinstance(entry_strategy, str):
        raise CandidateSchemaError(f"candidates[{idx}].entry_strategy must be a string when present")

    # 접근 성격 raw facts(W3-4): 부재 → 빈 ApproachFacts(구파일 byte-동일). 무효값은 fail-loud(원칙 A·D).
    approach_facts = _parse_approach_facts(raw.get("approach_facts"), idx)
    # 접근 라우팅 4분류(W3-5): 부재 → None(구파일 byte-동일). 화이트리스트 밖은 fail-loud(드리프트 차단).
    approach_route = _opt_enum(raw.get("approach_route"), APPROACH_ROUTES, "approach_route", idx)

    # 후보 등급(S7(b)): 부재 → None(구파일 하위호환). 존재하면 fail-loud 검증(원칙 A).
    candidate_grade = _parse_candidate_grade(raw.get("candidate_grade"), idx)
    # 플레이북 채점(STR-17): 부재 → None(구파일 하위호환). 존재하면 fail-loud 검증.
    playbook_score = _parse_playbook_score(raw.get("playbook_score"), idx)
    score_breakdown = _parse_score_breakdown(raw.get("score_breakdown"), idx)

    candidate_evidence: CandidateEvidence | None = None
    if raw.get("candidate_evidence") is not None:
        try:
            candidate_evidence = parse_candidate_evidence(raw["candidate_evidence"])
        except EvidenceContractError as exc:
            raise CandidateSchemaError(f"candidates[{idx}].candidate_evidence invalid: {exc}") from exc
        if candidate_evidence.symbol != symbol:
            raise CandidateSchemaError(
                f"candidates[{idx}].candidate_evidence.symbol must match candidate symbol"
            )
    scenario_match_set: ScenarioMatchSet | None = None
    if raw.get("scenario_match_set") is not None:
        try:
            scenario_match_set = parse_scenario_match_set(raw["scenario_match_set"])
        except ScenarioMatchContractError as exc:
            raise CandidateSchemaError(
                f"candidates[{idx}].scenario_match_set invalid: {exc}"
            ) from exc
        if scenario_match_set.symbol != symbol:
            raise CandidateSchemaError(
                f"candidates[{idx}].scenario_match_set.symbol must match candidate symbol"
            )
        if candidate_evidence is None or (
            scenario_match_set.candidate_id != candidate_evidence.candidate_id
            or scenario_match_set.scan_run_id != candidate_evidence.scan_run_id
        ):
            raise CandidateSchemaError(
                f"candidates[{idx}].scenario_match_set identity must match candidate_evidence"
            )

    return CandidateItem(
        symbol=symbol,
        rank=rank,
        context_score=context_score,
        intraday_potential_score=intraday_score,
        swing_context_score=swing_score,
        candidate_types=candidate_types,
        engine_family_scores=engine_family_scores,
        allowed_playbooks=allowed_playbooks,
        key_levels=key_levels,
        activation_required=activation_required,
        risk_flags=risk_flags,
        engine_votes=engine_votes,
        playbook_levels=playbook_levels,
        market_cap_krw=market_cap_krw,
        market_cap_usd=market_cap_usd,
        sector=sector,
        atr_at_scan=atr_at_scan,
        capture_price=capture_price,
        capture_volume=capture_volume,
        thesis_type=thesis_type,
        style=style,
        eligible_sleeves=eligible_sleeves,
        invalidation=invalidation,
        expected_path=expected_path,
        do_not_chase_above=do_not_chase_above,
        thesis_text=thesis_text,
        thesis_state=thesis_state,
        thesis_days_tracked=thesis_days_tracked,
        scenario_entry=scenario_entry,
        scenario_stop=scenario_stop,
        scenario_target=scenario_target,
        scenario_rr=scenario_rr,
        scenario_basis=scenario_basis,
        scenario_stop_floor_source=scenario_stop_floor_source,
        scenario_gap_reason=scenario_gap_reason,
        scenario_template_id=scenario_template_id,
        ladder_leg1=ladder_leg1,
        ladder_leg2=ladder_leg2,
        ladder_leg_source=ladder_leg_source,
        board=board,
        scan_strategy=scan_strategy,
        scan_strategies=scan_strategies,
        entry_strategy=entry_strategy,
        candidate_grade=candidate_grade,
        playbook_score=playbook_score,
        score_breakdown=score_breakdown,
        approach_facts=approach_facts,
        approach_route=approach_route,
        candidate_evidence=candidate_evidence,
        scenario_match_set=scenario_match_set,
    )


def _parse_playbook_score(raw: object, idx: int) -> float | None:
    """플레이북 점수(STR-17) 파싱 — 부재 → None(결측), 존재하면 0~100 유한 수만(fail-loud)."""
    if raw is None:
        return None
    if not isinstance(raw, (int, float)) or isinstance(raw, bool):
        raise CandidateSchemaError(f"candidates[{idx}].playbook_score must be number")
    v = float(raw)
    if not math.isfinite(v) or not (0.0 <= v <= 100.0):
        raise CandidateSchemaError(f"candidates[{idx}].playbook_score must be 0-100, got {raw!r}")
    return v


def _parse_score_breakdown(raw: object, idx: int) -> dict | None:
    """채점 근거 분해 파싱 — ``{"playbook": str, "score": float|None, "axes": [{axis, weight, score, state}, ...]}``.

    ``score`` 는 총점(``CandidateItem.playbook_score`` 와 같은 값)이다. 분해와 같이 실어야
    소비자가 축 목록을 보고 재정규화 규칙을 **다시 구현**하지 않는다(이원화). 구 파일엔 없으므로
    부재 = None(하위호환).

    축 상태 어휘(``scored``/``absent_data``/``absent_producer``)는 생산자
    (``strategies.ranking.playbook_score``)가 소유하고 여기선 **문자열 비공백**만 본다 — 계약이
    스캐너-측 enum 에 결합되지 않게(scan_strategy 선례). 점수는 None(결측) 또는 0~100.
    """
    if raw is None:
        return None
    if not isinstance(raw, dict):
        raise CandidateSchemaError(f"candidates[{idx}].score_breakdown must be object")
    pb = raw.get("playbook")
    if not isinstance(pb, str) or not pb.strip():
        raise CandidateSchemaError(
            f"candidates[{idx}].score_breakdown.playbook must be a non-empty string"
        )
    total = raw.get("score")
    if total is not None:
        if isinstance(total, bool) or not isinstance(total, (int, float)):
            raise CandidateSchemaError(
                f"candidates[{idx}].score_breakdown.score must be number or null"
            )
        if not math.isfinite(float(total)) or not (0.0 <= float(total) <= 100.0):
            raise CandidateSchemaError(
                f"candidates[{idx}].score_breakdown.score must be 0-100"
            )
        total = float(total)
    axes = raw.get("axes")
    if not isinstance(axes, list) or not axes:
        raise CandidateSchemaError(
            f"candidates[{idx}].score_breakdown.axes must be a non-empty list"
        )
    out_axes = []
    for row in axes:
        if not isinstance(row, dict):
            raise CandidateSchemaError(
                f"candidates[{idx}].score_breakdown.axes[] must be objects"
            )
        name, state = row.get("axis"), row.get("state")
        if not isinstance(name, str) or not name.strip():
            raise CandidateSchemaError(
                f"candidates[{idx}].score_breakdown.axes[].axis must be a non-empty string"
            )
        if not isinstance(state, str) or not state.strip():
            raise CandidateSchemaError(
                f"candidates[{idx}].score_breakdown.axes[{name}].state must be a non-empty string"
            )
        weight = row.get("weight")
        if not isinstance(weight, (int, float)) or isinstance(weight, bool)                 or not math.isfinite(float(weight)) or float(weight) <= 0:
            raise CandidateSchemaError(
                f"candidates[{idx}].score_breakdown.axes[{name}].weight must be positive finite"
            )
        score = row.get("score")
        if score is not None:
            if not isinstance(score, (int, float)) or isinstance(score, bool):
                raise CandidateSchemaError(
                    f"candidates[{idx}].score_breakdown.axes[{name}].score must be number or null"
                )
            if not math.isfinite(float(score)) or not (0.0 <= float(score) <= 100.0):
                raise CandidateSchemaError(
                    f"candidates[{idx}].score_breakdown.axes[{name}].score must be 0-100"
                )
            score = float(score)
        out_axes.append(
            {"axis": name, "weight": float(weight), "score": score, "state": state}
        )
    return {"playbook": pb, "score": total, "axes": out_axes}


def _parse_candidate_grade(raw: object, idx: int) -> CandidateGrade | None:
    """후보 등급 블록: 부재 → None(구파일 byte-동일). 존재 시 fail-loud 검증(조용한 강등 금지).

    ``grade`` 는 화이트리스트(A/B/C)·``basis`` 도 화이트리스트다 — 미등록 어휘를 조용히 통과시키면
    등급이 의미 없는 문자열로 드리프트한다. 판정 계약은 부재 시 기본값(현행 계약)으로 채우되,
    실린 값이 있으면 그대로 보존한다(과거 파일이 **그 시점 계약**으로 정산되게 — 계약 동결).
    """
    if raw is None:
        return None
    if not isinstance(raw, dict):
        raise CandidateSchemaError(f"candidates[{idx}].candidate_grade must be an object")
    grade = raw.get("grade")
    if grade not in GRADES:
        raise CandidateSchemaError(
            f"candidates[{idx}].candidate_grade.grade must be one of {sorted(GRADES)}, got {grade!r}"
        )
    basis = raw.get("basis", GRADE_BASIS_UNMEASURED_PRIOR)
    if basis not in GRADE_BASES:
        raise CandidateSchemaError(
            f"candidates[{idx}].candidate_grade.basis must be one of {sorted(GRADE_BASES)}"
        )
    axes: dict[str, tuple] = {}
    for key in ("axes_hit", "axes_missing"):
        seq = raw.get(key, [])
        if not isinstance(seq, list) or not all(isinstance(x, str) for x in seq):
            raise CandidateSchemaError(
                f"candidates[{idx}].candidate_grade.{key} must be a list of strings"
            )
        axes[key] = tuple(seq)
    mc_raw = raw.get("measurement_contract")
    if mc_raw is None:
        contract = GradeMeasurementContract()
    elif isinstance(mc_raw, dict):
        d = GradeMeasurementContract()
        try:
            contract = GradeMeasurementContract(
                metric=str(mc_raw.get("metric", d.metric)),
                horizon_days=int(mc_raw.get("horizon_days", d.horizon_days)),
                basis=str(mc_raw.get("basis", d.basis)),
                observation_unit=str(mc_raw.get("observation_unit", d.observation_unit)),
                min_observations=int(mc_raw.get("min_observations", d.min_observations)),
                min_abs_t=float(mc_raw.get("min_abs_t", d.min_abs_t)),
            )
        except (TypeError, ValueError) as exc:
            raise CandidateSchemaError(
                f"candidates[{idx}].candidate_grade.measurement_contract invalid: {exc}"
            ) from exc
    else:
        raise CandidateSchemaError(
            f"candidates[{idx}].candidate_grade.measurement_contract must be an object"
        )
    return CandidateGrade(
        grade=grade,
        axes_hit=axes["axes_hit"],
        axes_missing=axes["axes_missing"],
        basis=basis,
        measurement_contract=contract,
    )


def _parse_approach_facts(raw: object, idx: int) -> ApproachFacts:
    """접근 성격 raw facts(W3-4): 부재/빈 dict → 빈 ApproachFacts(구파일 byte-동일).

    존재 시 각 numeric 을 fail-loud 검증(조용한 None 강등 금지·원칙 A/D): rvol·nearest_level_dist_atr 는
    유한 ≥ 0(rvol=0 은 거래 없는 종목의 정직값), buy_strength_pct 는 유한 0-100(백분율). 알 수 없는 키는
    무시(additive 관측 블록 — 인접 스키마와 동형 lenient)."""
    if raw is None:
        return ApproachFacts()
    if not isinstance(raw, dict):
        raise CandidateSchemaError(f"candidates[{idx}].approach_facts must be an object")
    rvol = _opt_nonneg_number(raw.get("rvol"), "approach_facts.rvol", idx)
    nearest = _opt_nonneg_number(
        raw.get("nearest_level_dist_atr"), "approach_facts.nearest_level_dist_atr", idx
    )
    bsp_raw = raw.get("buy_strength_pct")
    buy_strength_pct: float | None = None
    if bsp_raw is not None:
        if not isinstance(bsp_raw, (int, float)) or isinstance(bsp_raw, bool):
            raise CandidateSchemaError(
                f"candidates[{idx}].approach_facts.buy_strength_pct must be number"
            )
        bsp_val = float(bsp_raw)
        if not math.isfinite(bsp_val) or not (0.0 <= bsp_val <= 100.0):
            raise CandidateSchemaError(
                f"candidates[{idx}].approach_facts.buy_strength_pct must be 0-100, got {bsp_raw!r}"
            )
        buy_strength_pct = bsp_val
    return ApproachFacts(
        rvol=rvol, buy_strength_pct=buy_strength_pct, nearest_level_dist_atr=nearest
    )


def _opt_nonneg_number(val: object, name: str, idx: int) -> float | None:
    """Optional 유한 ≥ 0 float: None→None, 그 외는 number 이고 finite≥0 이어야 함(fail-loud, 원칙 A/D)."""
    if val is None:
        return None
    if not isinstance(val, (int, float)) or isinstance(val, bool):
        raise CandidateSchemaError(f"candidates[{idx}].{name} must be number")
    fv = float(val)
    if not math.isfinite(fv) or fv < 0:
        raise CandidateSchemaError(
            f"candidates[{idx}].{name} must be finite and >= 0, got {val!r}"
        )
    return fv


def _opt_enum(val: object, allowed: frozenset[str], name: str, idx: int) -> str | None:
    """Optional 화이트리스트 문자열: None→None, 알려진 값만 통과, 그 외 fail-loud(원칙 A·드리프트 차단)."""
    if val is None:
        return None
    if not isinstance(val, str) or val not in allowed:
        raise CandidateSchemaError(f"candidates[{idx}].{name} unknown value {val!r}")
    return val


def _opt_pos_number(val: object, name: str, idx: int) -> float | None:
    """Optional 양수 유한 float: None→None, 그 외는 number이고 finite>0이어야 함(fail-loud, 원칙 A·D)."""
    if val is None:
        return None
    if not isinstance(val, (int, float)) or isinstance(val, bool):
        raise CandidateSchemaError(f"candidates[{idx}].{name} must be number")
    fv = float(val)
    if not math.isfinite(fv) or fv <= 0:
        raise CandidateSchemaError(f"candidates[{idx}].{name} must be positive finite, got {val!r}")
    return fv


def _parse_family_scores(raw: dict[str, Any], idx: int) -> EngineFamilyScores:
    def _get(key: str) -> float:
        v = raw.get(key, 0.0)
        if not isinstance(v, (int, float)) or isinstance(v, bool):
            raise CandidateSchemaError(
                f"candidates[{idx}].engine_family_scores.{key} must be number"
            )
        fv = float(v)
        if not (0.0 <= fv <= 100.0):
            raise CandidateSchemaError(
                f"candidates[{idx}].engine_family_scores.{key} must be 0-100"
            )
        return fv

    return EngineFamilyScores(
        liquidity=_get("liquidity"),
        volume=_get("volume"),
        trend=_get("trend"),
        level=_get("level"),
        event=_get("event"),
        regime=_get("regime"),
        risk=_get("risk"),
        playbook=_get("playbook"),
    )


def _parse_key_levels(raw: dict[str, Any], idx: int) -> KeyLevels:
    def _opt_price(key: str) -> float | None:
        v = raw.get(key)
        if v is None:
            return None
        if (
            not isinstance(v, (int, float))
            or isinstance(v, bool)
            or not math.isfinite(v)
            or v <= 0
        ):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.{key} must be finite positive number"
            )
        return float(v)

    def _opt_zone(prefix: str) -> tuple[float | None, float | None, int | None]:
        """confluence zone (lo, hi, count) — all-or-nothing 트리플 검증. ``prefix`` =
        "support_zone" (지지 밀집) 또는 "resistance_zone" (돌파 저항 밀집, A-2-6).

        규칙: ①셋 다 present 또는 셋 다 absent(부분 = 손상 → raise) ②lo/hi finite>0 ③lo<=hi
        (lo==hi 합법 = degenerate 단일선 zone) ④count int>=2(confluence). **의도적으로 빠진 규칙**:
        scalar .support/.resistance 와의 교차검증 안 함 — zone은 더 넓은 좌표 집합을 클러스터링하므로
        scalar가 nearest zone 밖에 있는 건 정상이고, 그런 가드는 합법 후보 파일을 통째로 reject하는
        자가-DoS다(실측 재현). KR ±30% 일일제한도 안 씀 — category error."""
        lo_raw = raw.get(f"{prefix}_lo")
        hi_raw = raw.get(f"{prefix}_hi")
        cnt_raw = raw.get(f"{prefix}_count")
        present = [x is not None for x in (lo_raw, hi_raw, cnt_raw)]
        if not any(present):
            return None, None, None
        if not all(present):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.{prefix}_* must be all present or all absent "
                f"(lo={lo_raw}, hi={hi_raw}, count={cnt_raw})"
            )
        for nm, v in ((f"{prefix}_lo", lo_raw), (f"{prefix}_hi", hi_raw)):
            if (
                not isinstance(v, (int, float))
                or isinstance(v, bool)
                or not math.isfinite(v)
                or v <= 0
            ):
                raise CandidateSchemaError(
                    f"candidates[{idx}].key_levels.{nm} must be finite positive number"
                )
        lo, hi = float(lo_raw), float(hi_raw)
        if lo > hi:
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.{prefix}_lo ({lo}) must be <= {prefix}_hi ({hi})"
            )
        if isinstance(cnt_raw, bool) or not isinstance(cnt_raw, int) or cnt_raw < 2:
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.{prefix}_count must be an int >= 2 "
                f"(got {cnt_raw!r})"
            )
        return lo, hi, int(cnt_raw)

    def _opt_supply_zone() -> tuple[float | None, float | None, float | None]:
        """매물대 zone (lo, hi, strength) — all-or-nothing. _opt_zone과 달리 셋째가 count(int>=2)가
        아니라 **strength(float ∈ (0,1])** — 매물대는 '겹친 레벨 수'가 아니라 '거래량 비중'이라 검증이
        다르다(원칙 A: _opt_zone 재사용 금지, Codex MF-3). 규칙: ①셋 다 present/absent ②lo/hi finite>0
        ③lo<=hi ④0<strength<=1(bool 거부)."""
        lo_raw = raw.get("supply_zone_lo")
        hi_raw = raw.get("supply_zone_hi")
        st_raw = raw.get("supply_zone_strength")
        present = [x is not None for x in (lo_raw, hi_raw, st_raw)]
        if not any(present):
            return None, None, None
        if not all(present):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.supply_zone_* must be all present or all absent "
                f"(lo={lo_raw}, hi={hi_raw}, strength={st_raw})"
            )
        for nm, v in (("supply_zone_lo", lo_raw), ("supply_zone_hi", hi_raw)):
            if (
                not isinstance(v, (int, float))
                or isinstance(v, bool)
                or not math.isfinite(v)
                or v <= 0
            ):
                raise CandidateSchemaError(
                    f"candidates[{idx}].key_levels.{nm} must be finite positive number"
                )
        lo, hi = float(lo_raw), float(hi_raw)
        if lo > hi:
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.supply_zone_lo ({lo}) must be <= supply_zone_hi ({hi})"
            )
        if (
            isinstance(st_raw, bool)
            or not isinstance(st_raw, (int, float))
            or not math.isfinite(st_raw)
            or not (0.0 < float(st_raw) <= 1.0)
        ):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.supply_zone_strength must be a float in (0, 1] "
                f"(got {st_raw!r})"
            )
        return lo, hi, float(st_raw)

    def _opt_limit_up() -> float | None:
        """상한가 limit_up_price — 단일 optional 가격(finite>0). 거리는 KeyLevels에 안 둠(상한가 마감
        dist==0이 ranker value<=0 드롭에 걸려 계약 깨짐, Codex MAJOR) → 버킷 태그가 측정 담당."""
        lp_raw = raw.get("limit_up_price")
        if lp_raw is None:
            return None
        if (
            not isinstance(lp_raw, (int, float))
            or isinstance(lp_raw, bool)
            or not math.isfinite(lp_raw)
            or lp_raw <= 0
        ):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.limit_up_price must be finite positive number"
            )
        return float(lp_raw)

    def _opt_age(key: str) -> float | None:
        """catalyst_age_sec — 가격이 아닌 지속시간(초): finite **>= 0**(0=스캔순간 기사) 허용, 음수·
        inf·bool 거부(_opt_price 는 >0 이라 age 0 을 reject → 별도 파서, supply_zone 선례)."""
        v = raw.get(key)
        if v is None:
            return None
        if (
            not isinstance(v, (int, float))
            or isinstance(v, bool)
            or not math.isfinite(v)
            or v < 0
        ):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.{key} must be a finite number >= 0"
            )
        return float(v)

    def _opt_value_area() -> tuple[float | None, float | None, float | None]:
        """Volume Profile Value Area (poc, vah, val) — all-or-nothing 트리플(같은 계산 산출이라 한쪽만
        present = 생산자 버그). 규칙: ①셋 다 present/absent ②셋 다 finite>0 ③val <= poc <= vah
        (VA 하단 <= POC <= 상단 — 정의상 보장, 위반 시 producer 버그 fail-loud). L-5."""
        poc_raw = raw.get("vp_poc")
        vah_raw = raw.get("vp_vah")
        val_raw = raw.get("vp_val")
        present = [x is not None for x in (poc_raw, vah_raw, val_raw)]
        if not any(present):
            return None, None, None
        if not all(present):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.vp_* must be all present or all absent "
                f"(poc={poc_raw}, vah={vah_raw}, val={val_raw})"
            )
        for nm, v in (("vp_poc", poc_raw), ("vp_vah", vah_raw), ("vp_val", val_raw)):
            if (
                not isinstance(v, (int, float))
                or isinstance(v, bool)
                or not math.isfinite(v)
                or v <= 0
            ):
                raise CandidateSchemaError(
                    f"candidates[{idx}].key_levels.{nm} must be finite positive number"
                )
        poc, vah, val = float(poc_raw), float(vah_raw), float(val_raw)
        if not (val <= poc <= vah):
            raise CandidateSchemaError(
                f"candidates[{idx}].key_levels.vp_* must satisfy val <= poc <= vah "
                f"(val={val}, poc={poc}, vah={vah})"
            )
        return poc, vah, val

    zone_lo, zone_hi, zone_count = _opt_zone("support_zone")
    rzone_lo, rzone_hi, rzone_count = _opt_zone("resistance_zone")
    szone_lo, szone_hi, szone_strength = _opt_supply_zone()
    vp_poc, vp_vah, vp_val = _opt_value_area()
    lu_price = _opt_limit_up()
    return KeyLevels(
        prior_high=_opt_price("prior_high"),
        prior_low=_opt_price("prior_low"),
        premarket_high=_opt_price("premarket_high"),
        premarket_low=_opt_price("premarket_low"),
        support=_opt_price("support"),
        resistance=_opt_price("resistance"),
        vwap=_opt_price("vwap"),
        orb_high=_opt_price("orb_high"),
        orb_low=_opt_price("orb_low"),
        orb_high_15m=_opt_price("orb_high_15m"),
        orb_low_15m=_opt_price("orb_low_15m"),
        support_zone_lo=zone_lo,
        support_zone_hi=zone_hi,
        support_zone_count=zone_count,
        resistance_zone_lo=rzone_lo,
        resistance_zone_hi=rzone_hi,
        resistance_zone_count=rzone_count,
        supply_zone_lo=szone_lo,
        supply_zone_hi=szone_hi,
        supply_zone_strength=szone_strength,
        limit_up_price=lu_price,
        # 직전 종가(L-7 정적 VI base): 단순 optional 가격 — _opt_price 재사용(finite>0·단일 producer).
        prior_close=_opt_price("prior_close"),
        # 멀티TF 레벨(L-1~L-3): 단순 optional 가격 — _opt_price 재사용(finite>0). 각 키 독립
        # (부분 방출 합법 — supply_zone 의 all-or-nothing 트리플과 달리 소스별 단일 스칼라).
        weekly_support=_opt_price("weekly_support"),
        weekly_resistance=_opt_price("weekly_resistance"),
        ma_support=_opt_price("ma_support"),
        ma_resistance=_opt_price("ma_resistance"),
        fib_support=_opt_price("fib_support"),
        fib_resistance=_opt_price("fib_resistance"),
        # 빗각 추세선 지지/저항(L-8): _opt_price 재사용(finite>0). 네임스페이스 격리 필드(부분 방출 합법).
        trendline_support=_opt_price("trendline_support"),
        trendline_resistance=_opt_price("trendline_resistance"),
        # 차트패턴 measured-move 목표가(L-4): _opt_price 재사용(finite>0). 네임스페이스 격리 필드.
        pattern_target=_opt_price("pattern_target"),
        # Volume Profile Value Area(L-5): all-or-nothing 트리플(val<=poc<=vah). 단일 생산자.
        vp_poc=vp_poc,
        vp_vah=vp_vah,
        vp_val=vp_val,
        catalyst_age_sec=_opt_age("catalyst_age_sec"),
    )


# ---------------------------------------------------------------------------
# Low-level helpers
# ---------------------------------------------------------------------------

def _check_forbidden_fields(raw: dict[str, Any], prefix: str = "root") -> None:
    found = _FORBIDDEN_FIELDS & set(raw.keys())
    if found:
        raise CandidateSchemaError(
            f"{prefix}: forbidden fields detected (action/buy/sell type): {sorted(found)}"
        )


def _req_str(raw: dict[str, Any], key: str, prefix: str = "root") -> str:
    v = raw.get(key)
    if not isinstance(v, str) or not v.strip():
        raise CandidateSchemaError(f"{prefix}.{key} must be non-empty string")
    return v


def _req_enum(raw: dict[str, Any], key: str, allowed: frozenset, prefix: str = "root") -> str:
    v = _req_str(raw, key, prefix)
    if v not in allowed:
        raise CandidateSchemaError(
            f"{prefix}.{key} must be one of {sorted(allowed)}, got {v!r}"
        )
    return v


def _req_positive_int(raw: dict[str, Any], key: str, prefix: str = "root") -> int:
    v = raw.get(key)
    if not isinstance(v, int) or isinstance(v, bool) or v < 1:
        raise CandidateSchemaError(f"{prefix}.{key} must be positive int")
    return v


def _req_score(raw: dict[str, Any], key: str, prefix: str = "root") -> float:
    v = raw.get(key)
    if not isinstance(v, (int, float)) or isinstance(v, bool):
        raise CandidateSchemaError(f"{prefix}.{key} must be number")
    fv = float(v)
    if not (0.0 <= fv <= 100.0):
        raise CandidateSchemaError(f"{prefix}.{key} must be 0-100")
    return fv


def _validate_date(value: str) -> None:
    # strptime은 '2026-5-9'(비제로패딩)도 수용 — trading_date는 파일명/코호트 키로 문자열 동등비교
    # 되므로 canonical 형식 강제(round-trip, review 2026-06-10 MINOR).
    try:
        dt = datetime.strptime(value, "%Y-%m-%d")
    except ValueError as exc:
        raise CandidateSchemaError(f"trading_date must be YYYY-MM-DD, got {value!r}") from exc
    if dt.strftime("%Y-%m-%d") != value:
        raise CandidateSchemaError(f"trading_date must be zero-padded YYYY-MM-DD, got {value!r}")


def _validate_iso_datetime(value: str, field: str) -> None:
    try:
        datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise CandidateSchemaError(f"{field} must be ISO-8601 datetime") from exc
