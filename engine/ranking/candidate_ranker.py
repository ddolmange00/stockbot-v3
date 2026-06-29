"""Rank scored candidates by the measured scout signal (Stage-1 정직 측정 모드).

랭킹 근거 = `selection_policy=scout_score_v0` = scout_score(RVOL + 레벨 근접, **실측 입력**).
**매직넘버 family weight 가중합(_CONTEXT_WEIGHTS curve-fit)은 폐기**(docs L5 명령 + §6.7):
그 가중합은 (a)미구현 엔진이 날조한 family_scores + (b)검증 안 된 curve-fit 가중치 → 랭킹과
reject_tracker rank_quota 측정을 동시 오염시켰다. Stage-1은 family_scores를 랭킹에서 완전 배제
하고 측정된 scout_score로만 정렬한다. family_scores는 emit은 하되(미래 calibration 데이터·schema
필드) 순서에 영향 없음. Stage-2(reject_tracker forward verdict → A-2-8)에서 측정된 edge로만
가중치를 재도입한다.

scout_score의 0.5/0.5·RVOL cap 10x·level 2ATR도 magic이지만 입력이 실측이라 "alpha score"가
아닌 **selection_policy v0**로 기록한다(config화·calibration 대상, cheap_scout_runner).
"""
from __future__ import annotations

import math
from collections.abc import Callable

from engine.ranking.activation_policy import merge_activation_conditions
from engine.ranking.factor_normalize import combine_profile, normalize_batch
from engine.ranking.family_score_aggregator import aggregate
from engine.ranking.quality_reversal_cohort import (
    compute_bear_accumulate,
    compute_quality_reversal_cohort,
)
from engine.ranking.swing_score import momentum_affine, ordinal_score, reversion_band
from engine.shared.contracts.candidate_schema import PLAYBOOK_ORDER
from engine.shared.contracts.scanner_models import RankedCandidate, ScoredCandidate
from engine.shared.utils.logging import get_logger
from engine.signals.enrich.fundamentals import (
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
    TAG_SUE_DRIFT,
    TAG_SUE_PREMIUM,
)
from engine.signals.specialists.connors_rsi import ConnorsRsiParams
from engine.signals.specialists.htf_support import (
    TAG_SUPPORT_ZONE_BROKEN,
    TAG_SUPPORT_ZONE_HOLD,
    TAG_SUPPORT_ZONE_RECLAIM,
    compute_htf_support_zone,
    compute_support_zone_state_tags,
)
from engine.signals.specialists.level_confluence import compute_level_confluence
from engine.signals.specialists.pullback import PullbackParams
from engine.signals.specialists.trend_state import TrendState

log = get_logger(__name__)

# 랭킹 selection policy 식별자(측정 메타 — "검증된 alpha" 아님, 측정 후 교체 대상).
SELECTION_POLICY = "scout_score_v0"

# day profile prior v2 (§4 equal-within-family·부호/카테고리). 크기 균등 = 측정 전 손추측 금지
# (cardinal weight는 forward IC FDR-significant 후·§5 S4 승격). day는 횡단면 mid-rank(linear monotone)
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
# (태그맵, swing raw 키) — _apply_profile_scores가 engine_votes에서 도출(중복 compute 0). family 구성은
# 아래 SWING_FAMILIES. 같은 family(value_quality)가 다 sub-signal(fund_quality·sue)을 가질 수 있음.
_TAG_ORDINAL_FACTORS: tuple[tuple[dict[str, float], str], ...] = (
    (_SUPPORT_STATE_ORD, "support_state_ord"),
    (_FUND_QUALITY_ORD, "fund_quality_ord"),
    (_SUE_ORD, "sue_ord"),
)
# family → {raw factor: per-candidate scorer(raw→0-100|None)}. S3b = reversion(connors·pullback)·
# trend_quality(trend_state ordinal)·support_structure(support_state ordinal)·value_quality(piotroski·SUE
# coarse)·momentum(rs_rating affine·BYPASS normalize). accumulation(flow)는 owner #5 defer(원칙 D — dead 금지).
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
    },
}

