"""Per-engine observation lens — what flagged this candidate and what to watch.

The scanner stamps each candidate with ``engine_votes`` (e.g. ``POCKET_PIVOT_DETECTED``,
``FUND_QUALITY_STRONG``). Until now the trader never read them: the watcher collapses every
candidate to one of three archetypes (breakout/reclaim/pullback) off the *primary playbook*,
so the engine-specific perspective the scanner discovered was dropped at the trader boundary.

This module is the consumer the design intended: it maps the *actionable* votes onto a short,
human "이 종목은 ○○엔진 포착 → △△ 주시" lens so the observe loop can show, per candidate, which
engine saw it and what to watch carefully (positive setups) or watch out for (risk cautions).

DISCIPLINE
  - **Curated, not a dump.** The overwhelming majority of ``engine_votes`` are diagnostics —
    ``*_EVALUATED_FALSE`` (engine ran, no pattern) / ``*_NOT_EVALUATED:*`` (no data) / context
    tags (``LIQUIDITY_ASSESSED``, ``KOSPI_REGIME_SOFT_WEIGHT``). Those carry no observation
    perspective, so :func:`lenses_for` maps ONLY the curated positive/risk tags and silently
    skips everything else (an unmapped vote yields no lens — never a fabricated one, principle A).
  - **Trade-inert (principle G).** This is an observation/display + future-measurement axis. It
    does NOT weight ranking, gate entry, or trigger an order — the entry path is unchanged. It
    only annotates the read-only observe projection.
  - **Vocabulary is verified, not invented.** Every key below was confirmed against the scanner
    emitters (``specialists/adapters.py`` *_DETECTED forms, ``signal_enrichment.py`` soft tags)
    AND real candidate files (``shared/candidates/KR_*.json``).
"""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass


@dataclass(frozen=True)
class ObservationLens:
    """One engine's perspective on a candidate.

    ``engine`` = which engine/pattern flagged it (human label). ``watch`` = what to watch
    carefully. ``caution`` = True for a risk signal (watch OUT for) vs a positive setup.
    """

    engine: str
    watch: str
    caution: bool = False

    def label(self) -> str:
        """Dashboard string: '엔진 → 주시포인트', risk cautions prefixed with ⚠️."""
        prefix = "⚠️ " if self.caution else ""
        return f"{prefix}{self.engine} → {self.watch}"


