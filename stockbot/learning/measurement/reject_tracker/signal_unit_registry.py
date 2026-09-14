"""SSOT for the ANALYSIS UNIT of each engine_vote tag — which tags are PER_STOCK (within-day
stratifiable) vs DAY_LEVEL / FILE_LEVEL (not). Measurement infrastructure, trade-inert.

WHY THIS EXISTS: the day-stratified edge test (``tag_day_stratified.compute_tag_stratified``) is valid
ONLY for tags whose value varies BETWEEN stocks on the SAME day — it builds a within-day treatment-vs-
control 2x2. A market-wide DAY_LEVEL signal (market breadth, regime) is identical on every candidate that
day, so it has no within-day contrast and must NOT be routed through the stratified test as if per-stock.

The codebase already enforces the invariant at the PRODUCER: market breadth is consumed at SCAN level and
is DELIBERATELY NOT a per-candidate engine_vote (breadth.py NOTE, a prior Codex MAJOR — a market-wide
regime as a per-candidate tag would create the exact day-clustered anti-conservative binomial we avoid).
RG-M1 market_regime lives on file-level ``provenance``, also not an engine_vote. So in practice every tag
that reaches ``CandidateTagRecord.tags`` is per-stock. This registry makes that EXPLICIT (the curated
measurement family — no blind "measure every string from the data") and is drift-guarded by a test.

DAY_LEVEL 구획(2026-09-06 추가): 어휘를 아예 등록 안 하면 다음 사람이 그것을 PER_STOCK 에 넣는다.
그래서 이벤트 창 태그(:data:`DAY_LEVEL_TAGS`)는 여기에 **등록하되 PER_STOCK_TAGS 밖**에 둔다 —
아래 ``_FAMILY_GROUPS`` 바로 위 절 참조.

DETECTOR FAMILY (specialists/adapters ``*_DETECTED`` signal-present tags — added 2026-06-14): the 16
geometric chart patterns + 10 breakout/volume + 1 reversion detector tags. The adapters emit these as
INLINE f-strings (``_breakout_vote`` → ``{prefix}_DETECTED``) / list literals — there is NO importable
constant for them. So they are listed here as literals but DRIFT-GUARDED: ``test_signal_unit_registry``
re-parses the adapter source (AST + ``*_DETECTED`` regex) and asserts the parsed set EQUALS these tuples
(the prompt_drift_audit pattern). A new/renamed detector tag fails that test until registered — so the
literals can never silently go stale (원칙 A satisfied by the guard, not by an import).

DEFERRED (still not registered): the NON-``_DETECTED`` specialist signals — Anchored VWAP (``*_RECLAIM`` /
``*_ABOVE_BOTH`` …), Connors RSI2 (``*_OVERSOLD`` / ``*_OVERBOUGHT`` …), ``MTF_ALIGNED``, trend-state
(``STOCK_TREND_*``), reversal-candle (``REVERSAL_CANDLE_CONFIRMED`` …) — heterogeneous semantics (level /
state / confirmation, not a single "detected" rule), so each needs per-tag verbatim handling. They are
measurable now by passing them to ``measure_tag_edges`` explicitly; registration is a follow-up.

EXCEPTION (2026-07-09): a state/grade family that DOES expose an importable tag constant can register
now via the import path — see ``trend_template`` (PASS/NEAR/FAIL, ``TREND_TEMPLATE_TAGS``) and
``momentum_pullback`` (T1/T2/T3 DETECTED, ``MPL_TAGS`` — the adapter emits them via the imported
constants, NOT string literals, so the ``*_DETECTED`` source re-parse below does not see them and does
not need them). Both are drift-guarded by the import itself (원칙 A), not a source re-parse. The DEFERRED
note above still holds for the tags with NO importable constant (``STOCK_TREND_*``,
``REVERSAL_CANDLE_CONFIRMED`` …, and MPL's ``MPL_SURGE_DAY`` reference tag).
"""
from __future__ import annotations

