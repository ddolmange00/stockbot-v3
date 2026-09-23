"""라이브 provider 빌더 — settings → provider 조립 (scan_runner에서 추출, 2026-06-14).

scan_runner의 '라이브 wiring' 관심사(build_*_provider)를 '스캔 실행/CLI'에서 분리.
소비처 = scan_orchestration(스캔 조립)과 scan_runner(import-back).

DK-18 S8(2026-09-03, owner "krx 완전히 빼고"): KRX MDC 로그인 세션은 **전 경로에서 삭제**됐다
(계정 CD007 잠금). 이 모듈이 조립하는 KR 소스는 셋뿐이다 —
①KIS(일봉·유니버스 멤버십·캘린더·수급·분봉·호가·상태) ②KRX Open API 키 방식(전시장 일봉 벌크 —
``krx_ohlcv.configure_daily_source`` 가 이 모듈에서 1회 설치된다) ③로컬 봉 아카이브(2차).
소스가 없어진 축은 **대체하지 않고 사유를 남긴 채 omit** 한다. 공매도 **잔고**는 W11-C(2026-09-06)
에서 이 모듈 밖의 경로로 돌아왔다 — 사람이 MDC 세션으로 받아 인박스에 넣은 CSV 를 읽는
``krx_short_balance_inbox`` 이고, 네트워크를 타지 않으므로 라이브 provider 조립기인 여기가 아니라
``scan_orchestration._build_short_balance_provider_or_none`` 이 소유한다(KIS ``daily-short-sale`` 은
여전히 거래량이라 대체재가 아니다).
섹터 RS **수치축**(등락률·시총)은 S9-a 에서 ③per-date 전시장 OHLCV 캐시로 복원했다(추가 콜 0 —
``build_sector_rs_provider``). 캐시가 콜드해 창을 못 만드는 경우만
``krx_sector.SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE`` 사유로 omit 한다.
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime, timedelta
from pathlib import Path

import httpx

from stockbot.app.scan.scan_orchestrator import (
    StockStatusProvider,
)
from stockbot.market_data.sector_rs import SectorRsLookup
from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none
from stockbot.markets.kr.market_context.krx_index_history import (
    RECENT_RETRY_TRADING_DAYS_DEFAULT,
    build_kis_krx_regime_bar_source,
    build_regime_bar_source,
)
from stockbot.markets.kr.signals.dart_disclosure import DisclosureAssessment
from stockbot.markets.kr.sources.dart_client import (
    DartDisclosureProvider,
    load_disclosure_list_cached,
)
from stockbot.markets.kr.sources.dart_governance_events import (
    DEFAULT_EVENT_WINDOW_TRADING_DAYS,
    DEFAULT_SCAN_CALL_BUDGET,
    GovernanceScanTagLoader,
    event_window_begin,
)
from stockbot.markets.kr.sources.dart_piotroski_provider import DartPiotroskiProvider
from stockbot.markets.kr.sources.kis_broker_provider import KisBrokerFlowProvider
from stockbot.markets.kr.sources.kis_credit_provider import KisCreditBalanceProvider
from stockbot.markets.kr.sources.kis_frgnmem_provider import KisForeignMemberProvider
from stockbot.markets.kr.sources.kis_fundamentals import KisFundamentalsProvider
from stockbot.markets.kr.sources.kis_intraday_provider import KisIntradayBarsProvider
from stockbot.markets.kr.sources.kis_krx_fallback import KisDailyBarBackend
from stockbot.markets.kr.sources.kis_order_book_provider import KisOrderBookProvider
from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.markets.kr.sources.kis_stock_status_provider import KisStockStatusProvider
from stockbot.markets.kr.sources.kis_supply_short_providers import KisSupplyFlowProvider
from stockbot.markets.kr.sources.krx_bar_provider import KrxBarProvider
from stockbot.markets.kr.sources.krx_board_context import KrxBoardContextProvider
from stockbot.markets.kr.sources.krx_breadth_provider import KrxMarketBreadthProvider
from stockbot.markets.kr.sources.krx_factor_provider import KrxFactorMomentumProvider
from stockbot.markets.kr.sources.krx_ohlcv import DailySourceConfig, configure_daily_source
from stockbot.markets.kr.sources.krx_ohlcv_cache import (
    PRICE_BASIS_UNKNOWN,
    MarketOhlcvCache,
    calendar_dates,
)
from stockbot.markets.kr.sources.krx_rs_provider import (
    KrxRsRatingProvider,
    _anchor_as_of,
    _submarkets,
)
from stockbot.markets.kr.sources.krx_sector import (
    CAP_SOURCE_MISSING,
    CAP_SOURCE_OFFICIAL,
    CAP_SOURCE_VALUE_MASTER,
    SECTOR_RS_CROSS_SECTION_EMPTY,
    SECTOR_RS_HORIZON_SESSIONS_DEFAULT,
    SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE,
    build_sector_members,
    sector_taxonomy_from_kis_master,
)
from stockbot.markets.kr.sources.krx_universe import build_universe_fetch
from stockbot.markets.kr.sources.naver_news import NaverNewsProvider
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import KisConfigError
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.strategies.signals.enrich import (
    CreditBalanceProvider,
    DisclosureProvider,
    FundamentalsProvider,
    RsRatingProvider,
    SupplyFlowProvider,
)

log = get_logger(__name__)


def build_supply_flow_provider(
    settings: Settings, *, client: KisReadOnlyClient | None = None
) -> SupplyFlowProvider | None:
    """일별 투자자 수급 provider — **KIS 단일 소스**(RD-8.9).

    KIS ``inquire-investor``(FHKST01010900)가 유일 소스다. 구 KRX MDC 폴백
    (``KisThenKrxSupplyFlowProvider`` + ``KrxSupplyFlowProvider``)은 제거했다 — KRX 공지
    (2026-06-01)가 비공식 사설 라이브러리 이용을 금지했고, 폴백은 **켜지는 순간이 위반 순간**이라
    "죽어 있는 안전망"으로 둘 수 없다. KIS 1차는 SH-8.12 에서 실응답으로 확정된 경로다.

    ``client is None``(KIS 자격증명 부재) → **None(정직 실패)**. 조용한 대체 소스가 없으므로 수급
    태그 자체가 빠지고, 호출부(``scan_orchestration``)의 back-stop 이 그 사실을 로그로 남긴다.
    """
    from stockbot.shared.paths import krx_supply_short_cache_dir, resolve_state_dir

    if client is None:
        log.warning("supply_flow: KIS quote 키 부재 — 수급 provider omit(대체 소스 없음·태그 무생산)")
        return None
    root = krx_supply_short_cache_dir(resolve_state_dir(settings))
    return KisSupplyFlowProvider(root / "supply", client)


def build_live_provider(
    settings: Settings,
    market: str = "KR",
    *,
    client: KisReadOnlyClient | None = None,
    today_yyyymmdd: str | None = None,
) -> KrxBarProvider:
    """라이브 KR 일봉 universe-bar + 일봉 history provider — **KIS 정규 경로**(DK-18 S8-a).

    구 구현은 KRX MDC 로그인 세션을 설치한 뒤 MDC 스크래핑 백엔드로 ``KrxBarProvider``
    를 돌려주고, 캘린더 probe 가 깨질 때만 KIS 로 갈아탔다. owner 결정(2026-09-03)으로 KRX 를
    라이브 경로에서 완전히 뺐으므로 **KIS 가 1차이자 유일 소스**다 — probe·failover·로그인이
    전부 사라졌다.

    KIS read-only quote client 가 필수다. ``client`` 미주입이면 공유 quote client 를 1회
    조립한다(``_shared_quote_client_or_none`` — 앱키 rate-limit 은 전역이므로 호출부가 이미
    client 를 갖고 있으면 그것을 주입해야 한다). 자격증명 부재 → ``KisConfigError``(fail-loud:
    빈 스캔 날조 금지, 원칙 D).
    """
    if client is None:
        client = _shared_quote_client_or_none(settings)
    if client is None:
        raise KisConfigError(
            "KR daily scan requires a KIS read-only quote client (KRX MDC path removed, DK-18 S8-a)"
        )
    return build_kis_daily_provider(
        settings,
        client=client,
        market=market,
        today_yyyymmdd=today_yyyymmdd or market_trading_date(market).replace("-", ""),
    )


def build_kis_daily_provider(
    settings: Settings,
    *,
    client: KisReadOnlyClient,
    market: str = "KR",
    today_yyyymmdd: str,
) -> KrxBarProvider:
    """KIS 완료-일봉 provider 조립(멤버십 = KIS 밸류 마스터).

    구 이름 ``build_kis_fallback_provider`` — KRX 캘린더 probe 가 깨진 뒤에만 조립되던 폴백이
    2026-09-03 부터 정규 경로가 됐다(``cause`` 인자 소멸).

    조립 전에 ``build_kis_sector_taxonomy`` 를 1회 태워 밸류 마스터(``kis_value_master.json``)
    를 오늘자로 맞춘다 — 마스터 zip 은 무인증 정적 파일이라 신선하면 네트워크 0콜이고, 그
    한 파일이 곧 유니버스 멤버십 SSOT 이므로 stale 이면 신규상장이 통째로 빠진다.

    ``source_name`` 에 **멤버십 as-of 를 각인**한다: 이 문자열이 candidate 파일의
    ``data_quality.provider`` 로 그대로 떨어지므로, 8/28 동결 같은 사고가 다시 나면 파일만 봐도
    보인다(구 구현은 로그 1줄이 유일한 흔적이었고 파일에는 coverage 1.0·OK 로만 남았다).
    """
    if market != "KR":
        raise ValueError(f"KIS daily provider supports only KR, got {market!r}")
    from stockbot.shared.paths import (
        index_history_cache_path,
        kis_value_master_cache_path,
        market_ohlcv_cache_dir,
        resolve_state_dir,
    )

    state_dir = resolve_state_dir(settings)
    # 멤버십 신선화(fail-soft): 실패하면 마지막 성공 마스터로 조립하고, 그 as-of 가 아래
    # source_name·evidence 에 그대로 실려 stale 이 보이게 된다.
    build_kis_sector_taxonomy(settings, client=client)
    backend = KisDailyBarBackend(
        client,
        cache_dir=market_ohlcv_cache_dir(state_dir),
        index_cache_path=index_history_cache_path("KOSPI", state_dir),
        membership_path=kis_value_master_cache_path(state_dir),
        today_yyyymmdd=today_yyyymmdd,
    )
    # 전시장 일봉 소스 구성을 **이 조립 지점에서 1회 설치**한다(quant-reviewer S2-1).
    # ``krx_ohlcv`` 는 프로세스 전역 구성(``configure_daily_source``)을 읽는데, 구 배선은 warmup
    # CLI 만 그것을 설치했다 → 러너/스캔 프로세스에서는 항상 키 없음(``openapi_key_absent``) →
    # 아카이브(야간 배치라 최신 완료세션 없음) → ``SOURCE_STALE`` → breadth omit → 후보 파일
    # ``market_context`` 통째 결손인데 화면은 지수 캐시 폴백으로 정상처럼 보였다(조용한 결손).
    # breadth 는 캐시를 거치지 않고 ``fetch_ohlcv_by_ticker_with_source`` 를 직접 부르므로
    # 설치 지점은 캐시 조립이 아니라 여기여야 한다.
    #   1차 = KRX Open API 키(``KRX_OPENAPI_KEY``·로그인 아님) · 2차 = 기본 로컬 아카이브 ·
    #   3차 seam = KIS 일봉 history(아카이브에 없는 종목·구간 보충)
    # 키 부재는 조용히 넘기지 않고 사유를 남긴다(1차가 통째로 빠지는 사실이 로그에만 있으면 안 됨).
    _openapi_key = settings.get("KRX_OPENAPI_KEY", "") or ""
    if not _openapi_key:
        log.warning(
            "kr_daily_source: KRX_OPENAPI_KEY 부재 — 전시장 일봉 1차(Open API) 없이 로컬 아카이브만 "
            "사용(야간 배치 지연분은 SOURCE_STALE → breadth·market_context omit)"
        )
    configure_daily_source(
        DailySourceConfig(
            openapi_key=_openapi_key or None,
            archive_db=None,
            kis_history_fetch=backend.history,
        )
    )
    log.info("kis_daily_provider_assembled", extra=backend.sweep_evidence())
    provider = KrxBarProvider(
        market,
        today_yyyymmdd=today_yyyymmdd,
        submarkets=("KR",),
        source_name=f"kis_daily@membership={backend.membership_as_of}",
        by_ticker_fn=backend.by_ticker,
        history_fn=backend.history,
        calendar_fn=backend.calendar,
    )
    # 멤버십 계보를 **후보 파일 evidence** 로 흘린다(scan_run_evidence.providers). 구 구현은
    # membership_as_of 가 로그 1줄뿐이라 8/28 동결이 파일에서 안 보였다.
    def _membership_evidence() -> SourceEvidence:
        ev = backend.sweep_evidence()
        swept = bool(ev["swept"])
        complete = bool(ev["sweep_complete"])
        stale = backend.membership_as_of != today_yyyymmdd
        # 신선도가 먼저다: 멤버십 as-of 는 스윕 실행 여부와 무관하게 조립 시점에 이미 아는
        # 사실이라, 스윕 전이라고 stale 을 EMPTY 로 덮으면 "왜 비었나"가 흐려진다.
        if stale:
            health = EvidenceHealth.STALE
        elif not swept:
            health = EvidenceHealth.EMPTY
        elif not complete:
            health = EvidenceHealth.STALE
        else:
            health = EvidenceHealth.LIVE
        reasons = []
        if stale:
            reasons.append(f"membership stale (as_of={backend.membership_as_of} < {today_yyyymmdd})")
        if swept and not complete:
            reasons.append(f"sweep failed for {ev['failed_tickers']} symbol(s)")
        if not swept:
            reasons.append("universe sweep not executed in this scan")
        as_of = backend.membership_as_of
        return SourceEvidence(
            source="kis_value_master_membership",
            revision=f"membership:{as_of}:{backend.membership_size}",
            # 계약상 타임스탬프가 필요하지만 마스터가 아는 사실은 **as-of 날짜**뿐이다 — 없는
            # 시각을 지어내지 않고 그 날짜의 KST 자정으로 정규화한다(정확한 값은 revision).
            as_of=f"{as_of[:4]}-{as_of[4:6]}-{as_of[6:8]}T00:00:00+09:00" if len(as_of) == 8 else None,
            health=health,
            coverage=float(ev["sweep_coverage"]) if swept else 0.0,
            blank_reason="; ".join(reasons) or None,
            error_code="MEMBERSHIP_STALE" if stale else None,
        )

    provider.source_evidence = _membership_evidence  # type: ignore[attr-defined]
    return provider


def build_live_intraday_provider(
    settings: Settings, market: str = "KR", *, http: httpx.Client | None = None
) -> KisIntradayBarsProvider:
    """라이브 KIS 분봉(UN 통합) provider (SCAN-6 슬라이스4, INTRADAY_HOT 전용).

    trade.env의 KIS 앱키로 account-less quote 클라이언트를 빌드(계좌 없음 — KisQuoteOnlyConfig에
    계좌 필드가 없어 주문/잔고 구조적 불가). 자격증명 부재 시 build_quote_client가
    KisConfigError로 fail-loud(원칙 D: half-built 금지 — INTRADAY_HOT은 KIS 분봉이 필수이므로
    키 없으면 빈 스캔 대신 실패). scout 통과분에만 분봉 fetch(rate-limit).

    **auth probe (정직성 게이트, probe_auth=True)**: INTRADAY_HOT의 정의 능력(minute_bars)은
    KIS 토큰이 실제로 발급돼야 성립한다. 키는 있으나 토큰 발급이 전면 실패(만료/무효/KIS 인증
    장애)하면 모든 종목 분봉 fetch가 per-symbol fail-soft로 None이 되어, 실제론 인증이 한 번도
    안 됐는데 "intraday 스캔했으나 신호 없음"처럼 보이는 scan_profile=intraday_hot 파일이 쓰인다.
    조립 시점에 토큰을 1회 강제 발급해 **전면 인증 실패는 파일 쓰기 전에 KisAuthError로 시끄럽게
    실패**시킨다(ensure_runnable 능력 게이트와 동형: 능력이 실제로 없으면 빈/오인 스캔 날조 금지,
    원칙 B/D). 발급된 토큰은 in-memory 캐시로 스캔이 재사용하므로 probe 성공 후의 일시적 실패는
    여전히 per-symbol fail-soft로 흡수된다(slice4 불변식: 한 종목 transient가 스캔 전체를 안 죽임).
    http=주입(결정론 테스트, MockTransport).
    """
    client = build_quote_client(settings, http=http, probe_auth=True)
    return KisIntradayBarsProvider(client, market=market)


def build_order_book_provider(
    settings: Settings,
    market: str = "KR",
    *,
    http: httpx.Client | None = None,
    client: KisReadOnlyClient | None = None,
) -> KisOrderBookProvider:
    """라이브 KIS 호가(OBI 임밸런스) provider ("OFI" gate, T4/AB-0002, INTRADAY 전용).

    호가 임밸런스는 intraday 미시구조 스냅샷이라 장전/장후엔 무의미 → INTRADAY_HOT에서만 조립
    (build_live_intraday_provider와 동일 게이팅). 단일 스냅샷(분봉 페이지네이션 없음)이라 per-symbol
    1콜로 가볍다.

    ``client`` 주입 시 그 read-only 클라이언트를 재사용한다 — **이것이 INTRADAY_HOT의 정규
    경로다**(execute_live_scan): 분봉 provider가 이미 auth-probed 클라이언트를 빌드하므로
    (build_live_intraday_provider) 같은 토큰을 재사용해 ⑴2차 토큰 발급을 피하고 ⑵**2차 auth
    probe 실패점을 제거**한다(OBI는 additive soft 신호라 자체 조립 실패가 분봉 스캔을 막으면 안
    된다 — Codex MAJOR). 미주입(standalone) 시에만 build_quote_client로 자체 조립(자격증명
    부재 → KisConfigError로 fail-loud, 원칙 D: half-built 금지). market 인자는 호출 일관성용
    (KIS 호가는 'J' 고정, provider 내부 market_div). http=주입(결정론 테스트, MockTransport)."""
    if client is None:
        client = build_quote_client(settings, http=http, probe_auth=True)
    return KisOrderBookProvider(client)


def build_kis_master_name_fn(settings: Settings | None) -> Callable[[str], str]:
    """티커 → 한글 종목명 lookup(KIS 종목 마스터 캐시 직독 · RD-8.9).

    마스터(``kis_sector_master.json``)는 무인증 정적 zip 다운로드 산출이라 네트워크·로그인 없이
    읽힌다. 구 경로였던 KRX MDC 종목명 조회는 KRX 공지(2026-06-01) 비공식 라이브러리
    금지 대상이라 제거했다. 캐시는 **lazy 1회 로드** — 스캔 조립 순서상 마스터가 아직 없을 수 있어
    (첫 호출 시점에 ``build_kis_sector_taxonomy`` 가 이미 만들어 둔다) 생성자에서 읽지 않는다.
    부재/손상 = 빈 맵 → 이름 미해소(``""``) → 뉴스 조회 omit(fail-soft·날조 0).
    """
    from stockbot.markets.kr.sources.kis_sector_master import (
        load_master_cache,
        load_or_build_taxonomy,
    )
    from stockbot.shared.paths import (
        kis_sector_master_cache_path,
        kis_sector_names_cache_path,
        kis_value_master_cache_path,
        resolve_state_dir,
    )

    state_dir = resolve_state_dir(settings) if settings is not None else None
    cache: dict[str, str] = {}
    loaded = False

    def _read_cache() -> dict[str, str]:
        markets, _fetched_at, _asof = load_master_cache(kis_sector_master_cache_path(state_dir))
        return {
            code: row.name
            for rows in markets.values()
            for code, row in rows.items()
            if row.name
        }

    def _lookup(symbol: str) -> str:
        nonlocal cache, loaded
        if not loaded:
            loaded = True
            try:
                cache = _read_cache()
                if not cache:
                    # 캐시 자체가 없는 첫 기동 순서 — 같은 SSOT 빌더로 1회 생성한다(무인증 정적
                    # zip · KIS 콜 0). 이후 taxonomy 빌더도 같은 파일을 쓴다(이원화 0).
                    # 밸류 경로도 같이 넘겨 이 1회 다운로드가 밸류 스냅샷까지 채우게 한다(SC-1②).
                    load_or_build_taxonomy(
                        master_cache_path=kis_sector_master_cache_path(state_dir),
                        names_cache_path=kis_sector_names_cache_path(state_dir),
                        value_cache_path=kis_value_master_cache_path(state_dir),
                        client=None,
                    )
                    cache = _read_cache()
            except Exception as exc:
                log.warning("ticker_name: KIS 마스터 로드 실패 — 종목명 해소 omit: %s", exc)
                cache = {}
            if not cache:
                log.warning("ticker_name: KIS 마스터 캐시가 비어 종목명 해소 불가(뉴스 태그 omit)")
        return cache.get(symbol, "")

    return _lookup


def build_news_provider(settings: Settings) -> NaverNewsProvider | None:
    """NAVER 키가 있으면 라이브 NaverNewsProvider, 없으면 None(뉴스 태그 omit).

    키 부재 = data-honest omit(스캔은 정상, 뉴스 soft 태그만 빠짐). 키 누출 위험 없음
    (분석 키, KIS-scope 아님). 미설정도 정상 운영(원칙 D: dangling
    아님 — provider None이면 enrich_news 자체가 omit).

    종목명 해소는 KIS 마스터 캐시 lookup 을 주입한다(RD-8.9 — 구 KRX MDC 기본값 제거).
    """
    cid = settings.get("NAVER_CLIENT_ID", "")
    sec = settings.get("NAVER_CLIENT_SECRET", "")
    if not cid or not sec:
        # honest 가시화(2026-07-06 S08): 키 부재 = 뉴스 velocity·catalyst_age_sec 무생산 →
        # EVENT_CONTINUATION 자격/catalyst_confirm 게이트가 전 경로 무발동(정상·data-honest).
        log.warning("news_velocity: NAVER 키 부재 — 뉴스 태그·catalyst 인프라 omit(S08 무발동)")
        return None
    return NaverNewsProvider(cid, sec, ticker_name_fn=build_kis_master_name_fn(settings))


def build_kis_sector_taxonomy(
    settings: Settings | None,
    *,
    client: KisReadOnlyClient | None = None,
    state_dir: str | Path | None = None,
) -> object | None:
    """SH-8.15: 종목→업종 분류(KIS 마스터 1차) 로드 — 일 캐시라 정상 상태의 스캔당 네트워크 0.

    마스터 zip 자체는 **무인증 정적 다운로드**라 ``settings`` 없이도 분류를 얻는다. ``settings``
    가 있으면 quote client 를 붙여 **한글 업종명 스윕**(하루 1회·10콜)까지 갱신한다 — 클라이언트는
    기존 ``_shared_quote_client_or_none`` 을 재사용해 가동 중 러너와 같은 토큰/스로틀을 공유한다
    (새 클라이언트 생성 금지 — 앱키 rate-limit 은 전역이다).

    같은 다운로드가 **전 유니버스 밸류 스냅샷**(SC-1② ``kis_value_master.json``)까지 갱신한다 —
    시총·E/P·S/P·OP/P·B/P·ROE 는 이 마스터 레코드 안에 이미 들어 있어서 별도 소스·별도 콜이 필요
    없다. 밸류 스냅샷이 stale 이면 마스터 zip 을 다시 받는다(무인증 정적 파일 = rate-limit 0).

    전 구간 fail-soft: 실패 → None → 호출자는 구 KRX 단독 거동으로 강등(회귀 0).
    """
    from stockbot.markets.kr.sources.kis_sector_master import load_or_build_taxonomy
    from stockbot.shared.paths import (
        kis_sector_master_cache_path,
        kis_sector_names_cache_path,
        kis_value_master_cache_path,
        resolve_state_dir,
    )

    try:
        if state_dir is None and settings is not None:
            state_dir = resolve_state_dir(settings)
        if client is None and settings is not None:
            client = _shared_quote_client_or_none(settings)
        if settings is not None and client is None:
            log.warning(
                "sector_taxonomy: KIS quote 키 부재 — 업종명 스윕 생략(마스터 분류 + 마지막 성공 이름맵)"
            )
        return load_or_build_taxonomy(
            master_cache_path=kis_sector_master_cache_path(state_dir),
            names_cache_path=kis_sector_names_cache_path(state_dir),
            value_cache_path=kis_value_master_cache_path(state_dir),
            client=client,
        )
    except Exception as exc:  # fail-soft: 분류 소스 실패가 스캔을 죽이지 않음(대체 소스 없음)
        log.warning(
            "sector_taxonomy: KIS 마스터 로드 실패 — 업종 분류 omit(대체 소스 없음·구 KRX 폴백은 "
            "DK-18 S8 에서 삭제): %s", exc,
        )
        return None


def _read_only_ohlcv_cache(
    settings: Settings | None, market: str, *, state_dir: str | Path | None = None
) -> MarketOhlcvCache | None:
    """섹터 RS 수치축용 **판독 전용** 캐시 핸들 — ``warm`` 을 부르지 않으므로 네트워크·API 콜 0.

    정규 스캔에서 이 빌더는 ``build_market_ohlcv_cache`` 보다 **먼저** 조립된다(그 캐시는
    PREMARKET_DAILY 전용이기도 하다). 그래서 자기 핸들을 하나 열고 ``load_cached_trading_days``
    로 **이미 디스크에 있는 날짜만** 올린다 — 같은 파일·같은 판독 코드(SSOT)이고, 결측 날짜를
    채우는 일(fetch)은 계속 캐시 warm 소유다. 호출부가 이미 warm 된 인스턴스를 갖고 있으면
    ``ohlcv_cache`` 로 주입해 중복 판독을 없앨 수 있다.
    """
    from stockbot.shared.paths import market_ohlcv_cache_dir, resolve_state_dir

    try:
        submarkets = _submarkets(market)
    except ValueError:
        log.warning("sector_rs: unsupported market %r — 수치축 omit", market)
        return None
    if state_dir is None and settings is not None:
        state_dir = resolve_state_dir(settings)
    return MarketOhlcvCache(market_ohlcv_cache_dir(state_dir), submarkets, prefix=market)


def _sector_rs_cap_lookup(
    cache: MarketOhlcvCache,
    anchor: str,
    settings: Settings | None,
    *,
    state_dir: str | Path | None = None,
) -> Callable[[str], tuple[float | None, str]]:
    """종목 → (시가총액 KRW, 출처). 1차 = anchor 날짜 파일의 공식 MKTCAP, 2차 = 밸류 마스터.

    1차는 그 세션의 값이라 정확하고, 2차(``kis_value_master.json``)는 마스터 스냅샷 as-of 의
    값이라 근사다 — 둘을 섞되 **어느 쪽을 썼는지 세어**(:class:`SectorRsNumericStats`) 가중치의
    계보를 남긴다. 둘 다 없으면 ``(None, "")``: 가중 불가라 그 종목은 cross-section 에서 빠진다
    (0 으로 채우면 "시총 0원" 이라는 거짓이 cap-weight 로 들어간다).
    """
    from stockbot.markets.kr.sources.kis_sector_master import load_value_master_cache
    from stockbot.shared.paths import kis_value_master_cache_path, resolve_state_dir

    if state_dir is None and settings is not None:
        state_dir = resolve_state_dir(settings)
    try:
        snapshot = load_value_master_cache(kis_value_master_cache_path(state_dir))
    except Exception as exc:  # fail-soft: 폴백 소스 부재는 1차만으로 계속 간다
        log.warning("sector_rs: 밸류 마스터 시총 폴백 판독 실패(1차만 사용): %s", exc)
        snapshot = None
    value_rows = snapshot.rows if snapshot is not None else {}

    def _cap(ticker: str) -> tuple[float | None, str]:
        _turnover, cap = cache.official_values(anchor, ticker)
        if math.isfinite(cap) and cap > 0:
            return cap, CAP_SOURCE_OFFICIAL
        row = value_rows.get(ticker)
        cap_100m = getattr(row, "market_cap_100m", None) if row is not None else None
        if isinstance(cap_100m, int) and not isinstance(cap_100m, bool) and cap_100m > 0:
            return float(cap_100m) * 1e8, CAP_SOURCE_VALUE_MASTER  # 억원 → 원
        return None, CAP_SOURCE_MISSING

    return _cap


def build_sector_rs_provider(
    ref_date_yyyymmdd: str, market: str = "KR",
    *, listed_names_out: set[str] | None = None, settings: Settings | None = None,
    ohlcv_cache: MarketOhlcvCache | None = None,
    state_dir: str | Path | None = None,
) -> SectorRsLookup | None:
    """섹터 RS provider 조립 — **분류 = KIS 마스터 · 수치축 = per-date OHLCV 캐시**(DK-18 S9-a).

    RS 는 두 축이 다 있어야 성립한다: ①종목→업종 분류 ②그 세션의 종목별 등락률·시가총액.
    ①은 KIS 종목 마스터가 유일 소스다(무인증 정적 zip·콜 0). ②는 구 KRX MDC 분류 프레임이
    유일 소스였고 owner 결정으로 폐기해 S8 동안 전면 omit 이었는데, S9-a 가 **이미 스캐너가
    채워 두는 로컬 파일**로 복원했다 — 추가 API 콜 0:

    * 등락률 = ``MarketOhlcvCache`` 의 완료 세션 종가로 ``SECTOR_RS_HORIZON_SESSIONS``(기본
      :data:`SECTOR_RS_HORIZON_SESSIONS_DEFAULT` = 21 세션·UNMEASURED_PRIOR) 창 수익률. 창 양
      끝(anchor·base) 완료봉이 **둘 다** 있어야 채택한다 — 종목마다 다른 창을 쓰면 한
      cross-section 안에서 지평이 섞인다. corporate-action 갭·조정기준 혼합 series 는 캐시의
      ``history_fetch`` 가 이미 omit 한다(같은 규율 재사용).
    * 시가총액 = 같은 anchor 파일의 공식 ``official`` MKTCAP(1차) → 밸류 마스터(2차).

    이 빌더는 ``warm`` 을 부르지 않는다(판독 전용 — 결측 날짜 fetch 는 캐시 warm 소유). 캐시가
    콜드해 **완료 거래일이 2개 미만**이면 RS 를 날조하지 않고 ``None`` + 사유
    (:data:`SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE`), 창은 있으나 쓸 수 있는 종목이 0 이면
    :data:`SECTOR_RS_CROSS_SECTION_EMPTY` 로 omit 한다.

    **정직성(숨김 금지)**: 캐시 anchor 가 요청 세션보다 오래됐거나, 창이 요청 지평보다 짧거나,
    창에 v1(계보 미상·``price_basis=unknown``) 파일이 섞여 있어도 **계산은 하고** 그 사실을
    ``source_evidence()`` 의 ``health=STALE`` + ``blank_reason``/``error_code`` 로 각인한다
    (v1 파일을 버리면 이관 기간에 축이 통째로 죽는다 — ``history_fetch`` 와 같은 판정).

    **분류 축의 부산물도 계속 소비된다**: ``listed_names_out``(뉴스 관련성 필터의 상장사 사전)은
    KIS 마스터 이름에서 채운다 — 여기서 안 채우면 뉴스 필터가 조용히 사전 없이 돈다.
    """
    taxonomy = build_kis_sector_taxonomy(settings, state_dir=state_dir)
    rows, stats = sector_taxonomy_from_kis_master(taxonomy)
    log.info(
        "sector_taxonomy_source",
        extra={
            "source": "kis_master" if taxonomy is not None else "unavailable",
            "market": market,
            "ref_date": ref_date_yyyymmdd,
            "asof": getattr(taxonomy, "asof", ""),
            "fetched_at_utc": getattr(taxonomy, "fetched_at_utc", ""),
            "total": stats.total,
            "from_kis": stats.from_kis,
            "kis_code_only": stats.kis_code_only,
            "unclassified": stats.unclassified,
        },
    )
    # 상장사명 사전 부산물(2026-07-18·추가 콜 0): 뉴스 관련성 필터의 계열사 판정 — 확장 토큰이
    # 실존 타 상장사명일 때만 기각(서비스명/희귀 조사 위음성 클래스 해소). 전달 시에만 채움.
    if listed_names_out is not None:
        listed_names_out.update(row.name for row in rows.values() if row.name)

    classified = stats.from_kis + stats.kis_code_only
    horizon = max(1, (
        settings.get_int("SECTOR_RS_HORIZON_SESSIONS", SECTOR_RS_HORIZON_SESSIONS_DEFAULT)
        if settings is not None
        else SECTOR_RS_HORIZON_SESSIONS_DEFAULT
    ))
    cache = (
        ohlcv_cache
        if ohlcv_cache is not None
        else _read_only_ohlcv_cache(settings, market, state_dir=state_dir)
    )
    window = (
        cache.load_cached_trading_days(end_date=ref_date_yyyymmdd, limit=horizon + 1)
        if cache is not None
        else []
    )
    if len(window) < 2:
        log.warning(
            "sector_rs_omitted",
            extra={
                "reason": SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE,
                "market": market,
                "ref_date": ref_date_yyyymmdd,
                "classified_symbols": classified,
                "cached_window_dates": len(window),
                "detail": (
                    "sector taxonomy is available (KIS master) but the per-date OHLCV cache holds "
                    "fewer than 2 completed trading days at/below the anchor — the return axis "
                    "cannot be computed and is omitted rather than fabricated"
                ),
            },
        )
        return None

    base, anchor = window[0], window[-1]
    actual_horizon = len(window) - 1

    def _return_pct(ticker: str) -> float | None:
        # 캐시 판독 전용(네트워크 0). history_fetch 는 조정기준 혼합·CA 갭 series 를 ()로 omit
        # 하므로 그 규율이 여기서도 그대로 적용된다(같은 SSOT).
        bars = cache.history_fetch(base, anchor, ticker)
        if len(bars) < 2 or bars[0].date != base or bars[-1].date != anchor:
            return None  # 창 양 끝이 없으면 종목마다 지평이 달라진다 → 채택 금지(honest omit)
        if bars[0].close <= 0:
            return None
        return (bars[-1].close / bars[0].close - 1.0) * 100.0

    members, numeric = build_sector_members(
        rows,
        return_pct_fn=_return_pct,
        market_cap_fn=_sector_rs_cap_lookup(cache, anchor, settings, state_dir=state_dir),
    )
    basis_counts = cache.price_basis_counts(window)
    if not members:
        log.warning(
            "sector_rs_omitted",
            extra={
                "reason": SECTOR_RS_CROSS_SECTION_EMPTY,
                "market": market,
                "ref_date": ref_date_yyyymmdd,
                "anchor_date": anchor,
                "classified_symbols": classified,
                "no_return": numeric.no_return,
                "cap_missing": numeric.cap_missing,
                "detail": (
                    "the cache window exists but no classified symbol had both a usable return "
                    "series and a positive market cap — RS is omitted rather than fabricated"
                ),
            },
        )
        return None

    lookup = SectorRsLookup(members)
    ranked = lookup.sector_signals()
    log.info(
        "sector_rs_built",
        extra={
            "market": market,
            "ref_date": ref_date_yyyymmdd,
            "anchor_date": anchor,
            "base_date": base,
            "horizon_sessions": actual_horizon,
            "requested_horizon_sessions": horizon,
            "classified_symbols": numeric.classified,
            "members": numeric.members,
            "no_return": numeric.no_return,
            "cap_official": numeric.cap_official,
            "cap_value_master": numeric.cap_value_master,
            "cap_missing": numeric.cap_missing,
            "ranked_sectors": len(ranked),
            "price_basis_counts": basis_counts,
        },
    )

    def _sector_rs_evidence() -> SourceEvidence:
        """이 스캔에서 섹터 RS 축이 무엇으로 계산됐는지 — 후보 파일 evidence 로 나가는 계보.

        omit 이 아닌 **강등 상태**(anchor 지연·짧은 창·계보 미상 v1 파일·시총 폴백)를 숨기지 않고
        STALE 로 각인한다. 값은 그대로 나가되 어떤 조건에서 나왔는지가 파일에 남는다.
        """
        reasons: list[str] = []
        error_code: str | None = None
        if anchor != ref_date_yyyymmdd:
            reasons.append(f"cache anchor {anchor} older than requested {ref_date_yyyymmdd}")
            error_code = "SECTOR_RS_ANCHOR_STALE"
        if actual_horizon < horizon:
            reasons.append(
                f"return window {actual_horizon}/{horizon} sessions (cache holds fewer days)"
            )
            error_code = error_code or "SECTOR_RS_HORIZON_SHORT"
        unknown_basis = basis_counts.get(PRICE_BASIS_UNKNOWN, 0)
        if unknown_basis:
            reasons.append(
                f"price_basis=unknown on {unknown_basis}/{len(window)} window dates (v1 cache)"
            )
            error_code = error_code or "SECTOR_RS_PRICE_BASIS_UNKNOWN"
        if numeric.cap_value_master:
            reasons.append(
                f"market cap fell back to the KIS value master for "
                f"{numeric.cap_value_master}/{numeric.members} member(s)"
            )
        return SourceEvidence(
            source="sector_rs",
            revision=(
                f"anchor:{anchor}:base:{base}:h{actual_horizon}:"
                f"{numeric.members}/{numeric.classified}:sectors{len(ranked)}"
            ),
            # 계약상 as_of 는 타임스탬프여야 하는데 이 축이 아는 사실은 **완료 세션 날짜**뿐이다 —
            # 없는 시각을 지어내지 않고 그 날짜의 KST 자정으로 정규화한다(정확한 값은 revision).
            as_of=_anchor_as_of(anchor),
            health=EvidenceHealth.STALE if error_code else EvidenceHealth.LIVE,
            coverage=(numeric.members / numeric.classified) if numeric.classified else 0.0,
            blank_reason="; ".join(reasons) or None,
            error_code=error_code,
        )

    lookup.source_evidence = _sector_rs_evidence  # type: ignore[attr-defined]
    return lookup


def build_sector_rs_lookup_for_session(
    now: datetime, market: str = "KR", *,
    calendar_lookback_days: int = 30,
    listed_names_out: set[str] | None = None,
    settings: Settings | None = None,
    state_dir: str | Path | None = None,
) -> SectorRsLookup | None:
    """최신 완료 KR 세션 anchor 로 sector RS lookup 을 1회 build(observe/order 조립 boot 용·슬라이스 A).

    스캔은 ``KrxBarProvider.latest_completed_date`` 로 anchor 를 얻지만, observe/order 조립은 그 provider
    를 갖지 않는다 → 같은 look-ahead-safe 로직(거래일 캘린더 + ``latest_completed_session``,
    ``KrxBarProvider._cutoff`` 미러)으로 anchor 를 재현한다: anchor = 15:30 KST 마감 후엔 오늘, 그 전엔
    직전 거래일 — 미완료 세션 혼입(look-ahead) 구조적 차단. exit_forecast 의 sector_bias 는 **전일 RS**
    (day-cached·프로세스 일일 재기동)라 boot 1회 build 로 충분.

    S9-a 부터 위임 대상 ``build_sector_rs_provider`` 가 per-date OHLCV 캐시로 **실제 RS 를 돌려준다**
    (구 DK-18 S8 상태 = 수치축 소스 부재로 항상 ``None``). 캐시가 콜드하면 여전히 ``None`` 이고
    사유가 로그에 남는다. 여기서 KIS 마스터 일 캐시(업종·이름·밸류)도 함께 warm 된다. 캘린더
    기본값은 XKRX 로컬 세션 테이블이라 네트워크 0 이다.

    fail-soft: 캘린더/분류 조립 실패 = None(sector_bias 0·byte-inert). 두 조립 경로(observe main·
    build_order_runtime)의 단일 진입점. ``state_dir`` 를 주면 ``settings`` 없이도 마스터·밸류·OHLCV
    캐시가 그 디렉터리를 쓴다(주문 런타임 = ``runtime.partition.state_dir``) — 기본값(CWD 상대
    ``data/state``)으로 떨어뜨리면 설정된 state 디렉터리와 split-brain 이 난다.
    """
    try:
        from stockbot.markets.kr.calendar.market_session import latest_completed_session
        from stockbot.markets.kr.sources.krx_bar_provider import _default_calendar_fn

        today = market_trading_date("KR").replace("-", "")
        start = (
            datetime.strptime(today, "%Y%m%d") - timedelta(days=calendar_lookback_days)
        ).strftime("%Y%m%d")
        dates = []
        for d in _default_calendar_fn(start, today):
            try:
                dates.append(datetime.strptime(d, "%Y%m%d").date())
            except (ValueError, TypeError):
                continue
        cutoff = latest_completed_session(now, dates)
        if cutoff is None:
            return None
        return build_sector_rs_provider(
            cutoff.strftime("%Y%m%d"), market,
            listed_names_out=listed_names_out, settings=settings, state_dir=state_dir,
        )
    except Exception as exc:  # fail-soft: anchor/분류 실패가 조립을 죽이지 않음(sector_bias 0)
        log.warning("sector_rs lookup for session skipped (fail-soft): %s", exc)
        return None


def build_market_ohlcv_cache(
    settings: Settings, *, latest_completed_date: str, market: str = "KR"
) -> MarketOhlcvCache | None:
    """per-date 전시장 OHLCV 캐시를 조립·증분 warm 해 RS/factor 가 공유(per-symbol fetch 대체).

    ``MARKET_OHLCV_CACHE_ENABLED``(기본 true)로 킬. lookback = factor 620봉을 덮는
    ``MARKET_OHLCV_LOOKBACK_DAYS``(기본 620 cal). 런타임은 ``MARKET_OHLCV_RUNTIME_MAX_FETCH``(기본
    5)로 **최신 결측만** 증분 fetch(non-blocking) — 콜드 캐시의 full backfill 은 별도 warmup CLI
    (``python -m trade.observe.providers.krx_ohlcv_cache``)가 out-of-band 로 채운다.

    **이 캐시에는 writer 가 둘**이고 둘 다 MDC 로그인을 쓰지 않는다(DK-18):
    ①``warm`` 의 per-date 벌크 = ``krx_ohlcv.fetch_ohlcv_by_ticker_with_source``(S8-b 로 KRX Open
    API 키 방식 + 로컬 봉 아카이브로 이관 — MDC 로그인 아님) ②KIS 일봉 스윕의 write-through
    (``KisDailyBarBackend._write_through`` — S8-a). 둘 다 **원주가**이고(S8-e 로 스윕의 조정기준을
    캐시 계약에 맞췄다), 같은 날짜 파일은 absent-check + 선점 우선순위(Open API > 아카이브 >
    스윕, 결손 심볼만 보충)로 보호되므로 충돌하지 않고 한쪽이 죽어도 다른 쪽이 캐시를 전진시킨다.

    반환 캐시를 RS·factor 빌더에 함께 주입해 한 벌크 스냅샷 세트를 공유(중복 fetch·메모리 방지).
    """
    if not settings.get_bool("MARKET_OHLCV_CACHE_ENABLED", True):
        return None
    from stockbot.shared.paths import market_ohlcv_cache_dir, resolve_state_dir

    state_dir = resolve_state_dir(settings)
    try:
        submarkets = _submarkets(market)
    except ValueError:
        log.warning("market_ohlcv_cache: unsupported market %r — cache disabled", market)
        return None
    cache = MarketOhlcvCache(market_ohlcv_cache_dir(state_dir), submarkets, prefix=market)
    lookback = settings.get_int("MARKET_OHLCV_LOOKBACK_DAYS", 620)
    max_fetch = settings.get_int("MARKET_OHLCV_RUNTIME_MAX_FETCH", 5)
    dates = calendar_dates(latest_completed_date, lookback)
    fetched = cache.warm(dates, max_fetch=max_fetch)
    # ``fetched=0`` 하나만으로는 "결측이 없었다"와 "결측을 전부 실패했다"가 구분되지 않는다
    # (quant-reviewer S3). 창 안에 실제로 캐시된 **거래일 수**를 같이 남겨 둘을 가른다 — 디스크
    # 판독만 하는 read-only 조회라 네트워크 0 이고, warm 이 이미 메모리에 올린 것은 재로드하지
    # 않는다. 창 전체가 비어 있으면 RS·factor history 가 통째로 죽는 상태라 WARNING 으로 올린다.
    cached_trading_days = len(
        cache.load_cached_trading_days(since=dates[0], end_date=dates[-1])
    ) if dates else 0
    # 창 안 날짜들의 **조정기준 분포**(S8-e). v1 잔존 파일은 ``unknown`` 으로 잡히므로 이관 진행률이
    # 그대로 보이고, ``raw`` 와 ``adjusted`` 가 동시에 있으면 그 창의 시계열은 기준이 섞인 것이다
    # (그 종목들은 ``history_fetch`` 가 omit 한다 — 조용한 혼합 금지).
    basis_counts = cache.price_basis_counts(dates) if dates else {}
    log.info(
        "market_ohlcv_cache_warm",
        extra={
            "market": market,
            "lookback_days": lookback,
            "window_dates": len(dates),
            "fetched_this_scan": fetched,
            "cached_trading_days_in_window": cached_trading_days,
            "runtime_max_fetch": max_fetch,
            "price_basis_counts": basis_counts,
        },
    )
    if len({b for b in basis_counts if b != "unknown"}) > 1:
        log.warning(
            "market_ohlcv_cache_basis_mixed_window",
            extra={
                "market": market,
                "price_basis_counts": basis_counts,
                "detail": (
                    "the lookback window holds more than one confirmed price basis — affected "
                    "symbols are omitted from RS/factor instead of being silently spliced"
                ),
            },
        )
    if cached_trading_days == 0:
        log.warning(
            "market_ohlcv_cache_empty",
            extra={
                "market": market,
                "window_dates": len(dates),
                "fetched_this_scan": fetched,
                "detail": (
                    "no cached trading day in the lookback window — RS/factor history is empty for "
                    "this scan (cold cache or every bulk fetch failed), not 'nothing was missing'"
                ),
            },
        )
    return cache


def build_rs_rating_provider(
    settings: Settings,
    *,
    latest_completed_date: str,
    market: str = "KR",
    ohlcv_cache: MarketOhlcvCache | None = None,
    universe_fetch: Callable[[str, str], list] | None = None,
) -> RsRatingProvider | None:
    """라이브 KRX IBD RS Rating provider(T4/AB-0002, **PREMARKET_DAILY 전용**).

    per-stock cross-sectional momentum(1-99). latest_completed_date(YYYYMMDD, 최신 완료 세션)를
    anchor로 top-N 유동 종목의 **수정주가** 일봉(252+봉)을 lazy하게 1회 fetch → RS 맵 구성 →
    종목→자기 RS 룩업. 유니버스·history 는 KIS 파생 캐시에서 온다. per-symbol fetch가 비싸므로(top_n개
    by_date 호출) 08:30 premarket 배치에서만 게이트(CLOSE_REVIEW/INTRADAY 부적합).

    top_n은 env(RS_RATING_TOP_N)로 튜닝 가능, 기본 500(유동성 상위만 = 스캐너가 실제 트레이드하는
    cross-section). 데이터 부재/유니버스 fetch 실패는 provider 내부서 빈 맵(전 종목 None, honest)으로
    흡수 → 항상 provider 반환(omit은 enrich_rs_rating이 None vote에서 처리). market="KR"=KOSPI+KOSDAQ.
    """
    top_n_raw = settings.get("RS_RATING_TOP_N", "") or ""
    try:
        top_n = int(top_n_raw) if top_n_raw else 500
    except ValueError:
        log.warning("rs_rating: RS_RATING_TOP_N=%r invalid — defaulting to 500", top_n_raw)
        top_n = 500
    # cache-backed history (per-date bulk cache) replaces the per-symbol by_date fetch — the same
    # completed closes without top_n network calls. Cold cache → short series → honest empty (as
    # before, but fast — no 180s budget burn / KRX reset). None cache → legacy per-symbol fallback.
    history_fetch = ohlcv_cache.history_fetch if ohlcv_cache is not None else None
    from stockbot.shared.paths import resolve_state_dir

    # universe_fetch 미주입 = 이 빌더가 자체 인스턴스를 만든다(standalone). 정규 스캔 경로는
    # scan_orchestration 이 **RS·factor 공용 인스턴스 하나**를 주입해 중복 조달을 없앤다.
    return KrxRsRatingProvider(
        latest_completed_date, top_n=top_n, market=market, history_fetch=history_fetch,
        universe_fetch=universe_fetch or build_universe_fetch(resolve_state_dir(settings)),
    )


def build_factor_momentum_provider(
    settings: Settings,
    *,
    latest_completed_date: str,
    market: str = "KR",
    ohlcv_cache: MarketOhlcvCache | None = None,
    universe_fetch: Callable[[str, str], list] | None = None,
) -> KrxFactorMomentumProvider:
    """라이브 KRX residual/dynamic 모멘텀 provider(V2 factor port, **PREMARKET_DAILY 전용**).

    잔차 모멘텀(Blitz-Huij-Martens, KOSPI beta hedge) + 변동성-스케일 모멘텀(Daniel-Moskowitz).
    RS rating과 동형으로 top-N 유동 종목의 **수정주가** 일봉(252+봉)을 lazy하게 1회 fetch + KOSPI
    지수 시계열(1001, beta hedge)을 1회 fetch → 두 cross-section 맵 구성. per-symbol fetch가
    비싸므로(top_n개 by_date) 08:30 premarket 배치에서만 게이트(RS rating과 동일 cadence).

    top_n은 RS_RATING_TOP_N env를 공유(같은 유동성 풀 = 같은 cross-section 벤치마크). 잔차
    모멘텀의 KOSPI 지수 spine 은 S8-b 에서 로컬 아카이브 ``index_bars`` 로 이관돼 MDC 로그인을
    쓰지 않는다. 데이터/지수 fetch 실패는 provider 내부서 빈 맵(전 종목 None, honest)으로
    흡수 → 항상 provider 반환(omit은 enrich가 None vote에서 처리). market="KR"=KOSPI+KOSDAQ.
    """
    top_n_raw = settings.get("RS_RATING_TOP_N", "") or ""
    try:
        top_n = int(top_n_raw) if top_n_raw else 500
    except ValueError:
        log.warning("factor_momentum: RS_RATING_TOP_N=%r invalid — defaulting to 500", top_n_raw)
        top_n = 500
    # Same per-date OHLCV cache as RS (shared instance) replaces the per-symbol by_date fetch. The
    # KOSPI index history (beta hedge) stays a single direct fetch. Cold cache → honest empty.
    history_fetch = ohlcv_cache.history_fetch if ohlcv_cache is not None else None
    from stockbot.shared.paths import resolve_state_dir

    # 지수 spine 허용 지연(세션). 기본 1 = 아카이브 EOD 배치가 하루 늦는 정상 상태까지만 허용하고,
    # 그 이상이면 residual 이 최근 구간을 못 본 채 계산된 것이라 evidence 를 STALE 로 강등한다
    # (DK-18 S8-e · 측정 전 prior 이므로 env 로 조정 가능).
    spine_lag = settings.get_int("FACTOR_INDEX_SPINE_MAX_LAG_SESSIONS", 1)
    return KrxFactorMomentumProvider(
        latest_completed_date, top_n=top_n, market=market, history_fetch=history_fetch,
        universe_fetch=universe_fetch or build_universe_fetch(resolve_state_dir(settings)),
        spine_max_lag_sessions=max(0, spine_lag),
    )


def build_market_breadth_provider(
    *, latest_completed_date: str, market: str = "KR"
) -> KrxMarketBreadthProvider:
    """라이브 KRX 시장 폭(breadth) provider(V2 breadth_engine port, daily profile).

    최신 완료 세션의 전종목 스냅샷(open/close/시총)으로 advance/decline + top-N 시총 쏠림 →
    1회 regime 산출. **scan-level CONTEXT로만 소비**(Codex MAJOR): scan_orchestrator가 스캔당 1회
    get_market_breadth()로 읽어 snapshot.health를 로그로 남기고, 후보 engine_votes에는 절대 안 찍는다
    (market-wide regime을 per-tag promotion이 stock-selection edge로 오승격하는 것 방지). per-symbol
    fetch 없음(전종목 스냅샷 1회/서브마켓 = sector RS와 동형, rate-limit 가벼움) → daily profile에서
    주입. 데이터 부재/소표본은 provider 내부서 None으로 흡수(orchestrator가 omit).
    전종목 스냅샷 fetch 는 ``krx_ohlcv`` 소스 체인(KRX Open API 키 1차 → 로컬 아카이브 2차)이며
    MDC 로그인을 쓰지 않는다(S8-b). 그 구성은 ``build_kis_daily_provider`` 가 프로세스당 1회
    설치한다 — 미설치면 1차가 통째로 빠져 ``SOURCE_STALE`` → breadth omit 이 된다."""
    return KrxMarketBreadthProvider(latest_completed_date, market=market)


def build_board_context_provider(
    *,
    latest_completed_date: str,
    market: str = "KR",
    client: KisReadOnlyClient | None = None,
    state_dir=None,
) -> KrxBoardContextProvider:
    """라이브 board-context provider(flow/03 F7-A, daily profile) — build_market_context 입력.

    SH-8.16(owner 2026-07-22 *"그것도 kis로 바꿔"*): 지수·수급을 **KIS 1차**로 전환.
    - 지수 일봉 = SH-8.11 KIS 1차 캐시(``index_history_cache_path``)를 read-only 로 재사용(백필은
      SH-8.11 regime feed 소관 — 여기서 재fetch 0·이원화 0).
    - 투자자 순매수 = KIS 시장 전체(``FHPTJ04040000``, ``client`` 주입) **단일 소스**(RD-8.9 에서
      구 board 단위 폴백 제거). ``client`` = 공유 read-only quote client(P2-5 limiter 공유 — 새
      클라이언트 금지). 부재면 flow 축 omit + ``blank_reasons`` 사유(정직 실패·대체 소스 없음).
    board별 trend/volatility/kr_flow **soft cohort** sub-state(랭킹·게이트 무영향·trade-inert).
    breadth 처럼 스캔당 1회 소비(lazy). market="KR"만 지원."""
    return KrxBoardContextProvider(
        latest_completed_date,
        market=market,
        kis_client=client,
        state_dir=state_dir,
    )


def _shared_quote_client_or_none(settings: Settings) -> KisReadOnlyClient | None:
    """P2-5: soft-신호 provider들이 공유할 단일 quote client (자격증명 부재 → None).

    이전엔 fundamentals/credit/status 빌더가 **각자** build_quote_client를 호출해 client마다
    별도 KisRateLimiter가 생겼다 — P2-4의 "프로세스당 하나의 스로틀" 의도가 스캐너 안에서
    단편화(Codex /codex-review 적발). 호출부가 이걸 1회 만들어 주입하면 스캔 프로세스의 모든
    soft-신호 KIS 콜이 한 limiter/토큰을 공유한다(토큰은 P2-3 디스크캐시로 이미 1발급).
    """
    try:
        return build_quote_client(settings)
    except KisConfigError:
        return None


# App-only surface refresh도 스캐너와 같은 계정없는 quote-client 조립 규칙을 써야 한다. 비공개
# 이름을 타 계층에서 import하지 않도록 공개 별칭을 둔다(기존 내부 호출과 하위 호환 유지).
build_shared_quote_client_or_none = _shared_quote_client_or_none


def build_fundamentals_provider(
    settings: Settings,
    *,
    client: KisReadOnlyClient | None = None,
    as_of_yyyymmdd: str | None = None,
) -> FundamentalsProvider | None:
    """라이브 KIS + 선택형 DART 재무 provider(T6, daily profile 전용).

    ``client`` 주입 시 그 read-only 클라이언트를 재사용한다(P2-5 limiter 공유 정규 경로).
    미주입(standalone) 시 자체 조립 — 자격증명 부재 → None(omit, KisConfigError soft 처리:
    펀더는 보조 신호라 스캔 중단 금지). DART 키와 PIT 기준일이 함께 있으면 한 annual filing의
    current/prior 묶음을 Piotroski 우선 입력으로 추가한다. DART 값 하나를 KIS 필드에 overlay하지 않는다.
    DART 부재/실패 시 기존 KIS 전체 묶음으로 fail-soft 강등한다."""
    if client is None:
        client = _shared_quote_client_or_none(settings)
    if client is None:
        log.warning("fundamentals: KIS quote 키 부재 — Piotroski/SUE 태그 omit")
        return None
    kis_provider = KisFundamentalsProvider(client)
    dart_key = settings.get("DART_API_KEY", "") or ""
    if not dart_key or as_of_yyyymmdd is None:
        return kis_provider

    from stockbot.shared.paths import resolve_observe_dir

    def _get_bytes(url: str, params: dict[str, str]) -> bytes:
        return httpx.get(url, params=params, timeout=30.0).content

    def _get_json(url: str, params: dict[str, str]) -> dict:
        return httpx.get(url, params=params, timeout=30.0).json()

    return DartPiotroskiProvider(
        kis_provider,
        api_key=dart_key,
        get_bytes=_get_bytes,
        get_json=_get_json,
        cache_dir=resolve_observe_dir(settings) / "dart_analysis_cache",
        as_of_yyyymmdd=as_of_yyyymmdd,
    )


def build_credit_provider(
    settings: Settings, *, client: KisReadOnlyClient | None = None
) -> CreditBalanceProvider | None:
    """라이브 KIS 신용잔고 provider(**daily profile 전용** — 신용잔고는 daily cadence).

    ``client`` 주입 시 재사용(P2-5 limiter 공유 정규 경로); 미주입 시 자체 조립.
    자격증명 부재 → None(omit, soft: 신용잔고는 보조 신호라 스캔 중단 금지).
    probe(daily-credit-balance FHPST04760000)로 응답 필드 라이브 검증 완료(원칙 A)."""
    if client is None:
        client = _shared_quote_client_or_none(settings)
    if client is None:
        log.warning("credit_balance: KIS quote 키 부재 — 신용잔고 급감 태그 omit")
        return None
    return KisCreditBalanceProvider(client)


def build_status_provider(
    settings: Settings, *, client: KisReadOnlyClient | None = None
) -> StockStatusProvider | None:
    """라이브 KIS 종목상태 HARD-filter provider(R1 — 全 라이브 profile, 거래정지/관리는 시점 무관 거래불가).

    ``client`` 주입 시 재사용(P2-5 limiter 공유 정규 경로); 미주입 시 자체 조립. 자격증명 부재 →
    None(omit, soft: 키 없으면 status 필터 미적용=레거시 동작이고 빈 스캔 만들지 않음).
    probe(inquire-price FHKST01010100, 2026-06-01 paper)로 상태 필드 라이브 검증 완료(원칙 A).
    ⚠️상태 캐시는 per-scan 인스턴스 유지(장중 거래정지 포착) — 종일 캐시는 안전상 금지(P2-5 기각)."""
    if client is None:
        client = _shared_quote_client_or_none(settings)
    if client is None:
        log.warning("stock_status: KIS quote 키 부재 — 거래정지/관리 hard 필터 omit")
        return None
    return KisStockStatusProvider(client)


def build_broker_provider(
    settings: Settings,
    *,
    client: KisReadOnlyClient | None = None,
) -> KisBrokerFlowProvider:
    """라이브 KIS 거래원(회원사) provider(**INTRADAY_HOT 전용** — 회원사 누적은 장중 갱신).

    거래원 외국계 우위는 intraday-ish 스냅샷(회원사 누적 장중 갱신) → 분봉/OBI와 같은 INTRADAY_HOT
    게이트에서만 조립(장전/장후 마감 스냅샷은 거래원 흐름 측정 의미 약함). 외국계 순매수는 보조 soft
    신호(family 비움)라 required_capabilities에 추가하지 않는다 — additive enrichment.

    ``client`` 주입 시 그 read-only 클라이언트를 재사용한다(INTRADAY_HOT 정규 경로): 분봉 provider가
    이미 auth-probed 클라이언트를 빌드하므로 같은 토큰을 재사용해 2차 토큰 발급·2차 auth probe 실패점을
    제거한다(OBI build_order_book_provider와 동형, Codex MAJOR). 미주입(standalone) 시에만
    build_quote_client로 자체 조립(자격증명 부재 → KisConfigError로 fail-loud, 원칙 D).
    probe(inquire-member FHKST01010600)로 glob_*/seln_mbcr_glob_yn 필드 라이브 검증 완료(원칙 A)."""
    if client is None:
        client = build_quote_client(settings, probe_auth=True)
    return KisBrokerFlowProvider(client)


def build_foreign_member_provider(
    settings: Settings,
    *,
    client: KisReadOnlyClient | None = None,
) -> KisForeignMemberProvider:
    """라이브 KIS 외국계 거래원 추세 provider(**INTRADAY_HOT 전용** — 장중 갱신).

    외국계 순매수 증감 추세는 보조 soft 신호(family 비움)라 required_capabilities에 추가하지
    않는다. ``client`` 주입 시 분봉 provider의 auth-probed read-only client를 재사용해 2차 토큰
    발급·2차 auth probe 실패점을 제거한다. 미주입(standalone) 시에만 quote client를 자체 조립한다.
    """
    if client is None:
        client = build_quote_client(settings, probe_auth=True)
    return KisForeignMemberProvider(client)


@dataclass(frozen=True)
class _WindowedDisclosure:
    """DartDisclosureProvider를 (bgn,end) 윈도우 baked-in DisclosureProvider로 어댑트.

    DisclosureProvider Protocol은 get_disclosure_risk(symbol)만 받으므로(uniform enrich seam),
    공시검색 날짜윈도우는 스캔 as_of 기준으로 여기서 고정한다(per-symbol 1콜).

    S12-e: 같은 어댑터가 거버넌스 이벤트 종류(``get_governance_tags``)도 낸다 — enrich 층이
    ``getattr`` 선택 seam 으로 소비한다. provider 를 하나 더 만들지 않는 이유는 corp_code 매핑과
    list.json 캐시를 **한 벌만** 두기 위해서다(두 벌이면 서로 다른 날의 매핑이 섞여 캐시가 빗나가고
    같은 DART 를 두 번 부른다)."""

    inner: DartDisclosureProvider
    bgn_de: str
    end_de: str
    governance: GovernanceScanTagLoader | None = None

    def get_disclosure_risk(self, symbol: str) -> DisclosureAssessment | None:
        return self.inner.get_assessment(symbol, bgn_de=self.bgn_de, end_de=self.end_de)

    def get_governance_tags(self, symbol: str) -> tuple[str, ...] | None:
        """창 내 거버넌스 이벤트 종류 코드. None=미평가(매핑/조회 실패·예산 소진)."""
        if self.governance is None:
            return None
        return self.governance.get_event_kinds(symbol)


def build_disclosure_provider(
    settings: Settings,
    *,
    as_of_yyyymmdd: str,
    scan_yyyymmdd: str | None = None,
    lookback_days: int = 90,
) -> DisclosureProvider | None:
    """라이브 DART 부정공시 provider(T6, **daily profile 전용** — 공시는 daily-cadence).

    trade 러너 env 의 DART_API_KEY(분석키, KIS-scope 아님)로 corpCode 매핑 + list.json 공시검색을
    바인딩한다 — 이 provider 는 scan_runner(--env-file=trade 러너 env)가 빌드하므로 키는 **런타임이
    읽는 trade 러너 env** 에 있어야 한다(discord 표면 env 아님 — warmup regime 과 동일 오귀속 정정
    2026-07-14). 키 부재 → None(omit, 부정공시는 보조 신호라 스캔 중단 금지). probe(scripts/probe_dart.py)로
    응답 구조 라이브 검증 완료.

    F 등록부 항목 'F' (DART risk as-of scan-time 분리, owner 위임 판정 2026-07-06): 가격/측정 앵커는
    완료봉(``as_of_yyyymmdd``)이지만 부정공시 필터의 검색 윈도우 end는 **scan-time(오늘,
    ``scan_yyyymmdd``)** 로 분리한다 — 주말/장전 스캔에서 완료봉(예: 금요일) 이후 접수된 상폐·횡령
    공시를 놓치던 fail-open을 폐쇄한다. 공시는 접수 시점에 공개되는 정보라 미래봉 look-ahead가 아니다.
    ``scan_yyyymmdd`` 미주입(레거시 호출) → end = ``as_of_yyyymmdd``(기존 동작). 윈도우 =
    [end-lookback, end](DartSeverityParams.max_age_days=90과 정렬)."""
    key = settings.get("DART_API_KEY", "") or ""
    if not key:
        log.warning("disclosure: DART_API_KEY 부재 — 부정공시 태그 omit")
        return None

    def _get_bytes(url: str, params: dict[str, str]) -> bytes:
        return httpx.get(url, params=params, timeout=30.0).content

    def _get_json(url: str, params: dict[str, str]) -> dict:
        return httpx.get(url, params=params, timeout=30.0).json()

    from stockbot.shared.paths import resolve_observe_dir

    # 조회창 산식은 provider 와 governance 조회기가 **같은 변수**를 봐야 캐시 파일이 겹친다.
    history_lookback_days = max(450, lookback_days)
    inner = DartDisclosureProvider(
        key,
        get_bytes=_get_bytes,
        get_json=_get_json,
        cache_dir=resolve_observe_dir(settings) / "dart_analysis_cache",
        history_lookback_days=history_lookback_days,
    )
    end_de = scan_yyyymmdd if scan_yyyymmdd is not None else as_of_yyyymmdd
    bgn_de = (
        datetime.strptime(end_de, "%Y%m%d").date() - timedelta(days=lookback_days)
    ).strftime("%Y%m%d")
    return _WindowedDisclosure(
        inner, bgn_de, end_de,
        governance=_build_governance_scan_loader(
            settings,
            inner=inner,
            api_key=key,
            get_json=_get_json,
            cache_dir=resolve_observe_dir(settings) / "dart_analysis_cache",
            bgn_de=bgn_de,
            end_de=end_de,
            history_lookback_days=history_lookback_days,
        ),
    )


def _build_governance_scan_loader(
    settings: Settings,
    *,
    inner: DartDisclosureProvider,
    api_key: str,
    get_json: Callable[[str, dict[str, str]], dict],
    cache_dir,
    bgn_de: str,
    end_de: str,
    history_lookback_days: int,
) -> GovernanceScanTagLoader | None:
    """S12-e 거버넌스 스캔 태그 조회기(가중 0 관측축). env 로 끌 수 있다.

    ``DART_GOVERNANCE_SCAN_TAGS=false`` -> None(태그 0·콜 0, 종전 동작). 창·예산도 env 노브다:
    ``DART_GOVERNANCE_EVENT_WINDOW_TRADING_DAYS``(기본 20 · UNMEASURED_PRIOR) ·
    ``DART_GOVERNANCE_SCAN_CALL_BUDGET``(기본 400 · 스캔 1회 상한, 실측 소요 113).

    두 seam 을 **disclosure provider 것 그대로** 넘긴다(이원화 금지):
    ①corp_code 매핑 = ``inner`` 가 이미 받아 둔 그 맵. ``DartDisclosureProvider`` 에 공개
      공개 접근자 ``corp_code_map`` 을 공유한다 — 별도 맵을 만들면 두 축이 다른 날의 매핑을
      보고 같은 종목에 다른 corp_code 를 써 캐시가 통째로 빗나간다(공개 접근자 추가는 별건 제안).
    ②list.json = ``get_assessment`` 이 쓴 것과 **같은 캐시 파일**. 조회창 산식(``min(bgn_de,
      end-history_lookback)``)을 그대로 복제하고, 어긋나면 list.json 이 두 번 불린다 —
      ``test_live_providers`` 가 "두 메서드 합쳐 list.json 1콜"로 그 어긋남을 잡는다.
    """
    if not settings.get_bool("DART_GOVERNANCE_SCAN_TAGS", True):
        return None
    trading_days = settings.get_int(
        "DART_GOVERNANCE_EVENT_WINDOW_TRADING_DAYS", DEFAULT_EVENT_WINDOW_TRADING_DAYS
    )
    if trading_days < 1:
        log.warning(
            "dart_governance_scan_window_invalid",
            extra={"value": trading_days, "note": "governance scan tags disabled"},
        )
        return None
    history_begin = (
        datetime.strptime(end_de, "%Y%m%d").date() - timedelta(days=history_lookback_days)
    ).strftime("%Y%m%d")
    query_begin = min(bgn_de, history_begin)
    return GovernanceScanTagLoader(
        get_json,
        api_key,
        corp_codes=inner.corp_code_map,
        records_for=lambda corp: load_disclosure_list_cached(
            get_json, api_key, corp, query_begin, end_de,
            cache_dir / f"disclosures_{corp}_{query_begin}_{end_de}.json",
        ),
        cache_dir=cache_dir,
        as_of_yyyymmdd=end_de,
        event_begin_yyyymmdd=event_window_begin(
            end_de, trading_days=trading_days, calendar=xkrx_calendar_or_none()
        ),
        call_budget=settings.get_int(
            "DART_GOVERNANCE_SCAN_CALL_BUDGET", DEFAULT_SCAN_CALL_BUDGET
        ),
    )


def build_krx_regime_bar_source(
    settings: Settings,
    *,
    cache_path,
    market: str = "KOSPI",
    idx_name: str = "코스피",
    max_fetch_per_call: int | None = None,
    client: KisReadOnlyClient | None = None,
    retry_window_trading_days: int | None = None,
):
    """지수 일봉 백필 bar_source(KospiRegimeFeed 주입용·I4b·§14 — SH-8.11 이후 **KIS 1차·KRX 폴백**).

    SH-8.11(owner 2026-07-22 — *"kis가 더 정확하고 잘 데이터 제공해주는거 아니냐? 왜자꾸 krx 고집"*):
    코스닥이 KRX 스크래핑에서 5거래일 연속 결손이던 그 시각 KIS 는 전부 정상 반환했다(실측 근거는
    ``krx_index_history`` 모듈 docstring). ``KRX_OPENAPI_KEY``(env)는 여전히 필수 — KRX 는 **폴백**
    경로로 존속하므로 그 키가 있어야 폴백까지 갖춘 소스가 만들어진다(부재 → None=fail-soft,
    KospiRegimeFeed 는 KIS 직결/inert 기존 거동 유지·회귀 0, dart 선례[build_disclosure_provider] 동형).
    KIS quote client 는 ``_shared_quote_client_or_none``(자격증명 부재 → None)로 얻고, 얻지 못하면
    구 KRX 단독 경로(``build_regime_bar_source``)로 자동 강등(회귀 0).
    ``max_fetch_per_call``: 런타임 배선=소값(tick-블록 방지)·warmup=None(bulk).
    ``KRX_INDEX_RETRY_WINDOW_TRADING_DAYS``(기본 10·SH-8.5): 최근 이 거래일수 안의 고착 None 자동재시도 창.
    """
    key = settings.get("KRX_OPENAPI_KEY", "") or ""
    if not key:
        log.warning("regime: KRX_OPENAPI_KEY 부재 — KRX regime bar_source omit(KIS/inert 폴백)")
        return None

    if retry_window_trading_days is None:
        retry_window_trading_days = settings.get_int(
            "KRX_INDEX_RETRY_WINDOW_TRADING_DAYS", RECENT_RETRY_TRADING_DAYS_DEFAULT
        )

    def _get_json(url: str, params: dict[str, str], headers: dict[str, str]) -> dict:
        return httpx.get(url, params=params, headers=headers, timeout=30.0).json()

    kis_client = client if client is not None else _shared_quote_client_or_none(settings)
    if kis_client is not None:
        return build_kis_krx_regime_bar_source(
            kis_client, _get_json, key, cache_path=cache_path, market=market, idx_name=idx_name,
            max_fetch_per_call=max_fetch_per_call, retry_window_trading_days=retry_window_trading_days,
        )
    log.warning("regime: KIS quote client 부재(자격증명) — index history KRX 단독(폴백 없는 구 경로)")
    return build_regime_bar_source(
        _get_json, key, cache_path=cache_path, market=market, idx_name=idx_name,
        max_fetch_per_call=max_fetch_per_call, retry_window_trading_days=retry_window_trading_days,
    )


def build_krx_regime_feeds(
    settings: Settings,
    *,
    alert=None,
    calendar=None,
    kosdaq_index_iscd: str | None = None,
    runtime_max_fetch: int = 5,
):
    """KRX OpenAPI 백필 소스로 (KOSPI, KOSDAQ) regime feed 조립 (I4b-2c·§14).

    키(``KRX_OPENAPI_KEY``) 부재 → ``(None, None)`` = 호출자(main)가 기존 KIS 소스로 폴백(회귀0·fail-soft).
    런타임 배선용이라 ``runtime_max_fetch``(소값)로 tick-블록 방지(콜드=regime None inert·warmup=CLI).
    KOSDAQ 는 kosdaq_index_iscd 무관하게 KRX 지수(코스닥)로 산출(KIS iscd 계와 별개·자체 소스).
    """
    from stockbot.markets.kr.market_context.kospi_regime_feed import KospiRegimeFeed
    from stockbot.shared.paths import index_history_cache_path

    kospi_src = build_krx_regime_bar_source(
        settings, cache_path=index_history_cache_path("KOSPI"),
        market="KOSPI", idx_name="코스피", max_fetch_per_call=runtime_max_fetch,
    )
    if kospi_src is None:
        return None, None   # 키 부재 → 전체 KIS 폴백(호출자 처리)
    kospi = KospiRegimeFeed(bar_source=kospi_src, alert=alert, calendar=calendar)
    kosdaq_src = build_krx_regime_bar_source(
        settings, cache_path=index_history_cache_path("KOSDAQ"),
        market="KOSDAQ", idx_name="코스닥", max_fetch_per_call=runtime_max_fetch,
    )
    kosdaq = (
        KospiRegimeFeed(bar_source=kosdaq_src, alert=alert, calendar=calendar, board="KOSDAQ")
        if kosdaq_src is not None else None
    )
    return kospi, kosdaq
