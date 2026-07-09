"""A-발굴 명명 검색식(named screener) cohort 레이어 — "어떤 신호 조합이면 크게/잘 갈 후보인가".

대표님 비전(A 발굴): HTS 조건검색식처럼 **명시적 복합 검색식**으로 후보를 SELECT한다. 봇 무관
(스캐너-측 측정축) — 어느 검색식이 사후에 강세주를 잘 잡는지 forward edge로 검증(measure-then-weight,
원칙 G). flow-upgrades 참조 구현을 main engine/ 구조에 재구현(2026-07-09).

올바른 형태(원칙 G·measure-first): 탐지기 내부 수치 재유도 금지. 우리가 **이미 emit하는 이진 태그**
(specialist + enrich 통합 `RankedCandidate.engine_votes`)의 명시적 AND/OR 조합만 쓴다. 매칭 후보 =
`SCREENER_*` cohort 태그(family={}·랭킹/진입 무영향) → 부착만 하고 봇은 이것만으론 진입 안 한다.
전적 trade-inert: engine_votes 자유문자열 태그만 추가, 스키마·family 무접촉(quality_reversal_cohort 동형).

look-ahead-safe: 조건 태그가 전부 완료봉/reject-이전 산출물이라 검색식도 look-ahead-safe. 순수·stdlib만.
"""
from __future__ import annotations

from collections.abc import Callable, Iterable

# 입력 vote 상수는 1차 출처 import(drift 방지·원칙 A) — import 가능한 3종.
from engine.signals.enrich.fundamentals import TAG_FUND_QUALITY_STRONG
from engine.signals.enrich.momentum import TAG_RS_LEADER
from engine.signals.specialists.reversal_confirmation import TAG_REVERSAL_CONFIRMED

# ── 부착 cohort 태그(측정축·family={}·랭킹/진입 무영향) ──────────────────────────
SCREENER_SWING_QUALITY = "SCREENER_SWING_QUALITY"  # 우량 스윙 풀백 후보

# ── 조건 태그 ──────────────────────────────────────────────────────────────────
# (1) import 가능 상수 없음 = producer가 f-string/리터럴로 emit → 리터럴이되 producer 소스를 핀하는
#     drift-guard(test_screeners)로 고정. STOCK_TREND_UPTREND=adapters/cohort.py f"STOCK_TREND_{state}",
#     LEVEL_CONFLUENCE_n=candidate_ranker._tag_confluence_cohorts(computed prefix), VOLUME_DRYUP=
#     adapters/breakout_volume.py votes=[리터럴](signal_unit_registry BREAKOUT_VOLUME_TAGS와 동일 값).
_TREND_UPTREND = "STOCK_TREND_UPTREND"
_CONFLUENCE_PREFIX = "LEVEL_CONFLUENCE_"
_VOLUME_DRYUP = "VOLUME_DRYUP_PULLBACK_DETECTED"
# (2) import 바인딩(rename 시 값 동반 이동 = 드리프트 구조적 불가, 가드 불필요).
_FUND_STRONG = TAG_FUND_QUALITY_STRONG
_REVERSAL_CONFIRMED = TAG_REVERSAL_CONFIRMED
_RS_LEADER = TAG_RS_LEADER

# drift-guard 대상 — import 상수가 없어 producer 소스로 핀해야 하는 exact 리터럴(prefix는 별도 처리).
# import 바인딩 3종은 가드 불필요(위 (2)).
LITERAL_GUARDED_TAGS: tuple[str, ...] = (_TREND_UPTREND, _VOLUME_DRYUP)


def matches_swing_quality(engine_votes: Iterable[str]) -> bool:
    """통합 engine_votes가 SWING_QUALITY 검색식(6 AND)을 만족하면 True. 순수·부수효과 없음.

    조건: 추세 정배열(STOCK_TREND_UPTREND) ∧ 지지 confluence(LEVEL_CONFLUENCE_*) ∧ 거래량 dry-up
    풀백(VOLUME_DRYUP_PULLBACK_DETECTED) ∧ 펀더 우량(FUND_QUALITY_STRONG) ∧ 반전 확정(=falling-knife
    아님, REVERSAL_CANDLE_CONFIRMED) ∧ 상대강도 리더(RS_LEADER).
    """
    votes = set(engine_votes)
    return (
        _TREND_UPTREND in votes
        and any(v.startswith(_CONFLUENCE_PREFIX) for v in votes)
        and _VOLUME_DRYUP in votes
        and _FUND_STRONG in votes
        and _REVERSAL_CONFIRMED in votes
        and _RS_LEADER in votes
    )


# (cohort 태그, 판정함수) 레지스트리 — 새 검색식은 여기 한 줄 추가(다음 = MEGA_MULTIDAY).
_SCREENERS: tuple[tuple[str, Callable[[Iterable[str]], bool]], ...] = (
    (SCREENER_SWING_QUALITY, matches_swing_quality),
)

# 등록(signal_unit_registry)·drift-guard용 — 부착 가능한 모든 검색식 cohort 태그.
SCREENER_TAGS: tuple[str, ...] = tuple(tag for tag, _ in _SCREENERS)


def compute_screener_cohorts(votes: Iterable[str]) -> list[str]:
    """통합 engine_votes에 매칭되는 검색식의 cohort 태그 리스트(없으면 []). 순수·부수효과 없음.

    호출부(candidate_ranker._build_ranked)가 ``votes.extend`` 로 부착. family 무주입·trade-inert —
    forward edge 측정으로 "어느 검색식이 강세주를 잘 잡나" 사후 검증(measure-then-weight, 원칙 G).
    """
    vs = frozenset(votes)
    return [tag for tag, match in _SCREENERS if match(vs)]