from stockbot.market_data.event_windows import EVENT_WINDOW_TAGS
from stockbot.market_data.market_context.theme_cluster import THEME_TAGS
from stockbot.markets.kr.signals.limit_up import LIMIT_UP_TAGS
from stockbot.strategies.ranking.screeners import SCREENER_TAGS
from stockbot.strategies.signals.enrich.flow import (
    TAG_CREDIT_BALANCE_DROP,
    TAG_FOREIGN_BROKER_NET_BUY,
    TAG_FOREIGN_MEMBER_ACCUM,
    TAG_FOREIGN_MEMBER_DISTRIB,
    TAG_SHORT_COVER,
    TAG_SHORT_SALE_RATIO_HIGH,
    TAG_SHORT_SALE_RATIO_LOW,
    TAG_SHORT_SURGE,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_FOREIGN_ONLY_STREAK,
    TAG_SUPPLY_INST_ONLY_STREAK,
    TAG_SUPPLY_STREAK,
    TAG_SUPPLY_STRENGTH_BOTTOM,
    TAG_SUPPLY_STRENGTH_TOP,
)
from stockbot.strategies.signals.enrich.fundamentals import (
    GOVERNANCE_TAGS,
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_WARN_RISK,
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
    TAG_SUE_DRIFT,
    TAG_SUE_PREMIUM,
)
from stockbot.strategies.signals.enrich.intraday import (
    TAG_EXEC_STRONG_BUY,
    TAG_EXEC_STRONG_SELL,
    TAG_INTRADAY_ABOVE_VWAP,
    TAG_INTRADAY_ORB_BREAKOUT,
    TAG_INTRADAY_VWAP_RECLAIM,
    TAG_OBI_ASK_HEAVY,
    TAG_OBI_BID_HEAVY,
)
from stockbot.strategies.signals.enrich.momentum import (
    TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
    TAG_DYNAMIC_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER,
    TAG_RS_LAGGARD,
    TAG_RS_LEADER,
    TAG_SECTOR_LAGGING,
    TAG_SECTOR_LEADING,
)
from stockbot.strategies.signals.enrich.news import TAG_NEWS_VELOCITY
from stockbot.strategies.signals.specialists.momentum_pullback import MPL_TAGS
from stockbot.strategies.signals.specialists.trend_template import TREND_TEMPLATE_TAGS
from stockbot.structure.producers.overhead_supply import OVERHEAD_SUPPLY_TAGS

