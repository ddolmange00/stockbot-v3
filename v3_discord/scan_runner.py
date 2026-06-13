"""v3_discord 장전 스캔 진입점 (CLI·launchd가 호출).

Usage:
    python -m v3_discord.scan_runner --env-file env/discord.env

Boot:
    1. load_env(--env-file)
    2. DiscordEnvGuard.check() — KIS 계좌/ENABLE_TRADING 차단(읽기전용 앱키만 허용)
    3. build_live_provider() — 라이브 KIS universe-bar provider
    4. run_scan_once() — 펀넬 1회 + candidate 파일 + reject jsonl 영속

provider(라이브 universe-bar 어댑터)는 월요일 KIS probe + 읽기전용 KIS 스택 common 승격
(KisDataFeed 기반 일봉+지표→BarData) 후 배선된다. 그 전엔 build_live_provider가
NotImplementedError로 fail-loud — 데이터 없는 빈 스캔 자동화는 dangling(원칙 D).
따라서 launchd 스케줄은 provider 배선 후 활성화한다(plist는 비활성으로 동봉).
"""
from __future__ import annotations

import argparse
import socket
from dataclasses import dataclass
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import httpx

from common.kis.client import KisReadOnlyClient
from common.kis.config import KisConfigError
from common.market_data.market_session import KR_CONTINUOUS_OPEN, ScanProfile
from common.utils.atomic_json import append_jsonl
from common.utils.env_loader import DiscordEnvGuard, Settings, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.provenance import new_run_id
from common.utils.time_utils import (
    is_kr_continuous_session,
    market_trading_date,
    utc_now,
    utc_now_iso,
)
from v3_discord.scanner.candidate_type_classifier import ClassifierParams
from v3_discord.scanner.cheap_scout_runner import (
    DEFAULT_SCOUT_RVOL_MIN,
    DEFAULT_SCOUT_SCORE_MIN,
)
from v3_discord.scanner.dart_client import DartDisclosureProvider
from v3_discord.scanner.dart_disclosure import DisclosureAssessment
from v3_discord.scanner.engine_registry import EngineToggleConfig
from v3_discord.scanner.kis_broker_provider import KisBrokerFlowProvider
from v3_discord.scanner.kis_credit_provider import KisCreditBalanceProvider
from v3_discord.scanner.kis_fundamentals import KisFundamentalsProvider
from v3_discord.scanner.kis_intraday_provider import KisIntradayBarsProvider
from v3_discord.scanner.kis_order_book_provider import KisOrderBookProvider
from v3_discord.scanner.kis_quote_feed import build_quote_client
from v3_discord.scanner.kis_stock_status_provider import KisStockStatusProvider
from v3_discord.scanner.krx_bar_provider import KrxBarProvider
from v3_discord.scanner.krx_breadth_provider import KrxMarketBreadthProvider
from v3_discord.scanner.krx_factor_provider import KrxFactorMomentumProvider
from v3_discord.scanner.krx_rs_provider import KrxRsRatingProvider
from v3_discord.scanner.krx_sector import (
    build_sector_members,
    fetch_sector_classifications,
)
from v3_discord.scanner.krx_session import authenticate_krx
from v3_discord.scanner.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    UniverseParams,
)
from v3_discord.scanner.naver_news import NaverNewsProvider
from v3_discord.scanner.reject_tracker.models import RejectRecord
from v3_discord.scanner.scan_orchestrator import (
    BarProvider,
    DailyHistoryProvider,
    RejectSink,
    ScanReport,
    StockStatusProvider,
    run_scan,
)
from v3_discord.scanner.scan_profile import (
    CAP_MINUTE_BARS,
    ScanProfilePolicy,
    ensure_runnable,
    policy_for,
)
from v3_discord.scanner.sector_rs import SectorRsLookup
from v3_discord.scanner.signal_enrichment import (
    BrokerFlowProvider,
    CreditBalanceProvider,
    DisclosureProvider,
    DynamicMomentumProvider,
    FundamentalsProvider,
    IntradayBarsProvider,
    MarketBreadthProvider,
    NewsVelocityProvider,
    OrderBookProvider,
    ResidualMomentumProvider,
    RsRatingProvider,
    SectorRsProvider,
    ShortInterestProvider,
    SupplyFlowProvider,
)
from v3_discord.scanner.thesis_store import WatchlistStore

log = get_logger(__name__)

_KST = ZoneInfo("Asia/Seoul")

# 외부 시세 HTTP/소켓 응답 대기 상한(초). KRX/pykrx가 연결을 받고도 응답을 안 주면 recv가 무한 대기해
# 스캔 전체가 멈춘다(2026-06-08 실측: RS provider가 KRX 응답대기로 73분 hang → candidate 미생성).
_SCAN_NET_TIMEOUT_S = 20.0


def _install_scan_net_timeout() -> None:
    """이 독립 스캔 프로세스의 외부 네트워크 호출에 응답 대기 상한을 건다(hang → 예외 → fail-soft).

    ⚠️ ``socket.setdefaulttimeout``만으론 부족하다 — pykrx는 requests를 ``timeout=None``으로 호출해
    전역 기본값을 무력화한다(2026-06-08 blackhole 실증). 그래서 ``requests.Session.request``에 기본
    timeout을 주입해야 pykrx(RS·factor 등 모든 KRX 호출)의 hang을 끊을 수 있다. 초과 시 requests
    ReadTimeout/ConnectTimeout(OSError 하위)이 나고 provider별 ``except Exception``이 fail-soft로 받는다.
    ⚠️ main()(launchd 독립 프로세스)에서만 호출 — 봇 프로세스 공유 금지(discord 웹소켓 롱폴에 영향)."""
    socket.setdefaulttimeout(_SCAN_NET_TIMEOUT_S)  # 원시 소켓 backstop(requests엔 불충분)
    import requests
    orig = requests.sessions.Session.request
    if getattr(orig, "_scan_timeout_wrapped", False):
        return

    def _request(self, *args, **kwargs):  # type: ignore[no-untyped-def]
        if kwargs.get("timeout") is None:
            kwargs["timeout"] = _SCAN_NET_TIMEOUT_S
        return orig(self, *args, **kwargs)

    _request._scan_timeout_wrapped = True  # type: ignore[attr-defined]
    requests.sessions.Session.request = _request

# Intraday fetch headroom above the writer's top_n. candidate_writer takes the first top_n
# VALID ranked candidates, skipping (quarantining) any schema-invalid one and backfilling from
# lower ranks (candidate_writer.py per-candidate quarantine). So a written candidate can sit at
# rank > top_n. Intraday tags don't affect a candidate's validity (free engine_votes strings),
# so the written set is independent of intraday enrichment — we just need to fetch a few ranks
# deeper than top_n to cover realistic quarantine backfill. 5 covers up to 5 quarantined
# candidates among the top (top_n+5); deeper quarantine is itself a surfaced producer bug
# (log.error) and would only cost that one candidate its soft intraday tag.
_INTRADAY_FETCH_MARGIN = 5


def build_jsonl_reject_sink(path: str | Path) -> RejectSink:
    """RejectRecord → jsonl append(영속). 복원(from_dict)은 forward verdict 작업서(월요일)."""

    def sink(rec: RejectRecord) -> None:
        append_jsonl(path, rec.to_dict())

    return sink