# Curated map: ACTIONABLE engine_vote -> lens. Positive setups (caution=False) first, then risk
# cautions (caution=True). Anything not here (diagnostics / *_EVALUATED_FALSE / context) is skipped.
_LENS_BY_VOTE: dict[str, ObservationLens] = {
    # ── 양성 셋업 (positive setups) ──────────────────────────────────────────────
    "VCP_DETECTED": ObservationLens("VCP 변동성 수축", "피벗 돌파 + 거래량 확장"),
    "VCP_NEAR_PIVOT": ObservationLens("VCP 피벗 임박", "돌파 트리거 거래량 — 임박"),
    "POCKET_PIVOT_DETECTED": ObservationLens("포켓 피벗", "거래량 동반 상승 (지지선 없음=관찰만)"),
    "OVERSOLD_REVERSAL_DETECTED": ObservationLens("과매도 반전", "반전 확정봉 (falling knife 주의)"),
    "GAPDOWN_RECLAIM_DETECTED": ObservationLens("갭다운 리클레임", "갭 메우고 전일 종가 회복"),
    "GAP_UP_CONTINUATION_DETECTED": ObservationLens("갭업 연속", "갭 유지·눌림 없이 지속"),
    "MOMENTUM_52W_BREAKOUT_DETECTED": ObservationLens("52주 신고가 모멘텀", "신고가 돌파 유지"),
    "BB_SQUEEZE_BREAKOUT_DETECTED": ObservationLens("볼린저 스퀴즈", "변동성 확장 방향"),
    "TTM_SQUEEZE_FIRE_DETECTED": ObservationLens("TTM 스퀴즈 발화", "모멘텀 방향 확장"),
    "VOLUME_MONEY_SURGE_DETECTED": ObservationLens("거래대금 폭증", "수급 지속·고가 형성"),
    "VOLUME_DRYUP_PULLBACK_DETECTED": ObservationLens("거래량 마름 눌림", "지지선 재테스트 거래량"),
    "PULLBACK_52W_DETECTED": ObservationLens("52주 고가 눌림", "지지 회복 + RSI 반등"),
    "TAIL_REVERSION_DETECTED": ObservationLens("꼬리 반전", "급락 후 저점 반전"),
    "REVERSAL_CANDLE_CONFIRMED": ObservationLens("반전 캔들 확정", "반전 후속 확인"),
    "CONNORS_RSI_OVERSOLD": ObservationLens("Connors RSI2 과매도", "단기 반등"),
    "CONNORS_RSI_STRONG_OVERSOLD": ObservationLens("Connors RSI2 강한 과매도", "단기 반등(강)"),
    "ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT": ObservationLens("Anchored VWAP 고점앵커 지지", "고점 VWAP 지지 유지"),
    "ANCHORED_VWAP_LOW_ANCHOR_REVERSAL": ObservationLens("Anchored VWAP 저점앵커 반전", "저점 VWAP 반전"),
    "ANCHORED_VWAP_RECLAIM": ObservationLens("Anchored VWAP 리클레임", "VWAP 회복"),
    "ANCHORED_VWAP_ABOVE_BOTH": ObservationLens("Anchored VWAP 양 위", "추세 유지"),
    "MTF_ALIGNED": ObservationLens("다중시간프레임 정렬", "주봉 추세 동조"),
    "INTRADAY_ORB_BREAKOUT": ObservationLens("ORB 돌파(장중)", "개장범위 돌파 유지"),
    "INTRADAY_VWAP_RECLAIM": ObservationLens("VWAP 리클레임(장중)", "VWAP 회복 유지"),
    "INTRADAY_ABOVE_VWAP": ObservationLens("VWAP 위(장중)", "VWAP 지지"),
    "FUND_QUALITY_STRONG": ObservationLens("펀더멘털 우량(Piotroski)", "지지선 매수 적합 우량주"),
    "SUE_EARNINGS_PREMIUM": ObservationLens("실적 서프라이즈(SUE)", "어닝 드리프트 지속"),
    "RS_LEADER": ObservationLens("상대강도 리더", "시장 대비 강세 유지"),
    "SECTOR_LEADING": ObservationLens("섹터 주도", "주도 섹터"),
    "RESIDUAL_MOMENTUM_LEADER": ObservationLens("잔차 모멘텀 리더", "모멘텀 지속"),
    "DYNAMIC_MOMENTUM_LEADER": ObservationLens("동적 모멘텀 리더", "모멘텀 지속"),
    "COUNTER_TREND_LEADER": ObservationLens("역행 강도 리더", "지수 하락일에도 상승 — 하락장 주도"),
    "OBI_BID_HEAVY": ObservationLens("호가 매수우위(OBI)", "매수 호가 두터움"),
    "FOREIGN_BROKER_NET_BUY": ObservationLens("외국계 순매수", "외국계 창구 매집"),
    "FOREIGN_MEMBER_ACCUMULATION": ObservationLens("외국인 회원사 매집", "지속 매집"),
    "SUPPLY_FOREIGN_INST_STREAK": ObservationLens("외인·기관 쌍끌이", "수급 연속"),
    "SUPPLY_ACCELERATING": ObservationLens("수급 가속", "쌍끌이 가속"),
    "SHORT_COVER_CANDIDATE": ObservationLens("숏커버 후보", "공매도 환매 압력"),
    "NEWS_VELOCITY_SURGE": ObservationLens("뉴스 관심 급증", "이벤트 해석 필요"),
    # ── 리스크 주의 (risk cautions — watch OUT for) ─────────────────────────────
    "DISCLOSURE_BLOCK_RISK": ObservationLens("공시 차단 위험", "거래정지/상폐 위험 — 진입 금지", caution=True),
    "DISCLOSURE_WARN_RISK": ObservationLens("공시 경고", "부정 공시 주의", caution=True),
    "SHORT_SURGE_RISK": ObservationLens("공매도 급증", "하락 압력 주의", caution=True),
    "FOREIGN_MEMBER_DISTRIBUTION": ObservationLens("외국인 분산매도", "이탈 주의", caution=True),
    "FUND_QUALITY_WEAK": ObservationLens("펀더 약함", "가치 함정 주의", caution=True),
    "SUE_EARNINGS_DRIFT_DOWN": ObservationLens("실적 하향 드리프트", "하향 주의", caution=True),
    "CREDIT_BALANCE_DROP": ObservationLens("신용잔고 급감", "반대매매 흔적 주의", caution=True),
    "OBI_ASK_HEAVY": ObservationLens("호가 매도우위(OBI)", "매도벽 주의", caution=True),
    "RS_LAGGARD": ObservationLens("상대강도 약세", "시장 대비 약세", caution=True),
    "SECTOR_LAGGING": ObservationLens("섹터 약세", "약세 섹터", caution=True),
    "RESIDUAL_MOMENTUM_LAGGARD": ObservationLens("잔차 모멘텀 약세", "모멘텀 부진", caution=True),
    "DYNAMIC_MOMENTUM_LAGGARD": ObservationLens("동적 모멘텀 약세", "모멘텀 부진", caution=True),
    "COUNTER_TREND_LAGGARD": ObservationLens("역행 강도 열위", "지수 하락일 낙폭 확대 주의", caution=True),
    "CONNORS_RSI_OVERBOUGHT": ObservationLens("Connors RSI2 과매수", "단기 과열 — 되돌림 주의", caution=True),
    "CONNORS_RSI_STRONG_OVERBOUGHT": ObservationLens("Connors RSI2 강한 과매수", "과열 — 되돌림 주의", caution=True),
    "ANCHORED_VWAP_BELOW_BOTH": ObservationLens("Anchored VWAP 양 아래", "추세 약세 주의", caution=True),
}


def lenses_for(votes: Iterable[str]) -> tuple[ObservationLens, ...]:
    """Map a candidate's ``engine_votes`` to its curated observation lenses.

    Preserves first-seen order within each group, de-duplicates, and orders positive setups
    before risk cautions so the panel reads "what it is" then "what to watch out for". Unknown /
    diagnostic votes (``*_EVALUATED_FALSE``, context tags) are skipped — never fabricated.
    """
    positives: list[ObservationLens] = []
    cautions: list[ObservationLens] = []
    seen: set[str] = set()
    for vote in votes:
        lens = _LENS_BY_VOTE.get(vote)
        if lens is None or vote in seen:
            continue
        seen.add(vote)
        (cautions if lens.caution else positives).append(lens)
    return tuple(positives) + tuple(cautions)


def lens_labels(votes: Iterable[str]) -> tuple[str, ...]:
    """Dashboard-ready '엔진 → 주시포인트' strings for a candidate's votes (positive first)."""
    return tuple(lens.label() for lens in lenses_for(votes))
