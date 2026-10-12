"""Builders of the desk market-data collectors (KIS quote client, KR index history, board
context, KIS master names, KIS stock status).

Moved 2026-10-03 (STR-25 S2) from ``stockbot.app.scan.live_providers``: the desk job
(``scripts/ops/data_jobs/desk_sections.py`` → ``analysis.refresh_desk_market_data``) reached the
scan orchestration graph through them. The bodies are unchanged; their imports are taken when a
builder is called (the desk job imports this module every run, the collectors run at most daily).
``live_providers`` (the legacy KR scan's provider assembly) was deleted afterwards (STR-25 1-D2);
this module is the only owner of these builders.
"""
from __future__ import annotations

from collections.abc import Callable
from typing import TYPE_CHECKING

from stockbot.shared.utils.logging import get_logger

if TYPE_CHECKING:
    from stockbot.shared.kis.client import KisReadOnlyClient
    from stockbot.shared.utils.env_loader import Settings

log = get_logger(__name__)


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


def build_shared_quote_client_or_none(settings: Settings) -> KisReadOnlyClient | None:
    """P2-5: soft-신호 provider들이 공유할 단일 quote client (자격증명 부재 → None).

    이전엔 fundamentals/credit/status 빌더가 **각자** build_quote_client를 호출해 client마다
    별도 KisRateLimiter가 생겼다 — P2-4의 "프로세스당 하나의 스로틀" 의도가 스캐너 안에서
    단편화(Codex /codex-review 적발). 호출부가 이걸 1회 만들어 주입하면 스캔 프로세스의 모든
    soft-신호 KIS 콜이 한 limiter/토큰을 공유한다(토큰은 P2-3 디스크캐시로 이미 1발급).
    """
    from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
    from stockbot.shared.kis.config import KisConfigError

    try:
        return build_quote_client(settings)
    except KisConfigError:
        return None


def build_board_context_provider(
    *,
    latest_completed_date: str,
    market: str = "KR",
    client: KisReadOnlyClient | None = None,
    state_dir=None,
):
    """라이브 board-context provider(flow/03 F7-A, daily profile) — build_market_context 입력.

    SH-8.16(owner 2026-07-22 *"그것도 kis로 바꿔"*): 지수·수급을 **KIS 1차**로 전환.
    - 지수 일봉 = SH-8.11 KIS 1차 캐시(``index_history_cache_path``)를 read-only 로 재사용(백필은
      SH-8.11 regime feed 소관 — 여기서 재fetch 0·이원화 0).
    - 투자자 순매수 = KIS 시장 전체(``FHPTJ04040000``, ``client`` 주입) **단일 소스**(RD-8.9 에서
      구 board 단위 폴백 제거). ``client`` = 공유 read-only quote client(P2-5 limiter 공유 — 새
      클라이언트 금지). 부재면 flow 축 omit + ``blank_reasons`` 사유(정직 실패·대체 소스 없음).
    board별 trend/volatility/kr_flow **soft cohort** sub-state(랭킹·게이트 무영향·trade-inert).
    breadth 처럼 스캔당 1회 소비(lazy). market="KR"만 지원."""
    from stockbot.markets.kr.sources.krx_board_context import KrxBoardContextProvider

    return KrxBoardContextProvider(
        latest_completed_date,
        market=market,
        kis_client=client,
        state_dir=state_dir,
    )


def build_status_provider(
    settings: Settings, *, client: KisReadOnlyClient | None = None
):
    """라이브 KIS 종목상태 HARD-filter provider(R1 — 全 라이브 profile, 거래정지/관리는 시점 무관 거래불가).

    ``client`` 주입 시 재사용(P2-5 limiter 공유 정규 경로); 미주입 시 자체 조립. 자격증명 부재 →
    None(omit, soft: 키 없으면 status 필터 미적용=레거시 동작이고 빈 스캔 만들지 않음).
    probe(inquire-price FHKST01010100, 2026-06-01 paper)로 상태 필드 라이브 검증 완료(원칙 A).
    ⚠️상태 캐시는 per-scan 인스턴스 유지(장중 거래정지 포착) — 종일 캐시는 안전상 금지(P2-5 기각)."""
    if client is None:
        client = build_shared_quote_client_or_none(settings)
    if client is None:
        log.warning("stock_status: KIS quote 키 부재 — 거래정지/관리 hard 필터 omit")
        return None
    from stockbot.markets.kr.sources.kis_stock_status_provider import KisStockStatusProvider

    return KisStockStatusProvider(client)


def build_krx_regime_bar_source(
    settings: Settings,
    *,
    cache_path,
    market: str = "KOSPI",
    idx_name: str = "코스피",
    max_fetch_per_call: int | None = None,
    client: KisReadOnlyClient | None = None,
    retry_window_trading_days: int | None = None,
    revise_recent_trading_days: int | None = None,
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
    ``KRX_INDEX_REVISE_RECENT_TRADING_DAYS``(기본 3·lead 97 2026-10-12): 봉이 있는 최근 이 거래일수를 매 호출
    KRX 우선·KIS 차선 기준으로 다시 받아 다르면 덮는 개정 창(provenance ``<원천>-revised-<td>``).
    """
    import httpx

    from stockbot.markets.kr.market_context.krx_index_history import (
        RECENT_RETRY_TRADING_DAYS_DEFAULT,
        REVISE_RECENT_TRADING_DAYS_DEFAULT,
        build_kis_krx_regime_bar_source,
        build_regime_bar_source,
    )

    key = settings.get("KRX_OPENAPI_KEY", "") or ""
    if not key:
        log.warning("regime: KRX_OPENAPI_KEY 부재 — KRX regime bar_source omit(KIS/inert 폴백)")
        return None

    if retry_window_trading_days is None:
        retry_window_trading_days = settings.get_int(
            "KRX_INDEX_RETRY_WINDOW_TRADING_DAYS", RECENT_RETRY_TRADING_DAYS_DEFAULT
        )
    if revise_recent_trading_days is None:
        revise_recent_trading_days = settings.get_int(
            "KRX_INDEX_REVISE_RECENT_TRADING_DAYS", REVISE_RECENT_TRADING_DAYS_DEFAULT
        )

    def _get_json(url: str, params: dict[str, str], headers: dict[str, str]) -> dict:
        return httpx.get(url, params=params, headers=headers, timeout=30.0).json()

    kis_client = client if client is not None else build_shared_quote_client_or_none(settings)
    if kis_client is not None:
        return build_kis_krx_regime_bar_source(
            kis_client, _get_json, key, cache_path=cache_path, market=market, idx_name=idx_name,
            max_fetch_per_call=max_fetch_per_call, retry_window_trading_days=retry_window_trading_days,
            revise_recent_trading_days=revise_recent_trading_days,
        )
    log.warning("regime: KIS quote client 부재(자격증명) — index history KRX 단독(폴백 없는 구 경로)")
    return build_regime_bar_source(
        _get_json, key, cache_path=cache_path, market=market, idx_name=idx_name,
        max_fetch_per_call=max_fetch_per_call, retry_window_trading_days=retry_window_trading_days,
        revise_recent_trading_days=revise_recent_trading_days,
    )


__all__ = [
    "build_board_context_provider",
    "build_kis_master_name_fn",
    "build_krx_regime_bar_source",
    "build_shared_quote_client_or_none",
    "build_status_provider",
]
