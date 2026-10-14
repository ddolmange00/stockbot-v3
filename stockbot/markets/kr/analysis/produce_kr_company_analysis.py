"""One-shot KR CompanyAnalysis producer over official DART and account-less KIS quotes."""
from __future__ import annotations

import hashlib
import logging
import math
import re
import threading
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import replace
from datetime import date, datetime, timedelta
from datetime import time as dt_time
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.analysis.build_chart_series import (
    build_chart_series,
    build_intraday_chart_series,
)
from stockbot.analysis.build_company_analysis import compute_drawdown_from_high
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.analysis.daily_history_reuse import extend_with_stored_daily
from stockbot.analysis.daily_history_reuse import stored_series_or_none as _stored_series
from stockbot.analysis.news_analysis_loaders import build_naver_news_load
from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    MarketLoader,
    SectionLoad,
    SectionNoData,
    SectionUnavailable,
    produce_company_analysis,
)
from stockbot.market_data.bar_integrity import (
    daily_series_integrity,
    expected_sessions_between,
    intraday_series_integrity,
)
from stockbot.markets.kr.analysis.dart_analysis_loaders import (
    build_dart_business_load,
    build_dart_disclosures_load,
    build_dart_fundamentals_load,
    build_dart_identity_load,
)
from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day, warm_kr_calendar
from stockbot.markets.kr.feed.kis_daily_minute_records import (
    DAILY_MINUTE_CHART_PATH,
    build_daily_minute_chart_params,
    fetch_daily_minute_history,
    resample_minute_bars,
)
from stockbot.markets.kr.feed.kis_daily_records import (
    DAILY_CHART_PATH,
    build_daily_chart_params,
    fetch_daily_history,
)
from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
from stockbot.markets.kr.feed.lake_minute_sessions import read_lake_minute_session
from stockbot.markets.kr.sources.dart_business_report import (
    load_business_document_cached,
    load_latest_business_report_receipt_cached,
)
from stockbot.markets.kr.sources.dart_client import load_disclosure_list_cached
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    DartCompanyProfile,
    DartFinancialReport,
    load_company_profile_cached,
    load_full_financial_report_cached,
)
from stockbot.markets.kr.sources.dart_governance_events import (
    DEFAULT_GOVERNANCE_LOOKBACK_DAYS,
    load_governance_events,
)
from stockbot.markets.kr.sources.dart_structured_risk import load_dart_structured_risk
from stockbot.markets.kr.sources.fnspace_consensus import (
    FetchFn as FnSpaceFetchFn,
)
from stockbot.markets.kr.sources.fnspace_consensus import (
    fetch_fnspace_consensus,
)
from stockbot.markets.kr.sources.investor_flows_dataset import SOURCE as INVESTOR_FLOW_SOURCE
from stockbot.markets.kr.sources.investor_flows_dataset import (
    read_series_window as read_investor_flow_window,
)
from stockbot.markets.kr.sources.investor_flows_dataset import (
    series_rows as investor_flow_series_rows,
)
from stockbot.markets.kr.sources.kis_research_axes import (
    CREDIT_BALANCE_TR_ID,
    LOAN_TRANS_TR_ID,
    fetch_consensus_opinions,
    fetch_credit_balances,
    fetch_loan_balances,
    fetch_short_sale_rows,
)
from stockbot.markets.kr.sources.kis_sector_master import (
    KisSectorRow,
    KisSectorTaxonomy,
    KisValueSnapshot,
)
from stockbot.markets.kr.sources.kis_supply_short_providers import SHORT_SALE_TR_ID
from stockbot.markets.kr.sources.naver_news import FetchFn, fetch_naver_news
from stockbot.shared.contracts.bar_integrity import price_basis_of
from stockbot.shared.contracts.chart_series import ChartSeries, ChartSeriesContractError
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysis,
    ConsensusSnapshot,
    CreditBalanceSeries,
    DerivedMetrics,
    GovernanceEvents,
    InvestorFlowSeries,
    MarketCapStanding,
    MarketSnapshot,
    PreferredSpread,
    ShortFlowSeries,
    ShortInterestSnapshot,
    SupplySnapshot,
    build_consensus_snapshot,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.paths import display_extended_chart_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.concurrent_fetch import start_in_background
from stockbot.strategies.ranking.sector_peers import (
    SectorPeerStanding,
    build_sector_peer_standing,
)
from stockbot.strategies.signals.flow_signals.short_interest import compute_short_signal

logger = logging.getLogger(__name__)

_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_HTS_AVLS_KRW_UNIT = 100_000_000.0
_KST = ZoneInfo("Asia/Seoul")

# 일봉 이력 깊이 — 대표님 지시(2026-08-01): "일봉으로 보여줄거면 기간 더 늘려야 신뢰성이 있다".
# 750 거래일 ≈ 3년 = 주봉 약 150개·월봉 약 36개의 리샘플 원료이자 장기 지지·저항/매물대의 관측창.
# KIS 는 1콜 100행 캡이므로(2026-08-02 실측) 750봉 = 8콜. 온디맨드 분석 경로 전용이며 스캔
# 경로(다종목 루프)는 이 깊이를 쓰지 않는다.
_DAILY_TARGET_BARS = 750
# 750 거래일을 덮는 달력 여유(주말·공휴일 포함 — 750×7/5 ≈ 1050일 + 휴장 버퍼).
_DAILY_LOOKBACK_DAYS = 1500
# 100행/콜 → 750봉에 8콜. 부분 페이지·경계 손실 여유로 10.
_DAILY_MAX_PAGES = 10
# 이 분석의 일봉 시리즈 원천 표기 — 저장본 재사용은 이 원천의 저장본만 잇는다.
_DAILY_SOURCE = "kis_daily_history"
#: 종목 분석 일별 수급의 세션 수(지금까지의 KIS 1콜 30행과 같다).
_INVESTOR_FLOW_SESSIONS = 30

# 리포트 심화 3축 조회 창(온디맨드 분석 전용 — 스캔 경로는 이 loader 를 쓰지 않는다).
# 컨센서스: 1년. 증권사 목표주가는 분기~반기 주기로 갱신돼 1년이면 대부분의 커버리지 증권사가
# 최소 1건씩 들어온다(005930 실측 1년 = 100행 상한 도달 — 상한 도달은 계약이 정직 표기).
_CONSENSUS_LOOKBACK_DAYS = 365
# 공매도·대차: 120 거래일 ≈ 6개월. 대차잔고 추세와 공매도 급증/커버 구간을 함께 보는 창이고,
# 두 TR 모두 1콜 100행 상한이라 달력 180일이 상한 근처에서 멈춘다(추가 페이징 없이 1콜).
_SHORT_FLOW_LOOKBACK_DAYS = 180
# 공매도 **순보유잔고** 섹션의 신선도 한계(캘린더일). 정상 지연 = T+2 공표 + 사람 손 수집 하루,
# 즉 최대 3 거래일이고 주말을 끼면 5 캘린더일이다. 스캔 게이트
# (`scan_orchestration._build_short_balance_provider_or_none`, 3 거래일)와 같은 선을 캘린더일로
# 옮긴 값이다 — 단위가 달라 상수를 공유하지 않고 여기서 사유와 함께 소유한다.
_SHORT_BALANCE_MAX_FRESH_DAYS = 5
# 지배구조·자본거래 결정공시 창(자사주·CB·BW·유증). 3년 = 리픽싱 조항이 붙은 CB 의 통상 만기
# (3~5년) 안쪽 발행을 잡는 최소 창이다 — 미상환 CB 는 지금도 희석 압력이라 최근 1년만 보면
# 놓친다. 내부자·5% 축은 API 가 기간 파라미터를 받지 않아 이 창과 무관하게 최신 N건이다.
_GOVERNANCE_LOOKBACK_DAYS = DEFAULT_GOVERNANCE_LOOKBACK_DAYS  # 스캔 거버넌스 레인(S12-e)과 같은 조회창 = 캐시 공유
# 최신 감사의견 상태는 90일 공시창보다 오래 지속된다. 최근 정기보고서를 찾기 위한 장기 목록은
# 종목당 한 번만 받고, 표제/이벤트 표시창은 기존 90일을 유지한다.
_DISCLOSURE_STATE_LOOKBACK_DAYS = 450

# 장중 1·5·15분봉(RD-8.8 → DK-2⑤): KIS 일자지정 1분봉(``TrIds.daily_minute_chart``)을 받아
# 세 시간축을 로컬 합성한다. 당일분봉 TR 은 최근 세션만 주므로 과거 심도는 이 경로가 유일하다.
#
# **콜 예산 계약**(분석 1건 · KIS rate-limit 은 앱키 단위 프로세스 전역이라 상한을 상수로 못박는다):
#
#     (갱신 _INTRADAY_REFRESH_SESSIONS + 백필 _INTRADAY_BACKFILL_SESSIONS) × _INTRADAY_PAGES_PER_DATE
#     = (2 + 3) × 5 = **최대 25콜/분석** (실측 4페이지/세션이므로 통상 20콜)
#
# 구 구현은 매 분석이 최근 5세션을 **전량** 재조회해 같은 20콜을 쓰면서도 심도가 5세션에 갇혔다.
# 이제 이미 저장된 세션은 다시 받지 않으므로(``_plan_intraday_fetch``) 같은 예산으로 분석을
# 반복할수록 심도가 목표까지 쌓인다(5세션 → 20세션까지 6회). 예산은 계약 테스트로 고정한다.
# 2026-09-28: 고른 세션 중 lake(분봉 백필)가 완결 세션으로 가진 날은 lake 에서 읽고(0콜), 저장본이
# 종가 봉까지 담은 세션은 갱신 창에서도 다시 받지 않는다 — 재분석의 통상 KIS 분봉 콜 = 당일 진행
# 세션 4콜(장 마감 뒤·휴장이면 0).
_INTRADAY_REFRESH_SESSIONS = 2   # 최신 2세션은 마감까지 받지 않았으면 재조회 — 당일은 진행 중이고,
                                 # 장중에 돌린 분석이 남긴 전일 세션은 장 마감까지의 봉이 빠져 있다.
_INTRADAY_BACKFILL_SESSIONS = 3  # 한 분석이 새로 메우는 과거 결측 세션 수(예산의 나머지).
# 하루 ≈ 382행 / 120행 = 3.2 → 4콜. 경계 여유 1.
_INTRADAY_PAGES_PER_DATE = 5

# (라벨, 분, 보관 세션 수). 보관 세션 = 그 시간축의 시리즈가 들고 있는 거래일 수 = 파일 크기 상한.
# 심도를 시간축마다 다르게 주는 이유는 **디스크**다. 2026-08-17 실측(000660): 봉당 180B ·
# 5세션 기준 1m 1,905봉 332KB · 5m 385봉 67KB · 15m 135봉 24KB. 분석 1건은 latest + 불변
# revision 사본 2벌을 쓰는데 chart_series revision 은 retention 대상이 아니다(실측 by_id 341MB).
# 그래서 다주(多週) 장중 구조를 읽는 15분봉에 심도를 몰아주고(20세션 ≈ 96KB), 5분봉은 2주
# (10세션 ≈ 134KB), 1분봉은 현행 5세션을 유지한다 → 분석당 영속 바이트 423KB→560KB(+32%).
# 세 축 모두 같은 1분 원천에서 합성되므로 심도가 늘어도 공급자 콜은 늘지 않는다.
_INTRADAY_INTERVAL = "15m"
_INTRADAY_INTERVALS: tuple[tuple[str, int, int], ...] = (
    ("1m", 1, 5), ("5m", 5, 10), ("15m", 15, 20),
)
# 조회 대상 거래일 창 = 가장 깊은 시간축의 보관 세션 수.
_INTRADAY_TARGET_SESSIONS = max(sessions for _label, _minutes, sessions in _INTRADAY_INTERVALS)
_NXT_PAGES_PER_DATE = 4
_NXT_OPEN = dt_time(8, 0)
_NXT_MORNING_CLOSE, _NXT_AFTER_OPEN = dt_time(8, 50), dt_time(15, 40)

