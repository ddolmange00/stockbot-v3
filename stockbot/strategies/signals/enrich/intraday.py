"""장중 미시구조 enrichment (분봉 ORB/VWAP·체결강도·호가 OBI) → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import replace
from datetime import time
from typing import Protocol, runtime_checkable

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.contracts.scanner_models import SpecialistVote
from stockbot.strategies.signals.flow_signals.execution_strength import (
    ExecutionStrengthParams,
    compute_execution_strength,
)
from stockbot.strategies.signals.flow_signals.order_book_imbalance import (
    ObiParams,
    ObiSignal,
    OrderBookSnapshot,
    compute_obi,
)
from stockbot.strategies.signals.specialists.intraday_signals import (
    IntradayParams,
    MinuteBarLike,
    _regular_session_bars,
    compute_intraday_swing_low,
    compute_orb,
    compute_premarket_low,
    compute_vwap,
)

_KST = KST  # canonical tz SSOT(market_session.py) — 리터럴 재선언 금지
# S01(flow/13, 2026-07-03): 5분 오프닝 레인지 = 트리거 SSOT(Zarattini SSRN 4729284 + KAIS 2022
# KR 첫 10분 변동성 최대 — 독립 2중 수렴 prior). 15분은 측정 레벨(orb_high_15m)로 병행 스탬프.
_ORB_RANGE_END_5M = time(9, 5)
# INTRADAY_ORB 진입권한 자격: 마지막 연속체결가가 [레인지 하단, 상단 x (1+3.5%)] 안 — 셋업이 아직
# 유효한 감시 구간일 때만 playbook 을 emit(전 종목에 5m 레인지가 존재하므로, 무자격 emit 은
# PLAYBOOK_ORDER 1순위인 INTRADAY_ORB 가 장중 스캔 후보 전원의 primary 를 탈취). 3.5% = watcher
# chase band(3% x 1.005)와 정합 — 그 밖(과확장/하향이탈)은 watcher 도 진입 안 하는 죽은 셋업.
_ORB_QUALIFY_ABOVE_PCT = 3.5
# S05(flow/13, 2026-07-05): INTRADAY_MOMENTUM_CHASE 진입권한 자격 — above_vwap 인 종목의 마지막
# 연속 종가가 세션 신고가에서 이 밴드(%) 이내면 "추격 셋업이 아직 유효"로 보고 playbook 을 emit.
# 1.0% = prior(문헌 아님·shadow S05 cohort 로 조정·research 01_manage_priors §3⑥). 기하·품질은 하위
# 계층 담당(watcher prior_high 트리거+3% chase cap · activation rvol_confirm+vwap_control) — 중복 게이트 금지.
_CHASE_NEAR_HIGH_PCT = 1.0
# S03d(flow/13, 2026-07-06): INTRADAY_PULLBACK_RETEST 진입권한 자격 — VWAP 위를 지켜낸(비리클레임)
# 종목이 세션 고가에서 물러나(추격 밴드의 정확 보수 = _CHASE_NEAR_HIGH_PCT 재사용) VWAP 근접까지
# 되돌린(vwap_dev_pct ≤ 이 값) "지지 리테스트" 상태일 때만 emit. 2.0% = V2 anchored_vwap is_near
# ±2% 승계(미검증 prior·shadow S03d cohort 조정). reclaimed(붕괴 이력) 형상은 S02 소유 — cohort
# 귀속 오염 방지. 분기표 = S03_pullback/plan/02_s03d_detector.md §2.
_PULLBACK_NEAR_VWAP_PCT = 2.0

TAG_INTRADAY_ORB_BREAKOUT = "INTRADAY_ORB_BREAKOUT"
# S01: 5분 레인지가 형성·자격 충족(감시 가능) — 돌파 전 arming 상태 태그(BREAKOUT 과 구분).
TAG_INTRADAY_ORB_RANGE = "INTRADAY_ORB_RANGE"


TAG_INTRADAY_VWAP_RECLAIM = "INTRADAY_VWAP_RECLAIM"


TAG_INTRADAY_ABOVE_VWAP = "INTRADAY_ABOVE_VWAP"


TAG_INTRADAY_MOMENTUM_CHASE = "INTRADAY_MOMENTUM_CHASE"


TAG_INTRADAY_PULLBACK_RETEST = "INTRADAY_PULLBACK_RETEST"


TAG_EXEC_STRONG_BUY = "EXEC_STRONG_BUY"


TAG_EXEC_STRONG_SELL = "EXEC_STRONG_SELL"


TAG_OBI_BID_HEAVY = "OBI_BID_HEAVY"


TAG_OBI_ASK_HEAVY = "OBI_ASK_HEAVY"


@runtime_checkable
class IntradayBarsProvider(Protocol):
    """종목별 당일 분봉(MinuteBar) 시계열 seam. 라이브=KIS quote feed(UN 통합, SCAN-6).

    capabilities는 ScanProfile 게이팅용(minute_bars advertise). get_intraday_bars는 당일
    분봉을 chronological(oldest-first)로 반환 — KIS time-chart는 당일만 서빙(date param 없음)
    이라 trading_date 인자는 없다. 조회불가/transient 실패는 None(soft 태그라 fail-soft).
    """

    name: str
    capabilities: frozenset[str]

    def get_intraday_bars(self, symbol: str) -> Sequence[MinuteBarLike] | None:
        ...


def _last_continuous_close(
    bars: Sequence[MinuteBarLike], p: IntradayParams
) -> float | None:
    """연속체결 세션([open, continuous_close)) 마지막 봉 close — ORB 자격 판정 기준가.
    범위 내 봉 부재/비유한 → None(honest)."""
    last: float | None = None
    for b in bars:
        tod = b.timestamp.astimezone(_KST).time()
        if p.session_open <= tod < p.continuous_close:
            last = b.close
    if last is None or not math.isfinite(last) or last <= 0:
        return None
    return last


def _first5m_volume(
    bars: Sequence[MinuteBarLike], params: IntradayParams
) -> float | None:
    """정규세션 첫 5분([session_open, 09:05)) 거래량 합 — future v2 RVOL(14d warm-up) 측정 원장 입력.

    ``_regular_session_bars`` 로 NXT pre/after·타 세션일 봉을 제거한 뒤 09:05 이전 봉 거래량 합산
    (5분 오프닝 레인지 = _ORB_RANGE_END_5M 와 동일 경계). 첫 5분 봉 부재(장전/데이터 갭) 또는 비유한/
    음수 거래량 → None(honest·날조 금지). look-ahead 없음: 완료된 첫5분 봉만 소비."""
    first5m: list[float] = []
    for b in _regular_session_bars(bars, params):
        if b.timestamp.astimezone(_KST).time() < _ORB_RANGE_END_5M:
            if not math.isfinite(b.volume) or b.volume < 0:
                return None
            first5m.append(b.volume)
    if not first5m:
        return None
    return float(sum(first5m))


def _orb5_position_pct(
    bars: Sequence[MinuteBarLike], base: IntradayParams
) -> float | None:
    """P1 ORB 자격 판정의 원시 관찰: 5분 오프닝 레인지 하단 대비 마지막 연속체결가 위치%.

    측정 전용(votes=[] 채널) — INTRADAY_ORB 자격(range_low <= last_close <= range_high x (1+3.5%))이
    내부에서 쓰는 원시 위치를 임계 재적용 없이 그대로 스탬프한다. 판정 게이트와 **정확히 같은 입력**
    (compute_orb 5분 레인지 + _last_continuous_close)을 재사용 = 새 데이터 접근·매직넘버 0. 값 =
    (last_close - range_low) / range_low x 100. 5분 레인지 미형성(None)·last_close 부재 → None
    (honest·날조 금지). look-ahead 없음: 판정과 동일 완결봉만 소비."""
    orb5 = compute_orb(bars, replace(base, orb_range_end=_ORB_RANGE_END_5M))
    if orb5 is None:
        return None
    last_close = _last_continuous_close(bars, base)
    if last_close is None:
        return None
    # compute_orb 가 range_low > 0 을 보장(degenerate/비유한 → None) → 0-division 불가.
    return (last_close - orb5.range_low) / orb5.range_low * 100.0


def _session_high_offset_pct(
    bars: Sequence[MinuteBarLike], base: IntradayParams
) -> float | None:
    """P3 chase 자격 판정(near_high)의 원시 관찰: 세션 신고가 대비 마지막 종가 이격%.

    측정 전용(votes=[] 채널) — INTRADAY_MOMENTUM_CHASE 자격(last_close >= session_high x (1-1%))이
    내부에서 쓰는 원시 근접을 임계 재적용 없이 그대로 스탬프한다. 판정과 **정확히 같은 입력**
    (_regular_session_bars · max(high) · session[-1].close)을 재사용 = 새 데이터 접근·매직넘버 0.
    값 = (session_high - last_close) / session_high x 100 (0 = 신고가·>0 = 고가에서 이격). 정규세션
    봉 부재·session_high ≤ 0 → None(honest). look-ahead 없음: 판정과 동일 완결봉만 소비."""
    session = _regular_session_bars(bars, base)
    if not session:
        return None
    session_high = max(b.high for b in session)
    if not math.isfinite(session_high) or session_high <= 0:
        return None
    last_close = session[-1].close
    if not math.isfinite(last_close):
        return None
    return (session_high - last_close) / session_high * 100.0


def intraday_vote(
    bars: Sequence[MinuteBarLike], *, params: IntradayParams | None = None
) -> SpecialistVote | None:
    """당일 분봉 → intraday 태그 + **S01 ORB 진입권한/레벨**(2026-07-03·prior-first).

    S01(flow/13): **5분 오프닝 레인지 = 트리거 SSOT** — 유효 레인지(비-degenerate·compute_orb 가드)
    이고 자격(마지막 연속체결가가 [하단, 상단x1.035] 내 = 아직 감시 가능한 셋업)이면
    ``key_levels{orb_high, orb_low}`` + RANGE 태그(``INTRADAY_ORB_RANGE``)를 emit.
    15분 레인지는 ``orb_high_15m/orb_low_15m`` **측정 레벨**(층화 비교 전용·트리거 미사용)로 병행.
    SL1b(2026-07-11): 어댑터는 **진입권한 stamp 를 안 한다**(``allowed_playbooks=[]``) — 부여는 랭커가
    이 DETECTED 태그에서 스캔→진입 매트릭스로 재구성한다(grant SSOT 단일 지점·5중 편집 폐기). firewall
    핀은 engine_registry.emits_playbooks 선언 표면이 계속 담당(deliberate 등록·test_entry_authority_firewall).
    paper 의 도지 오프닝 스킵(방향 선택용·양방향 전략)은 롱 전용이라 v1 미적용 — 측정 후 재검(정직).

    VWAP 태그는 기존 그대로(reclaim 우선). RVOL-pace 는 daily 베이스라인 조인 필요 → 연기(원칙 D).
    """
    base = params or IntradayParams()
    votes: list[str] = []
    key_levels: dict[str, float] = {}

    orb5 = compute_orb(bars, replace(base, orb_range_end=_ORB_RANGE_END_5M))
    if orb5 is not None:  # compute_orb 가 degenerate(high<=low)·비유한을 이미 None 처리
        key_levels["orb_high"] = orb5.range_high
        key_levels["orb_low"] = orb5.range_low
        last_close = _last_continuous_close(bars, base)
        qualified = (
            last_close is not None
            and orb5.range_low <= last_close <= orb5.range_high * (1.0 + _ORB_QUALIFY_ABOVE_PCT / 100.0)
        )
        if qualified:
            # SL1b(2026-07-11): 진입권한 부여는 랭커가 이 DETECTED 태그(RANGE)에서 매트릭스로 재구성한다
            # (grant SSOT 단일 지점). 어댑터는 태그만 emit — allowed_playbooks stamp 폐기(firewall 핀은
            # engine_registry.emits_playbooks 선언 표면이 계속 담당·test_entry_authority_firewall).
            votes.append(TAG_INTRADAY_ORB_RANGE)
            if orb5.is_orb:
                votes.append(TAG_INTRADAY_ORB_BREAKOUT)

    orb15 = compute_orb(bars, base)  # 측정 레벨(15m — 트리거 미사용·5m 층화 비교 축)
    if orb15 is not None:
        key_levels["orb_high_15m"] = orb15.range_high
        key_levels["orb_low_15m"] = orb15.range_low

    vwap = compute_vwap(bars, base)
    if vwap is not None:
        if vwap.reclaimed:
            votes.append(TAG_INTRADAY_VWAP_RECLAIM)  # SL1b: 부여는 랭커가 이 태그로 재구성(stamp 폐기)
            # S02(2026-07-05): 승격 시에만 kl.vwap stamp — stop_source="vwap" 구조 스톱 +
            # structure_lo 동결(anticipatory 재이탈 청산 활성)의 생산자. KeyLevels.vwap 필드는
            # 기실존(candidate_schema)·생산자만 부재였음(사문 방지 = 선언과 동커밋).
            key_levels["vwap"] = vwap.vwap_price
        elif vwap.above_vwap:
            votes.append(TAG_INTRADAY_ABOVE_VWAP)
        # S05(2026-07-05): 모멘텀 추격 진입권한 — above_vwap ∧ 세션 신고가 근접(마지막 종가 >=
        # session_high * (1-밴드)). RECLAIM/ABOVE 와 배타 아님(둘 다 참이면 둘 다 emit — primary 는
        # select_primary_playbook/PLAYBOOK_ORDER 이 결정). 세션 신고가 = 정규세션 봉 max(high)
        # (기존 _regular_session_bars 재사용·look-ahead 없음: 완료 봉 포함 last 까지만).
        if vwap.above_vwap:
            session = _regular_session_bars(bars, base)
            if session:
                session_high = max(b.high for b in session)
                last_close = session[-1].close
                near_high = session_high > 0 and last_close >= session_high * (
                    1.0 - _CHASE_NEAR_HIGH_PCT / 100.0
                )
                if near_high:
                    votes.append(TAG_INTRADAY_MOMENTUM_CHASE)  # SL1b: 부여는 랭커 매트릭스 재구성
                # S03d(2026-07-06): 눌림 리테스트 — 고가 밴드의 정확 보수(같은 상수 = 새 매직넘버 0·
                # CHASE 와 상호배타) ∧ VWAP 붕괴 이력 없음(reclaimed 는 S02 소유 — cohort 귀속 오염
                # 방지) ∧ VWAP 근접(dev ≤ 2% V2 승계 prior). 분기표 = S03d plan §2.
                elif not vwap.reclaimed and vwap.vwap_dev_pct <= _PULLBACK_NEAR_VWAP_PCT:
                    votes.append(TAG_INTRADAY_PULLBACK_RETEST)  # SL1b: 부여는 랭커 매트릭스 재구성
                    # S03d watcher trigger_chain=("support",): this detector's setup is explicitly
                    # a VWAP pullback/retest, so the measured VWAP is the operative support anchor.
                    # Without this stamp the real detector granted the strategy but writer→watcher
                    # resolved no trigger and stayed WATCH forever.
                    key_levels["support"] = vwap.vwap_price

    # S-U1(2026-07-14 plan_stop_placement): 진입TF 구조 스탑 원료 — 정규세션 분봉 detect_swings 로 뽑은
    # 현재가 아래 최근접 swing-low. 같은 bars 재사용(추가 fetch 0)·trade-inert(소비=S-U2).
    swing_low = compute_intraday_swing_low(bars, base)
    if swing_low is not None:
        key_levels["intraday_swing_low"] = swing_low

    # S3(2026-07-14·G6): 프리마켓 저가 = EVENT_GAP_FILL 1순위 트리거. fail-soft — 현 provider 는 09:00~만
    # fetch 하므로 프리마켓 봉 부재=None(support 폴백 유지·거동 무변). fetch 08:00 확장 시 자동 활성.
    premarket_low = compute_premarket_low(bars, base)
    if premarket_low is not None:
        key_levels["premarket_low"] = premarket_low

    if not votes and not key_levels:
        return None
    return SpecialistVote(
        engine_name="intraday_signals",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: 어댑터 stamp 폐기 — 부여는 랭커가 votes 태그로 매트릭스 재구성(grant SSOT)
    )


def execution_strength_vote(
    bars: Sequence[MinuteBarLike], *, params: ExecutionStrengthParams | None = None
) -> SpecialistVote | None:
    """당일 분봉 → 체결강도 soft 태그(EXEC_STRONG_BUY / EXEC_STRONG_SELL).

    매수 우위(>=strong_buy_pct)·매도 우위(<=strong_sell_pct)만 태그, 중립/불충분 → None(omit).
    family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first로 예정). intraday_vote와 같은 분봉을 소비
    (enrich_intraday에서 1회 fetch 재사용 = rate-limit 무관)."""
    sig = compute_execution_strength(bars, params)
    if sig is None:
        return None
    votes: list[str] = []
    if sig.is_strong_buy:
        votes.append(TAG_EXEC_STRONG_BUY)
    elif sig.is_strong_sell:
        votes.append(TAG_EXEC_STRONG_SELL)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="execution_strength",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def intraday_measurement_vote(
    bars: Sequence[MinuteBarLike],
    *,
    params: IntradayParams | None = None,
    exec_params: ExecutionStrengthParams | None = None,
) -> SpecialistVote | None:
    """측정 전용 vote — vwap_dev_pct·orb_vol_ratio·buy_strength_pct + 판정의 기저 관찰(orb5_pos_pct·
    session_high_offset_pct) raw를 votes 생성과 **무관하게** 수집.

    intraday_vote/execution_strength_vote는 positive tag(reclaim·above·ORB·strong-buy)일 때만 vote를 만들어,
    그 raw가 selection-conditioned로 누락된다(below-vwap·neutral 후보 = snapshot 분포 위로 편향, Codex MAJOR).
    measurement vote는 signal 측정값이 있으면 votes 무관하게 raw를 항상 emit → S2 횡단면 정규화 표본 편향 차단.
    votes=[]·family={}·key_levels={}이라 _merge/aggregate/tag 무기여(byte-identity); snapshot 측정 채널만 소비.

    배선②(2026-07-08): intraday_vote 의 ORB/chase 자격 판정이 내부에서만 쓰던 원시 관찰(5분 레인지 위치·
    세션 고가 이격)을 측정축으로 승격 — 판정과 동일 입력·임계 재적용 없이 raw 만 스탬프(additive·거동 불변).
    """
    raw_factors: dict[str, float] = {}
    base = params or IntradayParams()
    orb = compute_orb(bars, params)
    if orb is not None and orb.vol_ratio is not None:
        raw_factors["orb_vol_ratio"] = orb.vol_ratio
    # S01-Q3: 첫5분 거래량 raw(future v2 RVOL warm-up). votes 무관하게 수집(measurement 채널) — 이 값을
    # orchestrator 가 first5m_volume 원장으로도 persist(측정 전용·랭킹 무기여). None(첫5분 봉 부재)은 omit.
    vol5 = _first5m_volume(bars, base)
    if vol5 is not None:
        raw_factors["vol_5m"] = vol5
    # 배선② P1: INTRADAY_ORB 자격 판정의 원시 위치(5분 레인지 하단 대비 last_close %). 판정과 동일 입력
    # (compute_orb 5분 + _last_continuous_close) 재사용·임계 무적용. None(레인지/체결가 부재)은 omit(honest).
    orb5_pos = _orb5_position_pct(bars, base)
    if orb5_pos is not None:
        raw_factors["orb5_pos_pct"] = orb5_pos
    # 배선② P3: INTRADAY_MOMENTUM_CHASE near_high 판정의 원시 근접(세션 고가 대비 last_close 이격 %).
    # 판정과 동일 입력(_regular_session_bars max-high·session[-1].close) 재사용·임계 무적용. None 은 omit.
    sh_offset = _session_high_offset_pct(bars, base)
    if sh_offset is not None:
        raw_factors["session_high_offset_pct"] = sh_offset
    vwap = compute_vwap(bars, params)
    if vwap is not None:
        raw_factors["vwap_dev_pct"] = vwap.vwap_dev_pct
    sig = compute_execution_strength(bars, exec_params)
    if sig is not None:
        raw_factors["buy_strength_pct"] = sig.buy_strength_pct
    if not raw_factors:
        return None
    return SpecialistVote(
        engine_name="intraday_measurement",
        family_scores={},
        votes=[],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors=raw_factors,
    )


def enrich_intraday(
    symbol: str,
    *,
    intraday_provider: IntradayBarsProvider | None = None,
    params: IntradayParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 당일 분봉(ORB/VWAP) soft 태그를 부착.

    provider 미주입 → omit(data-honest). bars None/빈 → omit. family_scores 비어 랭킹 무영향.
    호출은 scout 통과분(상위)에만 = universe 규모 분봉 fetch 회피(rate-limit, daily_history와 동형).
    """
    if intraday_provider is None:
        return []
    bars = intraday_provider.get_intraday_bars(symbol)
    if not bars:
        return []
    # 같은 분봉 1회 fetch를 ORB/VWAP + 체결강도가 공유(rate-limit 무관). 각 None → omit.
    out: list[SpecialistVote] = []
    iv = intraday_vote(bars, params=params)
    if iv is not None:
        out.append(iv)
    ev = execution_strength_vote(bars)
    if ev is not None:
        out.append(ev)
    # 측정 전용 raw(편향 차단·Codex MAJOR): votes 생성과 무관하게 vwap_dev_pct·orb_vol_ratio·buy_strength_pct를
    # 항상 수집(votes=[]·랭킹 무기여). snapshot이 raw union으로 소비 — selection-conditioned 표본 누락 제거.
    mv = intraday_measurement_vote(bars, params=params)
    if mv is not None:
        out.append(mv)
    return out