# Family groupings (for the edge table). NOTE: this is the producing DOMAIN, NOT a bullish/bearish verdict
# — direction is NOT pre-judged here (that is the very "plausible score" anti-pattern the edge table
# rejects). A tag's direction is READ from its measured treat-vs-control rate, never asserted.
MOMENTUM_TAGS: tuple[str, ...] = (
    TAG_SECTOR_LEADING, TAG_SECTOR_LAGGING,
    TAG_RS_LEADER, TAG_RS_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER, TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER, TAG_DYNAMIC_MOMENTUM_LAGGARD,
    # 역행 강도(DK-18 S7(b)·S9-b) — 잔차 모멘텀의 **지수 하락일 파티션** 횡단면 리더/열위.
    # RS_LEADER/RS_LAGGARD 와 동일 계약으로 등록한다: ①PER_STOCK(같은 날 종목마다 값이 다름 =
    # within-day contrast 존재) ②import 가능 상수라 drift-guard 를 소스 re-parse 아닌 import 로 충족
    # (원칙 A) ③가중 0 — 등록의 효과는 ``tag_edge_report`` day-stratified forward edge 측정 대상이
    # 되는 것뿐이고 랭킹/진입/사이징에는 닿지 않는다(measure-then-weight·원칙 G).
    # 전체 창 RESIDUAL_MOMENTUM_* 과 **별 축**이며 한 후보에 동시 부착될 수 있다(같은 잔차의 다른
    # 구간 합이라 포함관계가 아니다) — 두 태그가 함께 걸린 날은 stratified 2x2 가 각각 독립 측정한다.
    #
    # ⚠️ **생산자가 두 시장이다**(2026-09-05·U-B): 위 momentum 4태그(RESIDUAL_MOMENTUM_*/
    # COUNTER_TREND_*)는 국장 ``enrich.momentum.residual_momentum_vote`` 뿐 아니라 미장
    # ``stockbot.markets.us.sources.us_factor_provider.UsFactorMomentumProvider`` 도 낸다(같은 순수
    # 함수·같은 태그 어휘 — 어휘 이원화 0). 이 등록부는 태그의 **분석 단위**(PER_STOCK)만 정의하므로
    # 시장 중립이고 재등록이 필요 없다. 다만 측정 시 **시장을 섞어 한 stratum 에 넣지 말 것**:
    # day-stratified 2x2 의 stratum 은 "같은 날 같은 모집단"이어야 하는데 KR/US 는 후보 파일도
    # 거래일 캘린더도 다르다 — 시장별로 따로 돌리고 결과를 나란히 읽는다.
    TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD,
)
FLOW_TAGS: tuple[str, ...] = (
    TAG_FOREIGN_BROKER_NET_BUY, TAG_FOREIGN_MEMBER_ACCUM, TAG_FOREIGN_MEMBER_DISTRIB,
    TAG_SUPPLY_STREAK, TAG_SUPPLY_ACCEL,
    TAG_SHORT_COVER, TAG_SHORT_SURGE, TAG_CREDIT_BALANCE_DROP,
    # ── DK-18 S12-c: 이진 임계가 버리던 수급 상태를 회수한 6 태그(전부 가중 0) ──────────
    # 등록 계약은 위 flow 태그와 동일: ①PER_STOCK ②import 가능 상수(drift-guard 는 import 로)
    # ③등록의 효과는 tag_edge_report forward edge 측정 대상이 되는 것뿐(랭킹·진입·사이징 무접촉 —
    # test_flow_strength_tags 뮤테이션 락). 방향은 등록하지 않는다 — 측정된 treat-vs-control 에서 읽는다.
    # 단측 streak: 동반 게이트는 9/4 실측 156 중 2건(1.3%)만 통과, 단측은 16·17건. COMBINED/FOREIGN_ONLY/
    # INST_ONLY 는 상호배타 3분할(combined == min(f, i))이라 2x2 대비가 깨끗하다.
    TAG_SUPPLY_FOREIGN_ONLY_STREAK, TAG_SUPPLY_INST_ONLY_STREAK,
    # 연속 강도: 최근 5일 (외인+기관) 순매수 ÷ 평소 흐름 크기의 횡단면 percentile 상/하위 20%(참조 = 직전
    # 세션 코호트). streak 축과 별 축이라 한 후보에 함께 붙을 수 있다(포함관계 아님).
    TAG_SUPPLY_STRENGTH_TOP, TAG_SUPPLY_STRENGTH_BOTTOM,
    # 공매도 거래 비중(체결량/거래량) 횡단면 percentile. ⚠️ 위 SHORT_COVER/SHORT_SURGE(공매도 잔고, 소스 부재라
    # 상시 absent)와 다른 지표다 — 대체재가 아니며 측정 해석 시 두 축을 합산하지 말 것.
    TAG_SHORT_SALE_RATIO_HIGH, TAG_SHORT_SALE_RATIO_LOW,
)
FUNDAMENTAL_TAGS: tuple[str, ...] = (
    TAG_FUND_QUALITY_STRONG, TAG_FUND_QUALITY_WEAK,
    TAG_SUE_PREMIUM, TAG_SUE_DRIFT,
    TAG_DISCLOSURE_BLOCK_RISK, TAG_DISCLOSURE_WARN_RISK, TAG_DISCLOSURE_CLEAR,
    # DK-18 S12-e: DART 거버넌스 6종(자사주 처분·유증·CB·BW·5% 변동·임원 소유변동 — typed endpoint 1:1, 가중 0).
    # PER_STOCK 충족(같은 날 종목마다 값이 다르다). 방향은 등록하지 않는다 — 측정에서 읽는다. 희석·처분 축은
    # 하루 1~2건이라 당분간 all_days_zero_treatment 로 뜬다(그 자체가 정직한 표시).
    *GOVERNANCE_TAGS,
)
NEWS_TAGS: tuple[str, ...] = (TAG_NEWS_VELOCITY,)
# microstructure tags: present in INTRADAY scans, mostly ABSENT from look-ahead-safe premarket candidate
# files (the verdict load gate excludes post-09:00 files). Registered for completeness; expect frequent
# all_days_zero_treatment until intraday measurement data accrues.
INTRADAY_MICRO_TAGS: tuple[str, ...] = (
    TAG_INTRADAY_ORB_BREAKOUT, TAG_INTRADAY_VWAP_RECLAIM, TAG_INTRADAY_ABOVE_VWAP,
    TAG_EXEC_STRONG_BUY, TAG_EXEC_STRONG_SELL,
    TAG_OBI_BID_HEAVY, TAG_OBI_ASK_HEAVY,
)