# 우선주 종목명 규칙: 보통주명 + (숫자)우(B/C). 실측 예 — 삼성전자→삼성전자우 · 현대차→현대차2우B ·
# 한화→한화3우B. 코드 규칙은 앞 5자리 공유(005930/005935 · 000880/00088K)라 이름과 코드 두 축을
# 모두 맞춘 종목만 우선주로 인정한다(이름만 맞는 동명이인 오탐 차단).
_PREFERRED_NAME_SUFFIX = re.compile(r"\d*우[A-Z]?")


def preferred_issuer_code(rows: Mapping[str, KisSectorRow], symbol: str) -> str | None:
    """우선주면 그 발행사 보통주 코드, 아니면 None — 위 이름·코드 두 축 규칙의 역방향(우선주 → 보통주)."""
    row = rows.get(symbol)
    if row is None or not row.name:
        return None
    for code, base in rows.items():
        if (
            code != symbol
            and code[:5] == symbol[:5]
            and base.name
            and re.fullmatch(f"{re.escape(base.name)}{_PREFERRED_NAME_SUFFIX.pattern}", row.name)
        ):
            return code
    return None


class PreferredShareNotAnalyzed(LookupError):
    """우선주인데 발행사 공시로 이을 수 없다. OpenDART 상장사 매핑은 보통주 코드만 갖고(2026-10-06 실측 —
    002790 있음 · 002795 없음), 대표님 결정(2026-10-06)대로 우선주는 KRX 상장 이력의 ISIN 발행체로 이은 발행사
    공시로 분석한다(``scripts/analyze_stock.py`` ``_listed_issuer``). 이 예외는 그 연결이 없거나(종목명 규칙으로만
    짐작한 발행사) 발행사의 고유번호가 매핑에 없을 때다. 메시지는 종목 코드만 담는다(job detail 로 그대로 나간다)."""

    def __init__(self, symbol: str, issuer: str) -> None:
        self.symbol = symbol
        self.issuer = issuer
        super().__init__(
            f"우선주 {symbol}: 발행사 보통주 {issuer} 의 공시로 잇지 못함 — "
            "KRX 상장 이력 발행체 연결 또는 OpenDART 고유번호 없음"
        )

# 동종 시총 순위를 만들 소스가 아예 주입되지 않은 경우의 사유(후보 pin 재분석·구 호출부).
_RANK_NO_SOURCE = (
    "섹터 내 시총 순위 미산출 — 밸류/업종 마스터 스냅샷이 이 실행에 주입되지 않았습니다."
)

# 분기 재무 수집 깊이(SC-4). 4기 → 8기로 넓힌 이유 둘: ①QoQ 가속을 보려면 최소 2년치 분기가
# 필요하다(4기는 QoQ 3점뿐이라 계절성과 추세를 구분할 수 없다) ②현금흐름 3개월 차분은 같은
# 사업연도의 형제 분기(1Q→반기→3Q)가 모두 있어야 성립한다. 비용은 사실상 1회다 — DART 재무
# 캐시는 (법인·연도·보고서코드·연결구분) 요청키로 **영구** 캐시라(load_full_financial_report_cached)
# 과거 분기는 처음 한 번만 받고 이후 분석은 디스크에서 읽는다.
_QUARTERLY_REPORT_TARGET = 8
_QUARTERLY_REPORT_YEARS = 3


def _positive_number(value: object, field: str) -> float:
    try:
        number = float(value)
    except (TypeError, ValueError) as exc:
        raise RuntimeError(f"KIS {field} is not numeric") from exc
    if not math.isfinite(number) or number <= 0:
        raise RuntimeError(f"KIS {field} is not positive")
    return number


def _optional_positive_number(value: object) -> float | None:
    try:
        number = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) and number > 0 else None


def _flow_net_value(groups: Mapping[str, Any], group: str) -> float | None:
    """investor_flows 칸 한 군의 순매수 금액(원). 빈 칸·비유한 = 모름(None) — 0 으로 접지 않는다."""
    value = (groups.get(group) or {}).get("net_value")
    if value is None or isinstance(value, bool):
        return None
    number = float(value)
    return number if math.isfinite(number) else None


def _covered_intraday_sessions(history: Iterable[Sequence[MinuteBar]]) -> set[str]:
    """승계 가능한 이력이 이미 담고 있는 거래일(``YYYYMMDD``).

    시간축들의 **합집합**을 쓴다. 1분봉은 보관 세션이 더 짧아(``_INTRADAY_INTERVALS``) 과거
    세션이 먼저 잘려나가므로, 1분봉만 기준으로 삼으면 이미 받아 둔 세션을 매 분석 다시 받는다
    (예산 낭비 + 깊은 백필이 영원히 밀린다).
    """
    covered: set[str] = set()
    for bars in history:
        covered.update(bar.timestamp.strftime("%Y%m%d") for bar in bars)
    return covered


# 종가 단일가 봉의 시작 라벨. 1분봉 15:30 · 5분/15분 리샘플도 15:30 버킷에 단독으로 남는다
# (``resample_minute_bars``) — 그래서 어느 시간축이든 이 라벨의 봉이 있으면 그 세션은 끝까지 받은 것이다.
_CLOSING_AUCTION_LABEL = dt_time(15, 30)


def _complete_intraday_sessions(history: Iterable[Sequence[MinuteBar]]) -> set[str]:
    """승계 이력 중 **장 마감까지** 받은 거래일(``YYYYMMDD``) — 종가 단일가(15:30) 봉이 있는 세션.

    분봉은 봉 시작 라벨이고 완료 구간만 저장되므로(PIT 커토프 기준) 15:30 봉이 있다는 것은 그
    세션이 끝난 뒤 받았다는 뜻이다. 그런 세션은 다시 받아도 같은 봉이라 갱신 대상이 아니다.
    종가 단일가 체결이 없던 세션(거래 없는 종목)이나 마감 시각이 다른 날(수능일 16:30 마감)은
    여기서 빠져 전처럼 갱신 창 안에서 다시 받는다 — 판정이 모자라면 한 번 더 받을 뿐이다.
    """
    complete: set[str] = set()
    for bars in history:
        complete.update(
            bar.timestamp.strftime("%Y%m%d")
            for bar in bars
            if bar.timestamp.astimezone(_KST).time() == _CLOSING_AUCTION_LABEL
        )
    return complete


def _matches_daily_price_basis(
    stored: Sequence[MinuteBar], daily_close: dict[str, float], *, tolerance: float = 0.05
) -> bool:
    """저장된 장중 이력이 **지금의 일봉과 같은 가격 기준**인가(액면분할·병합·무상증자 감지).

    분봉은 원주가로 저장되고(``adjusted=False``) 일봉은 KIS 수정주가라(DK-2②), 보관 창 안에서
    주식수 변경 사건이 일어나면 **사건 이전** 세션의 분봉만 옛 기준으로 남는다. 구 구현은 매
    분석이 창 전체를 재조회해 저절로 새 기준으로 갈아탔는데, 이력을 승계하는 순간 그 자기치유가
    사라진다 — 이 검사가 그 자리를 대신한다(§3-J: 병합이 만든 새 결합을 그 자리에서 막는다).

    가장 오래된 저장 세션 하나만 본다 — 사건 이전 세션은 전부 어긋나므로 그중 가장 오래된
    것이 반드시 걸린다. 그 세션 마지막 봉의 종가(정상 세션이면 15:30 종가단일가 = 그날 종가)를
    같은 날 일봉 종가와 비교한다: 사건이 없으면 같은 체결가라 오차가 사실상 0, 2:1 분할이면
    50%, 20% 무상증자면 16.7% 어긋난다. 5% 임계가 그 사이를 가른다.

    판정 근거가 없으면(그날 일봉 부재·종가 비양수) **참**으로 둔다 — 근거 없이 이력을 버리지 않는다.
    """
    if not stored:
        return True
    oldest_date = min(bar.timestamp.date() for bar in stored)
    session = [bar for bar in stored if bar.timestamp.date() == oldest_date]
    reference = daily_close.get(oldest_date.strftime("%Y%m%d"))
    if reference is None or reference <= 0:
        return True
    last_close = max(session, key=lambda bar: bar.timestamp).close
    return abs(last_close - reference) / reference <= tolerance


def _plan_intraday_fetch(
    session_dates: Sequence[str], covered: set[str], complete: set[str] | frozenset[str] = frozenset(),
) -> list[str]:
    """이번 분석이 조회할 거래일(최신순) — 콜 예산 계약의 집행 지점.

    * 최신 ``_INTRADAY_REFRESH_SESSIONS`` 세션은 저장본이 그 세션을 **장 마감까지** 담고 있지
      않으면(``complete`` 밖) 다시 받는다 — 당일은 진행 중이고, 장중에 돌린 분석이 남긴 전일
      세션은 마감까지의 봉이 빠져 있다. 마감까지 받은 세션은 다시 받아도 같은 봉이다.
    * 그 아래로는 저장본에 **없는** 세션만 최신순으로 최대 ``_INTRADAY_BACKFILL_SESSIONS`` 개.

    남는 한계(정직 표기): 세션이 한 번 저장되면 그 뒤로는 "받은 것"으로 본다. 장중 실행분이
    남긴 부분 세션은 다음 날 갱신 창(위 2세션) 안에서 완성되지만, 이틀 이상 분석이 없으면
    부분인 채로 남는다(봉이 사라지지는 않는다 — 깊이만 덜 찬다).
    """
    newest_first = sorted({str(value).strip() for value in session_dates}, reverse=True)
    refresh = [
        date for date in newest_first[:_INTRADAY_REFRESH_SESSIONS] if date not in complete
    ]
    backfill = [
        date for date in newest_first[_INTRADAY_REFRESH_SESSIONS:] if date not in covered
    ]
    return refresh + backfill[:_INTRADAY_BACKFILL_SESSIONS]


def _stored_intraday_bars(series: ChartSeries | None) -> list[MinuteBar]:
    """저장된 장중 시리즈를 다시 봉 객체로 — 이번에 받지 않은 과거 세션의 보존 입력.

    라벨(``YYYY-MM-DD HH:MM``)은 시리즈의 ``timezone`` 이 소유하는 거래소 로컬 시각이라
    그 tz 로 되읽는다(KRX 는 DST 가 없어 라벨→시각→라벨 왕복이 항등). 라벨/타임존이
    읽히지 않으면 병합 입력을 비우고 이번 조회분만 쓴다(조용히 시각을 지어내지 않는다).
    """
    if series is None:
        return []
    try:
        # ZoneInfo: 미등록 키=ZoneInfoNotFoundError(KeyError) · 형식 위반=ValueError · tzdata I/O=OSError.
        tz = ZoneInfo(series.timezone)
    except (KeyError, ValueError, OSError):
        logger.warning(
            "stored intraday series %s %s has unusable timezone %r; merging without history",
            series.symbol, series.interval, series.timezone,
        )
        return []
    bars: list[MinuteBar] = []
    for bar in series.bars:
        try:
            stamp = datetime.strptime(bar.date, "%Y-%m-%d %H:%M").replace(tzinfo=tz)
        except ValueError:
            continue  # 일봉 라벨이 장중 슬롯에 들어온 경우 — 계약상 불가하지만 지어내지 않는다
        bars.append(MinuteBar(
            timestamp=stamp, open=bar.open, high=bar.high, low=bar.low,
            close=bar.close, volume=bar.volume,
        ))
    return bars