@runtime_checkable
class OrderBookProvider(Protocol):
    """종목별 당일 호가 잔량 스냅샷(OrderBookSnapshot) seam. 라이브=KisOrderBookProvider('J' 호가).

    capabilities는 ScanProfile 게이팅용(order_book advertise). get_order_book은 한 시점의 상위
    호가 잔량(bid/ask sizes)을 반환 — 단일 스냅샷(분봉처럼 시계열 페이지네이션 없음). 조회불가/
    손상/transient 실패는 None(OBI는 soft 태그라 fail-soft, 한 종목 실패가 스캔 중단 안 함)."""

    name: str
    capabilities: frozenset[str]

    def get_order_book(self, symbol: str) -> OrderBookSnapshot | None:
        ...


def obi_vote(signal: ObiSignal | None) -> SpecialistVote | None:
    """OBI 신호 → SpecialistVote 태그. bid-heavy→OBI_BID_HEAVY, ask-heavy→OBI_ASK_HEAVY,
    중립(|OBI|<threshold)/None → None(omit, data-honest). family_scores 비움 = 랭킹 무영향
    (가중 배선은 prior-first로 예정). bid-heavy·ask-heavy는 상호배타(단일 OBI 부호라 동시 불가, compute_obi
    임계 보장)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_bid_heavy:
        votes.append(TAG_OBI_BID_HEAVY)
    if signal.is_ask_heavy:
        votes.append(TAG_OBI_ASK_HEAVY)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="order_book_imbalance",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_obi(
    symbol: str,
    *,
    order_book_provider: OrderBookProvider | None = None,
    params: ObiParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 호가 큐 임밸런스(OBI) soft 태그를 부착.

    provider 미주입 → omit(data-honest). 스냅샷 None(조회불가/손상)/중립 → omit. family_scores
    비어 랭킹 무영향. 호출은 scout 통과분(상위)에만 = universe 규모 호가 fetch 회피(per-symbol
    1콜, enrich_intraday와 동형 — 단 OBI는 페이지네이션 없는 단일 스냅샷이라 더 가볍다).
    """
    if order_book_provider is None:
        return []
    snapshot = order_book_provider.get_order_book(symbol)  # 1콜만(fetch 1회)
    if snapshot is None:
        return []
    v = obi_vote(compute_obi(snapshot, params))
    return [v] if v is not None else []
