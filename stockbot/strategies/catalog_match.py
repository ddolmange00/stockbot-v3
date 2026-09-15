"""추출된 전략 후보 ↔ 기존 카탈로그 자동 대조(KN-1) — 순수 함수·부수효과 0.

카탈로그 SSOT 3개를 **런타임에서 직접** 읽는다(사본 금지): 엔진
:data:`~stockbot.strategies.engine_registry.ENGINE_REGISTRY` · 검색식
:data:`~stockbot.strategies.ranking.screeners.SCREENER_TAGS` · 전략/playbook
:data:`~stockbot.strategies.strategy_spec.STRATEGY_REGISTRY`.

**왜 개념 사전인가**: 문서는 "전고점을 뚫을 때 거래량이 실리면 산다"라고 쓰고 카탈로그는
``momentum_breakout_engine`` / ``SWING_BREAKOUT`` 이라고 쓴다. 둘을 잇는 어휘 다리가 없으면 모든
문서가 NOVEL 로 나와 대조가 무의미해진다. 그래서 개념 축마다 ①문서에서 찾을 어휘 ②그 축을 이미
커버하는 카탈로그 키를 함께 선언한다. 카탈로그 키는 **실존이 테스트로 강제**되므로(엔진 이름이
바뀌면 ``tests/unit/test_catalog_match.py`` 가 깨진다) 사전이 조용히 낡지 않는다.

**판정은 신규 쪽으로 보수적이다**(비용 비대칭 — 계약 도크스트링). 진입 축 하나가 겹쳤다는 이유로
EXISTS 를 주지 않는다: 확인/청산 축까지 겹쳐야 "이미 있음"이고, 한 축만 겹치면 VARIANT 다.

**기계 한계 정직**: 이 대조는 키워드 축 매칭이고 의미 이해가 아니다. 그래서 판정에 항상
``matched_by``(어떤 개념 축이 걸렸나)와 ``matched_terms``(문서의 어떤 문자열이 걸렸나)를 실어
사람이 판정을 재검토할 수 있게 한다 — 최종 판단은 사람이다.
"""
from __future__ import annotations

import re
from dataclasses import dataclass

from stockbot.shared.contracts.strategy_proposal import (
    CATALOG_VERDICT_EXISTS,
    CATALOG_VERDICT_NOVEL,
    CATALOG_VERDICT_VARIANT,
    CatalogMatch,
)
from stockbot.strategies.engine_registry import all_engine_names
from stockbot.strategies.ranking.screeners import SCREENER_TAGS
from stockbot.strategies.strategy_spec import PLAYBOOKS


@dataclass(frozen=True)
class Concept:
    """전략 개념 축 1개 — 문서 어휘와 카탈로그 키를 잇는 다리.

    ``entry_grade`` = 이 축이 **진입 규칙 자체**를 커버하는가(엔진이 playbook 을 부여하거나 playbook
    자체). False = 맥락·측정 축(수급·매물대 등)이라, 그 축만 겹친 제안은 "진입 규칙은 아직 없음"이다.
    """

    key: str
    label: str
    terms: tuple[str, ...]
    refs: tuple[str, ...]
    entry_grade: bool = False