def _merge_intraday_bars(
    stored: Sequence[MinuteBar],
    fetched: Sequence[MinuteBar],
    *,
    keep_sessions: int,
    is_open_day: Callable[[str], bool | None] | None = None,
) -> list[MinuteBar]:
    """저장본 + 이번 조회분 → 시간순 병합 후 최근 ``keep_sessions`` **거래일** 창만 남긴다.

    같은 시각은 **이번 조회분이 이긴다** — 부분 세션을 다시 받아 완성하는 것이 재조회의
    목적이라 옛 봉이 새 봉을 이기면 갱신 자체가 무의미해진다. 보관 세션 트림은 파일 크기
    상한(시간축별 계약)이자 latest 포인터가 무한히 커지지 않게 하는 지점이다.

    **W3-T3 정정**: 구 구현은 "봉이 있는 날짜" 상위 N 개를 남겼다. 그래서 한 세션이 통째로
    결손되면 창이 조용히 **더 과거로 늘어나** 결번이 메워진 것처럼 보였다(결번 계량의 분모가
    관측에 따라 움직이는 자기참조). 캘린더를 주면 최신 관측일 기준 최근 N **거래일** 집합으로
    자르므로 결손 세션은 결손인 채 창 안에 남아 ``gap_count`` 에 잡힌다. 캘린더가 없거나
    판정을 모르면 구 동작(관측 날짜 기준)으로 폴백한다 — 트림은 안전 불변식이 아니라 크기
    상한이라 여기서 fail-loud 할 이유가 없다.
    """
    if keep_sessions < 1:
        raise ValueError(f"keep_sessions must be >= 1, got {keep_sessions}")
    merged = {bar.timestamp: bar for bar in stored}
    merged.update({bar.timestamp: bar for bar in fetched})
    if not merged:
        return []
    observed = sorted({stamp.date() for stamp in merged}, reverse=True)
    keep: set[date] = set()
    if is_open_day is not None:
        cursor = observed[0]
        while len(keep) < keep_sessions:
            verdict = is_open_day(cursor.strftime("%Y%m%d"))
            if verdict is None:
                keep = set()  # 캘린더가 모르는 구간 — 관측 기준 폴백
                break
            if verdict:
                keep.add(cursor)
            cursor -= timedelta(days=1)
    if not keep:
        keep = set(observed[:keep_sessions])
    return [merged[stamp] for stamp in sorted(merged) if stamp.date() in keep]


def _accountless(client: Any) -> None:
    config = getattr(client, "config", None)
    if config is None or any(
        hasattr(config, field)
        for field in ("account_no", "account_pd", "enable_trading", "confirm_live")
    ):
        raise RuntimeError("KR company analysis requires an account-less quote-only client")


