"""VALUE_PULLBACK 3층 측정 cohort — S7a (우량이 반전에 edge를 더하는가, measure-first).

대표님 "하락장 우량주 저점매수"의 forward edge를 측정하기 위한 cohort 분류축. 설계 §4.4의 3층:
  - VALUE_PULLBACK_COHORT : 우량 ∧ 반전확정 (primary — 우량주가 지지선에서 반등 확정)
  - QUALITY_DIP_ONLY      : 우량 ∧ 반전 미확정 (비교 — 우량이나 아직 떨어지는 중)
  - REVERSAL_ONLY         : 비우량(평가됨) ∧ 반전확정 (비교 — 반등하나 우량 아님)
세 cohort의 net-of-cost forward lift를 비교하면 **"우량 필터가 reversal 진입에 edge를 더하는가"**를
측정한다(VALUE_PULLBACK_COHORT vs REVERSAL_ONLY). primary가 희소(우량∧반전 동시는 드묾)해도 비교
cohort로 학습이 돈다(설계 §4.4 — AND-faithful 0이어도 substrate 생존).

우량 = FUND_QUALITY_STRONG(Piotroski 상위) ∧ **DART disclosure 평가됨** ∧ 차단공시 없음(설계 §4.1).
★deep-review 2026-06-11 MAJOR: 종전 'DISCLOSURE_BLOCK_RISK 부재'는 DART 미배선(DART_API_KEY 부재/
실패) 시에도 항상 참이라, 실제 차단공시(상폐/횡령) 종목이 우량으로 오염됐다(measure-first 누수).
→ '평가됨'을 적극 요구(DISCLOSURE_CLEAR/WARN/BLOCK 중 하나가 있어야 disclosure가 돌았다는 증거).
미평가(셋 다 없음=미배선)면 우량 판정 보류(cohort 분류 안 함). 마찬가지로 REVERSAL_ONLY(비우량)도
FUND_QUALITY_WEAK(평가됨+하위)를 요구해 fundamentals 미평가가 control 그룹에 새는 것 차단.

반전 = S4 REVERSAL_CANDLE_CONFIRMED. 입력 vote 상수는 1차 출처(signal_enrichment·reversal_confirmation)
import(drift 방지·원칙 A). 전적 trade-inert: 컴포지트 태그(engine_votes 자유문자열)만, family 무접촉·
스키마 무변경. 진입 토큰(VALUE_PULLBACK_BUY)은 S7b(게이트, 측정 후).
"""
from __future__ import annotations

from collections.abc import Iterable

from v3_discord.scanner.level_confluence import ConfluenceZone
from v3_discord.scanner.signal_enrichment import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_WARN_RISK,
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
)
from v3_discord.scanner.specialists.reversal_confirmation import (
    TAG_NO_REVERSAL,
    TAG_REVERSAL_CONFIRMED,
)

TAG_VALUE_PULLBACK_COHORT = "VALUE_PULLBACK_COHORT"   # 우량 ∧ 반전확정(primary)
TAG_QUALITY_DIP_ONLY = "QUALITY_DIP_ONLY"             # 우량 ∧ 반전 미확정(비교)
TAG_REVERSAL_ONLY = "REVERSAL_ONLY"                   # 비우량(평가됨) ∧ 반전확정(비교)
TAG_BEAR_ACCUMULATE_NEAR = "BEAR_ACCUMULATE_NEAR"     # VALUE_PULLBACK ∧ 긴 TF 지지 zone 근접/내부(flow/03 1단계-2)

# disclosure가 '평가됐다'는 증거(셋 중 하나). 미배선/미평가면 셋 다 없음 → 우량 판정 보류.
_DISCLOSURE_EVALUATED = frozenset(
    {TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_WARN_RISK, TAG_DISCLOSURE_BLOCK_RISK}
)


def compute_quality_reversal_cohort(votes: Iterable[str]) -> list[str]:
    """engine_votes 문자열 집합 → VALUE_PULLBACK 3층 cohort 태그(최대 1개, 없으면 빈 리스트).

    우량/비우량 판정 모두 **평가됨을 적극 요구**(disclosure_evaluated / FUND_QUALITY_WEAK)해 미평가
    종목이 어느 cohort에도 안 새게 한다(measure-first treatment/control 순수성). 반전 신호 부재
    (S4 NOT_EVALUATED)나 미평가면 빈 리스트 — 분류 불가를 날조 안 함.
    """
    vs = frozenset(votes)
    disclosure_evaluated = bool(_DISCLOSURE_EVALUATED & vs)
    # 우량 = Piotroski 상위 ∧ disclosure 평가됨 ∧ 차단공시 없음(평가됐고 block 아님).
    is_quality = (
        TAG_FUND_QUALITY_STRONG in vs
        and disclosure_evaluated
        and TAG_DISCLOSURE_BLOCK_RISK not in vs
    )
    # 비우량(control) = fundamentals 평가됨 + 하위(STRONG 아님). 미평가는 제외.
    is_nonquality_measured = TAG_FUND_QUALITY_WEAK in vs and TAG_FUND_QUALITY_STRONG not in vs
    is_reversal = TAG_REVERSAL_CONFIRMED in vs
    no_reversal = TAG_NO_REVERSAL in vs

    if is_quality and is_reversal:
        return [TAG_VALUE_PULLBACK_COHORT]
    if is_quality and no_reversal:
        return [TAG_QUALITY_DIP_ONLY]
    if is_nonquality_measured and is_reversal:
        return [TAG_REVERSAL_ONLY]
    return []


def compute_bear_accumulate(
    cohort_tags: Iterable[str], htf_zone: ConfluenceZone | None
) -> list[str]:
    """VALUE_PULLBACK_COHORT(우량∧반전) ∧ 긴 TF 지지 zone 근접/내부 → BEAR_ACCUMULATE_NEAR 태그.

    flow/03 하락장 playbook 1단계-2 (대표님 Q3: 하락장 = 긴 TF 지지구간 우량주 분할매수 기회).
    Mode A 항상-ON soft cohort — regime trigger 없음·family={}. 진입 토큰 아님(forward edge 측정용,
    measure-first 원칙 G). MarketContext composite_regime 켜지면 Mode B(regime 가중)로 자동 격상.
    ★ 근접/내부 판정은 compute_htf_support_zone 이 내장(zone 반환 자체가 "현재가 근접/내부 긴 TF
    지지 zone" — Codex MAJOR-2 반영) → 여기선 zone 존재만 확인.
    """
    if TAG_VALUE_PULLBACK_COHORT in frozenset(cohort_tags) and htf_zone is not None:
        return [TAG_BEAR_ACCUMULATE_NEAR]
    return []