# 개념 사전. ``refs`` 는 전부 실존 카탈로그 키여야 한다(드리프트 가드 = tests/unit/test_catalog_match.py).
# 어휘는 한국어 자료 기준이고 영문 표기는 원문 혼용을 위해 함께 싣는다(대소문자 무시 비교).
CONCEPTS: tuple[Concept, ...] = (
    Concept(
        "breakout_pivot", "돌파(전고점·저항·피벗)",
        ("돌파", "전고점", "박스 상단", "박스상단", "저항선 위", "피벗", "breakout", "pivot"),
        ("SWING_BREAKOUT", "momentum_breakout_engine", "rectangle_breakout_engine",
         "vcp_engine", "cup_handle_engine", "ascending_triangle_engine"),
        entry_grade=True,
    ),
    Concept(
        "new_high", "신고가·52주 고가",
        ("신고가", "52주", "52 주", "신고가 돌파", "new high", "52-week", "52week"),
        ("momentum_breakout_engine", "SCREENER_52W_HIGH_LEADER", "pullback_52w_engine"),
        entry_grade=True,
    ),
    Concept(
        "pullback", "눌림·되돌림 매수",
        ("눌림", "되돌림", "조정 후", "지지선 매수", "지지 매수", "풀백", "pullback", "dip"),
        ("SWING_PULLBACK_BUY", "volume_dryup_engine", "momentum_pullback_engine",
         "pullback_52w_engine", "SCREENER_PULLBACK_MOMENTUM_LEADER"),
        entry_grade=True,
    ),
    # STR-3(2026-09-15): 단타 폐기로 이 두 축의 **진입 규칙**(INTRADAY_VWAP_RECLAIM·INTRADAY_ORB)이
    # 카탈로그에서 사라졌다 — 남은 카탈로그 키는 관측 엔진뿐이라 ``entry_grade=False``(맥락 축).
    # 이 어휘가 든 제안은 이제 "진입 규칙은 아직 없음"으로 판정된다(보수·정직).
    Concept(
        "vwap", "VWAP 리클레임",
        ("vwap", "거래량가중평균", "거래량 가중평균"),
        ("anchored_vwap_engine", "intraday_signals"),
    ),
    Concept(
        "opening_range", "시가 레인지 돌파(ORB)",
        ("시가 레인지", "시초가 레인지", "오프닝 레인지", "장 시작 5분", "orb", "opening range"),
        ("intraday_signals",),
    ),
    Concept(
        "gap", "갭(갭업 지속·갭 채움)",
        ("갭업", "갭다운", "갭 채움", "갭메우기", "갭 상승", "gap"),
        ("EVENT_GAP_FILL", "gapdown_reclaim_engine", "gap_up_continuation_engine",
         "island_bottom_engine"),
        entry_grade=True,
    ),
    Concept(
        "volume_surge", "거래량·거래대금 급증",
        ("거래량 급증", "거래량이 실", "거래량 확인", "거래량 증가", "거래대금 급증", "대금 급증",
         "rvol", "volume surge", "거래량 폭증"),
        ("volume_money_surge_engine", "SWING_TREND_FOLLOW"),
    ),
    Concept(
        "volume_dryup", "거래량 고갈(수축)",
        ("거래량 감소", "거래량 고갈", "거래량이 마르", "dry up", "dryup"),
        ("volume_dryup_engine", "vcp_engine"),
    ),
    Concept(
        "volatility_squeeze", "변동성 수축·스퀴즈",
        ("변동성 수축", "스퀴즈", "vcp", "볼린저 밴드 수축", "squeeze"),
        ("vcp_engine", "bb_squeeze_engine", "ttm_squeeze_engine"),
        entry_grade=True,
    ),
    Concept(
        "moving_average", "이동평균선",
        ("이동평균", "이평선", "이평", "20일선", "60일선", "정배열", "골든크로스",
         "moving average", "sma", "ema"),
        ("ma_levels_engine", "trend_template_engine", "mtf_confluence_engine"),
    ),
    Concept(
        "trend_following", "추세 추종·SEPA",
        ("추세 추종", "추세추종", "상승 추세", "sepa", "미너비니", "minervini", "trend template",
         "trend following"),
        ("SWING_TREND_FOLLOW", "trend_template_engine", "trend_state_engine",
         "SCREENER_SEPA_STAGE2"),
        entry_grade=True,
    ),
    Concept(
        "relative_strength", "상대강도(RS)",
        ("상대강도", "주도주", "대장주", "rs rating", "relative strength"),
        ("rs_rating", "sector_rs", "SCREENER_SECTOR_ROTATION_LEADER"),
    ),
    Concept(
        "supply_flow", "수급(외국인·기관)",
        ("외국인", "외인", "기관 순매수", "수급", "순매수 연속", "프로그램 매매"),
        ("supply_short", "broker_flow", "foreign_member", "SCREENER_SUPPLY_LEADER"),
    ),
    Concept(
        "short_squeeze", "공매도·숏스퀴즈",
        ("공매도", "숏스퀴즈", "숏 스퀴즈", "대차잔고", "short squeeze"),
        ("supply_short", "SCREENER_SHORT_SQUEEZE_SETUP"),
    ),
    Concept(
        "earnings_event", "실적·어닝 서프라이즈",
        ("실적 발표", "어닝", "서프라이즈", "실적 시즌", "pead", "earnings"),
        ("fundamentals", "SCREENER_EARNINGS_SURPRISE_DRIFT", "EVENT_CONTINUATION"),
    ),
    Concept(
        "theme_news", "테마·뉴스 이벤트",
        ("테마주", "테마 ", "뉴스", "재료", "이슈 발생"),
        ("news_velocity", "SCREENER_THEME_LEADER", "EVENT_CONTINUATION"),
    ),
    Concept(
        "limit_up", "상한가",
        ("상한가", "상한", "점상", "limit up"),
        ("limit_up_engine", "SCREENER_LIMIT_UP_IMMINENT"),
    ),
    Concept(
        "close_bet", "종가 배팅·종가 강도",
        ("종가 배팅", "종가배팅", "종가 매수", "종가에 매수", "마감 직전"),
        ("close_strength_engine",),
    ),
    Concept(
        "false_break_reclaim", "거짓 이탈·스프링(shakeout)",
        ("거짓 이탈", "가짜 이탈", "속임수", "흔들기", "와이코프", "스프링", "wyckoff", "shakeout"),
        ("WYCKOFF_SPRING", "wyckoff_spring_engine"),
        entry_grade=True,
    ),
    Concept(
        "reversal_bottom", "바닥 반전 패턴",
        ("쌍바닥", "더블바텀", "역헤드", "역 헤드", "삼중바닥", "라운딩", "반전 패턴",
         "double bottom", "inverse head"),
        ("double_bottom_engine", "inverse_head_shoulders_engine", "triple_bottom_engine",
         "rounding_bottom_engine", "reversal_confirmation_engine"),
        entry_grade=True,
    ),
    Concept(
        "mean_reversion", "과매도 평균회귀",
        ("과매도", "rsi", "평균회귀", "낙폭과대", "oversold", "mean reversion"),
        ("oversold_reversal_engine", "connors_rsi_engine", "tail_reversion_engine",
         "VALUE_PULLBACK_BUY"),
        entry_grade=True,
    ),
    Concept(
        "fibonacci", "피보나치 되돌림",
        ("피보나치", "fibonacci", "38.2", "61.8"),
        ("fibonacci_levels_engine",),
    ),
    Concept(
        "overhead_supply", "매물대",
        ("매물대", "물린 물량", "저항 물량", "overhead supply"),
        ("overhead_supply_engine",),
    ),
    Concept(
        "flag_pennant", "플래그·페넌트·삼각수렴",
        ("플래그", "페넌트", "삼각수렴", "수렴 후", "쐐기", "flag", "pennant", "wedge"),
        ("bull_flag_engine", "bull_pennant_engine", "symmetrical_triangle_engine",
         "falling_wedge_engine"),
        entry_grade=True,
    ),
    # STR-3: 장중 모멘텀 추격 진입 규칙(INTRADAY_MOMENTUM_CHASE)은 삭제됐다 — 관측 엔진만 남아
    # 맥락 축이다(entry_grade=False).
    Concept(
        "momentum_chase", "장중 모멘텀 추격",
        ("모멘텀 추격", "추격 매수", "급등 추격", "momentum chase"),
        ("intraday_signals",),
    ),
    Concept(
        "order_book", "호가·체결 미시구조",
        ("호가", "매수벽", "체결강도", "order book", "imbalance"),
        ("order_book_imbalance",),
    ),
)