# key_levels 병합 방향 (audit 2026-06-10 M1): 다수 specialist가 같은 레벨 키(support 등)를 서로
# 다른 thesis 값으로 emit한다. 종전 last-writer-wins는 "엔진 등록 순서"가 트레이더의 진입 레벨을
# 결정하는 비결정론이었다. 병합은 이제 결정론적-보수(harder-entry) 방향:
#   - buy-below 레벨(support/lows) -> 최저값 (더 깊은 눌림 = 체결 어려움 = 미체결은 안전 방향)
#   - break-above 레벨(resistance/highs/vwap) -> 최고값 (더 높은 벽 = 트리거 어려움)
# 미지의 키는 first-writer(엔진 순서 고정 = 결정론). thesis 짝 자체는 playbook_levels가 보존.
_LEVEL_MIN_KEYS = frozenset({"support", "prior_low", "premarket_low", "orb_low"})
_LEVEL_MAX_KEYS = frozenset({"resistance", "prior_high", "premarket_high", "orb_high", "vwap"})
# A-2-6 resistance confluence 소스 = break-ABOVE 정적 레벨만(돌파 기준). vwap은 동적 지지/저항이라
# 한 가격대 "벽 두께" 측정에 부적합 → 제외(_LEVEL_MAX_KEYS - vwap).
_RESISTANCE_CONFLUENCE_KEYS = frozenset({"resistance", "prior_high", "premarket_high", "orb_high"})


def _merge_level(levels: dict[str, float], key: str, value: float) -> None:
    # ingress 가드(deep-review 2026-06-10): 양수 유한값만 병합. ①NaN은 min/max가 인자 순서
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
    elif key in _LEVEL_MIN_KEYS:
        levels[key] = min(cur, value)
    elif key in _LEVEL_MAX_KEYS:
        levels[key] = max(cur, value)
    # else: unknown key -> first-writer 유지(결정론; 새 레벨 키는 방향 분류에 등재할 것)


def rank(candidates: list[ScoredCandidate], top_n: int | None = None) -> list[RankedCandidate]:
    """scout_score 내림차순 정렬, rank 1..N 부여(측정된 실신호 기반, 매직 가중합 폐기)."""
    ranked = [_build_ranked(c) for c in candidates]
    # S3: day/swing score 분리 주입(횡단면 batch 정규화 + profile 결합). context_score(정렬 키)는
    # scout_score 유지 → 정렬·top_n·reject 불변(drift-guard). intraday/swing score만 분리(229-231 해소).
    # fail-soft(trade-inert·S0 선례): 측정성 score 분리 실패가 candidate production을 막지 않게 격리
    # (예외 시 _build_ranked의 scout 초기값 유지 = 분리 포기·정렬 무영향).
    try:
        _apply_profile_scores(ranked)
    except Exception as exc:
        log.warning(
            "profile_scores_failed",
            extra={"error_type": type(exc).__name__, "error": str(exc)},
        )
    # tie-break: scout_score 동률이면 symbol로 결정론(측정 재현성).
    ranked.sort(key=lambda r: (-r.context_score, r.scored.classified.scout.symbol))
    for i, r in enumerate(ranked):
        r.rank = i + 1
    if top_n is not None:
        ranked = ranked[:top_n]
    return ranked