# Detector ``*_DETECTED`` signal-present tags — literals (no adapter constant exists), drift-guarded by
# ``test_signal_unit_registry`` which re-parses the adapter source. Grouped by producing adapter file.
# Direction is NOT pre-judged: DOUBLE_TOP / HS_TOP / DESC_TRIANGLE are topping patterns but carry no
# bearish label here — their direction is read from the measured edge.
CHART_PATTERN_TAGS: tuple[str, ...] = (   # specialists/adapters/chart_patterns.py — 16 geometric patterns
    "ASC_TRIANGLE_DETECTED", "BULL_FLAG_DETECTED", "BULL_PENNANT_DETECTED", "CUP_HANDLE_DETECTED",
    "DESC_TRIANGLE_DETECTED", "DOUBLE_BOTTOM_DETECTED", "DOUBLE_TOP_DETECTED", "FALLING_WEDGE_DETECTED",
    "HS_TOP_DETECTED", "INVERSE_HS_DETECTED", "ISLAND_BOTTOM_DETECTED", "RECTANGLE_DETECTED",
    "ROUNDING_BOTTOM_DETECTED", "SYM_TRIANGLE_DETECTED", "TRIPLE_BOTTOM_DETECTED", "VCP_DETECTED",
)
BREAKOUT_VOLUME_TAGS: tuple[str, ...] = (   # specialists/adapters/breakout_volume.py
    "BB_SQUEEZE_BREAKOUT_DETECTED", "GAPDOWN_RECLAIM_DETECTED", "GAP_UP_CONTINUATION_DETECTED",
    "MOMENTUM_52W_BREAKOUT_DETECTED", "OVERSOLD_REVERSAL_DETECTED", "POCKET_PIVOT_DETECTED",
    "PULLBACK_52W_DETECTED", "TTM_SQUEEZE_FIRE_DETECTED", "VOLUME_DRYUP_PULLBACK_DETECTED",
    "VOLUME_MONEY_SURGE_DETECTED",
)
REVERSION_TAGS: tuple[str, ...] = (   # specialists/adapters/reversion.py (only its _DETECTED tag)
    "TAIL_REVERSION_DETECTED",
)