def produce_kr_company_analysis(
    request: CompanyAnalysisRequest,
    *,
    company_store: CompanyAnalysisStore,
    chart_store: ChartSeriesStore,
    quote_client: Any,
    dart_get_json: Callable[[str, dict[str, str]], dict],
    dart_get_bytes: Callable[[str, dict[str, str]], bytes] | None = None,
    dart_api_key: str,
    corp_code: str,
    cache_dir: str | Path,
    now: datetime,
    disclosure_lookback_days: int = 90,
    market_loader: MarketLoader | None = None,
    naver_client_id: str | None = None,
    naver_client_secret: str | None = None,
    naver_fetch_fn: FetchFn | None = None,
    fnspace_api_key: str | None = None,
    fnspace_fetch_fn: FnSpaceFetchFn | None = None,
    sector_taxonomy: KisSectorTaxonomy | None = None,
    # SC-4: 동종(중분류) 시총 순위의 모집단. 이미 디스크에 있는 밸류 마스터 스냅샷을 그대로
    # 받는다(추가 조회 0콜). 없으면 순위만 사유와 함께 비고 나머지 파생 지표는 그대로 산출된다.
    value_snapshot: KisValueSnapshot | None = None,
    pinned_market_cap: tuple[float, str] | None = None,
    pinned_supply: SupplySnapshot | None = None,
    short_provider: Any | None = None,
    benchmark_label: str | None = None,
    benchmark_closes: dict[str, float] | None = None,
    concurrent_sections: bool = True,
    # 과거 세션 1분봉을 KIS 대신 읽을 canonical lake 루트(``bars/market=KR/tf=M1``). None = 전부 KIS.
    lake_root: str | Path | None = None,
    # 일별 투자자 수급은 같은 lake 의 ``investor_flows`` 에서 읽는다(DAT-29 ②). 시험이 창 함수를 바꿔 끼운다
    # (None = 설치된 ``stockcore.investor_flows_window``).
    investor_flows_window_fn: Callable[..., dict] | None = None,
) -> CompanyAnalysis:
    """Produce and atomically store one partial-failure-isolated KR analysis revision."""
    if request.market != "KR":
        raise ValueError("produce_kr_company_analysis supports KR only")
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include timezone")
    if disclosure_lookback_days < 1:
        raise ValueError("disclosure_lookback_days must be positive")
    if bool(naver_client_id) != bool(naver_client_secret):
        raise ValueError("both Naver News credentials must be configured together")
    if pinned_market_cap is not None:
        pinned_value, pinned_revision = pinned_market_cap
        if (
            isinstance(pinned_value, bool)
            or not isinstance(pinned_value, (int, float))
            or not math.isfinite(pinned_value)
            or pinned_value <= 0
            or not isinstance(pinned_revision, str)
            or not pinned_revision.strip()
        ):
            raise ValueError("pinned market cap requires a positive value and revision")
    if pinned_supply is not None and not isinstance(pinned_supply, SupplySnapshot):
        raise ValueError("pinned_supply must be SupplySnapshot")
    if market_loader is None:
        _accountless(quote_client)
    cache_root = Path(cache_dir)
    now_kst = now.astimezone(_KST)
    cache_date = now_kst.strftime("%Y%m%d")
    cutoff = datetime.fromisoformat(request.pit_cutoff)
    cutoff_kst = cutoff.astimezone(_KST)
    if sector_taxonomy is not None:
        try:
            taxonomy_fetched = datetime.fromisoformat(sector_taxonomy.fetched_at_utc)
        except ValueError as exc:
            raise ValueError("taxonomy fetched_at must be ISO-8601") from exc
        if taxonomy_fetched.tzinfo is None or taxonomy_fetched.utcoffset() is None:
            raise ValueError("taxonomy fetched_at must include timezone")
        if taxonomy_fetched > cutoff:
            raise ValueError("taxonomy fetched_at exceeds analysis PIT")
        if sector_taxonomy.asof > cutoff_kst.strftime("%Y%m%d"):
            raise ValueError("taxonomy asof exceeds analysis PIT")
        if sector_taxonomy.sector_names_fetched_at_utc:
            names_fetched = datetime.fromisoformat(
                sector_taxonomy.sector_names_fetched_at_utc
            )
            if names_fetched.tzinfo is None or names_fetched.utcoffset() is None:
                raise ValueError("taxonomy sector names fetched_at must include timezone")
            if names_fetched > cutoff:
                raise ValueError("taxonomy sector names fetched_at exceeds analysis PIT")
    if market_loader is None and concurrent_sections:
        # 일봉 결번 기대 세션·분봉 병합이 XKRX 캘린더를 쓴다. 첫 구성(~1.2초 CPU)을 KIS 페이징
        # 대기 동안 미리 해 둔다 — 시세 loader 가 일봉을 받은 뒤 그 자리에서 기다리지 않게.
        start_in_background(warm_kr_calendar)
    profile_cache: dict[str, DartCompanyProfile | None] = {}
    kis_market_cache: dict[str, object] = {}
    # 구획 loader 가 동시에 돈다 — 아래 두 메모(회사 개황·KIS 시세)는 신원·뉴스·수급·파생 loader 가
    # 같이 부르므로, 첫 호출만 원천을 부르고 나머지는 그 값(또는 같은 예외)을 기다린다.
    profile_lock = threading.Lock()
    kis_market_lock = threading.Lock()
    # 시세 구획의 첫 단계(현재가·일봉) 메모 — 일봉 마지막 거래일만 필요한 구획이 분봉 처리를 기다리지
    # 않게 따로 둔다(``_daily_stage``).
    daily_stage: dict[str, object] = {}
    daily_stage_lock = threading.Lock()
    # investor_flows 창(완료 세션 30개) 메모 — 수급 분해(investor_flow)와 ownership 1일 스냅샷이
    # 같은 LIVE 창을 한 번 읽어 나눠 쓴다(같은 세션·같은 기준 시각).
    flow_window_cache: dict[str, object] = {}
    flow_window_lock = threading.Lock()

    def company_profile() -> DartCompanyProfile | None:
        with profile_lock:
            if "value" not in profile_cache:
                profile_cache["value"] = load_company_profile_cached(
                    dart_get_json,
                    dart_api_key,
                    corp_code,
                    cache_root / f"company_{corp_code}.json",
                    cache_date,
                )
            return profile_cache["value"]

    def identity_loader(inner: CompanyAnalysisRequest):
        profile = company_profile()
        if profile is None:
            raise SectionNoData("OpenDART 회사 개황 조회 결과 데이터 없음")
        base = build_dart_identity_load(inner, profile=profile, corp_code=corp_code)
        identity = base.payload
        members = [base.evidence.revision or ""]
        sources = ["opendart_company"]
        evidence_as_of = inner.pit_cutoff
        health = EvidenceHealth.LIVE
        blank_reasons: list[str] = []
        row = sector_taxonomy.rows.get(inner.symbol) if sector_taxonomy is not None else None
        if row is not None and row.sector and not row.blank_reason:
            sector_revision = "kis_sector_" + hashlib.sha256(
                (
                    f"{row.code}|{row.market}|{row.sector_code}|{row.sector}|"
                    f"{sector_taxonomy.asof}|{sector_taxonomy.fetched_at_utc}"
                ).encode()
            ).hexdigest()[:24]
            identity = replace(identity, sector=row.sector)
            members.append(sector_revision)
            sources.append("kis_sector_taxonomy")
            evidence_as_of = min(evidence_as_of, sector_taxonomy.fetched_at_utc)
            if sector_taxonomy.asof != cutoff_kst.strftime("%Y%m%d"):
                health = EvidenceHealth.STALE
                blank_reasons.append(f"KIS sector taxonomy asof={sector_taxonomy.asof}")
        if market_loader is None:
            try:
                _, market_cap_krw, market_cap_revision = load_kis_market(inner)
            except Exception:
                market_cap_krw = None
                market_cap_revision = None
            if market_cap_krw is not None and market_cap_revision is not None:
                identity = replace(identity, market_cap_krw=market_cap_krw)
                members.append(market_cap_revision)
                sources.append("kis_daily_market_cap")
        elif pinned_market_cap is not None:
            identity = replace(identity, market_cap_krw=float(pinned_market_cap[0]))
            members.append(pinned_market_cap[1])
            sources.append("candidate_market_cap_pin")
        if len(members) == 1:
            return base
        revision = "identity_manifest_" + hashlib.sha256(
            "\x1f".join(members).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="+".join(sources),
                section="identity",
                revision=revision,
                member_revisions=tuple(members),
                as_of=evidence_as_of,
                health=health,
                coverage=1.0,
                blank_reason="; ".join(blank_reasons) or None,
            ),
            payload=identity,
        )

    def _load_report(business_year: int, report_code: str) -> DartFinancialReport | None:
        for fs_div in ("CFS", "OFS"):
            report = load_full_financial_report_cached(
                dart_get_json,
                dart_api_key,
                corp_code,
                business_year,
                report_code,
                fs_div,
                cache_root
                / f"financial_{corp_code}_{business_year}_{report_code}_{fs_div}.json",
            )
            if report is not None:
                return report
        return None

    def fundamentals_loader(inner: CompanyAnalysisRequest):
        reports: list[DartFinancialReport] = []
        # 연간 3개년(최근→과거) — 장기 추세.
        for business_year in range(now_kst.year - 1, now_kst.year - 4, -1):
            report = _load_report(business_year, "11011")
            if report is not None:
                reports.append(report)
        # 최근 분기(최근→과거, 최대 _QUARTERLY_REPORT_TARGET 개). 손익은 당분기 3개월,
        # 현금흐름은 연초 누적이라 basis 가 period 에 각인되고, 같은 사업연도 형제가 모이면
        # 현금흐름이 3개월로 차분된다(build_dart_fundamentals_load).
        quarterly_seen = 0
        for business_year in range(now_kst.year, now_kst.year - _QUARTERLY_REPORT_YEARS, -1):
            for report_code in ("11014", "11012", "11013"):  # 3Q누적·반기·1Q
                if quarterly_seen >= _QUARTERLY_REPORT_TARGET:
                    break
                report = _load_report(business_year, report_code)
                if report is not None:
                    reports.append(report)
                    quarterly_seen += 1
        if not reports:
            raise SectionNoData("OpenDART 연간·분기 재무보고서 조회 결과 데이터 없음")
        return build_dart_fundamentals_load(inner, reports=tuple(reports), unit=1)

    def disclosure_loader(inner: CompanyAnalysisRequest):
        end = now_kst.strftime("%Y%m%d")
        begin = (now_kst - timedelta(days=disclosure_lookback_days)).strftime("%Y%m%d")
        history_begin = (
            now_kst - timedelta(days=max(
                disclosure_lookback_days, _DISCLOSURE_STATE_LOOKBACK_DAYS,
            ))
        ).strftime("%Y%m%d")
        records = load_disclosure_list_cached(
            dart_get_json,
            dart_api_key,
            corp_code,
            history_begin,
            end,
            cache_root / f"disclosures_{corp_code}_{history_begin}_{end}.json",
        )
        recent_records = tuple(
            record for record in records
            if not record.rcept_dt or begin <= record.rcept_dt <= end
        )
        structured = load_dart_structured_risk(
            dart_get_json,
            dart_api_key,
            corp_code,
            records,
            begin=begin,
            as_of=end,
            include_events=True,
            cache_dir=cache_root,
        )
        # 섹터 포커스는 KIS taxonomy 표기(전기·전자·제약 등). 없으면 general 가중.
        sector_name: str | None = None
        if sector_taxonomy is not None:
            row = sector_taxonomy.rows.get(inner.symbol)
            if row is not None and row.sector and not row.blank_reason:
                sector_name = row.sector
        return build_dart_disclosures_load(
            inner,
            records=recent_records,
            sector=sector_name,
            dart_get_bytes=dart_get_bytes,
            dart_api_key=dart_api_key,
            document_cache_dir=str(cache_root),
            structured=structured,
        )

    def business_loader(inner: CompanyAnalysisRequest):
        if dart_get_bytes is None:
            raise SectionUnavailable("OpenDART document transport is not configured")
        cutoff = datetime.fromisoformat(inner.pit_cutoff).astimezone(_KST)
        end = cutoff.strftime("%Y%m%d")
        begin = (cutoff - timedelta(days=550)).strftime("%Y%m%d")
        receipt_no = load_latest_business_report_receipt_cached(
            dart_get_json,
            dart_api_key,
            corp_code,
            begin,
            end,
            cache_root / f"business_report_{corp_code}_{begin}_{end}.json",
        )
        if receipt_no is None:
            raise SectionNoData("OpenDART 사업보고서 조회 결과 데이터 없음")
        sentences = load_business_document_cached(
            dart_get_bytes,
            dart_api_key,
            receipt_no,
            cache_root / f"business_document_{receipt_no}.json",
        )
        if not sentences:
            raise SectionNoData("OpenDART 사업보고서에서 검증 가능한 사업 본문 데이터 없음")
        return build_dart_business_load(
            inner, receipt_no=receipt_no, sentences=sentences
        )

    def news_loader(inner: CompanyAnalysisRequest):
        profile = company_profile()
        if profile is None:
            raise SectionUnavailable("OpenDART company profile is required for news search")
        articles = fetch_naver_news(
            profile.stock_name,
            client_id=naver_client_id or "",
            client_secret=naver_client_secret or "",
            fetch_fn=naver_fetch_fn,
        )
        return build_naver_news_load(inner, articles=tuple(articles))

    def supply_loader(inner: CompanyAnalysisRequest):
        # ownership 1일 스냅샷 = 정본 investor_flows(DAT-29 ⓑ) — KIS 를 부르지 않는다. 금액 = 원(KRW).
        # 고르는 세션 = 기준 시각에 보이는(LIVE) 가장 최근 실제 행. 거래 없음(NO_TRADE = 0)은 사실이지만
        # 창 안에 실제 행이 하나도 없을 때만 쓴다. 군 칸이 비면(모름) 그 군은 None — 0 이 아니다.
        _, window = investor_flow_window(inner)
        window_sessions: list[str] = list(window["sessions"])
        cells = window["cells"].get(inner.symbol) or [None] * len(window_sessions)
        if all(cell is None for cell in cells):
            raise SectionNoData(
                "investor_flows 에 이 종목의 아는 세션이 없음 — 적재 전(정기 수집 18:40)이거나 수집 대상 밖"
            )
        chosen: tuple[int, float | None, float | None] | None = None
        no_trade_at: int | None = None
        for i in range(len(cells) - 1, -1, -1):
            cell = cells[i]
            if cell is None:
                continue
            if cell == "NO_TRADE":
                if no_trade_at is None:
                    no_trade_at = i
                continue
            groups = cell.get("groups") or {}
            foreign = _flow_net_value(groups, "foreign")
            institution = _flow_net_value(groups, "institution")
            if foreign is None and institution is None:
                continue
            chosen = (i, foreign, institution)
            break
        notes: list[str] = []
        if chosen is None:
            if no_trade_at is None:
                raise SectionNoData(
                    f"investor_flows 최근 {len(window_sessions)}세션에 외국인·기관 순매수 값이 없음(모름)"
                )
            chosen = (no_trade_at, 0.0, 0.0)
            notes.append(f"{window_sessions[no_trade_at]} 거래 없음(순매수 0) — 창 안에 실제 행 없음")
        index, foreign, institution = chosen
        session = window_sessions[index]
        later = cells[index + 1:]
        # 고른 세션 뒤: 거래 없음은 아는 사실(LIVE 유지, 적어 둠), 모름·값 없는 행은 STALE.
        no_trade_later = sum(1 for cell in later if cell == "NO_TRADE")
        behind = len(later) - no_trade_later
        if no_trade_later:  # 고른 세션이 실제 행일 때만 생긴다(폴백은 가장 최근 거래 없음).
            notes.append(f"그 뒤 {no_trade_later}세션 거래 없음 — 마지막 실제 행 {session}")
        if behind:
            notes.append(f"investor_flows {session} 까지 — 그 뒤 완료 세션 {behind}개 적재 전이거나 값 없음")
        revision = "investor_flows_supply_" + hashlib.sha256(
            f"{inner.symbol}|{session}|{foreign}|{institution}|KRW".encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source=INVESTOR_FLOW_SOURCE,
                section="ownership",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if behind else EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=" · ".join(notes) or None,
            ),
            payload=SupplySnapshot(
                data_date=session,
                observed_at=inner.pit_cutoff,
                source_unit="KRW",
                source_revision=revision,
                foreign_net_buy=foreign,
                institution_net_buy=institution,
            ),
        )

    def pinned_supply_loader(inner: CompanyAnalysisRequest):
        assert pinned_supply is not None
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_scan_supply",
                section="ownership",
                revision=pinned_supply.source_revision,
                member_revisions=(pinned_supply.source_revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=1.0,
            ),
            payload=pinned_supply,
        )

    def short_loader(inner: CompanyAnalysisRequest):
        trading_date = cutoff_kst.strftime("%Y%m%d")
        # 오름차순 보장(compute_short_signal 계약) — provider 정렬에 의존하지 않는다.
        days = tuple(sorted(
            short_provider.get_short_balances(inner.symbol, trading_date),
            key=lambda row: row.date,
        ))
        signal = compute_short_signal(days)  # 정본 계산 재사용(스캐너와 동일 계산식)
        if signal.current_ratio_pct is None or signal.data_as_of is None:
            raise SectionNoData("KRX 공매도 잔고 조회 결과 유효 데이터 없음")
        d = signal.data_as_of  # YYYYMMDD
        data_date = f"{d[:4]}-{d[4:6]}-{d[6:8]}"
        revision = "krx_short_" + hashlib.sha256(
            (
                f"{inner.symbol}|{d}|{signal.current_ratio_pct}|"
                f"{signal.latest_balance_qty}"
            ).encode()
        ).hexdigest()[:24]
        # 공매도 순보유잔고는 **T+2 공표**이고(KRX MDC `[33001]` 실측 2026-09-05: 9/5 기준 최신 =
        # 9/2) 소스가 사람 손 수집이라(W11-C `krx_short_balance_inbox`) 정상 지연은 최대 3 거래일 =
        # 주말을 끼면 5 캘린더일이다. 그보다 오래면 수집이 멈춘 것이므로 STALE 로 정직 표기한다.
        # 스캔 쪽 게이트(`_build_short_balance_provider_or_none`, 3 거래일)와 같은 선이다 — 화면은
        # LIVE 인데 스캐너는 축을 끊는 라벨 어긋남을 만들지 않는다. 구 임계 10일은 폐기된 pykrx
        # `get_shorting_balance_by_date`(T+6 공시)의 값이었다.
        gap_days = (cutoff_kst.date() - datetime.strptime(d, "%Y%m%d").date()).days
        health = EvidenceHealth.STALE if gap_days > _SHORT_BALANCE_MAX_FRESH_DAYS else EvidenceHealth.LIVE
        return SectionLoad(
            evidence=SourceEvidence(
                source="krx_short_interest",
                section="short",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=health,
                coverage=1.0,
            ),
            payload=ShortInterestSnapshot(
                data_date=data_date,
                observed_at=inner.pit_cutoff,
                source_revision=revision,
                short_ratio_pct=signal.current_ratio_pct,
                balance_qty=signal.latest_balance_qty,
                rel_change_pct=(
                    signal.rel_change * 100 if signal.rel_change is not None else None
                ),
                cover_signal=signal.cover_meets,
                surge_risk=signal.surge_risk,
            ),
        )

    def load_intraday_series(
        inner: CompanyAnalysisRequest, daily_bars: tuple
    ) -> tuple[dict[str, ChartSeries], str | None, tuple[str, ...]]:
        """최근 거래일들의 1분 원천 → 1·5·15분 ChartSeries를 한 번에 저장한다.

        반환 = (시간축별 시리즈, 실패 사유, lake 에서 읽은 세션들의 revision).

        거래일 목록은 **이미 받아 둔 일봉의 마지막 N개 날짜**에서 온다(추가 콜 0 · 휴장일을
        고를 수 없음 — 달력으로 역산하면 공휴일에 빈 응답을 받아 콜을 버린다). 저장소에 별도의
        거래일 달력을 두지 않는 이유가 이것이다 — 일봉 응답 자체가 실측 거래일 원장이다.

        조회 대상은 그 창 전체가 아니라 ``_plan_intraday_fetch`` 가 고른 세션뿐이다(마감까지
        받지 못한 최신 2 + 결측 백필 3). 이미 저장된 과거 세션은 다시 받지 않고 **병합**으로
        승계하므로 심도는 분석을 반복할수록 쌓이고 콜 예산은 매번 같다. 승계 전에 옛 이력이 지금
        일봉과 같은 가격 기준인지 확인한다(``_matches_daily_price_basis`` — 분할·병합 뒤 옛 기준
        봉 차단).

        고른 세션 중 canonical lake 가 그 종목의 **완결 세션**으로 가진 날(분봉 백필이 같은 KIS
        TR 로 끝까지 받은 날)은 lake 에서 읽는다(``read_lake_minute_session`` — KIS 세션당 4콜 대신
        0콜). 나머지(당일 진행 세션, lake 에 없는 종목·날)만 KIS 로 받는다. lake 에서 읽은 세션은
        반환 셋째 값으로 올라가 price_bars 영수증의 구성원이 된다(원천 표기).

        실패 격리: 분봉은 일봉의 **보강**이다. 여기서 무슨 일이 나든 일봉 시계열과 price_bars
        섹션은 살아남고, 실패 사유만 evidence.blank_reason 으로 표면에 노출한다(§O-② 조용한
        폴백 금지 — 빈 15분 차트를 '거래 없음'처럼 보이게 두지 않는다).
        """
        dates = [bar.date for bar in daily_bars[-_INTRADAY_TARGET_SESSIONS:]]
        if not dates:
            return {}, "분봉: 일봉 날짜가 없어 장중 조회 기준일을 정할 수 없음", ()

        daily_close = {bar.date: bar.close for bar in daily_bars}
        history_by_interval: dict[str, list[MinuteBar]] = {}
        for interval, _minutes, _sessions in _INTRADAY_INTERVALS:
            try:
                stored = chart_store.load("KR", inner.symbol, interval)
            except (ChartSeriesContractError, ValueError) as exc:
                # 손상된 저장본은 승계 입력에서만 빼고(이번 조회분으로 새로 쓴다) 분석은 계속한다.
                logger.warning(
                    "stored %s intraday series for %s unreadable: %r; rebuilding from this fetch",
                    interval, inner.symbol, exc,
                )
                stored = None
            history = _stored_intraday_bars(stored)
            if not _matches_daily_price_basis(history, daily_close):
                logger.warning(
                    "stored %s intraday history for %s is on a different price basis than the "
                    "adjusted daily series (corporate action in window); rebuilding from this fetch",
                    interval, inner.symbol,
                )
                history = []
            history_by_interval[interval] = history
        # 기준 불일치로 버린 이력은 covered 에서도 빠진다 — 그래야 이번 조회가 그 구간을 다시
        # 채워 구멍 없는 최신 연속 구간이 된다(승계 판정 → 계획 순서가 뒤바뀌면 안 되는 이유).
        fetch_dates = _plan_intraday_fetch(
            dates,
            _covered_intraday_sessions(history_by_interval.values()),
            _complete_intraday_sessions(history_by_interval.values()),
        )
        # lake 는 끝난 세션만 가진다(백필은 마감 뒤에 돈다) — 커토프 당일 세션은 묻지 않는다.
        today = cutoff_kst.strftime("%Y%m%d")
        lake_sessions = {
            session.date: session
            for session in (
                read_lake_minute_session(lake_root, inner.symbol, date, cutoff=cutoff_kst)
                for date in fetch_dates
                if lake_root is not None and date < today
            )
            if session is not None
        }
        kis_dates = [date for date in fetch_dates if date not in lake_sessions]

        def fetch_minute_page(date: str, anchor: str) -> dict:
            return quote_client.query(
                tr_id=quote_client.config.tr_ids.daily_minute_chart,
                path=DAILY_MINUTE_CHART_PATH,
                params=build_daily_minute_chart_params(
                    inner.symbol, date_yyyymmdd=date, anchor_hhmmss=anchor
                ),
            )

        def refresh_nxt_display_bars() -> None:
            """Persist today's official NXT minute bars without contaminating decision series."""
            query_date = cutoff_kst.strftime("%Y%m%d")
            if cutoff_kst.time() < _NXT_OPEN or kr_is_open_day(query_date) is False:
                # 커토프 당일에 NXT 봉이 아직 있을 수 없다(08:00 개장 전 · 휴장일) — 부르면 빈
                # 응답 1콜이고 아래는 봉이 없으면 쓰지 않으므로 결과는 같다.
                return

            def fetch_nxt_page(date: str, anchor: str) -> dict:
                return quote_client.query(
                    tr_id=quote_client.config.tr_ids.daily_minute_chart,
                    path=DAILY_MINUTE_CHART_PATH,
                    params=build_daily_minute_chart_params(
                        inner.symbol,
                        date_yyyymmdd=date,
                        anchor_hhmmss=anchor,
                        market_div="NX",
                        include_past="N",
                    ),
                )

            try:
                raw_nxt = fetch_daily_minute_history(
                    fetch_nxt_page,
                    dates=[query_date],
                    anchor_hhmmss="200000",
                    stop_at_hhmmss="080000",
                    max_pages_per_date=_NXT_PAGES_PER_DATE,
                )
                completed = resample_minute_bars(raw_nxt, minutes=1, now=cutoff_kst)
                nxt_bars = [
                    bar for bar in completed
                    if (
                        bar.timestamp.time().replace(tzinfo=None) < _NXT_MORNING_CLOSE
                        or bar.timestamp.time().replace(tzinfo=None) >= _NXT_AFTER_OPEN
                    )
                ]
                if not nxt_bars:
                    return
                write_json(display_extended_chart_path(
                    chart_store.observe_dir, "KR", inner.symbol,
                ), {
                    "schema_version": "display_extended_chart.v1",
                    "market": "KR",
                    "symbol": inner.symbol,
                    "interval": "1m",
                    "timezone": "Asia/Seoul",
                    "source": "kis_daily_minute_history_nxt",
                    "as_of_utc": inner.pit_cutoff,
                    "bars": [
                        {
                            "time": bar.timestamp.isoformat(),
                            "open": bar.open,
                            "high": bar.high,
                            "low": bar.low,
                            "close": bar.close,
                            "volume": bar.volume,
                            "session": "NXT",
                            "complete": True,
                        }
                        for bar in nxt_bars
                    ],
                })
            except Exception as exc:
                logger.warning(
                    "kis NXT display history for %s failed: %r; decision chart kept",
                    inner.symbol, exc,
                )

        try:
            try:
                kis_bars = (
                    fetch_daily_minute_history(
                        fetch_minute_page,
                        dates=kis_dates,
                        max_pages_per_date=_INTRADAY_PAGES_PER_DATE,
                    )
                    if kis_dates else []
                )
            except Exception as exc:
                # 페이저는 가장 최신 날짜의 실패만 전파한다. 그보다 최신 세션을 lake 가 줬다면 이
                # 실패는 '과거 날짜 실패'다 — 전 조회 경로(한 페이저가 전 날짜를 받던 때)와 같이
                # 받은 최신 쪽을 남기고 이어 간다.
                if not lake_sessions or max(lake_sessions) < max(kis_dates):
                    raise
                logger.warning(
                    "kis daily-minute history for %s failed below the lake sessions: %r",
                    inner.symbol, exc,
                )
                kis_bars = []
            minute_bars = sorted(
                [bar for session in lake_sessions.values() for bar in session.bars] + kis_bars,
                key=lambda bar: bar.timestamp,
            )
            # 받을 세션이 있었는데 **지난** 세션들에서 한 봉도 못 받았으면 저장본을 as_of 만 바꿔
            # 다시 쓰지 않는다(받지 못한 것을 새로 받은 것처럼 보이게 하지 않는다 — 기존 latest 는
            # 그대로). 받을 것이 커토프 당일 세션뿐이고 아직 봉이 없거나(개장 전), 저장본이 모든
            # 세션을 마감까지 담고 있어 받을 것이 없으면 저장본이 곧 이번 시리즈다.
            nothing_received = bool(fetch_dates) and not minute_bars and (
                any(date < today for date in fetch_dates)
                or not any(history_by_interval.values())
            )
            # 완료 구간 판정 기준은 달력 현재가 아니라 이 분석의 PIT 커토프다(같은 revision 안에서
            # 봉과 커토프가 어긋나지 않는다).
            series_by_interval: dict[str, ChartSeries] = {}
            for interval, minutes, sessions in _INTRADAY_INTERVALS:
                resampled = resample_minute_bars(
                    minute_bars, minutes=minutes, now=cutoff_kst
                )
                if nothing_received or not (resampled or history_by_interval.get(interval)):
                    return {}, f"분봉: 완료된 {minutes}분 구간 없음", ()
                merged = _merge_intraday_bars(
                    history_by_interval.get(interval, []),
                    resampled,
                    keep_sessions=sessions,
                    is_open_day=kr_is_open_day,
                )
                # W3-T3: 결번은 **세어서 싣는다**(구 하드코딩 None → 데스크가 늘 "결번 미상").
                # 기대 격자 = 접속매매 + 종가단일가 1봉(15:20~15:29 는 체결봉이 원래 없다) ·
                # PIT 컷오프 이후 버킷은 기대에서 빠진다(리샘플러 완료 규칙과 같은 식).
                integrity = intraday_series_integrity(
                    [bar.timestamp for bar in merged],
                    market="KR",
                    minutes=minutes,
                    cutoff=cutoff_kst,
                    timezone=_KST,
                    price_basis=price_basis_of(False),
                )
                series_by_interval[interval] = build_intraday_chart_series(
                    symbol=inner.symbol,
                    market="KR",
                    interval=interval,
                    adjusted=False,
                    timezone="Asia/Seoul",
                    session="KRX_INTRADAY",
                    source="kis_daily_minute_history",
                    as_of=inner.pit_cutoff,
                    gap_count=integrity.gap_count,
                    bars=merged,
                )
            for series in series_by_interval.values():
                chart_store.save(series)
            refresh_nxt_display_bars()
        except Exception as exc:
            logger.warning(
                "kis intraday(1m/5m/15m) series for %s failed: %r; daily series kept",
                inner.symbol, exc,
            )
            return {}, f"분봉(1m/5m/15m) 수집 실패({type(exc).__name__})", ()
        return (
            series_by_interval,
            None,
            tuple(lake_sessions[date].revision for date in sorted(lake_sessions)),
        )

    def _daily_stage(
        inner: CompanyAnalysisRequest,
    ) -> tuple[dict, float, tuple, list[dict]]:
        """현재가 + 일봉(= 시세 구획의 첫 단계) — 메모. 일봉의 마지막 거래일만 필요한 구획(투자자
        분해·신용잔고)은 이것만 기다린다: 분봉·차트 저장까지 끝나기를 기다릴 이유가 없다."""
        with daily_stage_lock:
            cached_error = daily_stage.get("error")
            if isinstance(cached_error, Exception):
                raise cached_error
            if "value" in daily_stage:
                return daily_stage["value"]
            try:
                price_payload = quote_client.query(
                    tr_id=quote_client.config.tr_ids.price,
                    path=_PRICE_PATH,
                    params={"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": inner.symbol},
                )
                price_output = price_payload.get("output")
                if not isinstance(price_output, dict):
                    raise RuntimeError("KIS current-price output is not an object")
                price = _positive_number(price_output.get("stck_prpr"), "stck_prpr")
                # 같은 응답에 이미 들어 있는 주식수·자본금·액면가·PBR(추가 콜 0).
                # ``pbr`` = 종목검색·HTS 통상값 → valuation 주값(KIS). 자체 재무 BPS 폴백 분모용
                # 주식수도 같은 스냅샷에서 온다.
                start = (now_kst - timedelta(days=_DAILY_LOOKBACK_DAYS)).strftime("%Y%m%d")
                end = now_kst.strftime("%Y%m%d")
                daily_pages: list[dict] = []

                def fetch_daily_page(page_start: str, page_end: str) -> dict:
                    payload = quote_client.query(
                        tr_id=quote_client.config.tr_ids.daily_chart,
                        path=DAILY_CHART_PATH,
                        params=build_daily_chart_params(
                            inner.symbol,
                            start_yyyymmdd=page_start,
                            end_yyyymmdd=page_end,
                        ),
                    )
                    daily_pages.append(payload if isinstance(payload, dict) else {})
                    return payload

                # 지난 분석이 저장한 같은 원천의 750봉이 있으면 최신 1페이지만 받고, 겹치는 봉이 전부
                # 같을 때(수정주가 재산출 없음) 그보다 오래된 봉을 저장본에서 잇는다(8콜 → 1콜).
                # 어긋나면 전처럼 전부 받는다(``extend_with_stored_daily``).
                bars = None
                stored_daily = _stored_series(chart_store, "KR", inner.symbol, "1d")
                if stored_daily is not None:
                    recent = fetch_daily_history(
                        fetch_daily_page,
                        start_yyyymmdd=start,
                        end_yyyymmdd=end,
                        target_bars=_DAILY_TARGET_BARS,
                        max_pages=1,
                    )
                    bars = extend_with_stored_daily(
                        recent, stored_daily, source=_DAILY_SOURCE, target_bars=_DAILY_TARGET_BARS,
                    )
                if bars is None:
                    bars = tuple(fetch_daily_history(
                        fetch_daily_page,
                        start_yyyymmdd=start,
                        end_yyyymmdd=end,
                        target_bars=_DAILY_TARGET_BARS,
                        max_pages=_DAILY_MAX_PAGES,
                    ))
                if not bars:
                    raise RuntimeError("KIS daily history returned no usable bars")
            except Exception as exc:
                daily_stage["error"] = exc
                raise
            daily_stage["value"] = (price_output, price, bars, daily_pages)
            return daily_stage["value"]

    def load_kis_market(
        inner: CompanyAnalysisRequest,
    ) -> tuple[SectionLoad[MarketSnapshot], float | None, str | None]:
        with kis_market_lock:
            return _load_kis_market_once(inner)

    def _load_kis_market_once(
        inner: CompanyAnalysisRequest,
    ) -> tuple[SectionLoad[MarketSnapshot], float | None, str | None]:
        cached_error = kis_market_cache.get("error")
        if isinstance(cached_error, Exception):
            raise cached_error
        cached_result = kis_market_cache.get("result")
        if isinstance(cached_result, tuple):
            return cached_result
        try:
            price_output, price, bars, daily_pages = _daily_stage(inner)
            listed_shares = _optional_positive_number(price_output.get("lstn_stcn"))
            reference_pbr = _optional_positive_number(price_output.get("pbr"))
            # W3-T3: 이 창에 **있어야 할 거래일** 대비 실제 봉을 센다. 캘린더가 한 날이라도 모르면
            # expected 는 None 이고 그때 verdict 는 UNKNOWN 이다(온전한 것으로 접지 않는다).
            daily_integrity = daily_series_integrity(
                [bar.date for bar in bars],
                expected_sessions=expected_sessions_between(
                    bars[0].date, bars[-1].date, kr_is_open_day
                ),
                pit_cutoff_session=cutoff_kst.strftime("%Y%m%d"),
                price_basis=price_basis_of(True),
            )
            series = build_chart_series(
                symbol=inner.symbol,
                market="KR",
                interval="1d",
                # FHKST03010100 의 FID_ORG_ADJ_PRC 는 "0:수정주가 1:원주가"(KIS 공식
                # open-trading-api examples_llm 명세 — 일자별시세 FHKST01010400 의
                # "0:미반영 1:반영"과 반대). 기본 "0" 요청 = 수정주가이므로 True 가 사실
                # (구 False 는 라벨 오기 — DK-2 2026-08-16 정정, 스캔 KRX 수정주가와 동일 기준).
                adjusted=True,
                timezone="Asia/Seoul",
                session="KRX_AS_OF",
                source=_DAILY_SOURCE,
                as_of=inner.pit_cutoff,
                gap_count=daily_integrity.gap_count,
                bars=bars,
            )
            raw_series = series
            series, daily_basis = completed_daily_series(raw_series)
            # Keep the display/source pointer on the untouched provider set, including forming
            # observations. Analysis inputs have their own exact immutable revision.
            chart_store.save(raw_series, input_series=(series,) if series is not None else ())
            intraday, intraday_blank, lake_revisions = load_intraday_series(inner, bars)
            quote_revision = "quote_" + hashlib.sha256(
                f"{inner.symbol}|{inner.pit_cutoff}|{price}".encode()
            ).hexdigest()[:24]
            members = (
                raw_series.bar_set_id,
                *((series.bar_set_id,) if series is not None else ()),
                daily_basis.calendar_revision,
                daily_basis.revision,
                quote_revision,
                *(
                    intraday[interval].bar_set_id
                    for interval, _minutes, _sessions in _INTRADAY_INTERVALS
                    if interval in intraday
                ),
                # 분봉 세션을 lake 에서 읽었으면 그 파티션 세대가 구성원이다(원천 표기).
                *lake_revisions,
            )
            manifest_revision = "market_" + hashlib.sha256(
                "|".join(members).encode()
            ).hexdigest()[:24]
            load = SectionLoad(
                evidence=SourceEvidence(
                    source=(
                        "kis_quote_and_daily_history+lake_bars_m1"
                        if lake_revisions else "kis_quote_and_daily_history"
                    ),
                    section="price_bars",
                    revision=manifest_revision,
                    member_revisions=members,
                    as_of=inner.pit_cutoff,
                    health=EvidenceHealth.LIVE,
                    # W3-T3: 구 하드코딩 1.0 은 "받은 것 = 있어야 할 것 전부"라는 **주장**이었다.
                    # 실값 = 창 내부 기대 거래일 대비 실제 봉 비율(캘린더 미상이면 None = 미상).
                    coverage=daily_integrity.coverage,
                    # 일봉은 살아 있는데 분봉만 실패한 경우를 조용히 넘기지 않는다(빈 15분 차트가
                    # "거래 없음"으로 오독되는 것을 막는 사유 문자열).
                    blank_reason=" · ".join(filter(None, (intraday_blank, daily_basis.blank_reason))) or None,
                ),
                payload=MarketSnapshot(
                    price=price,
                    price_as_of=inner.pit_cutoff,
                    bar_revision=series.bar_set_id if series is not None else raw_series.bar_set_id,
                    daily_basis=daily_basis,
                    # 밸류에이션 배수의 가격 = 완료 일봉의 마지막 종가(G4 — 장중 price 가 아님).
                    completed_close=(
                        series.bars[-1].close if series is not None and series.bars else None
                    ),
                    intraday_bar_revision=(
                        intraday[_INTRADAY_INTERVAL].bar_set_id
                        if _INTRADAY_INTERVAL in intraday else None
                    ),
                    intraday_interval=(
                        _INTRADAY_INTERVAL if _INTRADAY_INTERVAL in intraday else None
                    ),
                    intraday_bar_revisions=tuple(
                        (interval, intraday[interval].bar_set_id)
                        for interval, _minutes, _sessions in _INTRADAY_INTERVALS
                        if interval in intraday
                    ),
                    listed_shares=listed_shares,
                    # lstn_stcn 은 **보통주** 상장주식수다(우선주 미포함) — 정의를 값과 함께 실어
                    # 소비자가 BPS 의 분모가 무엇인지 알 수 있게 한다.
                    shares_basis="COMMON_LISTED" if listed_shares is not None else None,
                    paid_in_capital_raw=_optional_positive_number(price_output.get("cpfn")),
                    face_value=_optional_positive_number(price_output.get("stck_fcam")),
                    reference_pbr=reference_pbr,
                    # 국내 KIS 시세는 원화 — BPS/PBR 통화 게이트(재무 통화 == 가격 통화)의 기준.
                    price_currency="KRW",
                ),
                chart_series=series,
            )
            # 시가총액은 가장 최근 페이지(첫 콜)의 output1 만 쓴다 — 과거 페이지의 output1 은
            # 그 구간 기준이라 현재 시총이 아니다.
            output1 = daily_pages[0].get("output1") if daily_pages else None
            hts_avls = (
                _optional_positive_number(output1.get("hts_avls"))
                if isinstance(output1, dict)
                else None
            )
            market_cap_krw = (
                hts_avls * _HTS_AVLS_KRW_UNIT if hts_avls is not None else None
            )
            market_cap_revision = (
                "kis_market_cap_" + hashlib.sha256(
                    f"{inner.symbol}|{raw_series.bar_set_id}|{hts_avls}".encode()
                ).hexdigest()[:24]
                if market_cap_krw is not None
                else None
            )
            result = (load, market_cap_krw, market_cap_revision)
            kis_market_cache["result"] = result
            return result
        except Exception as exc:
            kis_market_cache["error"] = exc
            raise

    def kis_market_loader(inner: CompanyAnalysisRequest):
        return load_kis_market(inner)[0]

    def completed_sessions(inner: CompanyAnalysisRequest) -> list[str]:
        """Same actual completion policy as indicators, using the memoized daily fetch only.

        Missing bars/calendar cannot turn the request date or a forming last row into a
        completed settlement date. No additional provider/network request is made.
        Returns the completed bars' dates (YYYY-MM-DD, ascending).
        """
        bars = _daily_stage(inner)[2]
        raw = build_chart_series(
            symbol=inner.symbol, market="KR", interval="1d", adjusted=True, timezone="Asia/Seoul",
            session="KRX_AS_OF", source=_DAILY_SOURCE, as_of=inner.pit_cutoff, gap_count=None, bars=bars,
        )
        completed, basis = completed_daily_series(raw)
        if completed is None:
            raise SectionUnavailable(basis.blank_reason or "완료 거래일 확인 불가")
        return [bar.date for bar in completed.bars]

    def last_trading_date(inner: CompanyAnalysisRequest) -> str:
        return completed_sessions(inner)[-1].replace("-", "")

    def consensus_loader(inner: CompanyAnalysisRequest):
        start = (cutoff_kst - timedelta(days=_CONSENSUS_LOOKBACK_DAYS)).strftime("%Y%m%d")
        end = cutoff_kst.strftime("%Y%m%d")
        opinions, sources, cap_reached = fetch_consensus_opinions(
            quote_client, inner.symbol, start, end
        )
        if not opinions and fnspace_api_key:
            points = fetch_fnspace_consensus(
                inner.symbol, start, end, api_key=fnspace_api_key,
                fetch_fn=fnspace_fetch_fn,
            )
            if points:
                latest = next(
                    (item for item in points if item.opinion_score is not None), points[0]
                )
                target_point = next(
                    (item for item in points if item.target_price_krw is not None), None
                )
                target_gap_days = (
                    (
                        cutoff_kst.date()
                        - datetime.strptime(target_point.date, "%Y-%m-%d").date()
                    ).days
                    if target_point is not None
                    else None
                )
                stale = None if target_gap_days is None else target_gap_days > 180
                target = (
                    target_point.target_price_krw
                    if target_point is not None and not stale
                    else None
                )
                revision = "fnspace_consensus_" + hashlib.sha256(
                    (
                        f"{inner.symbol}|{start}|{end}|{latest.date}|"
                        f"{latest.opinion_score}|{target}|{latest.opinion_firm_count}|"
                        f"{target_point.target_firm_count if target_point else None}"
                    ).encode()
                ).hexdigest()[:24]
                snapshot = ConsensusSnapshot(
                    as_of=inner.pit_cutoff,
                    source_revision=revision,
                    window_start=f"{start[:4]}-{start[4:6]}-{start[6:8]}",
                    window_end=f"{end[:4]}-{end[4:6]}-{end[6:8]}",
                    sources=("FnGuide FnSpace Consensus1Api",),
                    latest_date=latest.date,
                    firm_count=latest.opinion_firm_count,
                    target_price_sample=target_point.target_firm_count if target_point and not stale else 0,
                    target_price_avg=target,
                    target_firm_count=target_point.target_firm_count if target_point else None,
                    target_latest_date=target_point.date if target_point else None,
                    target_oldest_date=target_point.date if target_point else None,
                    targets_stale=stale,
                    recency_window_days=180,
                    aggregate_opinion_score=latest.opinion_score,
                    # The provider publishes aggregate counts, without adopted original rows.
                    # Preserve that distinction; never fabricate a history/adoption roster.
                    adopted_target_firm_count=(target_point.target_firm_count if target_point and not stale else 0),
                    target_summary_revision="fnspace_aggregate_targets.v2",
                )
                return SectionLoad(
                    evidence=SourceEvidence(
                        source="FnGuide FnSpace Consensus1Api (KIS empty fallback)",
                        section="consensus",
                        revision=revision,
                        as_of=inner.pit_cutoff,
                        health=EvidenceHealth.STALE if stale else EvidenceHealth.LIVE,
                        coverage=1.0,
                    ),
                    payload=snapshot,
                )
        if not opinions:
            reason = "KIS 공식 투자의견 최근 1년 조회 결과 데이터 없음"
            if fnspace_api_key:
                reason += " · FnSpace도 데이터 없음"
            raise SectionNoData(reason)
        revision = "kis_consensus_" + hashlib.sha256(
            (
                f"{inner.symbol}|{start}|{end}|{len(opinions)}|"
                f"{opinions[-1].date}|{opinions[-1].firm}|{opinions[-1].target_price}"
            ).encode()
        ).hexdigest()[:24]
        snapshot = build_consensus_snapshot(
            opinions,
            as_of=inner.pit_cutoff,
            source_revision=revision,
            window_start=f"{start[:4]}-{start[4:6]}-{start[6:8]}",
            window_end=f"{end[:4]}-{end[4:6]}-{end[6:8]}",
            sources=sources,
            row_cap_reached=cap_reached,
        )
        # 의견은 발표일 원장이라 최신 의견이 몇 주 전인 것이 정상이다. 커버리지가 끊긴 상태
        # (최신 의견 90일 초과)만 STALE 로 표기해 "컨센서스가 오래됐다"를 화면이 말하게 한다.
        gap_days = (
            cutoff_kst.date() - datetime.strptime(snapshot.latest_date, "%Y-%m-%d").date()
        ).days
        return SectionLoad(
            evidence=SourceEvidence(
                source="+".join(sources),
                section="consensus",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if gap_days > 90 else EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    f"최신 투자의견 {snapshot.latest_date} (기준일 대비 {gap_days}일 경과)"
                    if gap_days > 90
                    else None
                ),
            ),
            payload=snapshot,
        )

    def investor_flow_window(inner: CompanyAnalysisRequest) -> tuple[list[str], dict]:
        """완료 세션 30개(≈ 달력 6주)의 investor_flows LIVE 창 — 메모(수급 분해·ownership 공용)."""
        if lake_root is None:
            raise SectionUnavailable("canonical lake 미지정 — investor_flows 를 읽을 수 없음")
        with flow_window_lock:
            cached_error = flow_window_cache.get("error")
            if isinstance(cached_error, Exception):
                raise cached_error
            if "value" in flow_window_cache:
                return flow_window_cache["value"]  # type: ignore[return-value]
            try:
                sessions = completed_sessions(inner)[-_INVESTOR_FLOW_SESSIONS:]
                flow_cutoff = datetime.fromisoformat(inner.pit_cutoff)
                cutoff_ns = (
                    int(flow_cutoff.timestamp()) * 1_000_000_000 + flow_cutoff.microsecond * 1_000
                )
                try:
                    window = read_investor_flow_window(
                        lake_root, inner.symbol, sessions, cutoff_ns, window_fn=investor_flows_window_fn
                    )
                except (RuntimeError, ValueError, OSError) as exc:
                    raise SectionUnavailable(f"investor_flows 읽기 실패: {exc}") from exc
            except Exception as exc:
                flow_window_cache["error"] = exc
                raise
            flow_window_cache["value"] = (sessions, window)
            return sessions, window

    def investor_flow_loader(inner: CompanyAnalysisRequest):
        # 정본 investor_flows 데이터셋(DAT-29 ②) — KIS 를 부르지 않는다. 세션 = 이미 확정한 완료 일봉 날짜.
        sessions, window = investor_flow_window(inner)
        rows, revision = investor_flow_series_rows(window, inner.symbol)
        if not rows or revision is None:
            raise SectionNoData(
                "investor_flows 에 이 종목의 아는 세션이 없음 — 적재 전(정기 수집 18:40)이거나 수집 대상 밖"
            )
        behind = len(sessions) - 1 - sessions.index(rows[-1].date)
        start = sessions.index(rows[0].date)
        gaps: list[str] = []
        if behind:
            gaps.append(f"investor_flows {rows[-1].date} 까지 — 그 뒤 완료 세션 {behind}개 적재 전")
        if start:
            # 짧은 시계열을 온전한 것으로 읽지 않게: 끊긴 세션과 구간을 적는다.
            gaps.append(
                f"연속 구간 {rows[0].date}~{rows[-1].date}({len(rows)}/{len(sessions)}) — "
                f"{sessions[start - 1]} 모름(적재 전이거나 묻지 않은 수집)"
            )
        return SectionLoad(
            evidence=SourceEvidence(
                source=INVESTOR_FLOW_SOURCE,
                section="investor_flow",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if behind else EvidenceHealth.LIVE,
                coverage=len(rows) / len(sessions),
                blank_reason=" · ".join(gaps) or None,
            ),
            payload=InvestorFlowSeries(
                as_of=inner.pit_cutoff,
                source_revision=revision,
                source=INVESTOR_FLOW_SOURCE,
                rows=rows,
                decomposed=True,
                value_unit="KRW",
            ),
        )

    def short_flow_loader(inner: CompanyAnalysisRequest):
        start = (cutoff_kst - timedelta(days=_SHORT_FLOW_LOOKBACK_DAYS)).strftime("%Y%m%d")
        end = cutoff_kst.strftime("%Y%m%d")
        sale_rows = tuple(fetch_short_sale_rows(quote_client, inner.symbol, start, end))
        loan_error: str | None = None
        try:
            loan_rows = tuple(fetch_loan_balances(quote_client, inner.symbol, start, end))
        except Exception as exc:
            # 대차는 보강 축이다. 실패해도 공매도 거래 시계열은 살리되, 실패를 조용히 빈 배열로
            # 넘기지 않고 사유를 영수증에 적는다(빈 대차 차트 = "대차 0" 이라는 거짓말 방지).
            loan_rows = ()
            loan_error = f"KIS 대차거래 조회 실패({type(exc).__name__})"
        if not sale_rows and not loan_rows:
            raise SectionNoData("KIS 공매도·대차 시계열 조회 결과 데이터 없음")
        sources = tuple(
            name
            for name, rows in ((SHORT_SALE_TR_ID, sale_rows), (LOAN_TRANS_TR_ID, loan_rows))
            if rows
        )
        revision = "kis_short_flow_" + hashlib.sha256(
            (
                f"{inner.symbol}|{start}|{end}|{len(sale_rows)}|{len(loan_rows)}|"
                f"{sale_rows[-1].date if sale_rows else ''}|"
                f"{loan_rows[-1].balance_qty if loan_rows else ''}"
            ).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="+".join(sources),
                section="short_flow",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    None
                    if loan_rows
                    else f"{loan_error or 'KIS 대차거래 무응답'} — 공매도 거래만 수록"
                ),
            ),
            payload=ShortFlowSeries(
                as_of=inner.pit_cutoff,
                source_revision=revision,
                sale_rows=sale_rows,
                loan_rows=loan_rows,
                sources=sources,
            ),
        )

    def governance_loader(inner: CompanyAnalysisRequest):
        """DART 지배구조·자본거래 4축(7콜 · 축별 실패 격리 · 요청키 캐시로 당일 재호출 0)."""
        start = (cutoff_kst - timedelta(days=_GOVERNANCE_LOOKBACK_DAYS)).strftime("%Y%m%d")
        end = cutoff_kst.strftime("%Y%m%d")
        load = load_governance_events(
            dart_get_json,
            dart_api_key,
            corp_code,
            bgn_de=start,
            end_de=end,
            cache_dir=cache_root,
        )
        if load.is_empty and len(load.blank_reasons) == 4 and not load.sources:
            # 네 축이 전부 '실패'라면 DART 자체가 죽은 것이다 — 빈 섹션을 LIVE 로 저장하지 않는다.
            raise SectionUnavailable(
                "OpenDART governance endpoints all failed: "
                + "; ".join(reason for _axis, reason in load.blank_reasons)
            )
        revision = "dart_governance_" + hashlib.sha256(
            (
                f"{inner.symbol}|{corp_code}|{start}|{end}|"
                f"{len(load.insider_trades)}|{len(load.major_holders)}|"
                f"{len(load.treasury_events)}|{len(load.dilution_events)}|"
                f"{load.insider_trades[0].receipt_no if load.insider_trades else ''}|"
                f"{load.major_holders[0].receipt_no if load.major_holders else ''}|"
                f"{load.treasury_events[0].receipt_no if load.treasury_events else ''}|"
                f"{load.dilution_events[0].receipt_no if load.dilution_events else ''}"
            ).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="+".join(load.sources) or "opendart_governance",
                section="governance",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    "; ".join(f"{axis}: {reason}" for axis, reason in load.blank_reasons)
                    or None
                ),
            ),
            payload=GovernanceEvents(
                as_of=inner.pit_cutoff,
                source_revision=revision,
                insider_trades=load.insider_trades,
                major_holders=load.major_holders,
                treasury_events=load.treasury_events,
                dilution_events=load.dilution_events,
                window_start=f"{start[:4]}-{start[4:6]}-{start[6:8]}",
                window_end=f"{end[:4]}-{end[4:6]}-{end[6:8]}",
                sources=load.sources,
                blank_reasons=load.blank_reasons,
            ),
        )

    def credit_balance_loader(inner: CompanyAnalysisRequest):
        """일별 신용잔고 1콜(30행). 조회 파라미터는 **결제일** 기준이라 최신 행은 T+2 이르다."""
        settlement_date = last_trading_date(inner)
        rows = tuple(fetch_credit_balances(quote_client, inner.symbol, settlement_date))
        if not rows:
            raise SectionNoData("KIS 일별 신용잔고 조회 결과 데이터 없음")
        revision = "kis_credit_" + hashlib.sha256(
            (
                f"{inner.symbol}|{settlement_date}|{len(rows)}|{rows[-1].date}|"
                f"{rows[-1].loan_balance_qty}|{rows[-1].loan_balance_ratio_pct}"
            ).encode()
        ).hexdigest()[:24]
        # 최신 거래일이 조회 기준일보다 2 거래일 이르는 것은 정상(결제일 기준)이다. 그보다 크게
        # 벌어졌으면 소스 정체이므로 STALE 로 표기한다 — 정상 지연을 STALE 로 오판하지 않는다.
        gap_days = (
            datetime.strptime(settlement_date, "%Y%m%d").date()
            - datetime.strptime(rows[-1].date, "%Y-%m-%d").date()
        ).days
        return SectionLoad(
            evidence=SourceEvidence(
                source=f"kis_{CREDIT_BALANCE_TR_ID}",
                section="credit_balance",
                revision=revision,
                member_revisions=(revision,),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.STALE if gap_days > 7 else EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    f"신용잔고 최신 거래일 {rows[-1].date} (결제일 기준일 대비 {gap_days}일 경과)"
                    if gap_days > 7
                    else None
                ),
            ),
            payload=CreditBalanceSeries(
                as_of=inner.pit_cutoff,
                source_revision=revision,
                source=CREDIT_BALANCE_TR_ID,
                rows=rows,
            ),
        )

    def _sector_rank(symbol: str) -> SectorPeerStanding | None:
        """밸류 마스터 + 업종 마스터로 동종 시총 순위(추가 조회 0). 소스 부재면 None.

        PIT 가드: 밸류 마스터가 이 분석의 커토프보다 **최신**이면 순위를 만들지 않는다 —
        미래 시총으로 잰 과거 순위는 근사가 아니라 오염이다(업종 분류의 PIT 검사와 동형).
        """
        if value_snapshot is None or sector_taxonomy is None:
            return None
        if value_snapshot.asof and value_snapshot.asof > cutoff_kst.strftime("%Y%m%d"):
            return SectorPeerStanding(
                symbol=symbol, sector="", sector_code="", asof=value_snapshot.asof,
                blank_reason=(
                    f"밸류 마스터 기준일({value_snapshot.asof})이 분석 PIT 이후라 "
                    "동종 순위를 만들지 않습니다."
                ),
            )
        return build_sector_peer_standing(
            symbol,
            value_rows=value_snapshot.rows,
            sector_rows=sector_taxonomy.rows,
            asof=value_snapshot.asof,
        )

    def _preferred_rows(symbol: str) -> list[KisSectorRow]:
        """마스터에서 이 보통주의 우선주 종목들을 찾는다(이름 규칙 + 앞 5자리 코드 일치)."""
        if sector_taxonomy is None:
            return []
        base = sector_taxonomy.rows.get(symbol)
        if base is None or not base.name:
            return []
        prefix = symbol[:5]
        pattern = re.compile(
            f"^{re.escape(base.name)}{_PREFERRED_NAME_SUFFIX.pattern}$"
        )
        matched = [
            row
            for code, row in sector_taxonomy.rows.items()
            if code != symbol and code[:5] == prefix and pattern.fullmatch(row.name or "")
        ]
        # 대표 1종목 = 접미사 없는 '…우' 우선, 없으면 코드 오름차순 첫 종목(1콜 예산).
        matched.sort(key=lambda row: (row.name != f"{base.name}우", row.code))
        return matched

    def _preferred_block(
        symbol: str, price: float
    ) -> tuple[PreferredSpread | None, str | None]:
        rows = _preferred_rows(symbol)
        if not rows:
            if sector_taxonomy is None:
                return None, "우선주 괴리: 유니버스 마스터 미주입"
            return None, "우선주 괴리: 이 종목의 우선주가 마스터에 없음"
        if market_loader is not None:
            return None, "우선주 괴리: 후보 pin 재분석 경로는 KIS 시세를 호출하지 않음"
        target = rows[0]
        try:
            payload = quote_client.query(
                tr_id=quote_client.config.tr_ids.price,
                path=_PRICE_PATH,
                params={"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": target.code},
            )
        except Exception as exc:
            # 우선주 시세만 실패한 것으로 파생 섹션 전체(전고 낙폭·시총)를 BROKEN 으로 만들지 않는다.
            logger.warning("preferred quote for %s failed: %r", target.code, exc)
            return None, f"우선주 괴리: {target.code} 시세 조회 실패({type(exc).__name__})"
        output = payload.get("output") if isinstance(payload, dict) else None
        if not isinstance(output, dict):
            return None, "우선주 괴리: KIS 현재가 응답이 객체가 아님"
        preferred_price = _optional_positive_number(output.get("stck_prpr"))
        if preferred_price is None:
            return None, f"우선주 괴리: {target.code} 현재가를 읽을 수 없음"
        return PreferredSpread(
            common_symbol=symbol,
            common_price=price,
            preferred_symbol=target.code,
            preferred_name=target.name,
            preferred_price=preferred_price,
            preferred_price_as_of=request.pit_cutoff,
            discount_pct=(price - preferred_price) / price * 100.0,
            candidate_count=len(rows),
            source="kis_inquire_price+kis_sector_master",
        ), None

    def _market_cap_block(
        symbol: str, market_cap: tuple[float, str] | None
    ) -> tuple[MarketCapStanding | None, str | None]:
        """시총 + 동종(중분류) 시총 순위. 순위는 이미 디스크에 있는 두 마스터로만 만든다(0콜).

        SC-4 이전에는 "유니버스 마스터에 시총 금액이 없다"는 사유로 순위를 비웠다. SC-1② 가
        같은 마스터 zip 꼬리에서 전 유니버스 시총을 파싱해 밸류 마스터로 영속한 뒤로 그 사유는
        사실이 아니다 — 그래서 ``value_snapshot`` 이 주입되면 순위를 실제로 산출한다. 산식은
        :func:`build_sector_peer_standing` 단독 소유(스크린의 산업 그룹 키와 같은 축).
        """
        if market_cap is None:
            return None, "시총: KIS 일봉 output1 시가총액을 확보하지 못함"
        value, revision = market_cap
        row = sector_taxonomy.rows.get(symbol) if sector_taxonomy is not None else None
        sector = row.sector if row is not None and row.sector else None
        standing = _sector_rank(symbol)
        return MarketCapStanding(
            market_cap_krw=value,
            market_cap_revision=revision,
            sector=sector,
            sector_rank=standing.rank if standing is not None else None,
            sector_peer_count=standing.peer_count if standing is not None else None,
            rank_asof=standing.asof if standing is not None and standing.available else None,
            rank_blank_reason=(
                None
                if standing is not None and standing.available
                else (standing.blank_reason if standing is not None else _RANK_NO_SOURCE)
            ),
        ), None

    def derived_metrics_loader(inner: CompanyAnalysisRequest):
        """이미 pin 된 일봉·현재가에서 파생한 비교 지표(신규 소스 0 · 우선주 시세만 1콜)."""
        if market_loader is None:
            market_load, market_cap_krw, market_cap_revision = load_kis_market(inner)
            series = market_load.chart_series
            market_cap = (
                (market_cap_krw, market_cap_revision)
                if market_cap_krw is not None and market_cap_revision is not None
                else None
            )
        else:
            market_load = market_loader(inner)
            basis = market_load.payload.daily_basis
            # NOT_READY means no proven completed set. Loading its raw pin here would fabricate
            # a drawdown from the very forming/unknown bars the market loader excluded.
            series = market_load.chart_series
            if series is None and (basis is None or basis.status != "NOT_READY"):
                series = chart_store.load_by_id(market_load.payload.bar_revision)
            market_cap = pinned_market_cap
        price = market_load.payload.price
        basis = market_load.payload.daily_basis
        if (series is None or not series.bars) and (basis is None or basis.status != "NOT_READY"):
            raise SectionNoData("파생 지표 계산에 필요한 일봉 시계열 데이터 없음")

        blank_reasons: list[tuple[str, str]] = []
        drawdown = compute_drawdown_from_high(series, price) if series is not None else None
        if drawdown is None:
            blank_reasons.append(("drawdown", basis.blank_reason or "완료 일봉 시계열 없음"))
        bar_revision = series.bar_set_id if series is not None else market_load.payload.bar_revision
        preferred, preferred_blank = _preferred_block(inner.symbol, price)
        if preferred_blank is not None:
            blank_reasons.append(("preferred_spread", preferred_blank))
        market_cap_block, market_cap_blank = _market_cap_block(inner.symbol, market_cap)
        if market_cap_blank is not None:
            blank_reasons.append(("market_cap", market_cap_blank))
        revision = "derived_" + hashlib.sha256(
            (
                f"{inner.symbol}|{bar_revision}|{basis.revision if basis else ''}|{price}|"
                f"{preferred.preferred_symbol if preferred else ''}|"
                f"{preferred.preferred_price if preferred else ''}|"
                f"{market_cap_block.market_cap_krw if market_cap_block else ''}"
            ).encode()
        ).hexdigest()[:24]
        return SectionLoad(
            evidence=SourceEvidence(
                source="derived_from_pinned_bars",
                section="derived_metrics",
                revision=revision,
                member_revisions=(revision, bar_revision),
                as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=1.0,
                blank_reason=(
                    "; ".join(f"{block}: {reason}" for block, reason in blank_reasons)
                    or None
                ),
            ),
            payload=DerivedMetrics(
                as_of=inner.pit_cutoff,
                source_revision=revision,
                bar_revision=bar_revision,
                drawdown=drawdown,
                preferred_spread=preferred,
                market_cap=market_cap_block,
                blank_reasons=tuple(blank_reasons),
            ),
        )

    return produce_company_analysis(
        request,
        store=company_store,
        identity_loader=identity_loader,
        fundamentals_loader=fundamentals_loader,
        business_loader=business_loader if dart_get_bytes is not None else None,
        disclosure_loader=disclosure_loader,
        news_loader=(
            news_loader if naver_client_id and naver_client_secret else None
        ),
        # ownership 스냅샷은 investor_flows(KIS 0콜)지만 세션 목록 = 완료 일봉(quote_client 의
        # ``_daily_stage``)이라 market_loader 경로에서는 여전히 끈다. 후보 pin 이 있으면 pin 이 이긴다.
        supply_loader=(
            pinned_supply_loader
            if pinned_supply is not None
            else supply_loader if market_loader is None else None
        ),
        short_loader=short_loader if short_provider is not None else None,
        # 심화 3축은 KIS 라이브 조회 경로에서만 켠다. ``market_loader`` 가 주입된 경로(후보 pin
        # 재분석)는 quote_client 자체가 없어 KIS 를 부를 수 없다 — 없는 자격증명으로 호출을
        # 시도하는 대신 UNSUPPORTED 영수증으로 남긴다(기존 supply_loader 와 동일 게이트).
        consensus_loader=consensus_loader if market_loader is None else None,
        investor_flow_loader=investor_flow_loader if market_loader is None else None,
        short_flow_loader=short_flow_loader if market_loader is None else None,
        credit_balance_loader=credit_balance_loader if market_loader is None else None,
        # 지배구조 축은 DART 전용이라 KIS 자격증명과 무관하다 — 후보 pin 재분석 경로에서도 켠다.
        governance_loader=governance_loader,
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
        # 파생 지표는 두 경로 모두에서 켠다 — 전고 낙폭·시총은 이미 pin 된 봉만으로 계산되고,
        # KIS 콜이 필요한 우선주 축만 pin 재분석 경로에서 사유와 함께 비워진다.
        derived_metrics_loader=derived_metrics_loader,
        market_loader=market_loader or kis_market_loader,
        # 구획은 서로 다른 원천(KIS·DART·네이버·공매도 원장)을 부르므로 동시에 돈다. 공유 메모
        # 두 개는 위 잠금이 지킨다(다른 loader 가 남긴 값을 읽는 loader 는 이 두 메모뿐이다).
        concurrent_sections=concurrent_sections,
    )


__all__ = ["PreferredShareNotAnalyzed", "preferred_issuer_code", "produce_kr_company_analysis"]
