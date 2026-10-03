"""Rank scored candidates by 플레이북 점수(셋업별 채점)·質(day/swing prior)·타이밍(scout) 결합.

랭킹 근거 = `selection_policy=quality_scout_reliability_v2` = day/swing 質 점수(research.md §3~4
이론 prior)를 결측 coverage만큼 중립(50)으로 수축한 뒤
타이밍 scout_score(RVOL+레벨근접·실측)와 **equal-weight 결합**(각각 횡단면 rank pct → available-mean·§13)
= `context_score`. **STR-17(2026-09-15)**: 정렬키는 그 `context_score` 단독이 아니라
`playbook_score`(셋업이 자기 축으로 채점한 점수 — `strategies.ranking.playbook_score`)와의
rank-then-mean 이다(`_selection_scores`). 즉 돌파 후보는 돌파 기준으로, 눌림 후보는 눌림 기준으로
먼저 채점되고 공통 `context_score` 는 보조축이 된다.

과거 _CONTEXT_WEIGHTS curve-fit 가중합은 폐기됐고(임의 family_scores + 검증 안 된 가중치가 랭킹·
reject rank_quota 동시 오염), **family 8축 집계는 STR-17 에서 삭제**됐다 — 전 엔진이
`family_scores={}` 를 emit 해 후보 파일의 8축이 항상 0.0 이었고 어떤 소비자도 없었다(R5 §5-1).
質은 raw_factors 채널의 day/swing profile 로 반영한다(owner 결정 D1·research.md §5).

**prior-first(대표님 2026-07-02) 배선 완료**: 이론 prior로 산출된 day/swing 質을 즉시 랭킹에 태우고
shadow 매매 성과(cohort net-R)로 수치를 조정한다(알파-살 트랙). "측정 통과 전 가중 금지"·flow/04 plan의
"cohort 표본 2~3주 착수 게이트"는 폐기 — 이론 근거 있는 값은 즉시 태우고 shadow 로 보정한다.

scout_score의 0.5/0.5·RVOL cap 10x·level 2ATR은 v0 상수(config화·shadow 조정 대상, cheap_scout_runner).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass

from stockbot.entry.activation.activation_policy import merge_activation_conditions
from stockbot.market_data.market_context.theme_cluster import THEME_LEADER_CANDIDATE
from stockbot.shared.contracts.candidate_schema import (
    PLAYBOOK_ORDER,
    CandidateGrade,
)
from stockbot.shared.contracts.scanner_models import RankedCandidate, ScoredCandidate
from stockbot.shared.contracts.strategy_catalog import (
    derive_grant_trigger_map,
    derive_ranker_granted_playbooks,
)
from stockbot.shared.quant.candidate_grade import (
    compute_candidate_grade as kernel_compute_candidate_grade,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.labels import EntryStrategyLabel, derive_scan_strategy
from stockbot.strategies.matrix import granted_playbooks as matrix_granted_playbooks
from stockbot.strategies.matrix import resolve_entry_strategy
from stockbot.strategies.ranking.factor_normalize import combine_profile, normalize_batch
from stockbot.strategies.ranking.playbook_score import (
    CATALYST_MAX_AGE_SEC,
    PlaybookScore,
    PlaybookScoreInput,
    score_playbook,
)
from stockbot.strategies.ranking.quality_reversal_cohort import (
    compute_bear_accumulate,
    compute_quality_reversal_cohort,
)
from stockbot.strategies.ranking.screeners import (
    SCREENER_TAGS,
    ScreenerContext,
    ScreenerThresholds,
    compute_screener_cohorts,
)
from stockbot.strategies.ranking.swing_score import momentum_affine, ordinal_score, reversion_band
from stockbot.strategies.signal_contract import Signal, project_signal
from stockbot.strategies.signals.enrich.flow import (
    TAG_CREDIT_BALANCE_DROP,
    TAG_FOREIGN_BROKER_NET_BUY,
    TAG_FOREIGN_MEMBER_ACCUM,
    TAG_FOREIGN_MEMBER_DISTRIB,
    TAG_SHORT_COVER,
    TAG_SHORT_SURGE,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
)
from stockbot.strategies.signals.enrich.fundamentals import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_BONUS,
    TAG_DISCLOSURE_BUYBACK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_CONTRACT,
    TAG_DISCLOSURE_WARN_RISK,
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
    TAG_SUE_DRIFT,
    TAG_SUE_PREMIUM,
)
from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER, TAG_RS_LEADER
from stockbot.strategies.signals.enrich.news import KEY_CATALYST_AGE_SEC, TAG_NEWS_VELOCITY
from stockbot.strategies.signals.specialists.connors_rsi import ConnorsRsiParams
from stockbot.strategies.signals.specialists.crr import TAG_CRR_RECLAIM_CONFIRMED
from stockbot.strategies.signals.specialists.htf_support import (
    TAG_SUPPORT_ZONE_BROKEN,
    TAG_SUPPORT_ZONE_HOLD,
    TAG_SUPPORT_ZONE_RECLAIM,
    compute_htf_support_zone,
    compute_support_zone_state_tags,
)
from stockbot.strategies.signals.specialists.pullback import PullbackParams
from stockbot.strategies.signals.specialists.trend_state import TrendState
from stockbot.strategies.strategy_spec import resolve_strategy, select_primary_playbook
from stockbot.structure.producers.level_confluence import compute_level_confluence

log = get_logger(__name__)


def resolve_turnover_krw(official_krw: float | None, close: float, volume: float) -> float | None:
    """거래대금 해석 — 공식 거래대금(유한 양수) 우선 → ``close*volume`` proxy(유한 양수) → None.

    2026-10-04: ``stockbot.learning.measurement.reject_tracker.models`` 가 tag edge 의 Rust 이관
    (`stock-analysis tag-edge`)으로 삭제되며 이 랭커가 쓰던 한 함수만 그대로 옮겼다(같은 규칙 —
    Rust 측정은 ``stock_analysis::tag_edge::resolve_turnover``).
    """
    if official_krw is not None and math.isfinite(official_krw) and official_krw > 0:
        return float(official_krw)
    cv = close * volume
    return cv if math.isfinite(cv) and cv > 0 else None

# 랭킹 selection policy 식별자(provenance 메타 — prior-first 재설계 시 교체 대상).
SELECTION_POLICY = "quality_scout_reliability_v2"


@dataclass(frozen=True)
class EvidenceReliability:
    """Availability metadata used to temper, not fabricate, an observed quality score."""

    available_families: int
    expected_families: int
    health: str

    @classmethod
    def from_counts(cls, available: int, expected: int) -> EvidenceReliability:
        if expected <= 0 or available < 0 or available > expected:
            raise ValueError("invalid evidence family counts")
        health = "MISSING" if available == 0 else "COMPLETE" if available == expected else "PARTIAL"
        return cls(available_families=available, expected_families=expected, health=health)

    @property
    def coverage(self) -> float:
        return self.available_families / self.expected_families

# day profile prior v2 (§4 equal-within-family·부호/카테고리). 크기 균등 = v2 시점의 보수 prior
# (cardinal 가중은 prior-first: 이론 prior 로 채우고 shadow 성과로 조정). day는 횡단면 mid-rank(linear monotone)
# → DAY_PROFILE weight dict + combine_profile. swing은 비단조라 아래 SWING_FAMILIES(family 2-level)로 분리.
# 부호 전부 +(mid-rank 높을수록 유망); 음수 penalty는 §3 composite 후 별도.
DAY_PROFILE: dict[str, float] = {
    "vwap_dev_pct": 1.0,      # intraday momentum (above-vwap 강세, Heston 2010)
    "orb_vol_ratio": 1.0,     # opening-range 거래량 확장 (Gervais 2001)
    "buy_strength_pct": 1.0,  # 체결강도 directional volume
}
# swing은 비단조(reversion) 신호라 day의 횡단면 linear mid-rank(normalize_batch)를 그대로 못 쓴다 —
# raw를 신호별 per-candidate band/ordinal 스코어러로 0-100화한 뒤 **family 2-level 합성**(family 내
# available-mean → family 간 available-mean·박사토론 §10/§156·equal-within-family). LIVE는 sign-only·
# **frozen 경계만**(호출자가 기존 params 주입·신규 상수 0). flat weight dict는 동일 family 다(多)factor에서
# coverage 게이트가 단일-factor 후보를 fallback시켜 부적합(§10 "단일 linear dict 못 둠") → family 구조.
_CONNORS = ConnorsRsiParams()  # frozen(oversold_strong=5·oversold=15·half-open) — 신규 매직넘버 아님
_PULLBACK = PullbackParams()   # frozen(pullback_lo=0.90·pullback_hi=0.95·closed) — 신규 매직넘버 아님
# 이미 emit된 cohort 태그(engine_votes) → swing ordinal index(§169 순서/부호만·태그 READ·재compute 0).
# 각 맵은 후보당 **최대 1개 태그**만 매칭(상호배타 emit) → 결정론. 태그 상수 재사용(리터럴 금지·원칙 A).
_SUPPORT_STATE_ORD: dict[str, float] = {  # htf_support·_tag_value_cohorts emit (후보당 최대 1상태)
    TAG_SUPPORT_ZONE_BROKEN: 0.0,   # 무효화(회피)
    TAG_SUPPORT_ZONE_HOLD: 1.0,     # 사수
    TAG_SUPPORT_ZONE_RECLAIM: 2.0,  # 이탈 후 회복·반전 진입
}
# value_quality(§171): piotroski 품질·SUE 어닝 서프라이즈 coarse 태그(fundamentals_vote emit·라이브
# 프로파일서 KisFundamentalsProvider 배선 시 흐름). STRONG/WEAK·PREMIUM/DRIFT만 = 2-level binary
# (중간 f-score는 무태그=absent·honest). raw sue_value monotone rank는 후속(shadow·cross-sectional).
_FUND_QUALITY_ORD: dict[str, float] = {TAG_FUND_QUALITY_WEAK: 0.0, TAG_FUND_QUALITY_STRONG: 1.0}
_SUE_ORD: dict[str, float] = {TAG_SUE_DRIFT: 0.0, TAG_SUE_PREMIUM: 1.0}
# flow(수급) 태그 → binary ordinal(owner 2026-07-12 "전부 주입" — 구 accumulation defer #5 해제).
# value_quality 와 동일 coarse-binary 패턴: 중간 강도 = 무태그 = absent(honest·0 으로 안 끌어내림).
# 연속값(streak 일수·cover_drop 비율 등)은 signal 객체에 있으나 v1 은 태그 READ 만(§171 sue raw 후속과
# 동형 — 연속 스케일링은 shadow/cross-sectional 검증 후). 양방향 쌍(short surge/cover·member distrib/
# accum)은 악재=0·호재=1(상호배타 emit — producer 방향 판정이 배타적). 단방향(supply streak/accel·
# credit drop·broker net-buy)은 존재=1.
_SUPPLY_STREAK_ORD: dict[str, float] = {TAG_SUPPLY_STREAK: 1.0}
_SUPPLY_ACCEL_ORD: dict[str, float] = {TAG_SUPPLY_ACCEL: 1.0}
_SHORT_FLOW_ORD: dict[str, float] = {TAG_SHORT_SURGE: 0.0, TAG_SHORT_COVER: 1.0}
_CREDIT_FLOW_ORD: dict[str, float] = {TAG_CREDIT_BALANCE_DROP: 1.0}
_BROKER_FLOW_ORD: dict[str, float] = {TAG_FOREIGN_BROKER_NET_BUY: 1.0}
_FOREIGN_MEMBER_ORD: dict[str, float] = {
    TAG_FOREIGN_MEMBER_DISTRIB: 0.0, TAG_FOREIGN_MEMBER_ACCUM: 1.0,
}
# DART 호재 공시 촉매(자사주매입·공급계약·무상증자) → binary ordinal(prior-first 배선·2026-07-14).
# 종전 태그 생산만 하고 랭킹 미소비였던 것을 event family 로 소비(owner "prior-first·측정 게이트로 미루지
# 말 것"). 셋 다 존재=1.0(호재 있음). 근거 = 이벤트 드리프트(PEAD·buyback drift·contract 모멘텀) 문헌 prior
# → shadow 로 보정. 부재=absent(0 벌점 아님 — flow 단방향 태그와 동형·available-mean 제외). 악재는 별도
# hard-block(disclosure_block risk_flag)라 이 축과 무관.
_DISCLOSURE_CATALYST_ORD: dict[str, float] = {
    TAG_DISCLOSURE_BUYBACK: 1.0, TAG_DISCLOSURE_CONTRACT: 1.0, TAG_DISCLOSURE_BONUS: 1.0,
}
# 뉴스 velocity 급증(NEWS_VELOCITY_SURGE) → event family binary(prior-first·2026-07-14). 종전 진입권한
# (EVENT_CONTINUATION grant)만 부여하고 랭킹 미소비였던 것을 disclosure_catalyst 와 같은 event 축으로 소비
# (뉴스 촉매 모멘텀 prior). 존재=1.0·부재=absent. look-ahead 는 producer 가 age>=0 로 이미 가드(news.py).
_NEWS_VELOCITY_ORD: dict[str, float] = {TAG_NEWS_VELOCITY: 1.0}
# 테마 대장주(THEME_LEADER_CANDIDATE) → momentum family binary(prior-first). 종전 SCREENER_THEME_LEADER
# cohort(trade-inert)만이던 것을 랭킹에 소비 — "강테마 선도주"(강섹터 선도주 동형). 리더만 가점(단순 멤버는
# 제외 — 대장주 프리미엄). 존재=1.0·부재=absent(available-mean 제외·벌점 아님).
_THEME_ORD: dict[str, float] = {THEME_LEADER_CANDIDATE: 1.0}
# (태그맵, swing raw 키) — _apply_profile_scores가 engine_votes에서 도출(중복 compute 0). family 구성은
# 아래 SWING_FAMILIES. 같은 family(value_quality)가 다 sub-signal(fund_quality·sue)을 가질 수 있음.
_TAG_ORDINAL_FACTORS: tuple[tuple[dict[str, float], str], ...] = (
    (_SUPPORT_STATE_ORD, "support_state_ord"),
    (_FUND_QUALITY_ORD, "fund_quality_ord"),
    (_SUE_ORD, "sue_ord"),
    (_SUPPLY_STREAK_ORD, "supply_streak_ord"),
    (_SUPPLY_ACCEL_ORD, "supply_accel_ord"),
    (_SHORT_FLOW_ORD, "short_flow_ord"),
    (_CREDIT_FLOW_ORD, "credit_flow_ord"),
    (_BROKER_FLOW_ORD, "broker_flow_ord"),
    (_FOREIGN_MEMBER_ORD, "foreign_member_ord"),
    (_DISCLOSURE_CATALYST_ORD, "disclosure_catalyst_ord"),
    (_NEWS_VELOCITY_ORD, "news_velocity_ord"),
    (_THEME_ORD, "theme_leader_ord"),
)
# family → {raw factor: per-candidate scorer(raw→0-100|None)}. S3b = reversion(connors·pullback)·
# trend_quality(trend_state ordinal)·support_structure(support_state ordinal)·value_quality(piotroski·SUE
# coarse)·momentum(rs_rating + residual/dynamic rating affine + sector percentile — 전부 이미 universe-
# percentile 이라 BYPASS normalize)·flow(수급 6 sub-signal binary ordinal — 구 accumulation defer #5 를
# owner 2026-07-12 "전부 주입"으로 해제).
SWING_FAMILIES: dict[str, dict[str, Callable[[float | None], float | None]]] = {
    "reversion": {
        "connors_rsi": lambda v: reversion_band(
            v, good_lo=_CONNORS.oversold_strong, good_hi=_CONNORS.oversold
        ),
        "pullback_ratio": lambda v: reversion_band(
            v, good_lo=_PULLBACK.pullback_lo, good_hi=_PULLBACK.pullback_hi, hi_inclusive=True
        ),
    },
    "trend_quality": {
        # trend_state_ord(0/1/2·trend_state_engine cohort vote가 함께 emit) → equal-step ordinal
        # 0/50/100(§169·UPTREND>SIDEWAYS>DOWNTREND·등간격·DOWNTREND=0이되 hard-exclude 아님).
        "trend_state_ord": lambda v: ordinal_score(v, n_levels=len(TrendState)),
    },
    "support_structure": {
        # support_state_ord(0/1/2) → equal-step ordinal 0/50/100. ord는 _apply_profile_scores가 이미
        # emit된 SUPPORT_ZONE_* cohort 태그에서 도출(§169 중복 금지·compute 재호출 0). BROKEN<HOLD<RECLAIM.
        "support_state_ord": lambda v: ordinal_score(v, n_levels=len(_SUPPORT_STATE_ORD)),
    },
    "value_quality": {
        # piotroski 품질·SUE 어닝 서프라이즈 coarse binary(WEAK/DRIFT=0·STRONG/PREMIUM=100). 두 sub-signal
        # available-mean(둘 다면 평균·하나면 그 값·둘 다 absent면 family 부재). fundamentals_vote 태그 도출.
        "fund_quality_ord": lambda v: ordinal_score(v, n_levels=len(_FUND_QUALITY_ORD)),
        "sue_ord": lambda v: ordinal_score(v, n_levels=len(_SUE_ORD)),
    },
    "momentum": {
        # rs_rating(1-99·rs_rating_vote raw_factors·provider top-N liquid universe percentile) → affine
        # 0-100. **normalize_batch BYPASS**(재rank 금지·§167): _swing_family_scores는 per-candidate scorer라
        # 횡단면 재정규화를 안 거친다 = 이미 universe-percentile인 rating을 그대로 affine(selection-bias 차단).
        "rs_rating": momentum_affine,
        # 잔차/동적 모멘텀 rating(1-99·rs_rating 과 동일 percentile 관행 _percentile_rank 승계 —
        # factor_momentum.py) → 동일 affine BYPASS. 3 rating + 섹터 percentile 의 family 내
        # available-mean = 다각 모멘텀 합성(가용분만·결측 무벌점). owner 2026-07-12 "전부 주입".
        "residual_mom_rating": momentum_affine,
        "dynamic_mom_rating": momentum_affine,
        # 섹터 랭크 percentile(0-100·sector_rs_vote 산출 (n-rank)/(n-1)x100 — 섹터 universe 내 순위라
        # 이미 정규화) → pass-through(범위 밖/None = absent·재rank 금지 동일 논거).
        "sector_rs_pctile": lambda v: v if (v is not None and 0.0 <= v <= 100.0) else None,
        # 테마 대장주(binary) — 강테마 선도주 프리미엄(available-mean 내 momentum 합성). 부재=제외.
        "theme_leader_ord": lambda v: ordinal_score(v, n_levels=2),
    },
    "flow": {
        # 수급 6 sub-signal binary ordinal(위 _*_ORD 맵 — 태그 READ·재compute 0). 단방향 신호(supply
        # streak/accel·credit·broker)는 태그 존재=100·부재=absent(0 벌점 아님 — available-mean 제외),
        # 양방향(short·foreign_member)은 악재 0/호재 100. family 내 available-mean = 수급 합성 축.
        "supply_streak_ord": lambda v: ordinal_score(v, n_levels=2),
        "supply_accel_ord": lambda v: ordinal_score(v, n_levels=2),
        "short_flow_ord": lambda v: ordinal_score(v, n_levels=2),
        "credit_flow_ord": lambda v: ordinal_score(v, n_levels=2),
        "broker_flow_ord": lambda v: ordinal_score(v, n_levels=2),
        "foreign_member_ord": lambda v: ordinal_score(v, n_levels=2),
    },
    # event: 촉매 축(DART 호재 공시 + 뉴스 velocity 급증) binary ordinal. family 내 available-mean
    # (둘 중 present 만 평균). 존재=100·부재=absent(family 제외·0 벌점 아님). "공시 촉매"·"뉴스 촉매"
    # 스캔전략을 랭킹에 실배선(prior-first) — 종전 태그 inert 해소.
    "event": {
        "disclosure_catalyst_ord": lambda v: ordinal_score(v, n_levels=2),
        "news_velocity_ord": lambda v: ordinal_score(v, n_levels=2),
    },
}

# key_levels 병합 방향 (audit 2026-06-10 M1): 다수 specialist가 같은 레벨 키(support 등)를 서로
# 다른 thesis 값으로 emit한다. 종전 last-writer-wins는 "엔진 등록 순서"가 트레이더의 진입 레벨을
# 결정하는 비결정론이었다. 병합은 이제 결정론적-보수(harder-entry) 방향:
#   - buy-below 레벨(support/lows) -> 최저값 (더 깊은 눌림 = 체결 어려움 = 미체결은 안전 방향)
#   - break-above 레벨(resistance/highs/vwap) -> 최고값 (더 높은 벽 = 트리거 어려움)
# 미지의 키는 first-writer(엔진 순서 고정 = 결정론). thesis 짝 자체는 playbook_levels가 보존.
_LEVEL_MIN_KEYS = frozenset({"support", "prior_low", "premarket_low", "orb_low", "orb_low_15m"})
_LEVEL_MAX_KEYS = frozenset({"resistance", "prior_high", "premarket_high", "orb_high", "orb_high_15m", "vwap"})
# A-2-6 resistance confluence 소스 = break-ABOVE 정적 레벨만(돌파 기준). vwap은 동적 지지/저항이라
# 한 가격대 "벽 두께" 측정에 부적합 → 제외(_LEVEL_MAX_KEYS - vwap).
_RESISTANCE_CONFLUENCE_KEYS = frozenset({"resistance", "prior_high", "premarket_high", "orb_high"})
# 멀티TF 네임스페이스 레벨(L-1~L-3, 검수 F1 2026-07-07): 병합 방향만 등재 — support류=min·
# resistance류=max(같은 결정론-보수 규칙). ⚠️ 위 plain 집합과 **절대 혼합 금지**: _LEVEL_MIN_KEYS 는
# _merge_level 방향 겸 support confluence zone 입력(_tag_confluence_cohorts)이고, plain 키로 내면 병합
# kl.support/resistance 가 움직여 level_respect activation arming·support_break 무효화 veto 임계가
# 침묵 변경된다(F1). 이 키들은 L-6 멀티TF 병합기가 의도적으로 소비할 때까지 어떤 판정에도 안 들어간다.
_MTF_LEVEL_MIN_KEYS = frozenset({"weekly_support", "ma_support", "fib_support", "trendline_support"})
_MTF_LEVEL_MAX_KEYS = frozenset(
    {"weekly_resistance", "ma_resistance", "fib_resistance", "trendline_resistance"})
# 차트패턴 measured-move 목표가(L-4, 검수 F1 격리 규율): 여러 돌파형 패턴이 동시 발화하면 각자
# 목표가를 emit → **min** 병합(현재가 위 최근접 목표 = 보수적 1차 목표, 원거리 목표에 사이징 과대
# 금지). 전용 집합 — plain 방향 집합·confluence 집합과 절대 혼합 금지(위 _MTF 와 동일 trade-inert 격리).
_PATTERN_TARGET_MIN_KEYS = frozenset({"pattern_target"})

# ── S08 EVENT_CONTINUATION cross-vote 자격 게이트 (2026-07-06) ────────────────────────────────
# 형상 디텍터(gap_up_continuation_engine)는 후보별 vote 라 news surge/catalyst 를 못 본다 → 진입권한
# (allowed_playbooks)은 **vote 합류(_merge) 후 랭커만** cross-vote 복합 자격으로 부여할 수 있다. 이 grant
# 는 engine emits_playbooks 표면이 아니므로 firewall 이 `_RANKER_GRANTED_PLAYBOOKS` 로 별도 핀한다
# (test_entry_authority_firewall — 변경 시 same-commit 편집 강제 = diff 가시화).
# 배선 ①(2026-07-07): 이 집합은 이제 strategy_catalog 의 producer=="ranker" 행에서 파생된다(전략 추가 =
# 카탈로그 1행). 값은 파생 이전 리터럴 {"EVENT_CONTINUATION"} 과 byte-identical(test_strategy_catalog 박제).
_RANKER_GRANTED_PLAYBOOKS: frozenset[str] = derive_ranker_granted_playbooks()
# ── SL1b(2026-07-11): 어댑터 하드코딩 stamp 폐기 → 진입권한 부여는 랭커 단일 지점(매트릭스 lookup) ──
# engine-producer playbook 은 어댑터가 stamp 하던 것을 폐기하고, 후보가 실은 grant-trigger 태그(어댑터가
# DETECTED 시 emit 하는 그 태그)에서 **재구성**해 부여한다. 어댑터는 태그와 playbook 을 같은 브랜치에서 동시
# emit 했으므로 "태그 존재 ⟺ 부여"가 byte-faithful(stockbot.shared.contracts.grant_reconstruction 동형 규율·
# per-tag test_grant_reconstruction 박제). tag→playbook SSOT = strategy_catalog(derive_grant_trigger_map).
# 재구성한 playbook 과 cross-vote grant 는 전부 matrix_granted_playbooks 로 라우팅(부여 유일 출구·grant SSOT).
_GRANT_TRIGGER_MAP: dict[str, tuple[str, ...]] = derive_grant_trigger_map()


def _reconstruct_vote_grants(vote_tags: list[str]) -> list[str]:
    """이 vote 가 emit 한 grant-trigger 태그가 부여하는 engine-producer playbook 목록(결정론·태그 순서 무관).
    어댑터 stamp 폐기 승계 — vote.allowed_playbooks(리터럴) 대신 vote.votes 태그에서 부여를 재구성한다."""
    tags = set(vote_tags)
    return [pb for pb, tt in _GRANT_TRIGGER_MAP.items() if any(t in tags for t in tt)]
# 형상 태그(breakout_volume.gap_up_continuation_engine — 감지 시에만 emit) · 부정공시 hard-block 플래그
# (candidate_schema.RISK_FLAGS · enrich/fundamentals). 문자열은 1차 출처에서 확정(원칙 A).
_TAG_GAP_UP_CONTINUATION = "GAP_UP_CONTINUATION_DETECTED"
_FLAG_DISCLOSURE_BLOCK = "disclosure_block"
# catalyst 신선도 상한(초) — KR 정규장(~6.5h) 윈도우. 트레이더 catalyst_confirm 게이트
# (ActivationParams.catalyst_max_age_sec 기본 23400s)와 같은 크기의 emit-시점 신선도 컷(오래된 촉매는
# continuation thesis 아님). STR-17 부터 **값 SSOT 는 playbook_score.CATALYST_MAX_AGE_SEC** 다
# (채점기의 catalyst_freshness 축이 같은 상한을 쓰므로 사본 폐기). 미검증 prior·calibration 대상.


def _sort_allowed_playbooks(allowed_playbooks: list[str]) -> None:
    """allowed_playbooks 를 PLAYBOOK_ORDER canonical 순으로 정렬(in-place). 등재분 먼저(order 인덱스),
    미등재는 뒤(이름순) — vote/부여 순서 무관 동일 출력(결정론 계약, review 2026-06-10 MAJOR)."""
    order = {pb: i for i, pb in enumerate(PLAYBOOK_ORDER)}
    allowed_playbooks.sort(key=lambda pb: (order.get(pb, len(PLAYBOOK_ORDER)), pb))


def _positive_level(*values: float | None) -> bool:
    """인자 중 유한 양수가 하나라도 있으면 True (돌파 레벨 존재 여부 — bool 거부)."""
    for v in values:
        if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) and v > 0:
            return True
    return False


def _tag_event_continuation(
    votes: list[str],
    key_levels: dict[str, float],
    allowed_playbooks: list[str],
    risk_flags: list[str],
    bar,
) -> None:
    """S08 EVENT_CONTINUATION 복합 자격 게이트 (cross-vote·in-place·allowed_playbooks 부여).

    자격(전부 충족): 형상(GAP_UP_CONTINUATION_DETECTED vote) ∧ 뉴스 급증(NEWS_VELOCITY_SURGE vote) ∧
    catalyst 신선(0 < age ≤ 세션 윈도우) ∧ 돌파 레벨 유효(merged resistance|prior_high, 또는 writer
    가 백필할 bar.prior_high) ∧ 부정공시 hard-block 아님(disclosure_block). 하나라도 미충족 → 무부여
    (기존 vote-only 유지). 부여 시 canonical 재정렬. manage/stop 값은 무주입(strategy_spec S08=None —
    유형 반대방향 실증이라 중도 보간 기각).
    """
    if "EVENT_CONTINUATION" in allowed_playbooks:
        return  # 이미 부여(방어) — 중복 append 금지
    if _TAG_GAP_UP_CONTINUATION not in votes:
        return
    if TAG_NEWS_VELOCITY not in votes:
        return
    age = key_levels.get(KEY_CATALYST_AGE_SEC)
    if age is None or not (0.0 < age <= CATALYST_MAX_AGE_SEC):
        return
    if not _positive_level(
        key_levels.get("resistance"), key_levels.get("prior_high"),
        getattr(bar, "prior_high", None),
    ):
        return
    if _FLAG_DISCLOSURE_BLOCK in risk_flags:
        return
    _grant_ranker_playbook(allowed_playbooks, "EVENT_CONTINUATION")


def _grant_ranker_playbook(allowed_playbooks: list[str], playbook: str) -> None:
    """랭커-부여 진입권한의 유일한 합법 출구 — `_RANKER_GRANTED_PLAYBOOKS` 멤버십을 **집행**한다.

    검수 MINOR-2(2026-07-06): 핀 상수를 참조하지 않는 직접 append 는 firewall 핀을 침묵 우회할 수
    있었다(선언-only). 모든 랭커-부여는 이 함수를 거쳐야 하며, 미등록 playbook 은 fail-loud —
    핀 편집 없이 부여 표면을 넓힐 수 없다(same-commit diff 가시화 강제).
    """
    if playbook not in _RANKER_GRANTED_PLAYBOOKS:
        raise ValueError(
            f"ranker-granted playbook {playbook!r} not in _RANKER_GRANTED_PLAYBOOKS "
            f"{sorted(_RANKER_GRANTED_PLAYBOOKS)} — edit the pin in the same commit"
        )
    # SL1b: 부여는 매트릭스 grant SSOT 로 라우팅(cross-vote 랭커 행 = identity). firewall 핀 통과 후에만.
    for g in matrix_granted_playbooks(playbook):
        if g not in allowed_playbooks:
            allowed_playbooks.append(g)
    _sort_allowed_playbooks(allowed_playbooks)


# ── S09 VALUE_PULLBACK_BUY (CRR) cross-vote 자격 게이트 (2026-07-08) ───────────────────────────────
# CRR 형상 디텍터(crr_engine)는 후보별 vote 라 fundamentals/disclosure(질 필터 ⑤)를 못 본다 → 진입권한
# (VALUE_PULLBACK_BUY)은 vote 합류 후 랭커만 cross-vote 복합 자격으로 부여한다(S08 EVENT_CONTINUATION 동형).
# 이 grant 는 engine emits_playbooks 표면이 아니므로 firewall 이 `_RANKER_GRANTED_PLAYBOOKS` 로 별도 핀한다.
# disclosure 가 '평가됐다'는 증거(셋 중 하나) — 미배선/미평가면 셋 다 없음 → 질 판정 보류(falling-knife
# 방어: DART 미배선 시 우량 오염 차단, quality_reversal_cohort._DISCLOSURE_EVALUATED 동형 규율).
_DISCLOSURE_EVALUATED_TAGS = frozenset(
    {TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_WARN_RISK, TAG_DISCLOSURE_BLOCK_RISK}
)


def _tag_value_pullback_buy(
    votes: list[str],
    allowed_playbooks: list[str],
    risk_flags: list[str],
) -> None:
    """S09 VALUE_PULLBACK_BUY 복합 자격 게이트 (cross-vote·in-place·allowed_playbooks 부여).

    자격(전부 충족 = 하드 게이트, 완화 금지):
      ④ CRR 형상 확정(crr_engine 태그 CRR_RECLAIM_CONFIRMED) — 하락추세 종목의 투매소진+볼륨확장
         리클레임 종가(디텍터가 이미 볼륨/reclaim 을 집행). 없으면 무부여(단순 지지도달 = knife).
      ⑤ 질 필터(falling-knife 근본 차단): Piotroski 상위(FUND_QUALITY_STRONG) ∧ disclosure 평가됨
         (셋 중 하나) ∧ 차단공시 없음(¬DISCLOSURE_BLOCK_RISK vote ∧ ¬disclosure_block risk_flag) ∧
         상대강도(RS_LEADER). 하나라도 미충족 → 무부여(기존 CRR vote-only 유지·발화 0).
    manage/stop 값은 strategy_spec S09 에 실려 있다(랭커는 진입권한 부여만·정책 무접촉). 부여 시 canonical
    재정렬. is_crr=False 후보는 crr_engine 이 애초에 태그를 안 붙이므로 여기 도달 못 한다(이중 방어)."""
    if "VALUE_PULLBACK_BUY" in allowed_playbooks:
        return  # 이미 부여(방어) — 중복 append 금지
    vs = frozenset(votes)
    if TAG_CRR_RECLAIM_CONFIRMED not in vs:
        return  # 하드 ④ — CRR 형상 미확정
    # 하드 ⑤ 질 필터:
    if TAG_FUND_QUALITY_STRONG not in vs:
        return
    if not (_DISCLOSURE_EVALUATED_TAGS & vs):
        return  # disclosure 미평가(DART 미배선) = 우량 판정 보류(오염 차단)
    if TAG_DISCLOSURE_BLOCK_RISK in vs or _FLAG_DISCLOSURE_BLOCK in risk_flags:
        return  # 차단공시(상폐/횡령/거래정지) — hard-block
    if TAG_RS_LEADER not in vs:
        return  # 상대강도 미달(약세 종목 저점매수 = knife)
    _grant_ranker_playbook(allowed_playbooks, "VALUE_PULLBACK_BUY")


def _merge_level(levels: dict[str, float], key: str, value: float) -> None:
    # ingress 가드(review 2026-06-10): 양수 유한값만 병합. ①NaN은 min/max가 인자 순서
    # 의존이라 "결정론" 보장을 깨고(min(nan,x)=nan vs min(x,nan)=x) ②비양수/inf 1개가 writer
    # self-validate에서 파일 전체를 죽인다(quarantine 약속 위반 — 후보 1개 레벨 버그가 그 스캔의
    # 모든 후보를 잃게 함). 현 adapter 12곳은 전부 >0 가드를 갖지만(+inf는 통과) seam 차원에서
    # 차단·로깅(조용한 약화 아님 — 레벨은 optional 필드, 게이트/리스크 화이트리스트와 다름).
    if not (isinstance(value, (int, float)) and not isinstance(value, bool)
            and math.isfinite(value) and value > 0):
        log.warning("invalid key_level dropped at merge", extra={"key": key, "value": repr(value)})
        return
    cur = levels.get(key)
    if cur is None:
        levels[key] = value
    elif key in _LEVEL_MIN_KEYS or key in _MTF_LEVEL_MIN_KEYS or key in _PATTERN_TARGET_MIN_KEYS:
        levels[key] = min(cur, value)
    elif key in _LEVEL_MAX_KEYS or key in _MTF_LEVEL_MAX_KEYS:
        levels[key] = max(cur, value)
    # else: unknown key -> first-writer 유지(결정론; 새 레벨 키는 방향 분류에 등재할 것)
    # ⚠️ vp_poc/vp_vah/vp_val 은 **all-or-nothing 계약** — 위 ingress 가드가 셋 중 하나만 drop 해
    # partial 을 흘리면 writer self-validate(스키마 vp_* 트리플)가 파일 전체를 kill 한다. producer 는
    # compute_value_area 단일(셋 다 finite>0 보장·None 이면 셋 다 미방출)이라 현재 partial 경로 없음(§3-J lock).


# 지지 계열 키(buy-below·나쁜쪽 = 가장 가까운 지지는 max 값). plain + 멀티TF 네임스페이스 합집합 —
# trendline_support 는 위 _MTF_LEVEL_MIN_KEYS 에 포함되어 있어 자동 편입(SSOT 단일).
_SUPPORT_FAMILY_KEYS: frozenset[str] = _LEVEL_MIN_KEYS | _MTF_LEVEL_MIN_KEYS
_TRENDLINE_SUPPORT_KEY = "trendline_support"


def _refine_entry_strategy_trendline(
    entry_strategy: str | None, key_levels: dict[str, float], price: float | None
) -> str | None:
    """빗각 추세선이 이 후보의 **최근접(operative) 지지**일 때만 2차 라벨을 TRENDLINE_WAIT 로 정밀화.

    보수 가산 경로(회귀 0·B1): ①기존 파생 결과(resolve_entry_strategy)를 그대로 받고, ②trendline_support
    가 없거나 ③base 라벨이 SUPPORT_WAIT/None(지지-대기 자세) 이 아니면 **무변경**으로 반환한다 —
    돌파/리클레임/리테스트/반전확인 자세는 절대 뒤집지 않는다(support→breakout 류 카테고리 flip 금지).
    trendline_support 가 있는 지지-대기 후보 중에서도, **현재가 아래 지지 계열 중 최고값(=최근접 지지)**
    이 추세선일 때만 TRENDLINE_WAIT(가격이 눌림 시 먼저 닿는 operative 지지 = 추세선). 수평 지지가 더
    가까우면 그 수평 지지가 앵커라 SUPPORT_WAIT 유지. 순수·결정론(같은 입력 → 같은 출력).

    trendline_support 미보유 후보는 항상 base 라벨 그대로 → 기존 후보/기존 파생 테스트 byte-identical.
    """
    tl = key_levels.get(_TRENDLINE_SUPPORT_KEY)
    if tl is None or not _positive_level(tl):
        return entry_strategy
    if entry_strategy not in (None, EntryStrategyLabel.SUPPORT_WAIT.value):
        return entry_strategy  # 지지-대기 자세만 정밀화(다른 자세 flip 금지)
    if price is None or not (math.isfinite(price) and price > 0):
        return entry_strategy
    below = [
        v for k in _SUPPORT_FAMILY_KEYS
        if _positive_level(v := key_levels.get(k)) and v < price
    ]
    # tl ∈ below(자기 자신 포함) → tl >= max(below) ⟺ 추세선이 현재가 아래 최근접(최고) 지지.
    if below and tl >= max(below):
        return EntryStrategyLabel.TRENDLINE_WAIT.value
    return entry_strategy


def rank(
    candidates: list[ScoredCandidate],
    top_n: int | None = None,
    *,
    screener_thresholds: ScreenerThresholds | None = None,
) -> list[RankedCandidate]:
    """質(day/swing prior)·타이밍(scout) 결합 정렬, rank 1..N 부여. fail-soft 시 scout 단독 강등.

    ``screener_thresholds`` = A1~A3 숫자 게이트 검색식 floor(env 튜닝·미주입 시 prior 기본). trade-inert
    (측정축 cohort 태그만·랭킹/진입 무영향)."""
    ranked = [_build_ranked(c, screener_thresholds=screener_thresholds) for c in candidates]
    # 質·타이밍 결합 정렬(prior-first 2026-07-02): _apply_profile_scores가 day/swing 質(이론 prior 산출)을
    # scout(타이밍)와 equal-weight 결합해 context_score(정렬 키)를 산출 + intraday/swing score도 분리 주입.
    # fail-soft(trade-inert·S0 선례): 결합 실패가 candidate production을 막지 않게 격리(예외 시 _build_ranked의
    # scout 초기 context_score 유지 = 결합 포기·scout 단독 정렬로 안전 강등).
    try:
        _apply_profile_scores(ranked)
    except Exception as exc:
        log.warning(
            "profile_scores_failed",
            extra={"error_type": type(exc).__name__, "error": str(exc)},
        )
    # STR-17: 정렬키 = **플레이북 점수**(셋업별 채점) + 공통 context_score(보조). 아래 함수가
    # 둘을 각각 횡단면 rank pct 로 바꿔 available-mean 한다 — 플레이북 점수가 없는 후보는 종전과
    # 같은 context 단독 정렬(결측이 순위를 끌어내리지 않음·available-weight 규율).
    selection = _selection_scores(ranked)
    # tie-break: 정렬 점수 동률이면 symbol로 결정론(측정 재현성).
    ranked.sort(
        key=lambda r: (
            -selection[r.scored.classified.scout.symbol],
            r.scored.classified.scout.symbol,
        )
    )
    for i, r in enumerate(ranked):
        r.rank = i + 1
    if top_n is not None:
        ranked = ranked[:top_n]
    return ranked


#: 축이 성립한 배치에서 그 축의 값이 없는 후보에 넣는 **중립 rank pct**(mid-rank 백분위의 중앙).
#: 값을 발명한 게 아니라 0~100 rank 척도의 중점이다.
_NEUTRAL_RANK_PCT = 50.0


def _selection_scores(ranked: list[RankedCandidate]) -> dict[str, float]:
    """정렬키 산출 — 플레이북 점수 rank pct 와 context_score rank pct 의 available-mean.

    **왜 rank pct 인가**: 플레이북 점수(셋업별 available-weight 평균)와 context_score(scout·質
    rank 평균)는 스케일이 다르다 — 원값을 섞으면 어느 축이 세게 먹는지가 그날 분포에 좌우된다.
    각각 횡단면 mid-rank 로 바꾼 뒤 등가중 평균하는 것은 이 파일이 이미 ``context_score`` 산출에
    쓰는 규율(rank-then-mean·sign-only·curve-fit 0) 그대로다.

    **결측 규율**: 플레이북 점수가 없는 후보(진입권한 미부여·채점 축 부족)는 그 축에 **중립
    rank 50** 을 넣는다 — 0 점 강등도 면죄부도 아니다. 구 코드는 그 후보를 context rank 단독으로
    평균했는데, 그러면 context 90·playbook 없음 후보가 90 점이 되고 context 90·playbook 50 후보는
    70 점이 되어 **점수가 없는 쪽이 이긴다**(결측이 프리미엄). 두 축을 섞겠다고 정한 이상 한 축이
    빠진 후보는 그 축에서 평균이어야 한다.

    횡단면 표본 부족(N<30)·zero-dispersion 이면 rank 가 **전원** None 이라 축 자체가 성립하지
    않는다 — 그때는 중립값을 넣지 않고 ``context_score`` 원값으로 폴백한다(rank pct 는
    context_score 의 단조 변환이라 정렬 결과는 STR-17 이전과 같다·회귀 없음).
    """
    ctx_by_sym = {r.scored.classified.scout.symbol: r.context_score for r in ranked}
    pb_by_sym: dict[str, float | None] = {
        r.scored.classified.scout.symbol: r.playbook_score for r in ranked
    }
    ctx_rank = normalize_batch(ctx_by_sym)
    pb_rank = normalize_batch(pb_by_sym)
    # 축이 성립했는가(한 명이라도 rank 가 났는가) — 전원 None 이면 그 축은 이 배치에서 없는 축이다.
    pb_axis_live = any(v is not None for v in pb_rank.values())
    out: dict[str, float] = {}
    for sym, ctx in ctx_by_sym.items():
        pb = pb_rank.get(sym)
        if pb is None and pb_axis_live:
            pb = _NEUTRAL_RANK_PCT
        parts = [x for x in (pb, ctx_rank.get(sym)) if x is not None]
        out[sym] = sum(parts) / len(parts) if parts else ctx
    return out


_SELECTION_FAMILIES: tuple[str, ...] = ("intraday", "swing", "event")


def prioritize_family_balanced_candidates(
    ranked: list[RankedCandidate], top_n: int,
) -> list[RankedCandidate]:
    """Put a family-balanced selected prefix ahead of the untouched remainder.

    At least one distinct candidate from every available intraday/swing/event family is reserved
    when the slot count permits. Remaining slots use each candidate's best family-specific score;
    ``context_score`` is blended in so reliability shrinkage remains part of selection. Original
    ``rank`` and context display fields are not rewritten.
    """
    if top_n <= 0 or not ranked:
        return list(ranked)
    limit = min(top_n, len(ranked))
    by_family = {
        family: sorted(
            (r for r in ranked if family in _candidate_selection_families(r)),
            key=lambda r: (-_family_selection_score(r, family), r.rank),
        )
        for family in _SELECTION_FAMILIES
    }
    available_families = [family for family in _SELECTION_FAMILIES if by_family[family]]
    selected_symbols: set[str] = set()
    selected: list[RankedCandidate] = []

    if limit >= len(available_families):
        for family in available_families:
            # A multi-family candidate already selected satisfies this family's minimum quota.
            if any(family in _candidate_selection_families(r) for r in selected):
                continue
            pick = next(
                (r for r in by_family[family] if _ranked_symbol(r) not in selected_symbols),
                None,
            )
            if pick is not None:
                selected.append(pick)
                selected_symbols.add(_ranked_symbol(pick))

    remaining = sorted(
        (r for r in ranked if _ranked_symbol(r) not in selected_symbols),
        key=lambda r: (-_best_family_selection_score(r), r.rank),
    )
    for candidate in remaining:
        if len(selected) >= limit:
            break
        selected.append(candidate)
        selected_symbols.add(_ranked_symbol(candidate))
    selected.sort(key=lambda r: (-_best_family_selection_score(r), r.rank))
    unselected = [r for r in ranked if _ranked_symbol(r) not in selected_symbols]
    return [*selected, *unselected]


def _ranked_symbol(candidate: RankedCandidate) -> str:
    return candidate.scored.classified.scout.symbol


def _candidate_selection_families(candidate: RankedCandidate) -> frozenset[str]:
    types = set(candidate.scored.classified.candidate_types)
    families: set[str] = set()
    # STR-3(2026-09-15): 단타 유형 폐기 후 장중 코호트는 갭 지속(GAP_FOLLOW) 하나다.
    if "GAP_FOLLOW" in types:
        families.add("intraday")
    if types & {"SWING_BREAKOUT", "SWING_PULLBACK", "SWING_TREND"}:
        families.add("swing")
    if "EVENT_DRIVEN" in types:
        families.add("event")
    return frozenset(families)


def _family_selection_score(candidate: RankedCandidate, family: str) -> float:
    if family == "intraday":
        raw = candidate.intraday_potential_score
    elif family in {"swing", "event"}:
        raw = candidate.swing_context_score
    else:
        raw = candidate.context_score
    return (raw + candidate.context_score) / 2.0


def _best_family_selection_score(candidate: RankedCandidate) -> float:
    families = _candidate_selection_families(candidate)
    if not families:
        return candidate.context_score
    return max(_family_selection_score(candidate, family) for family in families)


def to_signals(ranked: list[RankedCandidate], as_of: str) -> list[Signal]:
    """랭킹 산출을 A2 Signal 계약(conviction[-1,1]+thesis+abstain+date-as-of)으로 투영(표준화
    레이어·trade-inert). 재스케일만 — 새 가중치/prior 상수 0(signal_contract.project_signal·D3-5).

    현 시점 호출부 없음이 정상(계약 레이어의 상류 앵커) — S5 learn·US 이식·후속 랭킹 개편이 소비.
    look-ahead 계약상 ``as_of``(date)를 호출부가 명시해야 한다(RankedCandidate 는 date 미보유)."""
    return [project_signal(r, as_of) for r in ranked]


def _apply_profile_scores(ranked: list[RankedCandidate]) -> None:
    """횡단면 batch 정규화 + day/swing profile 결합 → intraday/swing score 분리 주입 + 質·타이밍 결합으로
    context_score(정렬 키) 산출(prior-first·flow/04).

    質 = day/swing profile(**day는 횡단면 mid-rank linear monotone·swing은 per-candidate band/ordinal 스코어러**
    [비단조 reversion — 횡단면 rank가 부호를 잘못 인코딩, 박사토론 §10]). context_score = scout·quality 각각
    횡단면 rank pct → available-mean(質 부재/N<30/zero-disp → scout rank 단독 또는 scout raw fallback·honest).
    profile coverage 부족이면 intraday/swing score는 scout fallback(float 계약·§3 None 금지). 質은
    raw_factors 채널로만 반영한다(owner D1). fail-soft는 호출부 rank().
    """
    if not ranked:
        return
    # 1. per-candidate raw_factors 수집(measurement vote union + 이미 emit된 cohort 태그 도출 ordinal)
    raw_by_sym: dict[str, dict[str, float]] = {}
    for r in ranked:
        merged: dict[str, float] = {}
        for v in r.scored.specialist_votes:
            merged.update(v.raw_factors)
        # 이미 emit된 cohort 태그(engine_votes)에서 swing ordinal 도출 — §169 중복 금지(상태 compute
        # 재호출 안 함·태그 READ만 = trade-inert). 맵별 후보당 최대 1개 태그(상호배타) → 첫 매칭 종료.
        # 태그 부재 → 해당 raw absent(family/sub-signal 부재 = available-mean에서 제외, 0으로 안 끌어내림).
        for tag_map, raw_key in _TAG_ORDINAL_FACTORS:
            for tag, ord_val in tag_map.items():
                if tag in r.engine_votes:
                    merged[raw_key] = ord_val
                    break
        raw_by_sym[r.scored.classified.scout.symbol] = merged
    # 2. day: factor별 횡단면 정규화(mid-rank pct·N<30/zero-disp → None) — linear monotone 신호
    day_normalized: dict[str, dict[str, float | None]] = {
        f: normalize_batch({sym: raw_by_sym[sym].get(f) for sym in raw_by_sym}) for f in DAY_PROFILE
    }
    # 3. day profile 결합(available-weight 재정규화·coverage<0.6 → None)
    day = combine_profile(day_normalized, DAY_PROFILE)
    # 4. swing: family 2-level 합성(family 내 available-mean → family 간 available-mean·§10/§156).
    swing, swing_reliability = _swing_family_scores(raw_by_sym)
    day_reliability = {
        sym: EvidenceReliability.from_counts(
            sum(day_normalized[f].get(sym) is not None for f in DAY_PROFILE),
            len(DAY_PROFILE),
        )
        for sym in raw_by_sym
    }
    # 5. score 주입(None → scout fallback·float 계약) + 質(day/swing available-mean·실 prior만) 수집
    quality_by_sym: dict[str, float | None] = {}
    scout_by_sym: dict[str, float | None] = {}
    for r in ranked:
        sym = r.scored.classified.scout.symbol
        scout = r.scored.classified.scout.scout_score
        d = day.get(sym)
        s = swing.get(sym)
        r.intraday_potential_score = round(d if d is not None else scout, 2)
        r.swing_context_score = round(s if s is not None else scout, 2)
        # 質 랭킹에는 coverage reliability를 적용한다. raw 표시 점수는 위에서 그대로 보존하되,
        # 단일 family 100이 5개 독립 family 100과 같은 확신으로 취급되지 않게 중립 50으로 수축한다.
        reliable_day = _shrink_toward_neutral(d, day_reliability[sym])
        reliable_swing = _shrink_toward_neutral(s, swing_reliability[sym])
        quals = [x for x in (reliable_day, reliable_swing) if x is not None]
        quality_by_sym[sym] = sum(quals) / len(quals) if quals else None
        scout_by_sym[sym] = scout
    # 6. 質·타이밍 결합 → context_score(정렬 키). prior-first(대표님 2026-07-02): 이론 prior로 산출된
    #    day/swing 質을 타이밍(scout)과 **equal-weight 결합**해 랭킹에 반영(research.md §4·§13 rank-then-mean·
    #    sign-only·curve-fit 0). scout·quality 각각 횡단면 rank pct → available-mean(質 부재 후보는 scout rank
    #    단독 = 결측이 순위를 끌어내리지 않음·available-weight 규율). N<min_obs/zero-disp → rank None →
    #    scout raw fallback(honest·N≥30 규율). context_score 는 STR-17 정렬키의 **보조축**이고
    #    주축은 playbook_score 다(_selection_scores).
    scout_rank = normalize_batch(scout_by_sym)
    quality_rank = normalize_batch(quality_by_sym)
    for r in ranked:
        sym = r.scored.classified.scout.symbol
        scout = r.scored.classified.scout.scout_score
        parts = [x for x in (scout_rank.get(sym), quality_rank.get(sym)) if x is not None]
        r.context_score = round(sum(parts) / len(parts), 2) if parts else round(scout, 2)


def _swing_family_scores(
    raw_by_sym: dict[str, dict[str, float]],
) -> tuple[dict[str, float | None], dict[str, EvidenceReliability]]:
    """swing family 2-level 합성(§10/§156). family 내 available factor band score의 mean → family 간
    available family score의 mean. equal-within-family·equal-across-family(sign-only·과적합 0). 가용
    factor/family 전무 → None(scout fallback). 횡단면 rank 아님 = per-candidate band/ordinal scorer.

    coverage 게이트(combine_profile 0.60)를 쓰지 않는 이유: 같은 family에 다(多) factor가 있을 때
    단일-factor만 가진 후보가 coverage<0.6로 fallback되어 분리를 잃는다(§10 "단일 linear dict 못 둠").
    family 단위 available-mean은 신호 1개라도 그 family의 적합도를 정직히 반영.
    """
    out: dict[str, float | None] = {}
    reliability: dict[str, EvidenceReliability] = {}
    for sym, raw in raw_by_sym.items():
        fam_scores: list[float] = []
        for scorers in SWING_FAMILIES.values():
            factor_scores = [s for f, fn in scorers.items() if (s := fn(raw.get(f))) is not None]
            if factor_scores:
                fam_scores.append(sum(factor_scores) / len(factor_scores))
        out[sym] = sum(fam_scores) / len(fam_scores) if fam_scores else None
        reliability[sym] = EvidenceReliability.from_counts(len(fam_scores), len(SWING_FAMILIES))
    return out, reliability


def _shrink_toward_neutral(
    score: float | None, reliability: EvidenceReliability,
) -> float | None:
    """Shrink an available 0-100 score toward neutral by independent-family coverage."""
    if score is None:
        return None
    return 50.0 + (score - 50.0) * reliability.coverage


def _tag_value_cohorts(votes: list[str], candidate: ScoredCandidate, bar) -> None:
    """value cohort 태그 in-place (cohort 측정축·trade-inert·family 무접촉). flow/04 분해(핫스팟#2 책임7).

    VALUE_PULLBACK 3층(quality_reversal) + 긴 TF 지지 BEAR_ACCUMULATE_NEAR(flow/03 1단계-2). 로직 변경 0.
    """
    cohort_tags = compute_quality_reversal_cohort(votes)
    votes.extend(cohort_tags)
    daily_history = candidate.classified.completed_daily_history or ()
    htf_zone = compute_htf_support_zone(daily_history, price=bar.close, atr=bar.atr_14)
    votes.extend(compute_bear_accumulate(cohort_tags, htf_zone))
    # 1단계-3: 지지 zone 상태(hold/broken/reclaim) cohort 태그 — bear-accumulate cohort를 상태로 층화
    # (reclaim=반전 진입·broken=회피). family={}·랭킹 inert·forward 측정용(원칙 G).
    votes.extend(compute_support_zone_state_tags(daily_history, htf_zone))


def _merge_specialist_votes(
    candidate: ScoredCandidate,
) -> tuple[list[str], dict[str, float], dict[str, dict[str, float]], list[str], list[str], list[str]]:
    """specialist vote 합집합 병합 + playbook 결정론 정렬 (flow/04 분해 책임3·4, 로직 변경 0).

    각 specialist vote의 votes/key_levels(보수 병합)/playbook_levels(thesis 짝)/activation/risk 를
    dedup-append 순서 보존으로 합친다. **진입권한(allowed_playbooks)은 어댑터 stamp(폐기)가 아니라 vote 태그
    재구성 → 매트릭스 grant 로 부여**(SL1b·부여 유일 지점). engine-producer playbook 만 여기서 부여하고
    cross-vote grant(EVENT_CONTINUATION·VALUE_PULLBACK_BUY)는 _build_ranked 의 _tag_* 게이트가 담당한다.
    allowed_playbooks 는 PLAYBOOK_ORDER canonical 순(vote 순서 무관 동일 출력).
    """
    votes: list[str] = []
    key_levels: dict[str, float] = {}
    playbook_levels: dict[str, dict[str, float]] = {}
    activation_conditions: list[str] = []
    risk_flags: list[str] = []
    allowed_playbooks: list[str] = []

    for vote in candidate.specialist_votes:
        votes.extend(vote.votes)
        for k, v in vote.key_levels.items():
            _merge_level(key_levels, k, v)
        # SL1b: 이 vote 가 부여하는 engine-producer playbook = vote 태그 재구성 → 매트릭스 grant(identity).
        # 어댑터가 태그와 playbook 을 같은 브랜치에서 emit 했으므로 vote.allowed_playbooks 와 byte-identical.
        vote_grants = [
            g for p in _reconstruct_vote_grants(vote.votes)
            for g in matrix_granted_playbooks(p)
        ]
        if vote.key_levels:
            # thesis 짝 보존(M1): 이 vote 가 부여한 playbook 의 진입 레벨 = 이 vote 의 레벨.
            # 같은 playbook을 둘 이상이 부여하면 위와 동일한 보수 병합(결정론).
            for p in vote_grants:
                paired = playbook_levels.setdefault(p, {})
                for k, v in vote.key_levels.items():
                    _merge_level(paired, k, v)
        for c in vote.activation_conditions:
            if c not in activation_conditions:
                activation_conditions.append(c)
        for f in vote.risk_flags:
            if f not in risk_flags:
                risk_flags.append(f)
        for p in vote_grants:
            if p not in allowed_playbooks:
                allowed_playbooks.append(p)

    # 결정론 정렬(review 2026-06-10 MAJOR): vote 순서대로 쌓인 playbook은 엔진 등록 순서에
    # 의존 → watcher primary(=[0])가 흔들려 같은 vote 집합이 PULLBACK_LIMIT vs WATCH로 갈렸다
    # (실행 실증). PLAYBOOK_ORDER(스키마 canonical) 순으로 정렬 — vote 순서 무관 동일 출력.
    # 미등재 playbook은 화이트리스트 검증(writer quarantine)이 어차피 거르지만, 정렬은 robust하게
    # 등재분 먼저 + 미등재는 뒤(이름순).
    _sort_allowed_playbooks(allowed_playbooks)

    return votes, key_levels, playbook_levels, activation_conditions, risk_flags, allowed_playbooks


# ── 후보 결정론 등급 A/B/C (DK-18 S7(b) — "꿀종목 선별층") ──────────────────────
# 계산 SSOT 는 **커널** ``stockbot.shared.quant.candidate_grade`` 다(S11-g 승격 — 미장이 계층 경계상
# ``stockbot.strategies`` 를 import 할 수 없어 같은 등급을 매기려면 복제뿐이었다). 여기 남는 것은 KR
# **어휘 주입** 어댑터 하나뿐이다: 검색식 15종·리더 태그·리더십 rating 키가 KR SSOT 에 그대로
# 붙어 있으므로 어휘가 바뀌어도 사본이 생기지 않는다.
#
# 재료는 **이미 산출된 사실 4축**이고 새 계산·새 fetch 는 0 이다. 등급은 랭킹·사이징·진입에
# 일절 들어가지 않는다(측정 없는 가중 금지·원칙 E/G) — 표시 + forward 측정 등재 전용이며,
# 그 사실은 ``test_candidate_grade_does_not_affect_ranking`` 뮤테이션 테스트가 잠근다.
# 결측(축을 못 쟀다) 처리·컷오프 env·절대 컷의 근거는 커널 모듈 도크스트링이 소유한다.

# KR 리더십 축이 읽는 횡단면 rating 키(하나라도 실려 있으면 "쟀다"). raw_factor 이름 SSOT =
# 각 factor 생산자(rs_rating · residual momentum enrich)이며 여기서 문자열을 새로 만들지 않는다.
_KR_LEADERSHIP_RATING_KEYS = frozenset({"rs_rating", "residual_mom_rating"})


def compute_candidate_grade(
    votes: list[str],
    candidate_types: tuple[str, ...] | list[str],
    *,
    support_zone_count: int | None,
    raw_factor_keys: frozenset[str],
    playbook_score: float | None,
) -> CandidateGrade:
    """KR 어휘를 커널 등급 산출기에 먹이는 얇은 어댑터(계산은 커널이 소유).

    ``raw_factor_keys`` 는 이 후보에 실제로 실린 raw_factor 이름 집합이다 — 상대강도 rating 이
    하나도 없으면(오늘처럼 RS 맵이 비면) 리더십 축은 "리더 아님"이 아니라 **결측**이다.
    ``playbook_score`` 는 STR-17 플레이북 채점 결과(None = 채점 가능한 playbook 부재 = 결측).
    """
    return kernel_compute_candidate_grade(
        votes,
        candidate_types,
        support_zone_count=support_zone_count,
        leadership_measured=bool(raw_factor_keys & _KR_LEADERSHIP_RATING_KEYS),
        screener_tags=SCREENER_TAGS,
        leader_tags=(TAG_RS_LEADER, TAG_COUNTER_TREND_LEADER),
        playbook_score=playbook_score,
    )


def _tag_confluence_cohorts(
    votes: list[str], key_levels: dict[str, float], candidate: ScoredCandidate, bar
) -> tuple[int | None, int | None]:
    """support/resistance confluence cohort 태그 in-place (flow/04 분해 책임5·6, 로직 변경 0).

    cohort 측정축·trade-inert·family 무접촉. 현재가 이하 지지(LEVEL_CONFLUENCE_n)·현재가 위 저항
    (RESISTANCE_CONFLUENCE_n) zone count 를 votes 태그 + flat key_levels(zone_lo/hi/count)로 표면화.

    반환값 = **관측된 (지지, 저항) zone count**(zone 자체가 없으면 None = 못 쟀다). 태그/key_levels
    는 종전대로 count>=2 일 때만 붙으므로 부착 출력은 무변경이고, 이 반환값만 등급 산출기(지지)와
    STR-17 채점기의 ``level_strength`` 축(돌파=저항·눌림=지지)이 "count 1 = 측정된 낮은 밀집" 과
    "zone 부재 = 결측" 을 구분하는 데 쓴다(원칙 D).
    """
    # S3: support confluence cohort 태그(cohort 측정축·trade-inert, family 무접촉). 여러 specialist가
    # 병합 전 개별 emit한 buy-below 지지 좌표(_LEVEL_MIN_KEYS)를 ATR-비례로 클러스터링 → 몇 개의 독립
    # 지지가 한 가격대에 겹치는가(confluence_count)를 engine_votes 버킷 태그로 표면화. "단일 vs 범위"
    # 측정축(원칙 G — count↑→바운스 hit↑인지는 M1 forward로). 랭킹/진입 무영향(votes 태그만).
    support_cands: list[float] = []
    for vote in candidate.specialist_votes:
        for k in _LEVEL_MIN_KEYS:
            lv = vote.key_levels.get(k)
            if lv is not None:
                support_cands.append(lv)
    confl = compute_level_confluence(support_cands, price=bar.close, atr=bar.atr_14)
    # 현재가 '이하'(지지) confluence zone만 태그한다(review 2026-06-11 MINOR: max_count는
    # price-agnostic이라 현재가 위 저항선 클러스터도 카운트→바운스 cohort 오염). nearest_support_zone
    # = center<=price 가장 가까운 지지 zone → 그 count가 "buy-below 지지 밀집도" 측정축.
    zone = confl.nearest_support_zone
    support_zone_count = zone.count if zone is not None else None
    if zone is not None and zone.count >= 2:
        votes.append(f"LEVEL_CONFLUENCE_{zone.count}")
        # 지지 confluence zone(lo/hi/count)을 flat key_levels에 stamp — watcher(L1)가 진입 기하
        # (target=zone_hi·stop floor=zone_lo)로, sizer(L2)가 stop 깊이로 소비할 candidate-level
        # 좌표. zone은 여러 thesis의 support 좌표 집계라 per-playbook 아닌 flat에만 둔다. count는
        # 측정축(LEVEL_CONFLUENCE_n과 동일 값). 이 슬라이스(W)선 trade-inert(소비자 없음·진입 무영향).
        key_levels["support_zone_lo"] = zone.lo
        key_levels["support_zone_hi"] = zone.hi
        key_levels["support_zone_count"] = zone.count

    # A-2-6: resistance(break-ABOVE) confluence cohort 태그(cohort 측정축·trade-inert, family 무접촉).
    # 16 차트패턴 adapter(_breakout_vote)는 패턴별 돌파 기준(box_top/pivot/neckline/52w high/flag_upper/
    # upper_line…)을 전부 "resistance" 키 하나로 정규화해 emit → 그 좌표들이 한 가격대에 몇 개나 겹치는가
    # = "돌파해야 할 벽의 두께". support confluence와 대칭(현재가 '위' nearest zone). vwap은 동적
    # 지지/저항이라 돌파 confluence에서 제외(_RESISTANCE_CONFLUENCE_KEYS = _LEVEL_MAX_KEYS - {vwap}).
    # 측정축(원칙 G — count↑→돌파 follow-through↑인지는 forward verdict로). 랭킹/진입 무영향(votes 태그 +
    # flat key_levels만).
    resistance_cands: list[float] = []
    for vote in candidate.specialist_votes:
        for k in _RESISTANCE_CONFLUENCE_KEYS:
            lv = vote.key_levels.get(k)
            if lv is not None:
                resistance_cands.append(lv)
    rconfl = compute_level_confluence(resistance_cands, price=bar.close, atr=bar.atr_14)
    rzone = rconfl.nearest_resistance_zone
    resistance_zone_count = rzone.count if rzone is not None else None
    if rzone is not None and rzone.count >= 2:
        votes.append(f"RESISTANCE_CONFLUENCE_{rzone.count}")
        key_levels["resistance_zone_lo"] = rzone.lo
        key_levels["resistance_zone_hi"] = rzone.hi
        key_levels["resistance_zone_count"] = rzone.count
    return support_zone_count, resistance_zone_count


def _screener_context(bar, thresholds: ScreenerThresholds | None) -> ScreenerContext:
    """bar 숫자 특성 → ScreenerContext(A1~A3·B3 숫자 게이트 검색식 입력). trade-inert.

    turnover = universe/reject 와 동일 basis(resolve_turnover_krw: 공식 거래대금→close*volume proxy→None).
    atr_pct = atr14/close(close≤0/비유한 = None·honest·날조 금지). None floor 입력은 그 검색식만 불매칭.
    새 데이터 fetch 0 — 같은 bar 소스 재사용.
    """
    close = float(bar.close)
    turnover = resolve_turnover_krw(bar.turnover_krw, close, float(bar.volume))
    atr_pct = (
        bar.atr_14 / close
        if (math.isfinite(close) and close > 0 and math.isfinite(bar.atr_14))
        else None
    )
    return ScreenerContext(
        turnover_krw=turnover,
        market_cap_krw=bar.market_cap_krw,
        rvol=bar.rvol,
        atr_pct=atr_pct,
        thresholds=thresholds or ScreenerThresholds(),
    )


def _build_ranked(
    candidate: ScoredCandidate, *, screener_thresholds: ScreenerThresholds | None = None
) -> RankedCandidate:
    # 랭킹·schema score 3필드 전부 측정된 scout_score(intraday/swing 분별자 미측정 → 동일값,
    # 정직. schema v2에서 nullable/selection_score 분리는 별도).
    scout_score = candidate.classified.scout.scout_score

    votes, key_levels, playbook_levels, activation_conditions, risk_flags, allowed_playbooks = (
        _merge_specialist_votes(candidate)
    )

    bar = candidate.classified.scout.bar
    # S08(2026-07-06): cross-vote 복합 자격 시 EVENT_CONTINUATION 진입권한 부여(랭커-부여 표면).
    # merge 직후·activation 병합(아래) 전에 실행 → EVENT_CONTINUATION 의 activation_required
    # (catalyst_confirm·rvol_confirm)가 by_playbook 로 정상 합류. confluence 태그와 독립(raw vote 기반).
    _tag_event_continuation(votes, key_levels, allowed_playbooks, risk_flags, bar)
    # 책임5·6 (support/resistance confluence). 반환 = 관측된 (지지, 저항) zone count(None=zone 부재).
    support_zone_count, resistance_zone_count = _tag_confluence_cohorts(
        votes, key_levels, candidate, bar
    )

    # value cohort(VALUE_PULLBACK 3층 + 긴 TF 지지 BEAR_ACCUMULATE) — 책임7.
    _tag_value_cohorts(votes, candidate, bar)

    # S09(2026-07-08): CRR 형상(crr_engine 태그) ∧ 질 필터(cross-vote — Piotroski/disclosure/상대강도) 시
    # VALUE_PULLBACK_BUY 진입권한 부여(랭커-부여 표면·S08 동형). merge 직후·activation 병합(아래) 전 실행 →
    # VALUE_PULLBACK_BUY 의 activation_required(level_respect)가 by_playbook 로 정상 합류.
    _tag_value_pullback_buy(votes, allowed_playbooks, risk_flags)

    # A-발굴 검색식 레이어(2026-07-09): 명명 검색식(기존 이진 태그 AND/OR 조합) 매칭 시 SCREENER_*
    # cohort 태그 부착(family={}·측정축·랭킹/진입 무영향). 전 cohort-tagger 뒤에 실행 → 통합 votes
    # 최종본을 읽는다. 숫자 게이트 검색식(A1~A3)엔 bar 에서 구성한 ScreenerContext(거래대금·시총·rvol·
    # atr%)를 함께 넘긴다. forward edge로 "어느 검색식이 강세주를 잘 잡나" 사후 검증(원칙 G).
    # ``death_receipts=True``: 미매칭 검색식마다 첫 사망 게이트 1개(SCREENER_*_DIED_AT_*) — 0발화
    # 검색식의 병목을 후보 파일에서 바로 읽는다(종전엔 역산 전용). 검색식당 1개 상한.
    votes.extend(
        compute_screener_cohorts(
            votes,
            context=_screener_context(bar, screener_thresholds),
            death_receipts=True,
        )
    )

    # S3 SL1a(2026-07-11): 2단 전략 라벨 도출(1차 스캔 전략 provenance + 2차 진입 대기 상태). 전
    # cohort-tagger·screener extend 뒤에 실행 → 통합 votes 최종본을 읽는다(SCREENER_* cohort 우선순위 정확).
    # trade-inert(표시·매트릭스 키 전용·랭킹 점수/정렬 무영향, 원칙 G). SL1b: 2차 라벨은 primary 스캔
    # 전략으로 스캔→진입 정합 매트릭스를 lookup(scan-strategy 조건부·D3-2 — 일률 적용 폐기).
    scan_strategy, scan_strategies = derive_scan_strategy(
        votes, candidate.classified.candidate_types
    )
    entry_strategy = resolve_entry_strategy(scan_strategy)
    # B1(2026-07-12): 빗각 추세선이 최근접 지지인 지지-대기 후보만 TRENDLINE_WAIT 로 정밀화(가산·회귀 0).
    # bar.close = 스캔순간 완료봉 종가(producer price 와 동일 basis). trendline 미보유 후보는 무변경.
    entry_strategy = _refine_entry_strategy_trendline(entry_strategy, key_levels, bar.close)

    # SCAN-7: vote 합집합에 archetype별 baseline activation 조건 병합(책임8). 패턴 미검출 candidate도
    # candidate_type에 맞는 트레이더 진입 게이트(예: SWING_BREAKOUT→rvol_confirm)를 갖게 보장.
    # mean-reversion은 rvol_confirm 미요구(activation_policy 참조). 책임경계 A: recall 무영향.
    activation_conditions = merge_activation_conditions(
        activation_conditions,
        candidate.classified.candidate_types,
        allowed_playbooks,
        # 신호가용성 게이팅(2026-06-29): orb_hold(orb_high)·pre_range_hold(premarket_high)·
        # catalyst_confirm(catalyst_age_sec) 같은 신호-의존 트리거는 그 정적 신호가 이 후보의
        # key_levels에 실제 있을 때만 required로 단다. 없으면 진입 시점 영구 NA hard-block →
        # would_trigger 영구 False(섀도우/실거래 진입 0)를 만들기 때문(원칙 D — dead gate 금지).
        available_levels=frozenset(key_levels),
    )

    # STR-17 플레이북 채점: 전 cohort/screener 태그 부착이 끝난 votes 최종본 + 병합 key_levels 를
    # 읽어 **이 후보의 primary 진입권한 playbook** 을 그 셋업 자신의 축으로 채점한다(새 계산 0 —
    # 이미 산출된 사실만 재사용). 진입권한이 없거나 미등록 playbook 이면 None(honest 결측).
    playbook_score = _score_primary_playbook(
        candidate,
        votes=votes,
        key_levels=key_levels,
        allowed_playbooks=allowed_playbooks,
        bar=bar,
        support_zone_count=support_zone_count,
        resistance_zone_count=resistance_zone_count,
    )

    # 후보 결정론 등급(S7(b) 4축 + STR-17 PLAYBOOK_SCORE 축 = 5축): 전 cohort/screener 태그 부착이
    # 끝난 votes 최종본을 읽는다. RankedCandidate 스탬프 → candidate_writer 가 계약 필드로 전파.
    candidate_grade = compute_candidate_grade(
        votes,
        candidate.classified.candidate_types,
        support_zone_count=support_zone_count,
        raw_factor_keys=frozenset(
            k for v in candidate.specialist_votes for k in v.raw_factors
        ),
        playbook_score=playbook_score.score if playbook_score is not None else None,
    )

    return RankedCandidate(
        scored=candidate,
        rank=0,  # assigned after sort
        context_score=round(scout_score, 2),
        intraday_potential_score=round(scout_score, 2),
        swing_context_score=round(scout_score, 2),
        engine_votes=list(dict.fromkeys(votes)),
        key_levels=key_levels,
        playbook_levels=playbook_levels,
        activation_conditions=activation_conditions,
        risk_flags=risk_flags,
        allowed_playbooks=allowed_playbooks,
        scan_strategy=scan_strategy,
        scan_strategies=scan_strategies,
        entry_strategy=entry_strategy,
        candidate_grade=candidate_grade,
        playbook_score=playbook_score.score if playbook_score is not None else None,
        score_breakdown=playbook_score.to_dict() if playbook_score is not None else None,
    )


def _score_primary_playbook(
    candidate: ScoredCandidate,
    *,
    votes: list[str],
    key_levels: dict[str, float],
    allowed_playbooks: list[str],
    bar,
    support_zone_count: int | None,
    resistance_zone_count: int | None,
) -> PlaybookScore | None:
    """primary 진입권한 playbook 을 **그 셋업이 선언한 축**으로 채점(STR-17).

    primary 선택은 watcher/conviction 과 **같은 함수**(``select_primary_playbook``)를 쓴다 —
    스캔이 채점한 셋업과 트레이더가 진입할 셋업이 갈리면 점수가 다른 것을 재게 된다. 스캔 시점엔
    후보 ``style`` 이 아직 없어 ``style=None``(= canonical 정렬 ``[0]``)이고, 단타 폐기 후 출하
    레지스트리가 전부 스윙이라 style 분기가 이 시점에 값을 바꾸지 않는다.

    진입권한 0 개 · 미등록 playbook · 축 미선언 → None(honest 결측 — 랭킹은 ``context_score`` 로,
    등급은 PLAYBOOK_SCORE 축 결측으로 정직 강등된다).
    """
    primary = select_primary_playbook(allowed_playbooks, style=None)
    if primary is None:
        return None
    spec = resolve_strategy(primary)
    if spec is None or not spec.score_axes:
        return None
    return score_playbook(
        spec.score_axes,
        PlaybookScoreInput(
            playbook=primary,
            archetype=spec.archetype,
            price=bar.close,
            atr=bar.atr_14,
            rvol=bar.rvol,
            raw_factors={k: v for vote in candidate.specialist_votes
                         for k, v in vote.raw_factors.items()},
            votes=frozenset(votes),
            key_levels=key_levels,
            trigger_chain=spec.trigger_chain,
            support_zone_count=support_zone_count,
            resistance_zone_count=resistance_zone_count,
        ),
    )