def catalog_keys() -> frozenset[str]:
    """현재 카탈로그의 전 키(엔진명 + 검색식 태그 + playbook). 드리프트 가드의 기준 집합."""
    return frozenset({*all_engine_names(), *SCREENER_TAGS, *PLAYBOOKS})


def _normalize(text: str) -> str:
    """비교용 정규화 — 소문자 + 연속 공백 1칸(줄바꿈·다중 공백이 어휘 매칭을 깨지 않게)."""
    return re.sub(r"\s+", " ", str(text or "")).lower()


def match_catalog(
    *,
    name: str | None = None,
    entry_logic: str | None = None,
    exit_logic: str | None = None,
    rationale: str | None = None,
    required_data: tuple[str, ...] = (),
) -> CatalogMatch:
    """전략 후보 텍스트 → :class:`CatalogMatch`(기계 판정). LLM 없이 결정적으로 동작한다.

    판정 규칙(신규 쪽 보수):
      · 겹친 개념 0            → ``NOVEL``
      · 진입 축 겹침 + 총 2축↑ → ``EXISTS``(진입과 확인/청산이 함께 겹쳐야 "이미 있음")
      · 그 외(1축만·맥락축만) → ``VARIANT``
    """
    haystack = _normalize(" \n ".join(
        part for part in (name, entry_logic, exit_logic, rationale, *required_data) if part
    ))
    matched: list[Concept] = []
    terms: list[str] = []
    refs: list[str] = []
    for concept in CONCEPTS:
        hit = next((term for term in concept.terms if _normalize(term) in haystack), None)
        if hit is None:
            continue
        matched.append(concept)
        terms.append(hit.strip())
        refs.extend(ref for ref in concept.refs if ref not in refs)

    if not matched:
        return CatalogMatch(
            verdict=CATALOG_VERDICT_NOVEL, machine_verdict=CATALOG_VERDICT_NOVEL,
            difference_note=(
                "카탈로그의 어떤 개념 축과도 어휘가 겹치지 않았습니다 — 기계 대조는 키워드 축이라 "
                "표현이 달라 못 잡았을 수도 있습니다(사람 확인 필요)."
            ),
        )

    entry_hits = [concept for concept in matched if concept.entry_grade]
    matched_by = tuple(concept.key for concept in matched)
    if entry_hits and len(matched) >= 2:
        verdict = CATALOG_VERDICT_EXISTS
        note = None
    elif entry_hits:
        verdict = CATALOG_VERDICT_VARIANT
        note = (
            f"진입 축({entry_hits[0].label})만 카탈로그와 겹치고 확인·청산 축은 대조되지 "
            "않았습니다 — 같은 진입을 다른 규칙으로 쓰는 변형일 수 있습니다."
        )
    else:
        verdict = CATALOG_VERDICT_VARIANT
        note = (
            f"겹친 축이 맥락·측정 신호({', '.join(concept.label for concept in matched[:3])})뿐이고 "
            "진입 규칙 자체는 카탈로그에 대응이 없습니다."
        )
    return CatalogMatch(
        verdict=verdict, machine_verdict=verdict, matched_by=matched_by,
        matched_terms=tuple(dict.fromkeys(terms)), catalog_refs=tuple(refs[:24]),
        difference_note=note,
    )


def catalog_digest(limit: int = 60) -> str:
    """LLM 보조 대조에 넣을 카탈로그 요약(개념 축 → 카탈로그 키). 사본이 아니라 파생이다."""
    lines = [
        f"- {concept.label}: {', '.join(concept.refs[:4])}"
        for concept in CONCEPTS[:limit]
    ]
    return "\n".join(lines)


__all__ = ["CONCEPTS", "Concept", "catalog_digest", "catalog_keys", "match_catalog"]