_FAMILY_GROUPS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("momentum", MOMENTUM_TAGS),
    ("flow", FLOW_TAGS),
    ("fundamental", FUNDAMENTAL_TAGS),
    ("news", NEWS_TAGS),
    ("intraday_micro", INTRADAY_MICRO_TAGS),
    ("chart_pattern", CHART_PATTERN_TAGS),
    ("breakout_volume", BREAKOUT_VOLUME_TAGS),
    ("reversion", REVERSION_TAGS),
    # 매물대(overhead supply VAP 천장): import 가능 상수로 등록 → drift-guard를 가드 아닌 import로 충족
    # (원칙 A, Codex). CONTEXT 측정 신호라 PER_STOCK 측정 패밀리(tag_edge_report day-stratified 자동측정).
    ("overhead_supply", OVERHEAD_SUPPLY_TAGS),
    # 상한가 거리(±30% 하드 천장 NEAR/MID/FAR): 동형 import 상수 PER_STOCK 측정 패밀리.
    ("limit_up", LIMIT_UP_TAGS),
    # Minervini Trend Template(SEPA 7기준 PASS/NEAR/FAIL): trend_state 상위집합 daily-structure cohort 축.
    # import 가능 상수(trend_template.TREND_TEMPLATE_TAGS)로 등록 → drift-guard를 import로 충족(원칙 A).
    ("trend_template", TREND_TEMPLATE_TAGS),
    # 급등일-되돌림 눌림(donsan 3-tier T1/T2/T3 DETECTED): 조건부 발화 측정 cohort. import 가능 상수
    # (momentum_pullback.MPL_TAGS)로 등록 → drift-guard를 import로 충족(원칙 A). MPL_SURGE_DAY(참고 태그)는
    # tier 태그 아니라 미등록(STOCK_TREND_* 등 DEFERRED 동형).
    ("momentum_pullback", MPL_TAGS),
    # A-발굴 명명 검색식 cohort(SCREENER_*): 기존 이진 태그 AND/OR 조합의 종목별 매칭 태그라 PER_STOCK.
    # import 가능 상수(screeners.SCREENER_TAGS)로 등록 → drift-guard를 가드 아닌 import로 충족(원칙 A).
    ("screener", SCREENER_TAGS),
    # 뉴스 테마 클러스터 멤버십(THEME_CLUSTER_MEMBER/THEME_LEADER_CANDIDATE·A1): 종목별로 달라지는(멤버/
    # 비멤버·리더/멤버) 축이라 PER_STOCK(market_breadth 처럼 全후보 동일이 아님 = 내within-day contrast 있음).
    # ⚠️단 forward 결과가 day-cluster 상관이 강하므로 tag_edge 측정 시 반드시 day-stratified(CMH) 로 해석
    # (naive 이항 over-count 금지 — theme_cluster CAUTION·A1-5). import 가능 상수로 등록(원칙 A).
    ("theme", THEME_TAGS),
)

# ── DAY_LEVEL 구획(PER_STOCK 측정 family 에서 구조적으로 제외) ─────────────────────────────
# 이 모듈은 서두 선언대로 "각 태그의 ANALYSIS UNIT"의 SSOT 인데, 지금까지 PER_STOCK 만 열거하고
# DAY_LEVEL 은 문장으로만 금지했다.  이벤트 창(SH-9.2 ⑥ — FOMC/CPI·KR 옵션만기·MSCI 리밸·실적시즌)
# 태그는 그 날 시장 전체에 대해 하나라 within-day 대조가 없다(breadth·regime 과 같은 부류).  그래서
# **어휘는 여기 등록하되 :data:`PER_STOCK_TAGS` 에는 넣지 않는다** — 등록을 안 하면 다음 사람이
# "미등록이니 PER_STOCK 에 넣자"로 가고, 넣으면 day-stratified 2x2 가 무효인 채로 측정된다.
# 어휘 출처 = 생산 커널 상수 import(리터럴 재작성 0 · 원칙 A).
#
# 소비자: ①진입 1건 단위 기록 = ``stockbot.app.runtime.event_window_stamp``(같은 커널 상수를 읽는다)
# ②측정 = **미배선**.  창 안/밖 진입의 net R 비교는 ``breadth_cohort`` 처럼 DAY(또는 진입) 단위
# 방법이어야 하며 ``tag_edge_report`` 의 within-day 경로로는 성립하지 않는다(표본 축적 후 별 슬라이스).
DAY_LEVEL_TAGS: tuple[str, ...] = EVENT_WINDOW_TAGS

# tag -> producing family (deterministic; the first group that lists the tag wins — groups are disjoint).
TAG_FAMILY: dict[str, str] = {
    tag: family for family, tags in _FAMILY_GROUPS for tag in tags
}

# the curated PER_STOCK measurement family, in family/registry order (deterministic, de-duplicated).
PER_STOCK_TAGS: tuple[str, ...] = tuple(TAG_FAMILY.keys())


def family_of(tag: str) -> str:
    """Producing family for a registered tag, or 'unregistered' (caller passed an off-registry tag)."""
    return TAG_FAMILY.get(tag, "unregistered")
