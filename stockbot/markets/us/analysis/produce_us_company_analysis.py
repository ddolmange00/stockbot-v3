"""One-shot US CompanyAnalysis producer over the account-less KIS overseas quote stack (SU-1).

KR 형제 = :mod:`trade.application.produce_kr_company_analysis`. **계약은 이미 시장 중립**이라
(``produce_company_analysis`` 는 14개 섹션 loader 를 주입받고, 저장 경로·차트 계약·기술지표 계산은
market 파라미터를 받는다) 이 모듈은 US 전용 계약을 새로 만들지 않고 **loader 만** 갈아 끼운다.

이번 골격(SU-1)이 실제로 채우는 축은 셋이다:

  · 시세/차트 = KIS 해외 TR(``HHDFS00000300`` 현재가 · ``HHDFS76240000`` 일봉 페이징 ·
    ``HHDFS76950200`` 분봉 페이징 → 15분 리샘플). 리샘플러는 KR 것을 **그대로 재사용**한다
    (``resample_minute_bars`` 는 봉 라벨·완료구간 규칙만 알고 통화·시장을 모른다).
  · 기술지표/레벨 = ``build_company_analysis`` 가 pin 된 봉에서 파생(KR 과 동일 계산식).
  · 프로필(회사명·섹터·업종·시총) = 이미 디스크에 있는 NASDAQ 유니버스/스크리너 캐시 값(조회 0콜).
  · 재무(SU-3) = SEC EDGAR companyfacts 의 XBRL 정본을 분기 8기 + 연간 3기로 정규화한다
    (``sec_client`` 주입 시). 밸류(E/P·PER)는 그 연간 EPS + 현재가에서 ``compute_valuation`` 이
    자동 파생한다(통화 무관). B/P(PBR)는 SEC 정본(최신 재무상태표 자기자본 ÷ 주식수 = BPS →
    현재가/BPS)에서 ``_valuation_builder`` 가 산출한다(SU-4 · 소스 라벨 ``sec``).
  · 뉴스·사업(최소)·컨센서스(SU-2) = Finnhub 무료 티어(``finnhub_client`` 주입 시). company-news →
    NewsFact · profile2 메타 → 사업 1건 · recommendation 집계 → ConsensusSnapshot(목표가는 무료 403).
  · 재무·밸류 SEC 우선 규율(SU-2↔SU-3 통합): SEC 가 재무를 채우면 밸류는 SEC EPS 로 파생하고 PBR 은
    SU-4 로 남긴다. SEC 가 이 종목을 못 덮으면(CIK 부재 등) Finnhub Basic Financials 스냅샷이 **폴백**
    으로 재무(연간 비율)를 채우고 그때만 밸류에 Finnhub 연간 PBR 을 보탠다("SEC 미배선 시 Finnhub 단독").

수급 중 FINRA 반월 공매도 잔고·RegSHO 일별 공개량, SEC Form 4 공개시장 P/S, structured
Schedule 13D/G, companyfacts 자사주 실제 집계·EPS 분모 희석 proxy, 13F bulk 분기 보유를 전용
read-only client가 주입된 실행에서 채운다. 미국 일별 투자자별 순매수·종목별 신용잔고·SEC 본문
공시는 검증된 등가 정본이 없거나 미배선이므로 **가짜로 채우지 않고** UNSUPPORTED 영수증에 경계를
남긴다 — 화면은 그 사유를 그대로 렌더한다.

통화: 미장 시총은 ``CompanyIdentity.market_cap_usd``(USD 전용 슬롯)에 들어간다. KRW 슬롯을 재사용하면
원화 포맷터가 달러 값을 원으로 렌더하는 침묵 오염이 난다(candidate_schema 의 KRW/USD 2축 규율과 동형).
"""
from __future__ import annotations

import hashlib
import logging
import math
import sqlite3
import threading
from collections.abc import Sequence
from dataclasses import replace
from datetime import datetime, timedelta
from typing import Any
from urllib.error import HTTPError
from zoneinfo import ZoneInfo

from stockbot.analysis.build_chart_series import (
    build_chart_series,
    build_intraday_chart_series,
)
from stockbot.analysis.build_company_analysis import compute_drawdown_from_high
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.analysis.daily_history_reuse import extend_with_stored_daily, stored_series_or_none
from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    SectionLoad,
    SectionUnavailable,
    produce_company_analysis,
)
from stockbot.analysis.us_research_bundle import (
    build_earnings_history_component,
    build_us_research_snapshot,
    unavailable_component,
)
from stockbot.market_data.bar_integrity import (
    daily_series_integrity,
    expected_sessions_between,
    intraday_series_integrity,
)
from stockbot.markets.kr.feed.kis_daily_minute_records import resample_minute_bars
from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
from stockbot.markets.us.analysis.finnhub_analysis_loaders import (
    build_finnhub_business_load,
    build_finnhub_consensus_load,
    build_finnhub_fundamentals_load,
    build_finnhub_news_load,
)
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import expected_us_display_session
from stockbot.markets.us.sources.finnhub_client import FinnhubClient, UsBasicFinancials
from stockbot.markets.us.sources.finra_short import FinraShortClient
from stockbot.markets.us.sources.kis_us_quote_feed import (
    UsMinuteBar,
    fetch_us_daily_history,
    fetch_us_day_trade,
    fetch_us_minute_history,
    fetch_us_quote,
    fetch_us_session_trade,
)
from stockbot.markets.us.sources.official_sector_data import OfficialSectorDataClient
from stockbot.markets.us.sources.sec_13f import Sec13FCacheClient
from stockbot.markets.us.sources.sec_company_filing import SecCompanyFilingClient
from stockbot.markets.us.sources.sec_edgar_client import (
    SecEdgarClient,
    fetch_sec_document,
    latest_book_value_inputs,
    normalize_sec_capital_observations,
    normalize_sec_financials,
)
from stockbot.markets.us.sources.sec_form4 import SecForm4Client
from stockbot.markets.us.sources.sec_ftd import SecFtdCacheClient
from stockbot.markets.us.sources.sec_nport import SecNportCacheClient
from stockbot.markets.us.sources.sec_research import (
    build_capital_quality_component,
    build_equity_supply_component,
    build_segment_component,
    filter_companyfacts_pit,
)
from stockbot.markets.us.sources.sec_schedule13 import SecSchedule13Client
from stockbot.markets.us.sources.sec_submissions import SecSubmissionsClient
from stockbot.markets.us.us_market_clock import latest_completed_session
from stockbot.shared.contracts.bar_integrity import price_basis_of
from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysis,
    CompanyIdentity,
    DerivedMetrics,
    FinancialPeriod,
    GovernanceEvents,
    MarketSnapshot,
    ShortFlowSeries,
    ShortInterestSnapshot,
    ShortSaleRow,
    UpcomingEarningsEvent,
    ValuationSnapshot,
    compute_valuation,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.contracts.us_research import US_RESEARCH_COMPONENT_KEYS, UsResearchComponent
from stockbot.shared.utils.concurrent_fetch import prefetch_in_order, start_in_background

logger = logging.getLogger(__name__)

_ET = ZoneInfo("America/New_York")
_US_CALENDAR = UsTradingCalendar()


def _sec_disclosure_blank(facts: Sequence[Any]) -> str | None:
    """공시 구획의 빈칸 사유 — 본문을 못 읽은 공시를 원인별 건수로 나눈다(실패 ≠ 읽기 한도 밖)."""
    if not facts:
        return "조회 범위에 이 시점 전 SEC 공시가 없음."
    statuses = [fact.document_status for fact in facts]
    read = sum(1 for s in statuses if s in ("PARSED", "STRUCTURED"))
    if read == len(statuses):
        return None
    failed = statuses.count("FETCH_FAILED")
    skipped = statuses.count("NOT_REQUESTED")
    other = len(statuses) - read - failed - skipped
    parts = [f"SEC 공시 {len(statuses)}건 중 본문 읽음 {read}건"]
    if skipped:
        parts.append(f"읽기 한도 밖 {skipped}건은 제목·항목만")
    if failed:
        parts.append(f"본문 수집 실패 {failed}건(다음 실행 재시도)")
    if other:
        parts.append(f"본문 없이 목록만 {other}건")
    return " · ".join(parts) + "."

# 일봉 이력 깊이 — 1,000 거래일(≈4년): 주/월봉 리샘플 원료이자 장기 레벨·매물대의 관측창.
# 해외 일봉 TR 은 1콜 ~100행(probe 실측)이라 1,000봉 = 10콜. 온디맨드 분석 전용.
# (DK-2 2026-08-16: 750→1,000 — BYMD 커서는 달력 하한이 없어 즉시 확장 가능, KR 표시 심도
# [스캔 deep 재조회 ≈750거래일]와 동급 이상 확보)
_DAILY_TARGET_BARS = 1_000
# 100행/콜 → 10콜. 부분 페이지·경계 중복(커서 일자 1행 재반환) 여유로 13.
_DAILY_MAX_PAGES = 13
# 이 분석의 일봉 시리즈 원천 표기 — 저장본 재사용은 이 원천의 저장본만 잇는다.
_DAILY_SOURCE = "kis_us_daily_history"