def build_live_provider(settings: Settings, market: str = "KR") -> KrxBarProvider:
    """라이브 KRX 일봉 universe-bar + 일봉 history provider (A-1, KRX-first).

    KRX authed 세션을 먼저 설치(KRX_ID/KRX_PW, env/discord.env)한 뒤 KrxBarProvider 반환.
    이 provider는 BarProvider(get_universe_bars) + DailyHistoryProvider(get_daily_history)를
    둘 다 구현 → premarket 일봉 스캔 + VCP/oversold/gapdown specialist 일봉 history 공급.

    KIS 키 불요(env/discord.env엔 KRX creds만). intraday VWAP/분봉은 KIS common 승격(A-2-5).
    """
    authenticate_krx(settings)
    return KrxBarProvider(market)


def build_live_intraday_provider(
    settings: Settings, market: str = "KR", *, http: httpx.Client | None = None
) -> KisIntradayBarsProvider:
    """라이브 KIS 분봉(UN 통합) provider (SCAN-6 슬라이스4, INTRADAY_HOT 전용).

    discord.env의 읽기전용 KIS 앱키로 quote 클라이언트를 빌드(계좌 없음 — DiscordEnvGuard가
    KIS_ACCOUNT_NO 차단 → 주문/잔고 구조적 불가). 자격증명 부재 시 build_quote_client가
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


def build_news_provider(settings: Settings) -> NaverNewsProvider | None:
    """NAVER 키가 있으면 라이브 NaverNewsProvider, 없으면 None(뉴스 태그 omit).

    키 부재 = data-honest omit(스캔은 정상, 뉴스 soft 태그만 빠짐). 키 누출 위험 없음
    (분석 키, KIS-scope 아님 — DiscordEnvGuard 허용). 미설정도 정상 운영(원칙 D: dangling
    아님 — provider None이면 enrich_news 자체가 omit).
    """
    cid = settings.get("NAVER_CLIENT_ID", "")
    sec = settings.get("NAVER_CLIENT_SECRET", "")
    if not cid or not sec:
        return None
    return NaverNewsProvider(cid, sec)


def build_sector_rs_provider(
    ref_date_yyyymmdd: str, market: str = "KR"
) -> SectorRsLookup | None:
    """라이브 KRX 섹터 RS provider(1일 sector RS, SCAN-9). ref_date 세션의 업종 분류(등락률)로
    cross-section RS 맵을 1회 구성 → 종목→자기섹터 RS 룩업. authed KRX 선행(build_live_provider).

    KR=KOSPI+KOSDAQ 분류 머지. **전 market 성공 필수**(Codex MAJOR): 한쪽 fetch 실패 시 RS의
    benchmark universe가 KR전체→KOSPI-only로 바뀌는데 SECTOR_LEADING/LAGGING 태그·Track2 cohort엔
    그 차이가 안 남아 측정 데이터가 오염된다. partial 시 None→sector 태그 전체 omit(data-honest).
    멤버 0(데이터 없음)도 None.
    """
    pykrx_markets = ["KOSPI", "KOSDAQ"] if market == "KR" else [market]
    rows = {}
    for mkt in pykrx_markets:
        try:
            rows.update(fetch_sector_classifications(ref_date_yyyymmdd, mkt))
        except Exception as exc:
            log.warning(
                "sector_rs: classification fetch failed for %s@%s: %s — omitting all sector "
                "tags (partial universe would contaminate the RS benchmark)",
                mkt, ref_date_yyyymmdd, exc,
            )
            return None
    members = build_sector_members(rows)
    if not members:
        log.warning("sector_rs: no members for %s — sector tags omitted", ref_date_yyyymmdd)
        return None
    return SectorRsLookup(members)


def build_rs_rating_provider(
    settings: Settings, *, latest_completed_date: str, market: str = "KR"
) -> RsRatingProvider | None:
    """라이브 KRX IBD RS Rating provider(T4/AB-0002, **PREMARKET_DAILY 전용**).

    per-stock cross-sectional momentum(1-99). latest_completed_date(YYYYMMDD, 최신 완료 세션)를
    anchor로 top-N 유동 종목의 **수정주가** 일봉(252+봉)을 lazy하게 1회 fetch → RS 맵 구성 →
    종목→자기 RS 룩업. authed KRX 선행(build_live_provider). per-symbol fetch가 비싸므로(top_n개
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
    return KrxRsRatingProvider(latest_completed_date, top_n=top_n, market=market)


def build_factor_momentum_provider(
    settings: Settings, *, latest_completed_date: str, market: str = "KR"
) -> KrxFactorMomentumProvider:
    """라이브 KRX residual/dynamic 모멘텀 provider(V2 factor port, **PREMARKET_DAILY 전용**).

    잔차 모멘텀(Blitz-Huij-Martens, KOSPI beta hedge) + 변동성-스케일 모멘텀(Daniel-Moskowitz).
    RS rating과 동형으로 top-N 유동 종목의 **수정주가** 일봉(252+봉)을 lazy하게 1회 fetch + KOSPI
    지수 시계열(1001, beta hedge)을 1회 fetch → 두 cross-section 맵 구성. per-symbol fetch가
    비싸므로(top_n개 by_date) 08:30 premarket 배치에서만 게이트(RS rating과 동일 cadence).

    top_n은 RS_RATING_TOP_N env를 공유(같은 유동성 풀 = 같은 cross-section 벤치마크). authed KRX
    선행(build_live_provider). 데이터/지수 fetch 실패는 provider 내부서 빈 맵(전 종목 None, honest)으로
    흡수 → 항상 provider 반환(omit은 enrich가 None vote에서 처리). market="KR"=KOSPI+KOSDAQ.
    """
    top_n_raw = settings.get("RS_RATING_TOP_N", "") or ""
    try:
        top_n = int(top_n_raw) if top_n_raw else 500
    except ValueError:
        log.warning("factor_momentum: RS_RATING_TOP_N=%r invalid — defaulting to 500", top_n_raw)
        top_n = 500
    return KrxFactorMomentumProvider(latest_completed_date, top_n=top_n, market=market)


def build_market_breadth_provider(
    *, latest_completed_date: str, market: str = "KR"
) -> KrxMarketBreadthProvider:
    """라이브 KRX 시장 폭(breadth) provider(V2 breadth_engine port, daily profile).

    최신 완료 세션의 전종목 스냅샷(open/close/시총)으로 advance/decline + top-N 시총 쏠림 →
    1회 regime 산출. **scan-level CONTEXT로만 소비**(Codex MAJOR): scan_orchestrator가 스캔당 1회
    get_market_breadth()로 읽어 snapshot.health를 로그로 남기고, 후보 engine_votes에는 절대 안 찍는다
    (market-wide regime을 per-tag promotion이 stock-selection edge로 오승격하는 것 방지). per-symbol
    fetch 없음(전종목 스냅샷 1회/서브마켓 = sector RS와 동형, rate-limit 가벼움) → daily profile에서
    주입. 데이터 부재/소표본은 provider 내부서 None으로 흡수(orchestrator가 omit). authed KRX 선행."""
    return KrxMarketBreadthProvider(latest_completed_date, market=market)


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


def build_fundamentals_provider(
    settings: Settings, *, client: KisReadOnlyClient | None = None
) -> FundamentalsProvider | None:
    """라이브 KIS 재무 provider(T6, **daily profile 전용** — 연간 cadence·5콜/종목이라 INTRADAY 부적합).

    ``client`` 주입 시 그 read-only 클라이언트를 재사용한다(P2-5 limiter 공유 정규 경로).
    미주입(standalone) 시 자체 조립 — 자격증명 부재 → None(omit, KisConfigError soft 처리:
    펀더는 보조 신호라 스캔 중단 금지). probe로 5종 endpoint·필드 라이브 검증 완료."""
    if client is None:
        client = _shared_quote_client_or_none(settings)
    if client is None:
        log.warning("fundamentals: KIS quote 키 부재 — Piotroski/SUE 태그 omit")
        return None
    return KisFundamentalsProvider(client)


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


@dataclass(frozen=True)
class _WindowedDisclosure:
    """DartDisclosureProvider를 (bgn,end) 윈도우 baked-in DisclosureProvider로 어댑트.

    DisclosureProvider Protocol은 get_disclosure_risk(symbol)만 받으므로(uniform enrich seam),
    공시검색 날짜윈도우는 스캔 as_of 기준으로 여기서 고정한다(per-symbol 1콜)."""

    inner: DartDisclosureProvider
    bgn_de: str
    end_de: str

    def get_disclosure_risk(self, symbol: str) -> DisclosureAssessment | None:
        return self.inner.get_assessment(symbol, bgn_de=self.bgn_de, end_de=self.end_de)


def build_disclosure_provider(
    settings: Settings, *, as_of_yyyymmdd: str, lookback_days: int = 90
) -> DisclosureProvider | None:
    """라이브 DART 부정공시 provider(T6, **daily profile 전용** — 공시는 daily-cadence).

    discord.env DART_API_KEY(분석키, KIS-scope 아님)로 corpCode 매핑 + list.json 공시검색을 바인딩.
    키 부재 → None(omit, 부정공시는 보조 신호라 스캔 중단 금지). 공시검색 윈도우=[as_of-lookback, as_of]
    (DartSeverityParams.max_age_days=90과 정렬). probe(scripts/probe_dart.py)로 응답 구조 라이브 검증 완료."""
    key = settings.get("DART_API_KEY", "") or ""
    if not key:
        log.warning("disclosure: DART_API_KEY 부재 — 부정공시 태그 omit")
        return None

    def _get_bytes(url: str, params: dict[str, str]) -> bytes:
        return httpx.get(url, params=params, timeout=30.0).content

    def _get_json(url: str, params: dict[str, str]) -> dict:
        return httpx.get(url, params=params, timeout=30.0).json()

    inner = DartDisclosureProvider(key, get_bytes=_get_bytes, get_json=_get_json)
    end_de = as_of_yyyymmdd
    bgn_de = (
        datetime.strptime(end_de, "%Y%m%d").date() - timedelta(days=lookback_days)
    ).strftime("%Y%m%d")
    return _WindowedDisclosure(inner, bgn_de, end_de)


def run_scan_once(
    provider: BarProvider,
    *,
    market: str,
    scan_mode: str,
    trading_date: str,
    now_iso: str,
    output_dir: str | Path,
    reject_dir: str | Path,
    top_n: int = 10,
    run_id: str | None = None,
    expires_hours_from_open: float = 7.0,
    scan_profile: str | None = None,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    status_provider: StockStatusProvider | None = None,
    expected_bar_date: str | None = None,
    news_provider: NewsVelocityProvider | None = None,
    news_now: datetime | None = None,
    intraday_provider: IntradayBarsProvider | None = None,
    intraday_top_n: int | None = None,
    order_book_provider: OrderBookProvider | None = None,
    sector_rs_provider: SectorRsProvider | None = None,
    rs_rating_provider: RsRatingProvider | None = None,
    fundamentals_provider: FundamentalsProvider | None = None,
    disclosure_provider: DisclosureProvider | None = None,
    credit_provider: CreditBalanceProvider | None = None,
    broker_provider: BrokerFlowProvider | None = None,
    residual_momentum_provider: ResidualMomentumProvider | None = None,
    dynamic_momentum_provider: DynamicMomentumProvider | None = None,
    market_breadth_provider: MarketBreadthProvider | None = None,
    thesis_store: WatchlistStore | None = None,
    universe_params: UniverseParams | None = None,
    scout_rvol_min: float | None = None,
    scout_score_min: float | None = None,
    engine_toggle: EngineToggleConfig | None = None,
    classifier_params: ClassifierParams | None = None,
) -> ScanReport:
    """provider 주입형 1회 스캔(네트워크 격리 테스트 가능).

    candidate 파일은 output_dir(writer가 명명), reject jsonl은 reject_dir/<market>_<date>.jsonl.
    reject 0건이면 jsonl 미생성(빈 파일 안 만듦 — sink 미호출).

    supply/short provider 주입 시 scout 통과분에 수급/공매도 soft 태그 부착(랭킹 무영향).
    daily_history_provider 주입 시 scout 통과분에 완료 일봉 history 부착(VCP/oversold/gapdown
    specialist 평가). expected_bar_date(최신 완료 세션) 주입 시 그보다 오래된 봉만 STALE
    (premarket 주말 갭 안전). 라이브 KRX authed provider/날짜는 build_live_provider 계열서 조립.
    """
    output_dir = Path(output_dir)
    reject_dir = Path(reject_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    reject_dir.mkdir(parents=True, exist_ok=True)
    reject_path = reject_dir / f"{market}_{trading_date}.jsonl"

    report = run_scan(
        provider,
        market,
        scan_mode,
        trading_date,
        output_dir,
        top_n=top_n,
        run_id=run_id,
        expires_hours_from_open=expires_hours_from_open,
        scan_profile=scan_profile,
        now_iso=now_iso,
        reject_sink=build_jsonl_reject_sink(reject_path),
        supply_provider=supply_provider,
        short_provider=short_provider,
        daily_history_provider=daily_history_provider,
        status_provider=status_provider,
        expected_bar_date=expected_bar_date,
        news_provider=news_provider,
        news_now=news_now,
        intraday_provider=intraday_provider,
        intraday_top_n=intraday_top_n,
        order_book_provider=order_book_provider,
        sector_rs_provider=sector_rs_provider,
        rs_rating_provider=rs_rating_provider,
        fundamentals_provider=fundamentals_provider,
        disclosure_provider=disclosure_provider,
        credit_provider=credit_provider,
        broker_provider=broker_provider,
        residual_momentum_provider=residual_momentum_provider,
        dynamic_momentum_provider=dynamic_momentum_provider,
        market_breadth_provider=market_breadth_provider,
        thesis_store=thesis_store,
        universe_params=universe_params,
        scout_rvol_min=scout_rvol_min,
        scout_score_min=scout_score_min,
        engine_toggle=engine_toggle,
        classifier_params=classifier_params,
    )
    log.info(
        "scan_runner_done",
        extra={
            "run_id": report.run_id,
            "market": market,
            "trading_date": trading_date,
            "candidates": report.candidate_count,
            "rejects": report.reject_count,
            "data_quality": report.data_quality,
        },
    )
    return report


# ── M-INTAKE: 측정-전용 소형주 universe (거래 universe와 분리) ──────────────────────────────
# 워치리스트 의도("소형 성장주 추적")는 거래 universe 하한(1000억/50억, krx_universe.KR_MIN_*)이
# 배제한다. universe를 넓혀 거래에 노출하면 누수·유동성 위험(설계 docs/universe_reconciliation_design.md)
# → 거래 하한은 절대 안 낮추고, **측정-전용** 스캔만 낮은 하한으로 소형주를 펀넬에 영입해 신호-조건부
# forward edge를 측정만 한다(family 비움·trade-inert). ⚠️ 보수 가정값(KIS L1 실측 전): 시총 300억은
# KOSDAQ 상폐심사 시총 플로어 schedule(2028=300억)과 정합한 '생존 상장종목' 경계; 거래대금 10억은
# equity 1억·max_position_pct 20%(2천만) 기준 participation 2%로 거래해도 ≤2% ADV 안전권(측정 하한이지
# 거래 하한 아님). per-symbol 데이터 fetch 비용↑이라 EOD 1회·top_n cap으로 bound한다(운영).
WATCH_UNIVERSE = UniverseParams(
    min_market_cap=KR_MEASUREMENT_MIN_MARKET_CAP_KRW,  # 300억 (거래 universe 1000억 불변; 측정만 낮춤)
    min_turnover=KR_MEASUREMENT_MIN_TURNOVER_KRW,      # 10억  (거래 universe 50억 불변)
)

# 거래 universe candidate 디렉토리(트레이더가 glob). 측정 스캔이 여기에 쓰면 소형주가 트레이더로 누수
# → fail-closed로 차단(구조적 누수 방지).
_PROD_CANDIDATES_DIRNAME = "candidates"


def run_measurement_scan_once(
    provider: BarProvider,
    *,
    market: str,
    trading_date: str,
    now_iso: str,
    output_dir: str | Path,
    reject_dir: str | Path,
    top_n: int = 30,
    run_id: str | None = None,
    scan_profile: str | None = None,
    expected_bar_date: str | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    status_provider: StockStatusProvider | None = None,
    fundamentals_provider: FundamentalsProvider | None = None,
    disclosure_provider: DisclosureProvider | None = None,
    thesis_store: WatchlistStore | None = None,
) -> ScanReport:
    """측정-전용 소형주 스캔 (M-INTAKE) — WATCH_UNIVERSE(낮은 하한)로 소형주를 펀넬에 영입해 신호-
    조건부(우량∧지지선반전 등) forward edge를 **측정만** 한다. family_scores 비움·trade-inert.

    누수 방지(구조적·fail-closed): ``output_dir``/``thesis_store``는 호출자가 **거래 candidate 디렉토리
    (shared/candidates) 밖**의 측정 dir을 줘야 한다. output_dir이 production candidates dir이면 ValueError
    (소형주가 트레이더로 새는 것을 차단 — 트레이더는 shared/candidates만 glob하므로 측정 dir 후보는
    절대 도달 안 함). 거래 universe 하한은 건드리지 않으므로 production scan_runner 경로엔 무영향.

    신호 provider(daily_history=tail_reversion/connors/oversold·fundamentals=Piotroski 우량·disclosure=
    block_entry)를 주입해야 측정할 신호가 생긴다(미주입 시 가격만 = degenerate). top_n은 thesis 채널에
    들어갈 상위 소형주 수(기본 30 > 거래 10). 라이브 KIS provider/날짜는 build_* 계열서 조립(생산과 동일).
    """
    out = Path(output_dir)
    if out.name == _PROD_CANDIDATES_DIRNAME or out.resolve().name == _PROD_CANDIDATES_DIRNAME:
        raise ValueError(
            "measurement scan output_dir must NOT be the production candidates dir "
            f"(leak guard): got {out}"
        )
    return run_scan_once(
        provider,
        market=market,
        scan_mode="CLOSE",   # EOD 측정 스캔(완료 일봉). candidate.v1 scan_mode 화이트리스트값.
        trading_date=trading_date,
        now_iso=now_iso,
        output_dir=out,
        reject_dir=reject_dir,
        top_n=top_n,
        run_id=run_id,
        scan_profile=scan_profile,
        expected_bar_date=expected_bar_date,
        daily_history_provider=daily_history_provider,
        status_provider=status_provider,
        fundamentals_provider=fundamentals_provider,
        disclosure_provider=disclosure_provider,
        thesis_store=thesis_store,
        universe_params=WATCH_UNIVERSE,
    )


def execute_measurement_scan(
    settings: Settings,
    *,
    market: str = "KR",
    top_n: int = 30,
    now_iso: str | None = None,
) -> ScanReport:
    """라이브 측정-전용 소형주 스캔 1회 (M-INTAKE 라이브 glue) — EOD 1회 cadence.

    ``run_measurement_scan_once``(WATCH_UNIVERSE 낮은 하한·trade-inert·output_dir 누수
    fail-closed)를 생산과 동일한 build_* 라이브 provider로 조립한다. 주입 신호 = seam 시그니처가
    정의하는 범위 그대로: daily_history(=KRX provider; tail_reversion/connors/oversold/pullback
    reversal 디텍터의 입력), status(거래불가 HARD 필터 — 측정도 거래불가는 제외), fundamentals
    (Piotroski 우량), disclosure(부정공시 block-risk). 미주입이면 소형주 measurement가 가격만
    남는 degenerate라(M-INTAKE 설계) 신호-조건부 forward edge를 잴 수 없다.

    출력은 전부 측정 전용 dir(거래 dir과 분리 — 트레이더는 shared/candidates만 glob):
      * 후보: SHARED_MEASUREMENT_CANDIDATES_DIR (기본 shared/measurement_candidates)
      * reject: SHARED_MEASUREMENT_REJECT_DIR (기본 shared/measurement_reject_records)
      * thesis: SHARED_MEASUREMENT_THESIS_DIR (기본 shared/measurement_watchlist_thesis)
    scan_profile="measurement_close" 스탬프 = 측정 코호트 식별자(거래 코호트와 절대 혼합 금지 —
    reject/tag 측정이 universe basis가 다른 두 코호트를 한 분모로 합치면 오염).

    ⚠️ 비용: WATCH_UNIVERSE(시총 300억/거래 10억)는 거래 universe보다 훨씬 넓어 scout 통과분
    per-symbol fetch(status 1콜·fundamentals 5콜·disclosure 1콜)가 늘어난다 — EOD 1회 cadence
    전제(launchd com.stockbot.v3.discord.scan.measurement, 평일 16:10 KST). offline 테스트 불가
    (라이브 KRX/KIS 조립)라 첫 가동은 attended.

    ⚠️ 측정 코호트 무결성(2026-06-10 실측): reject jsonl은 날짜 파일에 APPEND되므로 launchd가
    이미 돈 날 ad-hoc --measurement를 다시 돌리면 두 run의 reject가 한 코호트 파일에 이중 누적
    된다(첫날 probe+16:10 정규 = 5,036줄 실측 → 정규 코호트만 남게 scan_id로 scrub). 같은 날
    재실행하지 말 것; 불가피하면 사후 scan_id 필터(레코드에 영속됨) — 미래의 측정 consumer는
    하루당 canonical 1 run(launchd) 가정 또는 scan_id 코호트 키를 쓸 것.
    """
    trading_date = market_trading_date(market)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()

    output_dir = Path(
        settings.get("SHARED_MEASUREMENT_CANDIDATES_DIR", "shared/measurement_candidates")
    )
    reject_dir = settings.get(
        "SHARED_MEASUREMENT_REJECT_DIR", "shared/measurement_reject_records"
    )
    thesis_store = WatchlistStore(
        settings.get("SHARED_MEASUREMENT_THESIS_DIR", "shared/measurement_watchlist_thesis")
    )

    provider = build_live_provider(settings, market)
    latest_dash = provider.latest_completed_date
    latest_yyyymmdd = latest_dash.replace("-", "") if latest_dash is not None else None

    # P2-5: 측정 스캔도 단일 quote client 공유(빌더별 limiter 단편화 제거)
    shared_quote = _shared_quote_client_or_none(settings)
    status_provider = build_status_provider(settings, client=shared_quote)
    fundamentals_provider = build_fundamentals_provider(settings, client=shared_quote)
    disclosure_provider = (
        build_disclosure_provider(settings, as_of_yyyymmdd=latest_yyyymmdd)
        if latest_yyyymmdd is not None
        else None
    )

    report = run_measurement_scan_once(
        provider,
        market=market,
        trading_date=trading_date,
        now_iso=now_iso,
        output_dir=output_dir,
        reject_dir=reject_dir,
        top_n=top_n,
        run_id=run_id,
        scan_profile="measurement_close",
        expected_bar_date=provider.latest_completed_date,
        daily_history_provider=provider,
        status_provider=status_provider,
        fundamentals_provider=fundamentals_provider,
        disclosure_provider=disclosure_provider,
        thesis_store=thesis_store,
    )
    # HARD-FILTER honesty back-stop (execute_live_scan과 동형): 전 status 조회 실패 = 필터
    # silent fail-OPEN(거래정지/관리 종목이 측정 후보에 남음) — 측정 cohort 오염도 loud하게.
    if status_provider is not None and getattr(
        status_provider, "had_systemic_failure", False
    ):
        log.error(
            "stock_status_filter_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": "measurement_close",
                "status_failures": status_provider.failure_summary,
                "detail": (
                    "every stock-status fetch failed/unusable — HARD filter OPEN: 거래불가 "
                    "종목이 측정 후보/코호트에 남을 수 있음"
                ),
            },
        )
    log.info(
        "measurement_scan_done",
        extra={
            "run_id": report.run_id,
            "market": market,
            "trading_date": trading_date,
            "candidates": report.candidate_count,
            "rejects": report.reject_count,
            "data_quality": report.data_quality,
            "output_dir": str(output_dir),
        },
    )
    return report


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_discord 장전 스캔 1회 실행")
    parser.add_argument("--env-file", required=True, help="Path to discord.env")
    parser.add_argument("--market", default="KR")
    parser.add_argument("--scan-mode", default="PREMARKET", help="(legacy) candidate.v1 scan_mode")
    parser.add_argument(
        "--profile",
        default="premarket_daily",
        choices=[str(p) for p in ScanProfile],
        help="ScanProfile (SCAN-2). 스케줄은 명시 profile 사용(시각 auto-resolve 금지). "
        "premarket_daily/close_review/intraday_hot 실행 가능; nxt_pre/nxt_after는 "
        "signal funnel 미배선(slice B) fail-loud, off는 비실행.",
    )
    parser.add_argument("--top-n", type=int, default=None,
                        help="기본: 거래 스캔 10 / --measurement 30")
    parser.add_argument(
        "--measurement", action="store_true",
        help="측정-전용 소형주 스캔(M-INTAKE, WATCH_UNIVERSE 낮은 하한·trade-inert). 출력은 "
        "측정 dir(shared/measurement_*)로만 — 거래 candidates와 구조적 분리(누수 fail-closed). "
        "--profile은 무시(EOD CLOSE 고정). launchd 평일 16:10 KST 1회.",
    )
    parser.add_argument("--log-json", action="store_true")
    return parser.parse_args(argv)


def current_scan_mode(now: datetime | None = None) -> str:
    """현재(또는 주어진 tz-aware) 시각 기준 스캔 모드.

    KRX 연속매매(09:00-15:20 KST)=INTRADAY, 개장 전(평일 09:00 이전)=PREMARKET, 그 외
    (장마감 후·주말)=CLOSE. INTRADAY는 INTRADAY_HOT(KRX 일봉 + KIS UN 분봉)으로 라우팅된다
    (SCAN-6 슬라이스4, 분봉 차별화 배선 완료). naive datetime은 is_kr_continuous_session이 raise.

    ⚠️ is_kr_continuous_session은 공휴일 미인식(time_utils 명시). 따라서 공휴일 09:00-15:20에
    mode=None refresh는 INTRADAY로 떨어지고(KIS 분봉 비어 intraday 태그 omit·일봉은 직전
    완료봉) KR_INTRADAY_<holiday>.json이 생산될 수 있다 — 거래일 캘린더 근본수정(PHASES,
    별도 deferred) 전까지 남는 알려진 한계. 실해는 on-demand 수동 refresh로 제한적.
    """
    if is_kr_continuous_session(now):
        return "INTRADAY"
    base = now if now is not None else utc_now()
    kst = base.astimezone(_KST)
    if kst.weekday() >= 5:  # 주말 = 직전 거래일 마감 조사
        return "CLOSE"
    return "PREMARKET" if kst.time() < KR_CONTINUOUS_OPEN else "CLOSE"


# legacy /scan mode(또는 시각) → 현재 실행 가능한 ScanProfile. SCAN-6 슬라이스4가 INTRADAY_HOT을
# runnable로 만든 뒤(KRX 일봉 + KIS UN 분봉) 이 매핑이 갱신됐다 — INTRADAY는 더 이상 CLOSE_REVIEW로
# degrade하지 않고 진짜 장중 hot 스캔(INTRADAY_HOT)을 돌린다(이전 SCAN-2b degrade가 남긴 loose end,
# Codex SCAN-2 NXT slice A 검수서 적발). ⚠️동작 변경 함의: on-demand /scan refresh가 INTRADAY로
# 떨어지면 execute_live_scan이 KIS 분봉 provider(build_live_intraday_provider)를 조립한다 —
# (1) discord.env KIS 앱키 필수(부재 시 build_quote_client가 KisConfigError로 fail-loud, 빈 스캔
# 날조 대신 정직 실패; discord.env엔 이미 paper KIS 키 주입됨) (2) scout 통과분 분봉 fetch로 일봉
# 전용 경로보다 느림(rate-limit cap intraday_top_n으로 ~분 단위; Discord defer 15분 윈도우 내·
# _refresh_lock 직렬화). PREMARKET/CLOSE는 KRX 일봉만이라 무영향.
_LEGACY_MODE_TO_RUNNABLE_PROFILE: dict[str, ScanProfile] = {
    "PREMARKET": ScanProfile.PREMARKET_DAILY,
    "CLOSE": ScanProfile.CLOSE_REVIEW,
    "INTRADAY": ScanProfile.INTRADAY_HOT,  # SCAN-6 슬라이스4: KRX 일봉 + KIS UN 분봉
}


def resolve_runnable_scan_profile(
    mode: str | None = None, now: datetime | None = None
) -> ScanProfile:
    """/scan 라이브 refresh가 쓸 실행 가능한 ScanProfile.

    explicit mode(legacy 라벨) 우선, 없으면 시각 기준(current_scan_mode). 현재 runnable한
    profile만 반환: PREMARKET→PREMARKET_DAILY, CLOSE→CLOSE_REVIEW(둘 다 KRX 일봉),
    INTRADAY→INTRADAY_HOT(KRX 일봉 + KIS UN 분봉, SCAN-6 슬라이스4). INTRADAY_HOT은 분봉
    provider 조립이 필요하므로 KIS 키 의존·rate-limit이 on-demand 경로에 생긴다(매핑 주석 참조).
    """
    resolved = mode or current_scan_mode(now)
    return _LEGACY_MODE_TO_RUNNABLE_PROFILE.get(resolved, ScanProfile.CLOSE_REVIEW)


def _load_universe_params(settings: Settings) -> UniverseParams:
    """P3-4: 거래 universe 하한 4종을 env 로드(기본=krx_universe 상수 → 동작 불변). UniverseParams
    __post_init__가 범위검증(max_price>min_price 등) → 잘못된 env는 boot fail-loud."""
    d = UniverseParams()
    return UniverseParams(
        min_market_cap=settings.get_float("KR_MIN_MARKET_CAP_KRW", d.min_market_cap),
        min_turnover=settings.get_float("KR_MIN_TURNOVER_KRW", d.min_turnover),
        min_price=settings.get_float("KR_MIN_PRICE", d.min_price),
        max_price=settings.get_float("KR_MAX_PRICE", d.max_price),
    )


def execute_live_scan(
    settings: Settings,
    *,
    market: str = "KR",
    scan_mode: str = "PREMARKET",
    profile: ScanProfile | None = None,
    top_n: int = 10,
    capture_rejects: bool = True,
    now_iso: str | None = None,
) -> ScanReport:
    """라이브 KRX provider 조립 + 1회 스캔. launchd main()·봇 /scan refresh가 공유.

    SCAN-2 profile(additive): profile 주입 시 provider 조립 후 `ensure_runnable`로 capability
    게이트. KRX provider는 daily_bars/daily_history만 advertise → PREMARKET_DAILY/CLOSE_REVIEW가
    통과한다. INTRADAY_HOT은 minute_bars도 요구하므로 KIS 분봉 provider(build_live_intraday_provider)
    를 추가 조립해 능력을 합집합으로 평가 → 통과(SCAN-6 슬라이스4). 이 조립은 auth를 1회 probe하므로
    KIS 인증 전면 실패(키는 있으나 토큰 발급 불가)는 파일 쓰기 전에 KisAuthError로 시끄럽게 실패한다
    ("intraday 스캔했으나 신호 없음" 오인 파일 방지; 성공 후 일시 실패는 per-symbol fail-soft). NXT_*는 runnable=False라
    `ensure_runnable`이 거부(빈 스캔 날조 금지, 원칙 D). 통과 시 policy의 legacy_scan_mode
    (candidate.v1)·만료·profile 식별자를 펀넬에 주입. profile 미주입(legacy /scan 경로):
    scan_mode 문자열 그대로·게이트 없음·기본 만료(기존 호환, 무회귀).

    capture_rejects=True(launchd 스케줄): reject jsonl 영속(Track2 forward verdict 데이터).
    False(on-demand /scan): candidate만 생산, reject_sink 생략 → reject 영속 안 함. 같은 날
    봇이 여러 번 재스캔해도 reject_records cohort(baseline)를 오염시키지 않는다 — Track2는
    launchd 1회 스캔의 reject만 측정 대상으로 본다(원칙: 측정 데이터 무결성).
    """
    trading_date = market_trading_date(market)
    # Engine on/off toggle (env SCAN_DISABLED_ENGINES) — lets an operator disable specialist engines
    # by name without code changes. None of this changes ranking/weighting (family_scores stay {});
    # it only controls whether an engine's vote/tag/level is produced (원칙 G measure-first 보존).
    engine_toggle = EngineToggleConfig.from_settings(settings)
    classifier_params = ClassifierParams.from_settings(settings)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()

    # runnable=False(NXT signal funnel 미배선·OFF)는 **어떤 부작용(dir 생성·라이브 provider
    # 조립[KRX 인증·KIS quote])보다도 먼저** fail-fast한다 — NXT가 이제 minute_bars를 요구하므로
    # 아래 경로를 타면 "slice B 미배선"이 아니라 KRX/KIS 인프라 오류가 먼저 날 수 있다.
    # ensure_runnable을 빈 capability로 선호출해 not_runnable_reason을 정직하게 표면화(원칙 B).
    # frozenset() OK: runnable 체크가 capability 체크보다 앞이라 미사용.
    if profile is not None and not policy_for(profile).runnable:
        ensure_runnable(policy_for(profile), frozenset())

    output_dir = Path(settings.get("SHARED_CANDIDATES_DIR", "shared/candidates"))
    output_dir.mkdir(parents=True, exist_ok=True)

    provider = build_live_provider(settings, market)

    intraday_provider: IntradayBarsProvider | None = None
    order_book_provider: OrderBookProvider | None = None
    broker_provider: BrokerFlowProvider | None = None
    scan_profile: str | None = None
    expires = 7.0  # legacy 기본(profile 미주입 시)
    if profile is not None:
        policy: ScanProfilePolicy = policy_for(profile)
        # capability 게이트: KRX provider(daily_bars/daily_history)에 더해, profile이 분봉을
        # 요구하면(INTRADAY_HOT) KIS 분봉 provider를 조립해 능력을 합집합으로 평가. 미배선
        # 데이터(NXT 등)로 가는 profile은 여전히 fail-loud(빈 스캔 날조 금지, 원칙 D).
        available = provider.capabilities
        if CAP_MINUTE_BARS in policy.required_capabilities:
            # build_live_intraday_provider probes auth (forces one token issuance): a TOTAL
            # auth failure raises KisAuthError HERE — before any candidate file is written —
            # instead of producing a misleadingly "scanned" empty intraday_hot file. Per-symbol
            # transient failures during the scan still fail-soft (slice4 invariant).
            intraday_provider = build_live_intraday_provider(settings, market)
            available = available | intraday_provider.capabilities
            # OBI 호가 임밸런스 ("OFI" gate): intraday 미시구조 스냅샷이라 분봉과 같은 INTRADAY
            # 게이트에만 조립(장전/장후 무의미). OBI는 보조 soft 신호(family 비움)라
            # required_capabilities에 추가하지 않는다 — additive enrichment로만 둔다(분봉은
            # profile의 정의 능력이라 required, OBI는 그 위의 부가 측정 신호).
            # ⚠️분봉 provider가 이미 auth를 probe한 client를 **재사용**한다(Codex MAJOR): OBI가
            # 자체 client를 새로 빌드하면 2차 auth probe가 생겨, 분봉 조립은 성공했는데 OBI 2차
            # probe가 실패하면 INTRADAY_HOT 전체가 파일 쓰기 전 중단된다(additive 계약 위반).
            # 같은 토큰을 공유하면 2차 실패점이 사라지고 per-symbol fail-soft만 남는다.
            order_book_provider = build_order_book_provider(
                settings, market, client=intraday_provider.client
            )
            available = available | order_book_provider.capabilities
            # 거래원 외국계 우위(foreign accumulation): OBI와 동형으로 intraday 미시구조 신호라
            # INTRADAY_HOT에서만 조립. 같은 auth-probed client를 재사용(2차 토큰 발급·실패점 제거).
            # additive soft 신호(family 비움)라 required_capabilities에 추가하지 않는다.
            broker_provider = build_broker_provider(
                settings, client=intraday_provider.client
            )
            available = available | broker_provider.capabilities
        ensure_runnable(policy, available)
        scan_mode = policy.legacy_scan_mode
        scan_profile = str(policy.profile)
        expires = policy.expires_hours_from_open
    # 분봉 enrich(종목당 4-13콜 페이지네이션)를 후보 리스트(top_n)와 분리해 독립 상한으로 bound한다.
    # 관찰 후보군을 넓혀도(top_n↑=scout-gate 통과 전부 등재) 분봉 fetch는 폭증하지 않게: 상위
    # INTRADAY_FETCH_TOP_N(기본 20)만 ORB/VWAP 분봉 태그를 받고, rank가 그보다 깊은 후보는 scout_score+
    # 일봉 레벨로 후보 등재(intraday 태그는 free engine_votes=후보 validity 무관, 관찰은 스냅샷으로).
    # min(top_n+margin, cap): top_n이 작으면(<=cap-margin) 기존처럼 전 후보 enrich(하위호환), 넓히면 cap.
    intraday_fetch_cap = settings.get_int("INTRADAY_FETCH_TOP_N", 20)
    intraday_top_n = (
        min(top_n + _INTRADAY_FETCH_MARGIN, intraday_fetch_cap)
        if intraday_provider is not None else None
    )

    news_provider = build_news_provider(settings)
    news_now = datetime.fromisoformat(now_iso) if news_provider is not None else None

    # 최신 완료 세션 anchor(YYYYMMDD). provider.latest_completed_date는 str|None(완료 세션
    # 없으면 None — krx_bar_provider). 과거엔 sector_rs/disclosure가 이걸 .replace() 무가드 호출해
    # 완료 세션 0일 때 AttributeError로 라이브 스캔이 크래시했다(Codex MAJOR). None이면 세 daily-anchor
    # 신호(sector_rs/rs_rating/disclosure)를 통째로 omit(data-honest) — 앵커 1회 가드로 근본수정.
    latest_dash = provider.latest_completed_date
    latest_yyyymmdd = latest_dash.replace("-", "") if latest_dash is not None else None

    # sector RS(SCAN-9): 최신 완료 세션의 업종 분류로 cross-section 1일 RS 맵 1회 구성.
    # 종목→자기섹터 RS soft 태그(family 비움). 데이터 부재/완료세션 없음→None→omit.
    sector_rs_provider = (
        build_sector_rs_provider(latest_yyyymmdd, market)
        if latest_yyyymmdd is not None
        else None
    )

    # IBD RS Rating(per-stock 1-99, T4/AB-0002): **PREMARKET_DAILY 전용**. top-N 유동 종목의 수정주가
    # 252+봉을 per-symbol fetch(by_date)하므로 비싸 — 08:30 premarket 배치만 적합(CLOSE_REVIEW/
    # INTRADAY는 부적합·과도). 종목→자기 RS soft 태그(family 비움 = 측정 후 가중, V3 ⑤). legacy
    # profile=None은 보수적 omit(per-symbol fetch를 명시 daily 배치 밖에서 돌리지 않음).
    rs_rating_provider = (
        build_rs_rating_provider(
            settings, latest_completed_date=latest_yyyymmdd, market=market
        )
        if profile == ScanProfile.PREMARKET_DAILY and latest_yyyymmdd is not None
        else None
    )

    # residual/dynamic 모멘텀(V2 factor port): RS rating과 동일하게 top-N 유동 종목 수정주가
    # per-symbol fetch(by_date) + KOSPI 지수 1회 fetch라 비싸 — **PREMARKET_DAILY 전용**(08:30 배치).
    # 종목→자기 factor RS soft 태그(family 비움 = 측정 후 가중, V3 ⑤). legacy profile=None은 보수적 omit.
    factor_momentum_provider = (
        build_factor_momentum_provider(
            settings, latest_completed_date=latest_yyyymmdd, market=market
        )
        if profile == ScanProfile.PREMARKET_DAILY and latest_yyyymmdd is not None
        else None
    )

    # 시장 폭(breadth, V2 breadth_engine port): 전종목 스냅샷 1회/서브마켓(sector RS처럼 가벼움) →
    # scan-level regime context. 펀더/공시처럼 **daily profile 명시 시만** 주입(INTRADAY 매회 무의미).
    # scan_orchestrator가 스캔당 1회 get_market_breadth()로 읽어 로그로만 남긴다(후보 engine_votes
    # 비부착 — market-wide regime의 per-tag 오승격 방지, Codex MAJOR). 데이터/완료세션 부재→None→omit.
    market_breadth_provider = (
        build_market_breadth_provider(latest_completed_date=latest_yyyymmdd, market=market)
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        and latest_yyyymmdd is not None
        else None
    )

    # P2-5: soft-신호 provider(fundamentals/credit/status)가 공유할 단일 quote client.
    # INTRADAY_HOT이면 이미 auth-probed인 분봉 client를 재사용(OBI/거래원과 동일 패턴),
    # daily profile이면 1회 soft 조립 — 이전엔 빌더마다 별도 client(=별도 limiter)가 생겨
    # P2-4 스로틀이 스캔 프로세스 안에서 단편화됐다(Codex 적발).
    shared_quote = (
        intraday_provider.client if intraday_provider is not None
        else _shared_quote_client_or_none(settings)
    )

    # 펀더멘털(Piotroski/SUE, T6): KIS 재무는 연간 cadence·5콜/종목이라 **daily profile 명시 시만**
    # (INTRADAY_HOT 제외 — 매회 과도. legacy profile=None은 보수적으로 omit). launchd는 명시 profile 사용.
    fundamentals_provider = (
        build_fundamentals_provider(settings, client=shared_quote)
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        else None
    )

    # DART 부정공시(T6): 공시는 daily-cadence라 펀더와 동일하게 **daily profile 명시 시만** 주입
    # (INTRADAY 매회 재조회 무의미). per-symbol 1콜(scout 통과분). 키/완료세션 부재→None→omit.
    disclosure_provider = (
        build_disclosure_provider(settings, as_of_yyyymmdd=latest_yyyymmdd)
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        and latest_yyyymmdd is not None
        else None
    )

    # 신용잔고 급감(V2 kr_credit_balance_drop 포팅): 신용잔고는 daily-cadence라 펀더/공시와 동일하게
    # **daily profile 명시 시만** 주입(INTRADAY 매회 재조회 무의미). per-symbol 1콜(scout 통과분).
    # 키 부재→None→omit. legacy profile=None은 보수적 omit.
    credit_provider = (
        build_credit_provider(settings, client=shared_quote)
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        else None
    )

    # R1 거래정지/관리/투자위험·경고/정리매매 HARD 필터: 거래불가는 시점 무관 객관사실이라 全 라이브
    # profile에 적용(PREMARKET_DAILY/CLOSE_REVIEW/INTRADAY_HOT). scout 통과분에만 KIS inquire-price
    # status 1콜. 키 부재→None→필터 omit(레거시 동작, 빈 스캔 안 만듦, 원칙 D dangling 회피).
    status_provider = build_status_provider(settings, client=shared_quote)

    # P3-3/P3-4: scout 게이트·universe 하한을 env에서 로드(기본=DEFAULT_SCOUT_*/krx_universe 상수 →
    # 동작 불변, 원칙 G). production capture·on-demand 두 경로가 같은 값을 공유.
    scout_rvol_min = settings.get_float("SCOUT_RVOL_MIN", DEFAULT_SCOUT_RVOL_MIN)
    scout_score_min = settings.get_float("SCOUT_SCORE_MIN", DEFAULT_SCOUT_SCORE_MIN)
    universe_params = _load_universe_params(settings)

    if capture_rejects:
        reject_dir = settings.get("SHARED_REJECT_DIR", "shared/reject_records")
        # W3: durable watchlist thesis layer. Scanner-private (the trader never reads it; not under
        # shared/candidates) — its own state dir, parallel to shared/reject_records. Only on the
        # durable/production path (capture_rejects); on-demand /scan stays thesis-inert.
        thesis_store = WatchlistStore(settings.get("SHARED_THESIS_DIR", "shared/watchlist_thesis"))
        report = run_scan_once(
            provider,
            engine_toggle=engine_toggle,
            classifier_params=classifier_params,
            market=market,
            scan_mode=scan_mode,
            trading_date=trading_date,
            now_iso=now_iso,
            output_dir=output_dir,
            reject_dir=reject_dir,
            top_n=top_n,
            run_id=run_id,
            expires_hours_from_open=expires,
            scan_profile=scan_profile,
            daily_history_provider=provider,
            status_provider=status_provider,
            expected_bar_date=provider.latest_completed_date,
            news_provider=news_provider,
            news_now=news_now,
            intraday_provider=intraday_provider,
            intraday_top_n=intraday_top_n,
            order_book_provider=order_book_provider,
            sector_rs_provider=sector_rs_provider,
            rs_rating_provider=rs_rating_provider,
            fundamentals_provider=fundamentals_provider,
            disclosure_provider=disclosure_provider,
            credit_provider=credit_provider,
            broker_provider=broker_provider,
            residual_momentum_provider=factor_momentum_provider,
            dynamic_momentum_provider=factor_momentum_provider,
            market_breadth_provider=market_breadth_provider,
            thesis_store=thesis_store,
            universe_params=universe_params,
            scout_rvol_min=scout_rvol_min,
            scout_score_min=scout_score_min,
        )
    else:
        # on-demand: reject_sink 생략(영속 안 함). now_iso는 줘도 sink None이면 count만 — jsonl 무기록.
        report = run_scan(
            provider,
            market,
            scan_mode,
            trading_date,
            output_dir,
            top_n=top_n,
            run_id=run_id,
            expires_hours_from_open=expires,
            scan_profile=scan_profile,
            now_iso=now_iso,
            reject_sink=None,
            daily_history_provider=provider,
            status_provider=status_provider,
            expected_bar_date=provider.latest_completed_date,
            news_provider=news_provider,
            news_now=news_now,
            intraday_provider=intraday_provider,
            intraday_top_n=intraday_top_n,
            order_book_provider=order_book_provider,
            sector_rs_provider=sector_rs_provider,
            rs_rating_provider=rs_rating_provider,
            fundamentals_provider=fundamentals_provider,
            disclosure_provider=disclosure_provider,
            credit_provider=credit_provider,
            broker_provider=broker_provider,
            residual_momentum_provider=factor_momentum_provider,
            dynamic_momentum_provider=factor_momentum_provider,
            market_breadth_provider=market_breadth_provider,
            universe_params=universe_params,
            scout_rvol_min=scout_rvol_min,
            scout_score_min=scout_score_min,
            engine_toggle=engine_toggle,
            classifier_params=classifier_params,
        )

    # Honesty back-stop to the assembly auth probe (Codex MAJOR): the probe confirms a token
    # issues, but NOT that the minute endpoint actually serves bars. If EVERY intraday fetch
    # errored post-probe (endpoint-permission / mid-scan KIS outage), the file was still written
    # looking "scanned" with no tags — surface that loudly (DATA_STALE-class) so it isn't read as
    # "intraday scanned, found nothing". Not raised: the file already exists; this makes the
    # systemic failure visible (all-empty, error_count=0, does NOT trip — only all-errored does).
    if intraday_provider is not None and getattr(
        intraday_provider, "had_systemic_failure", False
    ):
        log.error(
            "intraday_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "intraday_failures": intraday_provider.failure_summary,
                "detail": (
                    "every intraday fetch errored post-probe (auth/endpoint outage) — "
                    "intraday_hot file has NO intraday tags despite being labeled scanned"
                ),
            },
        )
    # Same honesty back-stop for the order book: every OBI fetch erroring post-probe means the
    # 호가 endpoint permission/outage killed the capability, not "all neutral" — surface loudly so
    # a no-OBI-tag intraday_hot file isn't read as "looked, found no imbalance".
    if order_book_provider is not None and getattr(
        order_book_provider, "had_systemic_failure", False
    ):
        log.error(
            "order_book_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "order_book_failures": order_book_provider.failure_summary,
                "detail": (
                    "every order-book fetch errored post-probe (auth/endpoint outage) — "
                    "intraday_hot file has NO OBI tags despite being labeled scanned"
                ),
            },
        )
    # Same honesty back-stop for the 거래원 회원사 fetch (intraday-ish, INTRADAY_HOT): every fetch
    # erroring post-probe means the inquire-member endpoint permission/outage killed the capability,
    # not "all neutral" — surface loudly so a no-foreign-broker-tag file isn't read as "looked, none".
    if broker_provider is not None and getattr(
        broker_provider, "had_systemic_failure", False
    ):
        log.error(
            "broker_flow_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "broker_flow_failures": broker_provider.failure_summary,
                "detail": (
                    "every broker-member fetch errored post-probe (auth/endpoint outage) — "
                    "intraday_hot file has NO foreign-broker tags despite being labeled scanned"
                ),
            },
        )
    # Same honesty back-stop for the daily 신용잔고 fetch (daily profile): every fetch erroring means
    # the daily-credit-balance endpoint permission/outage killed the capability, not "all neutral".
    if credit_provider is not None and getattr(
        credit_provider, "had_systemic_failure", False
    ):
        log.error(
            "credit_balance_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "credit_balance_failures": credit_provider.failure_summary,
                "detail": (
                    "every credit-balance fetch errored (auth/endpoint outage) — "
                    "file has NO credit-balance-drop tags despite being labeled scanned"
                ),
            },
        )
    # ⚠️ HARD-FILTER honesty back-stop (Codex 안전감사 UNSAFE-1): status는 soft 태그가 아니라
    # 거래불가 hard 필터다. 모든 status 조회가 실패/unusable(KIS 토큰·권한 장애 or schema drift)하면
    # 필터가 silent fail-OPEN → 거래정지/관리 종목이 candidate 파일에 남아 트레이더 주문경로로 흘러간다.
    # soft enrichment 실패보다 위험하므로 loud하게 표면화(파일 이미 쓰였으니 raise 안 함 — 운영자 즉시 인지).
    if status_provider is not None and getattr(
        status_provider, "had_systemic_failure", False
    ):
        log.error(
            "stock_status_filter_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "status_failures": status_provider.failure_summary,
                "detail": (
                    "every stock-status fetch failed/unusable (KIS auth/endpoint outage or schema "
                    "drift) — HARD filter is OPEN: 거래정지/관리 종목이 후보에 남을 수 있음"
                ),
            },
        )
    return report


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    settings = load_env(args.env_file)

    try:
        DiscordEnvGuard.check(settings)
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        return 1

    configure_logging(level="INFO", json_output=args.log_json)
    # 외부 시세 응답 대기 hang 방지 — 이 독립 스캔 프로세스 전역에만(봇 프로세스와 분리).
    _install_scan_net_timeout()
    if args.measurement:
        # 측정-전용 분기: profile 무시(EOD CLOSE 고정), top_n 기본 30(thesis 채널 > 거래 10).
        top_n = args.top_n if args.top_n is not None else 30
        log.info(
            "scan_runner booting (measurement)",
            extra={"market": args.market, "top_n": top_n, "net_timeout_s": _SCAN_NET_TIMEOUT_S},
        )
        execute_measurement_scan(settings, market=args.market, top_n=top_n)
        return 0
    profile = ScanProfile(args.profile)
    log.info(
        "scan_runner booting",
        extra={"market": args.market, "profile": str(profile), "net_timeout_s": _SCAN_NET_TIMEOUT_S},
    )
    # 스케줄은 명시 profile 사용(시각 auto-resolve 금지). 08:30 launchd가 NXT_PRE(08:00-08:50)로
    # 잘못 떨어져 runnable=False fail-loud 되는 것을 방지(GPT structure 지적). premarket_daily는
    # daily_bars만 요구 → KRX provider로 통과.
    execute_live_scan(
        settings,
        market=args.market,
        profile=profile,
        # 관찰 후보군 = scout-gate 통과한 유력 후보 전부(임의 top-10 컷 폐기). env SCAN_TOP_N로 튜닝
        # (기본 60=오늘 scout 통과 ~44 + 여유, rate-limit 안전상한). CLI --top-n이 있으면 그게 우선.
        # candidate 파일=워치리스트 계약(매수신호 아님)이라 넓혀도 됨; 진입은 트레이더 게이트가 제한.
        top_n=args.top_n if args.top_n is not None else settings.get_int("SCAN_TOP_N", 60),
        capture_rejects=True,  # launchd 스케줄 = Track2 reject 데이터 영속
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