def _apply_profile_scores(ranked: list[RankedCandidate]) -> None:
    """횡단면 batch 정규화 + day/swing profile 결합 → intraday/swing score 분리 주입(S3·flow/04).

    context_score(정렬 키)는 scout_score 유지(drift-guard·정렬/top_n/reject 불변). profile coverage 부족
    (raw 부재·N<30·zero-disp)이면 해당 score는 scout fallback(score float 계약·§3 None 금지). **day는 횡단면
    mid-rank(linear monotone), swing은 per-candidate band/ordinal 스코어러**(비단조 reversion — 횡단면 rank가
    부호를 잘못 인코딩, 박사토론 §10). raw는 측정 채널(measurement vote)에서만 수집 — 랭킹 정렬·선별 무영향
    (drift-guard 회귀가 보증).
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
    swing = _swing_family_scores(raw_by_sym)
    # 5. score 주입(None → scout fallback·float 계약; context_score는 안 건드림 = 정렬 불변)
    for r in ranked:
        sym = r.scored.classified.scout.symbol
        scout = r.scored.classified.scout.scout_score
        d = day.get(sym)
        s = swing.get(sym)
        r.intraday_potential_score = round(d if d is not None else scout, 2)
        r.swing_context_score = round(s if s is not None else scout, 2)


def _swing_family_scores(raw_by_sym: dict[str, dict[str, float]]) -> dict[str, float | None]:
    """swing family 2-level 합성(§10/§156). family 내 available factor band score의 mean → family 간
    available family score의 mean. equal-within-family·equal-across-family(sign-only·과적합 0). 가용
    factor/family 전무 → None(scout fallback). 횡단면 rank 아님 = per-candidate band/ordinal scorer.

    coverage 게이트(combine_profile 0.60)를 쓰지 않는 이유: 같은 family에 다(多) factor가 있을 때
    단일-factor만 가진 후보가 coverage<0.6로 fallback되어 분리를 잃는다(§10 "단일 linear dict 못 둠").
    family 단위 available-mean은 신호 1개라도 그 family의 적합도를 정직히 반영.
    """
    out: dict[str, float | None] = {}
    for sym, raw in raw_by_sym.items():
        fam_scores: list[float] = []
        for scorers in SWING_FAMILIES.values():
            factor_scores = [s for f, fn in scorers.items() if (s := fn(raw.get(f))) is not None]
            if factor_scores:
                fam_scores.append(sum(factor_scores) / len(factor_scores))
        out[sym] = sum(fam_scores) / len(fam_scores) if fam_scores else None
    return out


def _tag_value_cohorts(votes: list[str], candidate: ScoredCandidate, bar) -> None:
    """value cohort 태그 in-place (measure-first·trade-inert·family 무접촉). flow/04 분해(핫스팟#2 책임7).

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

    각 specialist vote의 votes/key_levels(보수 병합)/playbook_levels(thesis 짝)/activation/risk/
    allowed_playbooks 를 dedup-append 순서 보존으로 합친다. allowed_playbooks 는 PLAYBOOK_ORDER
    canonical 순(vote 순서 무관 동일 출력).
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
        if vote.key_levels:
            # thesis 짝 보존(M1): 이 playbook을 emit한 vote의 레벨이 그 playbook의 진입 레벨.
            # 같은 playbook을 둘 이상이 emit하면 위와 동일한 보수 병합(결정론).
            for p in vote.allowed_playbooks:
                paired = playbook_levels.setdefault(p, {})
                for k, v in vote.key_levels.items():
                    _merge_level(paired, k, v)
        for c in vote.activation_conditions:
            if c not in activation_conditions:
                activation_conditions.append(c)
        for f in vote.risk_flags:
            if f not in risk_flags:
                risk_flags.append(f)
        for p in vote.allowed_playbooks:
            if p not in allowed_playbooks:
                allowed_playbooks.append(p)

    # 결정론 정렬(deep-review 2026-06-10 MAJOR): vote 순서대로 쌓인 playbook은 엔진 등록 순서에
    # 의존 → watcher primary(=[0])가 흔들려 같은 vote 집합이 PULLBACK_LIMIT vs WATCH로 갈렸다
    # (실행 실증). PLAYBOOK_ORDER(스키마 canonical) 순으로 정렬 — vote 순서 무관 동일 출력.
    # 미등재 playbook은 화이트리스트 검증(writer quarantine)이 어차피 거르지만, 정렬은 robust하게
    # 등재분 먼저 + 미등재는 뒤(이름순).
    _order = {pb: i for i, pb in enumerate(PLAYBOOK_ORDER)}
    allowed_playbooks.sort(key=lambda pb: (_order.get(pb, len(PLAYBOOK_ORDER)), pb))

    return votes, key_levels, playbook_levels, activation_conditions, risk_flags, allowed_playbooks


def _tag_confluence_cohorts(
    votes: list[str], key_levels: dict[str, float], candidate: ScoredCandidate, bar
) -> None:
    """support/resistance confluence cohort 태그 in-place (flow/04 분해 책임5·6, 로직 변경 0).

    measure-first·trade-inert·family 무접촉. 현재가 이하 지지(LEVEL_CONFLUENCE_n)·현재가 위 저항
    (RESISTANCE_CONFLUENCE_n) zone count 를 votes 태그 + flat key_levels(zone_lo/hi/count)로 표면화.
    """
    # S3: support confluence cohort 태그(measure-first·trade-inert, family 무접촉). 여러 specialist가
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
    # 현재가 '이하'(지지) confluence zone만 태그한다(deep-review 2026-06-11 MINOR: max_count는
    # price-agnostic이라 현재가 위 저항선 클러스터도 카운트→바운스 cohort 오염). nearest_support_zone
    # = center<=price 가장 가까운 지지 zone → 그 count가 "buy-below 지지 밀집도" 측정축.
    zone = confl.nearest_support_zone
    if zone is not None and zone.count >= 2:
        votes.append(f"LEVEL_CONFLUENCE_{zone.count}")
        # 지지 confluence zone(lo/hi/count)을 flat key_levels에 stamp — watcher(L1)가 진입 기하
        # (target=zone_hi·stop floor=zone_lo)로, sizer(L2)가 stop 깊이로 소비할 candidate-level
        # 좌표. zone은 여러 thesis의 support 좌표 집계라 per-playbook 아닌 flat에만 둔다. count는
        # 측정축(LEVEL_CONFLUENCE_n과 동일 값). 이 슬라이스(W)선 trade-inert(소비자 없음·진입 무영향).
        key_levels["support_zone_lo"] = zone.lo
        key_levels["support_zone_hi"] = zone.hi
        key_levels["support_zone_count"] = zone.count

    # A-2-6: resistance(break-ABOVE) confluence cohort 태그(measure-first·trade-inert, family 무접촉).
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
    if rzone is not None and rzone.count >= 2:
        votes.append(f"RESISTANCE_CONFLUENCE_{rzone.count}")
        key_levels["resistance_zone_lo"] = rzone.lo
        key_levels["resistance_zone_hi"] = rzone.hi
        key_levels["resistance_zone_count"] = rzone.count


def _build_ranked(candidate: ScoredCandidate) -> RankedCandidate:
    family_scores = aggregate(candidate)  # emit·calibration 용도(랭킹 미사용)
    # 랭킹·schema score 3필드 전부 측정된 scout_score(intraday/swing 분별자 미측정 → 동일값,
    # 정직. schema v2에서 nullable/selection_score 분리는 별도).
    scout_score = candidate.classified.scout.scout_score

    votes, key_levels, playbook_levels, activation_conditions, risk_flags, allowed_playbooks = (
        _merge_specialist_votes(candidate)
    )

    bar = candidate.classified.scout.bar
    _tag_confluence_cohorts(votes, key_levels, candidate, bar)  # 책임5·6 (support/resistance confluence)

    # value cohort(VALUE_PULLBACK 3층 + 긴 TF 지지 BEAR_ACCUMULATE) — 책임7.
    _tag_value_cohorts(votes, candidate, bar)

    # SCAN-7: vote 합집합에 archetype별 baseline activation 조건 병합(책임8). 패턴 미검출 candidate도
    # candidate_type에 맞는 트레이더 진입 게이트(예: INTRADAY_MOMENTUM→rvol_confirm)를 갖게 보장.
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

    return RankedCandidate(
        scored=candidate,
        rank=0,  # assigned after sort
        context_score=round(scout_score, 2),
        intraday_potential_score=round(scout_score, 2),
        swing_context_score=round(scout_score, 2),
        engine_family_scores=family_scores.to_dict(),
        engine_votes=list(dict.fromkeys(votes)),
        key_levels=key_levels,
        playbook_levels=playbook_levels,
        activation_conditions=activation_conditions,
        risk_flags=risk_flags,
        allowed_playbooks=allowed_playbooks,
    )