# 장중 1·5·15분봉: KIS 해외 분봉을 NMIN=1로 한 번만 페이징한 뒤 세 TF를 같은 원천에서 합성한다.
# 목표 1,920행 = 120행×16콜로 프리+정규+애프터(04:00~20:00 ET) 약 2거래일. TF별 별도 조회는
# 하지 않으므로 호출 증폭 없이 세 시계열의 OHLCV가 같은 원천에 정합한다.
_INTRADAY_INTERVAL = "15m"
_INTRADAY_SOURCE_NMIN = 1
_INTRADAY_INTERVALS: tuple[tuple[str, int], ...] = (("1m", 1), ("5m", 5), ("15m", 15))
_INTRADAY_TARGET_BARS = 1_920
_INTRADAY_MAX_PAGES = 16

# 실행에 전용 client가 없거나 아직 구현하지 않은 축의 정직한 사유(가짜 값 금지). 화면은 이 문자열을 그대로
# 렌더하므로 "왜 비었나"가 사람에게 읽히는 형태여야 한다. business/news/consensus 는 Finnhub(SU-2)가
# 채우므로 여기서 빠지고, Finnhub 미주입 시의 사유는 _FINNHUB_MISSING 이 담는다.
# SU-4 접근 판정(2026-08-05 실측 · 무키 200): FINRA 반월 short interest(consolidatedShortInterest API)와
# 일별 RegSHO 공매도량은 **무키로 접근 가능**하다(계정 불요 — grok 의 "API=계정" 가정을 실측으로 정정).
# SEC Form 4·structured Schedule 13D/G 는 filing 별 raw XML을 파싱한다. SEC 13F는 종목별 조회
# 엔드포인트가 없어 공식 분기 bulk corpus를 별도 인제스트하고 CUSIP으로 집계한다. 전용 client가
# 주입된 실행은 아래 planned loader 대신 실제 loader를 선택한다. 아래 사유는 미주입/등가부재 경계다.
_PLANNED_SECTIONS: tuple[tuple[str, str], ...] = (
    (
        "disclosures",
        "SEC submissions 공시 loader는 구현됐지만 이 실행에는 SEC filing client가 미주입.",
    ),
    (
        "ownership",
        "미국은 KR 같은 일별 투자자 순매수 원장이 없다 — SEC 13F 분기 보유는 별도 "
        "institutional_ownership 축에 표시하며 일별 순매수로 변환하지 않는다.",
    ),
    (
        "short",
        "FINRA 반월 short interest·SEC 주식수 분모 loader는 구현됐으나 이 실행에 client가 미주입.",
    ),
    (
        "short_flow",
        "FINRA RegSHO 일별 공개량 loader는 구현됐으나 이 실행에 client가 미주입.",
    ),
    ("investor_flow", "일별 투자자 분해는 미국 등가가 없다 — 13F를 일별 순매수로 변환하지 않는다."),
    (
        "governance",
        "SEC Form 4·Schedule 13D/G loader는 구현됐으나 이 실행에 client가 미주입.",
    ),
    ("credit_balance", "종목별 신용잔고의 검증된 미국 등가 원장이 없어 UNSUPPORTED."),
)

# SU-2 축(사업·뉴스·컨센서스)의 클라이언트 미주입 사유(키 부재 등 fail-soft). 사업은 SEC 10-K
# Item 1 정본이 우선이고, 해당 client도 없을 때에만 Finnhub 프로필 폴백 부재를 함께 밝힌다.
_FINNHUB_MISSING: dict[str, str] = {
    "business": "SEC 10-K Item 1 loader가 이 실행에 미주입됐고 Finnhub 프로필 폴백도 없음.",
    "news": "뉴스는 Finnhub company-news 로 배선(SU-2) — 이 실행에 Finnhub 키가 미주입.",
    "consensus": "컨센서스는 Finnhub 의견 집계로 배선(SU-2 · 목표가는 무료 부재) — 이 실행에 "
                 "Finnhub 키가 미주입.",
    "earnings_event": "다음 실적은 Finnhub 무료 earnings calendar로 배선 — 이 실행에 "
                      "Finnhub 키가 미주입.",
}

# Finnhub 종목 뉴스·컨센서스 조회 창(일). 뉴스는 최근 소식, 컨센서스는 월별 집계라 반년이면 추세가 잡힌다.
_FINNHUB_NEWS_LOOKBACK_DAYS = 30
_FINNHUB_CONSENSUS_LOOKBACK_DAYS = 200


def _planned_loader(reason: str):
    """항상 :class:`SectionUnavailable` 를 던지는 loader — 미배선을 '영수증 있는 공백'으로 만든다.

    loader 를 아예 주지 않으면 사유가 ``<section> provider not configured`` 라는 기계 문구가 되고,
    사용자는 "고장인지 아직 안 만든 건지"를 구별할 수 없다.
    """

    def load(_request: CompanyAnalysisRequest):
        raise SectionUnavailable(reason)

    return load


def _accountless(client: Any) -> None:
    config = getattr(client, "config", None)
    if config is None or any(
        hasattr(config, field)
        for field in ("account_no", "account_pd", "enable_trading", "confirm_live")
    ):
        raise RuntimeError("US company analysis requires an account-less quote-only client")


def _positive(value: object) -> float | None:
    try:
        number = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) and number > 0 else None


def _number_or_none(value: object) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _earnings_event_is_upcoming(
    row: dict[str, object], *, cutoff_et: datetime,
) -> bool:
    """Use a same-day event only while its coarse BMO/AMC window is still ahead."""
    try:
        event_date = datetime.fromisoformat(str(row.get("date") or "")).date()
    except ValueError:
        return False
    if event_date > cutoff_et.date():
        return True
    if event_date < cutoff_et.date():
        return False
    minute = cutoff_et.hour * 60 + cutoff_et.minute
    hour = str(row.get("hour") or "").strip().lower()
    if hour == "bmo":
        return minute < 9 * 60 + 30
    if hour == "amc":
        return minute < 16 * 60
    # DMH/unknown has no timestamp capable of proving that a same-day release is still ahead.
    return False


#: 저장된 1분봉과 새로 받은 봉이 겹쳐야 하는 봉 수 · 대조에서 빼는 저장본 끝 봉 수(체결 지연 반영이
#: 끝나지 않았을 수 있는 마지막 몇 분 — 그 구간은 새로 받은 봉이 이긴다).
_MINUTE_MIN_OVERLAP = 30
_MINUTE_SETTLE_BARS = 5
_INTRADAY_SOURCE = "kis_us_minute_history_1m"


def _minute_key(label: str) -> tuple[str, str]:
    """``YYYY-MM-DD HH:MM`` (ET) → the pager's ``(YYYYMMDD, HHMMSS)`` key."""
    return label[:10].replace("-", ""), f"{label[11:13]}{label[14:16]}00"


def _reusable_minutes(stored: ChartSeries | None) -> ChartSeries | None:
    if (
        stored is None
        or stored.interval != "1m"
        or stored.source != _INTRADAY_SOURCE
        or stored.timezone != "America/New_York"
        or len(stored.bars) < _MINUTE_MIN_OVERLAP + _MINUTE_SETTLE_BARS
    ):
        return None
    return stored


def _minute_stop_key(stored: ChartSeries | None) -> tuple[str, str] | None:
    """How far back the newest pages must reach: ``_MINUTE_MIN_OVERLAP`` settled stored bars."""
    stored = _reusable_minutes(stored)
    if stored is None:
        return None
    return _minute_key(stored.bars[-(_MINUTE_SETTLE_BARS + _MINUTE_MIN_OVERLAP)].date)


def _extend_with_stored_minutes(
    recent: Sequence[UsMinuteBar], stored: ChartSeries | None, *, target_bars: int,
) -> list[UsMinuteBar] | None:
    """The newest pages + the stored 1-minute bars older than them, or ``None`` = page it all.

    The stored ``1m`` series is the previous analysis' own pager output resampled to completed
    minutes (``resample_minute_bars(minutes=1)`` keeps a 1-minute bar as it is), so its older bars
    are the bars a full fetch returns again — provided the provider did not change them. That is
    checked where the two overlap: every stored bar from the oldest fetched one up to the stored
    series' last ``_MINUTE_SETTLE_BARS`` bars must come back equal (open·high·low·close·volume),
    at least ``_MINUTE_MIN_OVERLAP`` of them. The stored ``1m`` series carries no ``eamt`` —
    the spliced older bars have ``amount=None``; this producer reads only prices and volume.
    The result must reach the target depth (a full fetch does), else ``None``.
    """
    stored = _reusable_minutes(stored)
    if stored is None or not recent:
        return None
    fetched = {(bar.date, bar.time): bar for bar in recent}
    oldest = min(fetched)
    held = [(_minute_key(bar.date), bar) for bar in stored.bars]
    compared = [
        (key, bar) for key, bar in held[:-_MINUTE_SETTLE_BARS] if key >= oldest
    ]
    if len(compared) < _MINUTE_MIN_OVERLAP:
        return None
    for key, bar in compared:
        again = fetched.get(key)
        if again is None or (again.open, again.high, again.low, again.close, again.volume) != (
            bar.open, bar.high, bar.low, bar.close, bar.volume,
        ):
            return None
    older = [
        UsMinuteBar(
            date=key[0], time=key[1], open=bar.open, high=bar.high, low=bar.low,
            close=bar.close, volume=bar.volume,
        )
        for key, bar in held
        if key < oldest
    ]
    merged = older + sorted(recent, key=lambda bar: (bar.date, bar.time))
    if len(merged) < target_bars:
        return None
    return merged[-target_bars:]


def produce_us_company_analysis(
    request: CompanyAnalysisRequest,
    *,
    company_store: CompanyAnalysisStore,
    chart_store: ChartSeriesStore,
    quote_client: Any,
    now: datetime,
    sec_client: SecEdgarClient | None = None,
    finnhub_client: FinnhubClient | None = None,
    finra_client: FinraShortClient | None = None,
    form4_client: SecForm4Client | None = None,
    schedule13_client: SecSchedule13Client | None = None,
    sec13f_client: Sec13FCacheClient | None = None,
    sec_filing_client: SecCompanyFilingClient | None = None,
    sec_submissions_client: SecSubmissionsClient | None = None,
    sec_ftd_client: SecFtdCacheClient | None = None,
    sec_nport_client: SecNportCacheClient | None = None,
    official_sector_client: OfficialSectorDataClient | None = None,
    company_name: str | None = None,
    exchange: str | None = None,
    sector: str | None = None,
    industry: str | None = None,
    market_cap_usd: float | None = None,
    profile_asof: str | None = None,
    daily_target_bars: int = _DAILY_TARGET_BARS,
    intraday_target_bars: int = _INTRADAY_TARGET_BARS,
    benchmark_label: str | None = None,
    benchmark_closes: dict[str, float] | None = None,
    concurrent_sections: bool = True,
) -> CompanyAnalysis:
    """Produce and atomically store one partial-failure-isolated US analysis revision.

    프로필 인자(``company_name``/``exchange``/``sector``/``industry``/``market_cap_usd``)는 이미
    디스크에 있는 캐시(NASDAQ 심볼 디렉터리 · 스크리너 스냅샷)에서 호출부가 읽어 넘긴다 —
    이 함수는 프로필 소스를 직접 부르지 않는다(조회 0콜 · 실패 격리는 호출부 몫).
    ``profile_asof`` 는 그 캐시의 기준일(YYYYMMDD)이며 오늘(ET)이 아니면 identity 영수증이 STALE 이 된다.
    """
    if request.market != "US":
        raise ValueError("produce_us_company_analysis supports US only")
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include timezone")
    _accountless(quote_client)

    cutoff = datetime.fromisoformat(request.pit_cutoff.replace("Z", "+00:00"))
    cutoff_et = cutoff.astimezone(_ET)
    market_cache: dict[str, object] = {}
    nport_warm = getattr(sec_nport_client, "warm", None)
    if nport_warm is not None and concurrent_sections:
        # 펀드 보유(심층)는 13D/G CUSIP 을 기다린 뒤 N-PORT 색인(~1.4GB) 해시를 검증한다 — 그
        # 검증을 지금 배경에서 해 두면 CUSIP 이 정해진 뒤엔 조회만 남는다(같은 검증).
        start_in_background(nport_warm)

    def identity_loader(inner: CompanyAnalysisRequest):
        name = (company_name or "").strip()
        sector_value = (sector or "").strip() or None
        industry_value = (industry or "").strip() or None
        cap = _positive(market_cap_usd) if market_cap_usd is not None else None
        if not name and sector_value is None and cap is None:
            raise SectionUnavailable(
                "미장 프로필 캐시(NASDAQ 유니버스·스크리너)가 이 실행에 주입되지 않았습니다 — "
                "심볼과 요청 이름만으로 신원을 구성합니다."
            )
        revision = "us_profile_" + hashlib.sha256(
            (
                f"{inner.symbol}|{name}|{exchange or ''}|{sector_value or ''}|"
                f"{industry_value or ''}|{cap or ''}|{profile_asof or ''}"
            ).encode()
        ).hexdigest()[:24]
        today_et = cutoff_et.strftime("%Y%m%d")
        stale = bool(profile_asof) and profile_asof != today_et
        return SectionLoad(
            evidence=SourceEvidence(
                source="nasdaq_symbol_directory+nasdaq_screener",
                section="identity",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if stale else EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    f"미장 프로필 캐시 기준일 {profile_asof} (분석일 {today_et})" if stale else None
                ),
            ),
            payload=CompanyIdentity(
                symbol=inner.symbol,
                market="US",
                name=name or inner.fallback_name,
                sector=sector_value,
                industry=industry_value,
                market_cap_usd=cap,
                # 상장 거래소(NASDAQ/NYSE/AMEX)는 KR 의 보드(코스피/코스닥)와 같은 자리에 둔다.
                corp_class=(exchange or "").strip() or None,
            ),
        )

    def _load_intraday(
        inner: CompanyAnalysisRequest,
    ) -> tuple[dict[str, ChartSeries], str | None, tuple[Any, ...]]:
        """1분봉 페이징 → 1·5·15분 ChartSeries 저장. 반환 = (series map, 실패사유).

        분봉은 일봉의 **보강**이다 — 여기서 무슨 일이 나든 일봉과 price_bars 섹션은 살아남고
        실패 사유만 영수증에 남는다(빈 15분 차트를 '거래 없음'으로 오독시키지 않는다).
        """
        try:
            # 지난 분석이 저장한 1분봉(같은 원천)이 있으면 그 끝과 겹칠 때까지만 거슬러 받고, 겹치는
            # 봉이 전부 같으면 더 오래된 봉은 저장본에서 잇는다(``_extend_with_stored_minutes``) —
            # 16콜 → 새 봉 수/120 + 1콜. 어긋나거나 이을 수 없으면 전처럼 목표 깊이까지 받는다.
            stored_minutes = stored_series_or_none(chart_store, "US", inner.symbol, "1m")
            stop_at = _minute_stop_key(stored_minutes)
            raw = fetch_us_minute_history(
                quote_client,
                inner.symbol,
                nmin=_INTRADAY_SOURCE_NMIN,
                target_bars=intraday_target_bars,
                max_pages=_INTRADAY_MAX_PAGES,
                stop_at=stop_at,
            )
            if stop_at is not None and raw:
                spliced = _extend_with_stored_minutes(
                    raw, stored_minutes, target_bars=intraday_target_bars,
                )
                if spliced is not None:
                    raw = spliced
                elif len(raw) < intraday_target_bars:
                    raw = fetch_us_minute_history(
                        quote_client,
                        inner.symbol,
                        nmin=_INTRADAY_SOURCE_NMIN,
                        target_bars=intraday_target_bars,
                        max_pages=_INTRADAY_MAX_PAGES,
                    )
            if not raw:
                return {}, "분봉: KIS 해외 1분봉 응답 없음", ()
            minute_bars = [
                MinuteBar(
                    timestamp=datetime.strptime(
                        f"{bar.date}{bar.time}", "%Y%m%d%H%M%S"
                    ).replace(tzinfo=_ET),
                    open=bar.open, high=bar.high, low=bar.low, close=bar.close,
                    volume=bar.volume,
                )
                for bar in raw
            ]
            # 완료 구간 판정 기준은 달력 현재가 아니라 이 분석의 PIT 커토프다(같은 revision 안에서
            # 봉과 커토프가 어긋나지 않는다). 리샘플러는 KR 과 공유한다.
            series_by_interval: dict[str, ChartSeries] = {}
            for interval, minutes in _INTRADAY_INTERVALS:
                resampled = resample_minute_bars(
                    minute_bars, minutes=minutes, now=cutoff_et
                )
                if not resampled:
                    return {}, f"분봉: 완료된 {minutes}분 구간 없음", tuple(raw)
                # W3-T3: 기대 격자 = **정규장 [09:30, close)** 만(조기폐장은 캘린더가 안다).
                # 04:00~09:30·close~20:00 확장장 봉은 결번이 아니라 **세션 혼입**이라 결번
                # 분자에서 빼고 ``session_mix`` 로 따로 센다(1m↔1d 종가 비교가 어긋나던 근본).
                integrity = intraday_series_integrity(
                    [bar.timestamp for bar in resampled],
                    market="US",
                    minutes=minutes,
                    cutoff=cutoff_et,
                    timezone=_ET,
                    early_close_sessions=[
                        day for day in {bar.timestamp.date() for bar in resampled}
                        if _US_CALENDAR.is_early_close_day(day)
                    ],
                    price_basis=price_basis_of(False),
                )
                series_by_interval[interval] = build_intraday_chart_series(
                    symbol=inner.symbol,
                    market="US",
                    interval=interval,
                    adjusted=False,
                    timezone="America/New_York",
                    session="US_INTRADAY",
                    source=_INTRADAY_SOURCE,
                    as_of=inner.pit_cutoff,
                    gap_count=integrity.gap_count,
                    bars=resampled,
                )
            for series in series_by_interval.values():
                chart_store.save(series)
        except Exception as exc:
            logger.warning(
                "us intraday(1m/5m/15m) series for %s failed: %r; daily series kept",
                inner.symbol, exc,
            )
            return {}, f"분봉(1m/5m/15m) 수집 실패({type(exc).__name__})", ()
        return series_by_interval, None, tuple(raw)

    def _regular_close(raw_minutes: tuple[Any, ...]) -> float | None:
        completed = latest_completed_session(cutoff, _US_CALENDAR)
        if completed is None:
            return None
        target = completed.strftime("%Y%m%d")
        end = "130000" if _US_CALENDAR.is_early_close_day(completed) else "160000"
        eligible = [
            bar for bar in raw_minutes
            if getattr(bar, "date", None) == target
            and "093000" <= str(getattr(bar, "time", "")) < end
        ]
        return float(eligible[-1].close) if eligible else None

    def _load_market_once(inner: CompanyAnalysisRequest) -> SectionLoad[MarketSnapshot]:
        cached_error = market_cache.get("error")
        if isinstance(cached_error, Exception):
            raise cached_error
        cached = market_cache.get("result")
        if isinstance(cached, SectionLoad):
            return cached
        try:
            expected_session = expected_us_display_session(cutoff, _US_CALENDAR)
            try:
                session_trade = (
                    fetch_us_day_trade(quote_client, inner.symbol)
                    if expected_session == "DAY"
                    else fetch_us_session_trade(quote_client, inner.symbol)
                )
            except Exception as exc:
                logger.warning("US session quote %s failed: %r", inner.symbol, exc)
                session_trade = None
            quote = fetch_us_quote(quote_client, inner.symbol)
            venue = (
                session_trade.excd if session_trade is not None
                else (quote.excd if quote is not None else None)
            )
            if venue is None:
                raise RuntimeError(
                    "KIS overseas session/quote returned no usable venue on NAS/NYS/AMS"
                )
            # 지난 분석이 저장한 같은 원천의 1,000봉이 있으면 최신 1페이지만 받고, 겹치는 봉이 전부
            # 같을 때(수정주가 재산출 없음 — 이 차트는 배당도 소급 반영하므로 배당락 날엔 어긋난다)
            # 그보다 오래된 봉을 저장본에서 잇는다(10콜+ → 1콜). 어긋나면 전처럼 전부 받는다.
            bars = None
            stored_daily = stored_series_or_none(chart_store, "US", inner.symbol, "1d")
            if stored_daily is not None:
                recent = fetch_us_daily_history(
                    quote_client,
                    inner.symbol,
                    target_bars=daily_target_bars,
                    excd=venue,
                    max_pages=1,
                )
                bars = extend_with_stored_daily(
                    recent, stored_daily, source=_DAILY_SOURCE, target_bars=daily_target_bars,
                )
            if bars is None:
                bars = tuple(fetch_us_daily_history(
                    quote_client,
                    inner.symbol,
                    target_bars=daily_target_bars,
                    excd=venue,  # 세션/현재가가 응답한 거래소로 고정(페이지마다 재탐색 금지)
                    max_pages=_DAILY_MAX_PAGES,
                ))
            if not bars:
                raise RuntimeError("KIS overseas daily history returned no usable bars")
            # W3-T3: NYSE 거래일 대비 결번 계량(KR 동형). 캘린더가 한 날이라도 모르면 expected 는
            # None → verdict UNKNOWN(온전한 것으로 접지 않는다).
            daily_integrity = daily_series_integrity(
                [bar.date for bar in bars],
                expected_sessions=expected_sessions_between(
                    bars[0].date, bars[-1].date, _US_CALENDAR.is_open_day
                ),
                pit_cutoff_session=cutoff_et.strftime("%Y%m%d"),
                price_basis=price_basis_of(True),
            )
            series = build_chart_series(
                symbol=inner.symbol,
                market="US",
                interval="1d",
                adjusted=True,  # MODP=1 수정주가(액면분할·배당 반영) — 장기 창의 연속성 확보
                timezone="America/New_York",
                session="US_AS_OF",
                source=_DAILY_SOURCE,
                as_of=inner.pit_cutoff,
                gap_count=daily_integrity.gap_count,
                bars=bars,
            )
            raw_series = series
            series, daily_basis = completed_daily_series(raw_series)
            chart_store.save(raw_series, input_series=(series,) if series is not None else ())
            intraday, intraday_blank, raw_minutes = _load_intraday(inner)
            regular_close = _regular_close(raw_minutes)
            daily_reference = series.bars[-1].close if series is not None else None
            price = (
                quote.last if quote is not None
                else (regular_close if regular_close is not None else daily_reference)
            )
            if price is None:
                raise RuntimeError("KIS overseas quote had no live or completed-close reference")
            price_session = "CLOSED_REFERENCE"
            price_status = "REFERENCE"
            price_source = (
                "kis_overseas_quote_close_reference" if quote is not None
                else ("kis_us_minute_regular_close" if regular_close is not None
                      else "kis_us_daily_completed_close")
            )
            if (
                session_trade is not None
                and expected_session != "CLOSED"
                and session_trade.session == expected_session
            ):
                price = session_trade.last
                price_session = session_trade.session
                price_status = "LIVE"
                price_source = (
                    "kis_overseas_day_minute" if expected_session == "DAY"
                    else "kis_overseas_session_trade"
                )
            elif expected_session == "CLOSED" and regular_close is not None:
                price = regular_close
                price_session = "CLOSED"
                price_status = "CLOSE"
                price_source = "kis_us_minute_regular_close"
            quote_revision = "us_quote_" + hashlib.sha256(
                f"{inner.symbol}|{venue}|{inner.pit_cutoff}|{price}|{price_session}".encode()
            ).hexdigest()[:24]
            members = (
                raw_series.bar_set_id,
                *((series.bar_set_id,) if series is not None else ()),
                daily_basis.calendar_revision,
                daily_basis.revision,
                quote_revision,
                *(
                    intraday[interval].bar_set_id
                    for interval, _minutes in _INTRADAY_INTERVALS
                    if interval in intraday
                ),
            )
            manifest = "us_market_" + hashlib.sha256(
                "|".join(members).encode()
            ).hexdigest()[:24]
            load = SectionLoad(
                evidence=SourceEvidence(
                    source="kis_us_quote_and_daily_history",
                    section="price_bars",
                    revision=manifest,
                    member_revisions=members,
                    as_of=inner.pit_cutoff,
                    health=EvidenceHealth.LIVE,
                    # W3-T3(KR price_bars 동형): 구 하드코딩 1.0 은 주장이었다 — 실값 = 창 내부
                    # NYSE 거래일 대비 실제 봉 비율(캘린더 미상이면 None = 미상).
                    coverage=daily_integrity.coverage,
                    blank_reason=" · ".join(filter(None, (intraday_blank, daily_basis.blank_reason))) or None,
                ),
                payload=MarketSnapshot(
                    price=price,
                    price_as_of=inner.pit_cutoff,
                    bar_revision=series.bar_set_id if series is not None else raw_series.bar_set_id,
                    daily_basis=daily_basis,
                    intraday_bar_revision=(
                        intraday[_INTRADAY_INTERVAL].bar_set_id
                        if _INTRADAY_INTERVAL in intraday else None
                    ),
                    intraday_interval=(
                        _INTRADAY_INTERVAL if _INTRADAY_INTERVAL in intraday else None
                    ),
                    intraday_bar_revisions=tuple(
                        (interval, intraday[interval].bar_set_id)
                        for interval, _minutes in _INTRADAY_INTERVALS if interval in intraday
                    ),
                    # 미장 시세는 달러 — BPS/PBR 통화 게이트(재무 통화 == 가격 통화)의 기준.
                    price_currency="USD",
                    price_session=price_session,
                    expected_session=expected_session,
                    price_status=price_status,
                    price_source=price_source,
                    regular_close=regular_close,
                    # 주식수/액면/참고 PBR 은 KIS 해외 현재가 응답에 없다 — 지어내지 않는다.
                    # BPS/PBR 은 SEC 정본(자기자본·주식수)에서 _valuation_builder 가 산출한다(SU-4).
                ),
                chart_series=series,
            )
            market_cache["result"] = load
            return load
        except Exception as exc:
            market_cache["error"] = exc
            raise

    market_lock = threading.Lock()

    def load_market(inner: CompanyAnalysisRequest) -> SectionLoad[MarketSnapshot]:
        # 시세·파생·RegSHO·실적 반응 loader 가 동시에 부른다 — 첫 호출만 KIS 를 부르고 나머지는
        # 그 결과(또는 같은 예외)를 기다려 받는다(순차 실행의 메모와 같은 의미).
        with market_lock:
            return _load_market_once(inner)

    def derived_metrics_loader(inner: CompanyAnalysisRequest):
        """이미 pin 된 일봉·현재가에서 파생한 지표(신규 조회 0콜). 통화 중립 축만 채운다."""
        market_load = load_market(inner)
        series = market_load.chart_series
        if series is None or not series.bars:
            raise SectionUnavailable("파생 지표 계산에 필요한 일봉 시계열이 없음")
        price = market_load.payload.price
        drawdown = compute_drawdown_from_high(series, price)
        blank_reasons = [
            (
                "market_cap",
                "미장 시총은 USD 라 KRW 표준 블록(MarketCapStanding)에 넣지 않는다 — "
                "값은 identity.market_cap_usd, NASDAQ 동일 산업 순위는 surface context.peers에 표시한다.",
            ),
            ("preferred_spread", "우선주 괴리는 한국 시장 구조 지표라 미장에 해당 없음."),
        ]
        revision = "us_derived_" + hashlib.sha256(
            f"{inner.symbol}|{series.bar_set_id}|{price}".encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="derived_from_pinned_bars",
                section="derived_metrics",
                revision=revision,
                member_revisions=(revision, series.bar_set_id),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason="; ".join(
                    f"{block}: {reason}" for block, reason in blank_reasons
                ),
            ),
            payload=DerivedMetrics(
                as_of=inner.pit_cutoff,
                source_revision=revision,
                bar_revision=series.bar_set_id,
                drawdown=drawdown,
                preferred_spread=None,
                market_cap=None,
                blank_reasons=tuple(blank_reasons),
            ),
        )

    # SEC companyfacts 캐시(재무 loader → 밸류 builder 공유). 재무를 SEC 로 채웠을 때만 채워진다.
    sec_cache: dict[str, Any] = {}
    # 재무 loader 가 companyfacts 를 정했는지(채웠든 못 채웠든) — 구획이 동시에 돌 때 이 값을 읽는
    # loader(공매도 잔고·지배구조·심층·밸류)는 여기서 기다린다. 순차 실행에서는 재무가 먼저라 즉시 통과.
    facts_settled = threading.Event()

    def _sec_facts() -> Any:
        facts_settled.wait()
        return sec_cache.get("facts")

    def sec_fundamentals_loader(inner: CompanyAnalysisRequest):
        """SEC EDGAR companyfacts → 분기 8기 + 연간 3기 재무(정본 · SU-3).

        1콜(companyfacts, us-gaap/dei 전 개념) + CIK 맵 1콜(일 캐시). 정규화·basis 판정은 provider
        가 소유하고(``normalize_sec_financials``), 여기서는 period 들을 pin 하는 evidence 만 만든다.
        빈 결과·미해결 CIK 는 가짜 값 없이 UNSUPPORTED 사유로 남긴다.
        """
        assert sec_client is not None
        cik = sec_client.cik_for(inner.symbol)
        if cik is None:
            raise SectionUnavailable(
                f"SEC EDGAR 티커→CIK 맵에 {inner.symbol} 없음(미국 상장 정본 재무 조회 불가)."
            )
        # as-of = 제출일: 분석 기준 시각(UTC 날짜) **전에** 접수된 사실만 — `filter_companyfacts_pit` 와
        # 같은 보수 규칙이되, 정정(/A)이 기준일 뒤면 정정 전 값이 남도록 dedup 전에 거른다.
        cutoff = datetime.fromisoformat(inner.pit_cutoff.replace("Z", "+00:00")).date()
        facts = sec_client.fetch_companyfacts(cik, filed_before=cutoff)
        if facts is None:
            raise SectionUnavailable(
                f"SEC companyfacts(CIK{cik:010d}) 응답이 없거나 형식이 유효하지 않음."
            )
        # BPS 산출부(_valuation_builder)가 같은 companyfacts 에서 최신 자기자본·주식수를 뽑도록 캐시
        # (추가 콜 0 · SEC 재무를 실제로 채운 경로에서만 저장).
        sec_cache["facts"] = facts
        facts_settled.set()  # 값이 정해졌다 — 정규화(CPU)를 기다리지 않고 읽는 쪽을 풀어 준다
        periods = normalize_sec_financials(facts)
        if not periods:
            raise SectionUnavailable(
                "SEC companyfacts 에서 정규화 가능한 분기/연간 재무 기간을 찾지 못함."
            )
        members = tuple(period.source_revision for period in periods)
        revision = "sec_financial_" + hashlib.sha256(
            (f"{inner.symbol}|CIK{cik:010d}|" + "|".join(members)).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="sec_edgar_companyfacts",
                section="fundamentals",
                revision=revision,
                member_revisions=members,
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=sum(period.coverage for period in periods) / len(periods),
            ),
            payload=periods,
        )

    # ── Finnhub 무료 티어(SU-2): 뉴스·사업·컨센서스 + SEC 부재 시 재무/PBR 폴백 ──────────────
    finnhub_cache: dict[str, Any] = {}

    def _finnhub_financials() -> UsBasicFinancials | None:
        """Basic Financials 를 실행당 1회만 조회(재무 폴백·PBR 보강 공용). 실패 = None(fail-soft)."""
        if "financials" not in finnhub_cache:
            finnhub_cache["financials"] = (
                finnhub_client.fetch_basic_financials(request.symbol)
                if finnhub_client is not None else None
            )
        return finnhub_cache["financials"]

    def fundamentals_loader(inner: CompanyAnalysisRequest):
        try:
            return _fundamentals_load(inner)
        finally:
            facts_settled.set()

    def _fundamentals_load(inner: CompanyAnalysisRequest):
        """재무 = SEC 정본 우선, SEC 가 이 종목을 못 덮으면(CIK 부재 등) Finnhub 스냅샷 폴백."""
        if sec_client is not None:
            try:
                return sec_fundamentals_loader(inner)
            except SectionUnavailable:
                if finnhub_client is None:
                    raise  # SEC 부재를 그대로 UNSUPPORTED 로(폴백 없음)
        elif finnhub_client is None:
            raise SectionUnavailable(
                "미국 재무는 SEC EDGAR(SU-3)·Finnhub(SU-2) 로 배선 — 이 실행에 둘 다 미주입."
            )
        fin = _finnhub_financials()
        if fin is None:
            raise SectionUnavailable(
                "SEC 정본 미배선/부재 + Finnhub Basic Financials 조회 실패 — 재무 없음."
            )
        return build_finnhub_fundamentals_load(inner, financials=fin)

    def _valuation_builder(
        market_snapshot: MarketSnapshot | None,
        financial_periods: tuple[FinancialPeriod, ...],
    ) -> ValuationSnapshot | None:
        """PER/EPS 는 compute_valuation SSOT(연간 EPS+현재가). PBR 은 소스별 정본으로 파생한다(SU-4):

        · SEC 재무 = **정본**. 최신 재무상태표 자기자본 ÷ 주식수 = BPS → 현재가/BPS = PBR.
          소스 라벨 ``sec``. (KR 은 KIS 현재가에 주식수가 있어 compute_valuation 이 자체 산출하지만,
          미장 KIS 해외 현재가 응답에는 주식수가 없어 SEC companyfacts 로 분모를 채운다.)
        · SEC 미덮음(CIK 부재)으로 Finnhub 가 재무 소스면 Finnhub 연간 PBR 을 스탬프한다(BPS 없음 ·
          소스 라벨 ``finnhub``). 두 소스를 혼입하지 않는다(provenance 정본 통일).
        """
        base = compute_valuation(market_snapshot, financial_periods)
        if base is None or market_snapshot is None or not financial_periods:
            return base
        is_sec = financial_periods[0].source_revision.startswith("sec:")
        facts = _sec_facts()
        if base.pbr is None and is_sec and facts is not None:
            inputs = latest_book_value_inputs(facts)
            if (
                inputs is not None
                and market_snapshot.price_currency == financial_periods[0].currency
                and inputs.shares > 0
            ):
                bps = inputs.equity / inputs.shares
                if math.isfinite(bps) and bps > 0:
                    return replace(
                        base,
                        pbr=market_snapshot.price / bps,
                        bps=bps,
                        shares_outstanding=inputs.shares,
                        shares_basis=inputs.shares_basis,
                        bps_source="sec",
                        pbr_source="sec",
                    )
        fin = finnhub_cache.get("financials")
        if (
            base.pbr is None
            and fin is not None
            and fin.pb_annual is not None
            and financial_periods[0].source_revision.startswith("finnhub_")
        ):
            return replace(base, pbr=fin.pb_annual, pbr_source="finnhub")
        return base

    def short_loader(inner: CompanyAnalysisRequest):
        """FINRA 반월 short-interest 잔고 ÷ SEC 주식수 — 서로 다른 정본을 manifest로 pin."""
        if finra_client is None:
            raise SectionUnavailable(
                "FINRA consolidated short interest 클라이언트가 이 실행에 미주입."
            )
        rows = tuple(
            row for row in finra_client.fetch_short_interest(inner.symbol)
            if row.settlement_date <= cutoff_et.date().isoformat()
        )
        if not rows:
            raise SectionUnavailable(
                "FINRA consolidated short interest에 PIT 이전 종목 행이 없음."
            )
        facts = _sec_facts()
        inputs = latest_book_value_inputs(facts) if facts is not None else None
        if inputs is None:
            raise SectionUnavailable(
                "FINRA short-interest 비율 분모인 SEC 발행/가중평균 주식수 정본이 없음."
            )
        latest = max(rows, key=lambda row: row.settlement_date)
        ratio = latest.current_short_qty / inputs.shares * 100.0
        revision = "finra_short_" + hashlib.sha256(
            (
                f"{inner.symbol}|{latest.settlement_date}|{latest.current_short_qty}|"
                f"{latest.previous_short_qty}|{inputs.shares}|{inputs.shares_basis}|"
                f"{inputs.shares_end.isoformat()}"
            ).encode()
        ).hexdigest()[:24]
        gap_days = (cutoff_et.date() - datetime.fromisoformat(latest.settlement_date).date()).days
        return SectionLoad(
            evidence=SourceEvidence(
                source="finra_consolidated_short_interest+sec_shares",
                section="short", revision=revision, member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if gap_days > 45 else EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    "FINRA 반월 잔고이며 SEC 주식수 분모와 기준일이 다를 수 있음"
                ),
            ),
            payload=ShortInterestSnapshot(
                data_date=latest.settlement_date,
                observed_at=inner.pit_cutoff,
                source_revision=revision,
                short_ratio_pct=ratio,
                balance_qty=latest.current_short_qty,
                rel_change_pct=latest.change_pct,
                cover_signal=False,
                surge_risk=False,
                ratio_denominator_qty=inputs.shares,
                ratio_denominator_date=inputs.shares_end.isoformat(),
                ratio_denominator_basis=inputs.shares_basis,
                change_basis="PREVIOUS_SEMIMONTHLY_SETTLEMENT",
            ),
        )

    def short_flow_loader(inner: CompanyAnalysisRequest):
        """FINRA consolidated NMS RegSHO 일별 off-exchange 공매도 유량."""
        if finra_client is None:
            raise SectionUnavailable("FINRA RegSHO 클라이언트가 이 실행에 미주입.")
        # 조회 거래일은 아래에서 시세 일봉이 정한다(KIS 페이징 수 초 뒤). 그 첫 후보는 거의 늘
        # 달력상 마지막 완료 세션(장중이면 오늘도)이라, 그 날짜의 FINRA 파일을 미리 받기 시작해
        # 두고 일봉이 그 날짜를 고르면 그 결과(값·예외 그대로)를 쓴다 — 같은 날짜·같은 호출이라
        # 결과는 같고, FINRA CDN 왕복(1~5초)이 시세 뒤에 줄서지 않는다. 다른 날짜는 전처럼 받는다.
        speculative: dict[str, Any] = {}
        completed = latest_completed_session(cutoff, _US_CALENDAR)
        for guess in (cutoff_et.date(), completed):
            if guess is None or guess > cutoff_et.date() or not _US_CALENDAR.is_trading_day(guess):
                continue
            compact = guess.strftime("%Y%m%d")
            if compact not in speculative:
                speculative[compact] = start_in_background(
                    lambda day=guess.isoformat(): finra_client.fetch_regsho(inner.symbol, day)
                )
        market_load = load_market(inner)
        series = market_load.chart_series
        if series is None or not series.bars:
            raise SectionUnavailable("RegSHO 조회 기준 거래일을 정할 US 일봉이 없음.")
        candidate_dates = tuple(dict.fromkeys(
            bar.date[:10] for bar in reversed(series.bars)
            if bar.date[:10] <= cutoff_et.date().isoformat()
        ))[:5]
        rows = ()
        last_unavailable_error: HTTPError | None = None
        received_response = False
        for trading_date in candidate_dates:
            try:
                prefetched = speculative.get(trading_date.replace("-", ""))
                fetched = (
                    prefetched() if prefetched is not None
                    else finra_client.fetch_regsho(inner.symbol, trading_date)
                )
            except HTTPError as exc:
                if exc.code in {403, 404}:  # unpublished CDN objects answer 403 or 404
                    last_unavailable_error = exc
                    continue
                raise
            received_response = True
            rows = tuple(
                row for row in fetched
                if row.trade_date <= cutoff_et.date().isoformat()
            )
            if rows:
                break
        if not rows:
            if last_unavailable_error is not None and not received_response:
                raise last_unavailable_error
            raise SectionUnavailable(
                "최근 5개 완료 거래일 FINRA RegSHO에 해당 종목의 PIT 이전 거래 행이 없음."
            )
        sale_rows = tuple(ShortSaleRow(
            date=row.trade_date,
            short_qty=row.short_volume,
            short_volume_ratio_pct=row.short_volume_ratio_pct,
            volume=row.total_volume,
        ) for row in sorted(rows, key=lambda row: row.trade_date))
        revision = "finra_regsho_" + hashlib.sha256(
            "|".join(
                f"{row.date}:{row.short_qty}:{row.volume}" for row in sale_rows
            ).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="finra_regsho_consolidated_nms", section="short_flow",
                revision=revision, member_revisions=(revision,), as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE, coverage=1.0,
                blank_reason=(
                    "FINRA TRF/ADF 공개거래만 포함하며 거래소 전체 공매도량이 아님; "
                    "대차잔고 원천은 없음"
                ),
            ),
            payload=ShortFlowSeries(
                as_of=inner.pit_cutoff, source_revision=revision,
                sale_rows=sale_rows, loan_rows=(),
                sources=("finra_regsho_consolidated_nms",),
            ),
        )

    governance_cache: dict[str, object] = {}
    # 지배구조 loader 가 13D/G 보유자를 정했는지 — 13F·펀드 보유(심층)가 그 CUSIP 을 기다린다.
    # 지배구조 loader 가 배선되지 않은 실행에서는 기다릴 것이 없다(순차 실행의 "값 없음"과 같다).
    holders_settled = threading.Event()
    if form4_client is None and schedule13_client is None:
        holders_settled.set()

    def _major_holders() -> Any:
        holders_settled.wait()
        return governance_cache.get("major_holders")

    def governance_loader(inner: CompanyAnalysisRequest):
        try:
            return _governance_load(inner)
        finally:
            holders_settled.set()

    def _governance_load(inner: CompanyAnalysisRequest):
        """SEC Form 4 중 비파생 공개시장 P/S만. 13D/G·자사주·희석은 별도 사유로 빈 축."""
        if (form4_client is None and schedule13_client is None) or sec_client is None:
            raise SectionUnavailable(
                "SEC governance 클라이언트 또는 티커→CIK 정본이 이 실행에 미주입."
            )
        cik = sec_client.cik_for(inner.symbol)
        if cik is None:
            raise SectionUnavailable(f"SEC 티커→CIK 맵에 {inner.symbol} 없음.")
        # Form 4 와 13D/G 는 서로 독립인 SEC 문서 묶음이다 — 함께 받고, 실패는 원래 순서(Form 4
        # 먼저)대로 드러낸다.
        fetched_transactions, fetched_holders = prefetch_in_order(
            lambda fetch: fetch(),
            (
                lambda: (
                    form4_client.fetch_transactions(
                        cik, cutoff_date=cutoff_et.date().isoformat(),
                        pit_cutoff=inner.pit_cutoff, max_filings=20
                    )
                    if form4_client is not None else ()
                ),
                lambda: (
                    schedule13_client.fetch_major_holders(
                        cik, pit_cutoff=inner.pit_cutoff, max_filings=40
                    )
                    if schedule13_client is not None else ()
                ),
            ),
            max_workers=2,
        )
        transactions = fetched_transactions()
        major_holders = fetched_holders()
        governance_cache["major_holders"] = tuple(major_holders)
        holders_settled.set()
        facts = _sec_facts()
        repurchase_periods, dilution_proxies = (
            normalize_sec_capital_observations(facts) if facts is not None else ((), ())
        )
        revision = "sec_governance_" + hashlib.sha256(
            (
                f"{inner.symbol}|{cik}|{cutoff_et.date().isoformat()}|"
                + "|".join(
                    f"{row.receipt_no}:{row.transaction_date}:{row.transaction_code}:"
                    f"{row.shares_change}"
                    for row in transactions
                )
                + "|"
                + "|".join(
                    f"{row.receipt_no}:{row.reporter}:{row.shares}:{row.holding_pct}"
                    for row in major_holders
                )
                + "|"
                + "|".join(row.accession_number for row in repurchase_periods)
                + "|"
                + "|".join(row.accession_number for row in dilution_proxies)
            ).encode()
        ).hexdigest()[:24]
        blank_reasons = [
            (
                "treasury_events",
                "자사주 매입 실적은 SEC 분기 집계로 따로 표시 · 이사회 매입 승인 공시는 아직 수집하지 않음.",
            ),
            (
                "dilution_events",
                "주당이익 분모 희석은 따로 표시 · 전환사채·워런트·RSU 전량 잠재 희석은 공시 주석 원문 없이 계산하지 않음.",
            ),
        ]
        if not transactions:
            blank_reasons.insert(
                0,
                ("insider_trades", "최근 Form 4에서 비파생 공개시장 P/S 거래가 확인되지 않음."),
            )
        if not major_holders:
            blank_reasons.insert(
                1 if not transactions else 0,
                ("major_holders", "PIT 이전 structured Schedule 13D/G 보유행이 확인되지 않음."),
            )
        sources = tuple(
            source for source, client in (
                ("sec_form4", form4_client), ("sec_schedule13", schedule13_client),
            ) if client is not None
        ) + (("sec_companyfacts_capital",) if repurchase_periods or dilution_proxies else ())
        return SectionLoad(
            evidence=SourceEvidence(
                source="sec_governance", section="governance", revision=revision,
                member_revisions=(revision,), as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE, coverage=1.0,
                blank_reason="; ".join(f"{axis}: {reason}" for axis, reason in blank_reasons),
            ),
            payload=GovernanceEvents(
                as_of=inner.pit_cutoff, source_revision=revision,
                insider_trades=tuple(transactions),
                major_holders=tuple(major_holders),
                repurchase_periods=repurchase_periods,
                dilution_proxies=dilution_proxies,
                window_start=(cutoff_et.date() - timedelta(days=365)).isoformat(),
                window_end=cutoff_et.date().isoformat(),
                sources=sources,
                blank_reasons=tuple(blank_reasons),
            ),
        )

    def institutional_ownership_loader(inner: CompanyAnalysisRequest):
        if sec13f_client is None:
            raise SectionUnavailable("SEC Form 13F bulk cache client가 이 실행에 미주입.")
        # CUSIP 연결 순서: ① SEC FTD 파일이 이 티커 옆에 찍은 CUSIP(종목 표기 — 13D/G 가 없는 대형주도 있다,
        # 2026-10-04 실측 유니버스 6,179 중 6,086 티커) ② 이 회사가 **대상**인 13D/G 의 CUSIP 이 하나뿐일 때.
        ftd = None
        ftd_reason = "SEC FTD 클라이언트 미주입"
        if sec_ftd_client is not None:
            try:
                ftd = sec_ftd_client.cusip_for(inner.symbol, pit_cutoff=inner.pit_cutoff)
                ftd_reason = None if ftd is not None else "SEC FTD 최근 1년에 이 티커 행 없음"
            except (OSError, ValueError, sqlite3.Error) as exc:
                ftd_reason = f"SEC FTD 색인 사용 불가({type(exc).__name__})"
        holders = _major_holders()
        cusips = {
            row.cusip for row in holders or ()
            if isinstance(row.cusip, str) and row.cusip.strip()
        }
        if ftd is not None:
            cusip = ftd.cusip
            link = (
                f"CUSIP {cusip} = SEC FTD 티커 표기({ftd.settlement_date} 결제분)"
                + (f" · 이전 CUSIP {', '.join(ftd.earlier_cusips)} 은 쓰지 않음" if ftd.earlier_cusips else "")
            )
            link_members: tuple[str, ...] = (f"sec_ftd:{ftd.generation}",)
        elif len(cusips) == 1:
            cusip = next(iter(cusips))
            link = f"CUSIP {cusip} = 이 회사가 대상인 Schedule 13D/G"
            link_members = ()
        else:
            raise SectionUnavailable(
                f"13F 를 종목에 연결할 CUSIP 없음 — {ftd_reason}; "
                f"이 회사가 대상인 PIT 이전 structured Schedule 13D/G 의 CUSIP {len(cusips)}개(하나여야 함)."
            )
        snapshot = sec13f_client.fetch(cusip, pit_cutoff=inner.pit_cutoff)
        if snapshot is None:
            raise SectionUnavailable(f"CUSIP {cusip} 의 SEC 13F bulk cache가 아직 인제스트되지 않음({link}).")
        gap_days = (cutoff_et.date() - datetime.fromisoformat(snapshot.report_period).date()).days
        return SectionLoad(
            evidence=SourceEvidence(
                source="sec_form13f_bulk", section="institutional_ownership",
                revision=snapshot.source_revision,
                member_revisions=(snapshot.source_revision, *link_members), as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if gap_days > 180 else EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=f"분기 보고 보유량이며 매매 유량이 아님; SEC as-filed value 품질 경고 적용; {link}",
            ),
            payload=snapshot,
        )

    def business_loader(inner: CompanyAnalysisRequest):
        if sec_filing_client is not None and sec_client is not None:
            cik = sec_client.cik_for(inner.symbol)
            if cik is not None:
                facts = sec_filing_client.fetch_business_facts(
                    cik, pit_cutoff=inner.pit_cutoff
                )
                if facts:
                    members = tuple(fact.source_revision for fact in facts)
                    revision = "sec_business_manifest_" + hashlib.sha256(
                        f"{inner.symbol}|{'|'.join(members)}".encode()
                    ).hexdigest()[:24]
                    return SectionLoad(
                        evidence=SourceEvidence(
                            source="sec_10k_item1", section="business",
                            revision=revision, member_revisions=members,
                            as_of=inner.pit_cutoff, health=EvidenceHealth.LIVE,
                            coverage=1.0,
                            blank_reason="SEC 10-K Item 1 원문 발췌 — 자동 요약·번역 없음",
                        ),
                        payload=facts,
                    )
        if finnhub_client is not None:
            profile = finnhub_client.fetch_company_profile(inner.symbol)
            if profile is not None:
                return build_finnhub_business_load(inner, profile=profile)
        raise SectionUnavailable(
            "PIT-valid SEC 10-K Item 1을 찾지 못했고 Finnhub 프로필 폴백도 없음."
        )

    def disclosure_loader(inner: CompanyAnalysisRequest):
        if sec_filing_client is None or sec_client is None:
            raise SectionUnavailable(
                "SEC submissions 공시 클라이언트 또는 티커→CIK 정본이 이 실행에 미주입."
            )
        cik = sec_client.cik_for(inner.symbol)
        if cik is None:
            raise SectionUnavailable(f"SEC 티커→CIK 맵에 {inner.symbol} 없음.")
        facts = sec_filing_client.fetch_disclosures(
            cik, pit_cutoff=inner.pit_cutoff, limit=20,
            sector=sector, industry=industry, market_cap_usd=market_cap_usd,
            # 8-K/6-K 는 인덱스 페이지가 신고한 문서 유형 EX-99.x(보도자료·실적 발표 등) 첨부를
            # 최대 2건 함께 읽는다(``sec_filing_index.exhibit_urls`` — 공시 해석과 같은 규칙).
            # 불변 문서라 영구 캐시(sec_document_cache)가 재분석의 재요청을 없앤다.
        )
        members = tuple(fact.source_revision for fact in facts)
        revision = "sec_disclosures_manifest_" + hashlib.sha256(
            f"{inner.symbol}|{'|'.join(members)}".encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="sec_submissions+filing_documents", section="disclosures", revision=revision,
                member_revisions=members, as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE, coverage=1.0,
                blank_reason=_sec_disclosure_blank(facts),
            ),
            payload=facts,
        )

    def news_loader(inner: CompanyAnalysisRequest):
        end = cutoff_et.date()
        start = end - timedelta(days=_FINNHUB_NEWS_LOOKBACK_DAYS)
        items = finnhub_client.fetch_company_news(
            inner.symbol, from_date=start.isoformat(), to_date=end.isoformat(),
        )
        return build_finnhub_news_load(inner, items=tuple(items))

    def consensus_loader(inner: CompanyAnalysisRequest):
        trends = finnhub_client.fetch_recommendation_trends(inner.symbol)
        end = cutoff_et.date()
        start = end - timedelta(days=_FINNHUB_CONSENSUS_LOOKBACK_DAYS)
        return build_finnhub_consensus_load(
            inner, trends=tuple(trends),
            window_start=start.isoformat(), window_end=end.isoformat(),
        )

    def upcoming_earnings_loader(inner: CompanyAnalysisRequest):
        observation_lag = (
            now.astimezone(cutoff.tzinfo) - cutoff
        ).total_seconds()
        if observation_lag < 0 or observation_lag > 300:
            raise SectionUnavailable(
                "Finnhub 실적 캘린더는 현재 스냅샷만 제공하므로 historical/future PIT에 "
                "현재 응답을 과거 관측값처럼 붙이지 않음."
            )
        start = cutoff_et.date()
        end = start + timedelta(days=120)
        rows = finnhub_client.fetch_earnings_calendar(
            from_date=start.isoformat(), to_date=end.isoformat(),
            symbol=inner.symbol, limit=40, raise_on_error=True,
        )
        matches = sorted(
            (
                row for row in rows
                if str(row.get("symbol") or "").strip().upper() == inner.symbol
                and _earnings_event_is_upcoming(row, cutoff_et=cutoff_et)
                and str(row.get("date") or "") <= end.isoformat()
            ),
            key=lambda row: str(row.get("date") or ""),
        )
        if not matches:
            raise SectionUnavailable(
                f"Finnhub 무료 실적 캘린더 {start.isoformat()}~{end.isoformat()}에 "
                f"{inner.symbol} 예정 행이 없음."
            )
        row = matches[0]
        hour = str(row.get("hour") or "").strip().lower() or None
        if hour not in {None, "bmo", "amc", "dmh"}:
            hour = None
        eps_estimate = _number_or_none(row.get("eps_estimate"))
        revenue_estimate = _number_or_none(row.get("revenue_estimate"))
        revision = "finnhub_earnings_" + hashlib.sha256(
            (
                f"{inner.symbol}|{row.get('date')}|{hour}|{eps_estimate}|"
                f"{revenue_estimate}|{inner.pit_cutoff}"
            ).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="finnhub_earnings_calendar", section="earnings_event",
                revision=revision, member_revisions=(revision,),
                as_of=inner.pit_cutoff, health=EvidenceHealth.LIVE, coverage=1.0,
            ),
            payload=UpcomingEarningsEvent(
                event_date=str(row["date"]), hour=hour,
                eps_estimate=eps_estimate, revenue_estimate=revenue_estimate,
                observed_at=inner.pit_cutoff, source_revision=revision,
            ),
        )

    def us_research_loader(inner: CompanyAnalysisRequest):
        """Collect seven independent free-source components into one revision-pinned snapshot."""
        components: list[UsResearchComponent] = []

        def collect(key: str, loader) -> None:
            try:
                component = loader()
                if not isinstance(component, UsResearchComponent) or component.key != key:
                    raise ValueError(f"{key} component contract mismatch")
            except (FileNotFoundError, SectionUnavailable) as exc:
                component = unavailable_component(key, str(exc))
            except Exception as exc:
                logger.warning("US research component %s failed: %r", key, exc)
                component = unavailable_component(
                    key, f"{key} provider failed ({type(exc).__name__})", broken=True,
                )
            components.append(component)

        def capital_quality():
            if sec_client is None:
                raise SectionUnavailable("SEC EDGAR client가 이 실행에 미주입되었습니다.")
            cik = sec_client.cik_for(inner.symbol)
            if cik is None:
                raise SectionUnavailable(f"SEC 티커→CIK 맵에 {inner.symbol} 없음.")
            current_facts = _sec_facts() or sec_client.fetch_companyfacts(cik)
            if current_facts is None:
                raise SectionUnavailable("SEC companyfacts 응답이 없습니다.")
            facts = filter_companyfacts_pit(current_facts, inner.pit_cutoff)
            periods = normalize_sec_financials(facts)
            if not periods:
                raise SectionUnavailable("PIT 이전 정규화 재무 기간이 없습니다.")
            return build_capital_quality_component(facts, periods, observed_at=inner.pit_cutoff)

        def equity_supply():
            if sec_client is None or sec_submissions_client is None:
                raise SectionUnavailable("SEC submissions/CIK client가 미주입되었습니다.")
            cik = sec_client.cik_for(inner.symbol)
            if cik is None:
                raise SectionUnavailable(f"SEC 티커→CIK 맵에 {inner.symbol} 없음.")
            return build_equity_supply_component(
                sec_submissions_client, cik=cik, pit_cutoff=inner.pit_cutoff,
                fetch_bytes=fetch_sec_document,
            )

        def segment_facts():
            if sec_client is None or sec_submissions_client is None:
                raise SectionUnavailable("SEC submissions/CIK client가 미주입되었습니다.")
            cik = sec_client.cik_for(inner.symbol)
            if cik is None:
                raise SectionUnavailable(f"SEC 티커→CIK 맵에 {inner.symbol} 없음.")
            return build_segment_component(
                sec_submissions_client, cik=cik, pit_cutoff=inner.pit_cutoff,
                fetch_bytes=fetch_sec_document,
            )

        def earnings_history():
            if finnhub_client is None:
                raise SectionUnavailable("FINNHUB_API_KEY가 없어 과거 실적 캘린더를 조회하지 않습니다.")
            lag = (now.astimezone(cutoff.tzinfo) - cutoff).total_seconds()
            if lag < 0 or lag > 300:
                raise SectionUnavailable("현재 Finnhub 응답을 historical/future PIT에 소급하지 않습니다.")
            end = cutoff_et.date() - timedelta(days=1)
            start = end - timedelta(days=550)
            # 실적 이력 조회는 일봉과 무관하다 — 시세(KIS 페이징)를 기다리는 동안 받아 두고, 판정
            # 순서(일봉 없음이 먼저)와 결과(값·예외)는 그대로 쓴다.
            history = start_in_background(lambda: finnhub_client.fetch_earnings_history(
                symbol=inner.symbol, from_date=start.isoformat(), to_date=end.isoformat(),
                limit=12, raise_on_error=True,
            ))
            market = load_market(inner)
            if market.chart_series is None:
                raise SectionUnavailable("실적 후 반응을 계산할 pin 일봉이 없습니다.")
            rows = history()
            return build_earnings_history_component(
                rows, chart_series=market.chart_series, observed_at=inner.pit_cutoff,
            )

        def ftd():
            if sec_ftd_client is None:
                raise SectionUnavailable("SEC FTD 로컬 세대가 이 실행에 미주입되었습니다.")
            return sec_ftd_client.fetch_component(inner.symbol, pit_cutoff=inner.pit_cutoff)

        def sector_data():
            if official_sector_client is None:
                raise SectionUnavailable("미국 섹터 공식 API client가 미주입되었습니다.")
            lag = (now.astimezone(cutoff.tzinfo) - cutoff).total_seconds()
            if lag < 0 or lag > 300:
                raise SectionUnavailable(
                    "현재 섹터 공식 API 응답을 historical/future PIT에 소급하지 않습니다."
                )
            return official_sector_client.fetch_component(
                company_name=company_name or inner.fallback_name,
                sector=sector, industry=industry, pit_cutoff=inner.pit_cutoff,
            )

        def fund_holdings():
            if sec_nport_client is None:
                raise SectionUnavailable("SEC N-PORT 로컬 세대가 이 실행에 미주입되었습니다.")
            holders = _major_holders()
            cusips = {
                row.cusip for row in holders or ()
                if isinstance(row.cusip, str) and row.cusip.strip()
            }
            return sec_nport_client.fetch_component(
                inner.symbol, pit_cutoff=inner.pit_cutoff,
                cusip=(next(iter(cusips)) if len(cusips) == 1 else None),
            )

        component_loaders = (
            ("capital_quality", capital_quality), ("equity_supply", equity_supply),
            ("segment_facts", segment_facts), ("earnings_history", earnings_history),
            ("fails_to_deliver", ftd), ("sector_official", sector_data),
            ("fund_holdings", fund_holdings),
        )
        # 7개 component 는 서로 독립이다(공유 입력은 이미 끝난 재무·지배구조 loader 결과와 잠긴 시세
        # 메모뿐) — 동시에 받고, 결과는 같은 순서로 모은다(실패 판정은 collect 가 그대로 한다).
        outcomes = prefetch_in_order(
            lambda item: item[1](), component_loaders, max_workers=len(component_loaders),
        )
        for (key, _loader), outcome in zip(component_loaders, outcomes, strict=True):
            collect(key, outcome)
        usable = [component for component in components if component.health in {"LIVE", "STALE"}]
        if not usable:
            raise SectionUnavailable("7개 미국 심층 데이터 component가 모두 사용 불가합니다.")
        snapshot = build_us_research_snapshot(components, observed_at=inner.pit_cutoff)
        member_revisions = tuple(dict.fromkeys(
            component.revision for component in usable if component.revision is not None
        ))
        missing = [component.label for component in components if component.health not in {"LIVE", "STALE"}]
        return SectionLoad(
            evidence=SourceEvidence(
                source="sec+finnhub+us_official_research_bundle", section="us_research",
                revision=snapshot.source_revision, member_revisions=member_revisions,
                as_of=inner.pit_cutoff, health=EvidenceHealth.LIVE,
                coverage=len(usable) / len(US_RESEARCH_COMPONENT_KEYS),
                blank_reason=("미사용 component: " + ", ".join(missing) if missing else None),
            ),
            payload=snapshot,
        )

    planned = {
        section: _planned_loader(reason) for section, reason in _PLANNED_SECTIONS
    }
    has_finnhub = finnhub_client is not None
    return produce_company_analysis(
        request,
        store=company_store,
        identity_loader=identity_loader,
        market_loader=load_market,
        derived_metrics_loader=derived_metrics_loader,
        fundamentals_loader=fundamentals_loader,
        business_loader=(
            business_loader
            if sec_filing_client is not None or has_finnhub
            else _planned_loader(_FINNHUB_MISSING["business"])
        ),
        disclosure_loader=(
            disclosure_loader if sec_filing_client is not None else planned["disclosures"]
        ),
        news_loader=(
            news_loader if has_finnhub else _planned_loader(_FINNHUB_MISSING["news"])
        ),
        supply_loader=planned["ownership"],
        short_loader=short_loader if finra_client is not None else planned["short"],
        consensus_loader=(
            consensus_loader if has_finnhub else _planned_loader(_FINNHUB_MISSING["consensus"])
        ),
        investor_flow_loader=planned["investor_flow"],
        short_flow_loader=(
            short_flow_loader if finra_client is not None else planned["short_flow"]
        ),
        governance_loader=(
            governance_loader
            if form4_client is not None or schedule13_client is not None
            else planned["governance"]
        ),
        credit_balance_loader=planned["credit_balance"],
        institutional_ownership_loader=(
            institutional_ownership_loader
            if sec13f_client is not None else None
        ),
        upcoming_earnings_loader=(
            upcoming_earnings_loader
            if has_finnhub else _planned_loader(_FINNHUB_MISSING["earnings_event"])
        ),
        us_research_loader=(
            us_research_loader
            if any((
                sec_client, sec_submissions_client, finnhub_client, sec_ftd_client,
                sec_nport_client, official_sector_client,
            ))
            else None
        ),
        # 벤치마크(베타·잔차변동성) = 호출부가 넘긴 **미장** 지수 일봉 캐시
        # (``stockbot.markets.us.us_index_history`` · SPY). 국장 캐시를 붙이면 미국 종목을 한국
        # 지수에 회귀시킨 값이 되어 근사가 아니라 오염이므로, 시장이 섞이지 않게 호출부가 시장별
        # 벤치마크를 고른다(``scripts/analyze_stock._benchmark_for_symbol``). 미주입이면 그대로
        # None → 6필드가 정직하게 빈다.
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
        valuation_builder=_valuation_builder,
        # 구획 loader 는 서로 다른 원천(KIS·SEC·Finnhub·FINRA·로컬 세대)을 부르므로 동시에 돈다.
        # 다른 loader 가 남긴 값을 읽는 곳은 그 값만 기다린다: companyfacts(재무 loader →
        # sec_cache)는 facts_settled, 13D/G 보유자(지배구조 loader → governance_cache)는
        # holders_settled, 시세 메모는 load_market 의 잠금. 각 loader 의 원천 조회는 곧바로 시작한다.
        concurrent_sections=concurrent_sections,
    )


__all__ = ["produce_us_company_analysis"]
