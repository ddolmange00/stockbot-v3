"""Shared pre-refresh for every producer of ``surface_snapshot``.

The trade runner and the desk-only analysis worker used to prepare different inputs before
exporting the same surface contract.  This module owns that preparation sequence so an app-only
session and a runner-owned session publish the same market-data meaning.  Every axis is isolated:
one provider failure is recorded in the receipt and cannot suppress the remaining axes or the
subsequent surface export.

Order capability is structurally absent.  Dependencies are public/read-only market clients already
used by the project: Finnhub/FRED, DART, and the KIS quote-only index source.
"""
from __future__ import annotations

import hashlib
import json
import logging
import re
import threading
from collections.abc import Callable, Iterable, Mapping, Sequence
from contextlib import suppress
from dataclasses import dataclass
from datetime import UTC, datetime, time, timedelta
from html import unescape
from pathlib import Path

from stockbot.analysis.desk_source_health_store import DeskSourceHealthStore
from stockbot.analysis.holding_events import (
    HeldTargets,
    read_held_kr_symbols,
    refresh_holding_events,
)
from stockbot.analysis.linked_ideas import build_linked_ideas
from stockbot.analysis.public_figure_digest import (
    REACTION_ELIGIBLE_DAYS,
    PostReactionConfig,
    collect_post_reactions,
    digest_cache_dir,
    watch_axis_plan,
)
from stockbot.analysis.public_figure_feed import (
    fetch_public_figure_posts,
    interpret_public_figure_post,
)
from stockbot.analysis.public_figure_store import (
    PUBLIC_FIGURE_STORE_FILENAME,
    PublicFigureStore,
)
from stockbot.analysis.us_market_brief import refresh_us_market_brief
from stockbot.market_data.macro_release_store import (
    MACRO_RELEASE_STORE_FILENAME,
    MacroReleaseStore,
)
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.markets.kr.market_context.market_context_builder import (
    refresh_market_context_cache_fallback,
)
from stockbot.markets.kr.sources.desk_collectors import (
    build_board_context_provider,
    build_kis_master_name_fn,
    build_krx_regime_bar_source,
    build_shared_quote_client_or_none,
)
from stockbot.markets.kr.sources.kr_earnings_calendar import refresh_kr_earnings_calendar
from stockbot.markets.kr.sources.kr_macro_calendar import (
    KR_MACRO_CALENDAR_ENABLED_ENV,
    refresh_kr_macro_calendar,
)
from stockbot.markets.kr.sources.naver_news import fetch_naver_news
from stockbot.markets.us.sources.finnhub_client import FinnhubClient
from stockbot.markets.us.sources.macro_reaction_collector import (
    MacroReactionConfig,
    collect_macro_reactions,
)
from stockbot.markets.us.sources.official_macro_releases import (
    MacroSourceConfig,
    collect_macro_releases,
    filter_rows_by_country,
)
from stockbot.markets.us.sources.polymarket_macro import (
    DEFAULT_POLYGON_RPC_URL,
    POLYMARKET_LICENSE_ACK,
    PolymarketMacroConfig,
    collect_polymarket_macro_probabilities,
)
from stockbot.markets.us.sources.polymarket_macro import (
    parse_registry as parse_polymarket_registry,
)
from stockbot.shared.paths import (
    index_history_cache_path,
    resolve_observe_dir,
    watchlist_news_path,
    watchlist_path,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.time_utils import utc_now
from stockbot.shared.watchlist import WatchlistCurationStore

log = logging.getLogger(__name__)


MarketContextRefresh = Callable[[datetime], object]


@dataclass(frozen=True)
class MarketDataRefreshReceipt:
    attempted: tuple[str, ...]
    failures: dict[str, str]


# When the KR index daily bar may be fixed in the desk cache (lead 97 2026-10-12, 정민님: "일봉은 마감
# 확정 뒤 값으로만 고정"). At the 15:30 auction end KIS still served the pre-auction close (cache KOSPI
# 10-08 6666.92 / 10-07 6816.00, fetched at the old 15:30 flip; official 6625.93 / 6803.90), while the
# lake's kis_index_daily rows ingested 18:30-18:54 KST were the official closes on every day checked
# (09-28..10-06). On 10-12 the bar taken at the 15:30 flip was 6394.26, a KIS re-fetch at 16:43 gave
# 6384.24 and the 18:57 re-check gave the same 6384.24 (KOSDAQ 849.99 -> 849.19 -> 849.19). The
# settle minute therefore lies between 15:30 and 16:43 on one day's evidence; 18:30 stays the bound
# backed by every day checked (lead 97: not moved earlier on one day). The cache's revision window
# (``KRX_INDEX_REVISE_RECENT_TRADING_DAYS``) re-checks the last bars against KRX on every later fire.
KR_INDEX_DAILY_FINAL = time(18, 30)

_context_lock = threading.Lock()
_context_sources: dict[str, dict[str, object]] = {}
_context_dates: dict[str, str] = {}
_context_clients: dict[str, object | None] = {}
#: The completed-index gate's cursor, kept across runs (``_refresh_completed_index_context``). The
#: desk job is a one-shot process every few minutes: the in-memory ``_context_dates`` gate was empty
#: on every run, so the index bars were fetched and the fallback context rebuilt on 441 of 442 runs
#: on 2026-10-13 instead of once per cursor (lead 46 #5, the memory inventory).
_CONTEXT_GATE_FILENAME = "desk_market_context_gate.json"
_SOURCE_HEALTH_FILENAME = "desk_source_health.json"
_SOURCE_HEALTH_STORE_FILENAME = "desk_source_health.sqlite3"
_MACRO_STORE_FILENAME = MACRO_RELEASE_STORE_FILENAME
#: ``schedule_source`` of the FOMC rows (`stockbot_io.providers.us.fed_fomc_calendar.SCHEDULE_SOURCE`).
_FOMC_SCHEDULE_SOURCE = "FED_FOMC_CALENDAR"
_MACRO_REACTION_ATTEMPTS_FILENAME = "macro_reaction_attempts.json"
_POLYMARKET_MACRO_REGISTRY_FILENAME = "polymarket_macro_markets.json"
_POLYMARKET_ONCHAIN_CURSOR_FILENAME = "polymarket_onchain_cursor.json"
# 15분 cadence × 96 = 약 24시간.  그 넘게 일시 실패가 이어지면 소스 문제로 보고 사유와 함께
# terminal 종결한다(감사 A10 — 영원 재시도 금지, 조용한 포기도 금지).
_MACRO_REACTION_MAX_TRANSIENT_ATTEMPTS = 96
_SOURCE_CADENCE_SECONDS = {
    "official_macro": 24 * 60 * 60,
    # W4-P0a VIX 기간구조 — provider 자체가 6회/일·30분 간격을 강제하므로 cadence 는 느슨해도 된다.
    "vix_term_structure": 60 * 60,
    # 예측시장 가격은 공식 일정/actual 과 독립된 CONTEXT_ONLY 관측이다. 원장 전체 fold 비용과
    # 공개 데이터 호출을 억제하면서도 장중 변화를 볼 수 있는 초기 cadence 를 1시간으로 둔다.
    "macro_predictions": 60 * 60,
    # 발표 후 +30분 창이 닫힌 이벤트만 골라 4축 반응을 1회 관측한다.  대상이 없으면 콜 0.
    "macro_reactions": 15 * 60,
    "us_market_brief": 5 * 60,
    "kr_market_news": 5 * 60,
    # 관심종목 뉴스는 종목당 기사 회전이라 시장 피드보다 느려도 된다(콜 예산 보호).
    "watchlist_news": 15 * 60,
    "kr_earnings": 5 * 60,
    # STR-9 보유 종목 이벤트 — 수집 축(KIS 종목상태, 보유 KR 종목당 1콜). 보유는 Rust 러너 장부라
    # 장중에 바뀐다: 새 보유가 다음 날까지 '미수집'으로 남지 않게 1시간마다 다시 묻는다.
    "holding_events": 60 * 60,
    # 사전 공표 일정이라 장중 변화 없음(월간 HTML 1콜 + 연간 XLSX 주 1회 = 하루 최대 2콜).
    "kr_macro_calendar": 24 * 60 * 60,
    "kr_market_context": 60,
    "stock_ownership": 15 * 60,
    "public_figures": 10 * 60,
    # 레이더 확인 자산 반응(발표 후 +5/+30분 · KR 다음 정규장) — 대상 없으면 콜 0.
    "public_figure_reactions": 15 * 60,
    "open_gap_forecast": 5 * 60,
    "linked_ideas": 5 * 60,
}
#: 보조 캘린더(ForexFactory weekly export)에서 **원장에 보존할** 국가.  US 외 통화는 국장·미장
#: 브리핑의 배경 사실(무슨 나라가 무슨 지표를 언제 내나)로만 쓰이며, 추적 kind 승격·숫자 컨센서스·
#: 서프라이즈 산식에는 구조적으로 들어가지 못한다(``official_macro_releases._foreign_kind``).
#: KRW 는 실측 0행이지만(2026-08-30 주 114행/9통화) 원천이 내주면 받도록 넣는다 — 없는 것을
#: 만들지 않고, 생기면 버리지 않는다.
_SUPPLEMENTAL_COUNTRIES = frozenset({"USD", "US", "EUR", "JPY", "CNY", "KRW"})
_PROJECT_ROOT = Path(__file__).resolve().parents[2]
_PUBLIC_FIGURE_STORE_FILENAME = PUBLIC_FIGURE_STORE_FILENAME  # SSOT = stockbot.analysis.public_figure_store
_OPEN_GAP_FORECAST_FILENAME = "open_gap_forecast.json"
_LINKED_IDEAS_FILENAME = "linked_ideas.json"
_KR_MARKET_NEWS_FILENAME = "kr_market_news.json"
# 국장을 움직이는 축. 각 항목 = (topic, 검색 질의, 제목 별칭).  별칭은 그 토픽의 **표준 동의어**
# 뿐이며(코스피=KOSPI, 환율=원달러 …) 새 의미를 만들지 않는다 — 아래 제목 매칭이 질의어 정확
# 일치만 요구하면 같은 사건을 다른 표기로 쓴 기사가 통째로 버려지기 때문이다(실패 사례: 질의
# "코스피"인데 제목이 "KOSPI 2,600 회복"·"증시 급락"). 질의어 자신은 항상 첫 별칭이다.
#
# 예산(2026-08-23): 토픽 10 × display 15 = 사이클당 최대 150행(구 5×30 과 동일) → dedupe 후
# 상한 80행도 그대로. 콜은 사이클당 10회이고 cadence 300초라 하루 최대 10×288=2,880콜이며,
# 관심종목 뉴스(사이클당 ≤10콜 · cadence 900초 → 하루 ≤960콜)와 스캔의 종목별 news velocity 가
# 같은 Naver 검색 무료 한도 25,000콜/일(근거 = stockbot/markets/kr/sources/naver_news.py 헤더 probe
# 기록)을 공유한다. 이 두 데스크 축의 합이 ≤3,840콜/일이라 스캔 몫을 잠식하지 않는다.
_KR_MARKET_NEWS_TOPICS: tuple[tuple[str, str, tuple[str, ...]], ...] = (
    ("MARKET", "증시", ("증시", "주식시장", "증권시장")),
    ("KOSPI", "코스피", ("코스피", "KOSPI")),
    ("KOSDAQ", "코스닥", ("코스닥", "KOSDAQ")),
    ("FX", "환율", ("환율", "원달러", "원·달러", "달러화", "외환")),
    ("RATES", "금리", ("금리", "국채", "채권", "한은", "금통위")),
    ("FED", "연준", ("연준", "FOMC", "파월")),
    ("OIL", "유가", ("유가", "원유", "WTI", "브렌트", "OPEC")),
    # "통상"은 부사("통상적으로")로도 흔해 별칭에서 뺀다 — 별칭은 오탐이 없는 표기만 넣는다.
    ("TRADE", "관세", ("관세", "무역수지", "수출입")),
    ("SEMICONDUCTOR", "반도체", ("반도체", "파운드리", "HBM", "D램")),
    ("BATTERY", "2차전지", ("2차전지", "이차전지", "배터리", "전기차")),
)
_KR_MARKET_NEWS_DISPLAY = 15
_KR_MARKET_NEWS_MAX_ROWS = 80
# 관심종목 뉴스: 사이클(15분)당 조회할 심볼 수와 심볼당 보존 기사 수.  관심종목이 이보다 많으면
# 가장 오래 조회하지 못한 심볼부터 라운드로빈으로 돈다(전수 조회 = 콜 폭증).  이 예산은 KR(Naver)
# 과 US(Finnhub) 가 **합산으로** 나눠 쓴다 — 축이 늘었다고 예산을 늘리지 않는다.
_WATCHLIST_NEWS_SYMBOLS_PER_CYCLE = 10
_WATCHLIST_NEWS_DISPLAY = 5
_WATCHLIST_NEWS_ITEMS_PER_SYMBOL = 5
# US 축 조회 창: 분석 경로(stockbot/markets/us/analysis/produce_us_company_analysis.py
# `_FINNHUB_NEWS_LOOKBACK_DAYS = 30`)와 같은 30일.  한 번 받은 목록에서 최신순 상위
# `_WATCHLIST_NEWS_ITEMS_PER_SYMBOL` 건만 남기며, Finnhub 응답 정렬은 문서로 보장되지 않아
# `_WATCHLIST_NEWS_US_FETCH_LIMIT` 만큼 여유 있게 받아 발행시각 기준으로 직접 정렬한다
# (limit 은 응답 파싱 상한이라 콜 수와 무관하다 — 종목당 언제나 1콜).
_WATCHLIST_NEWS_US_LOOKBACK_DAYS = 30
_WATCHLIST_NEWS_US_FETCH_LIMIT = 20
# 예외 메시지에는 호출 URL 이 그대로 실린다(httpx 는 요청 URL 을 메시지에 넣는다).  따라서 쿼리
# 파라미터 이름을 전부 덮어야 실키가 health 파일→화면까지 새지 않는다.  `\b` 대신 언더스코어를
# 포함한 경계를 쓰는 이유: `client_secret`·`app_secret` 은 `_` 가 단어문자라 `\bsecret\b` 로 잡히지
# 않는다.  긴 이름을 먼저 두어 짧은 대안이 앞에서 소비하지 못하게 한다.
_SECRET_TEXT = re.compile(
    r"(?i)(?<![0-9A-Za-z_])("
    r"api[_-]?key|app[_-]?key|app[_-]?secret|client[_-]?id|client[_-]?secret|"
    r"crtfc[_-]?key|service[_-]?key|access[_-]?token|secret|token|authorization|"
    r"account_no|bearer"
    r")(?![0-9A-Za-z_])(?:\s*[:=]?\s*[^\s,;]+)?"
)


def _normalized_headline(text: str) -> str:
    """Whitespace-insensitive, case-insensitive form used for deterministic headline matching."""
    return re.sub(r"\s+", "", text).casefold()


def _redacted_error(exc: Exception) -> str:
    text = f"{type(exc).__name__}: {exc}"[:300]
    return _SECRET_TEXT.sub(lambda match: f"{match.group(1)} [REDACTED]", text)


def refresh_official_macro(
    settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    # 보조 컨센서스는 대표님 지시(2026-08-26 — 지표 해석의 예상·서프라이즈 축 가동)로 기본 활성.
    # PIT 가드(merge_release_rows: 발표 후 수집분 기각)·원문 hash 보존은 provider 가 강제하고,
    # 소스 실패는 receipt PARTIAL 로 격리된다.  env 로 끌 수 있다(비상 스위치).
    config = MacroSourceConfig(
        include_supplemental_consensus=settings.get_bool(
            "PUBLIC_MACRO_SUPPLEMENTAL_ENABLED", True
        ),
        # 모델 나우캐스트(Cleveland Fed · 무키 공개 · 일 1회) — 다음 CPI 계열 발표의 "예상(모델)"
        # 칸을 설문 수집 주간 전에도 채운다.  설문 컨센서스와 별도 필드이며 서프라이즈 미사용.
        include_model_nowcast=settings.get_bool("PUBLIC_MACRO_NOWCAST_ENABLED", True),
        # W11-A: BEA 공식 발표 **시각**(GDP·PCE) — owner 승인으로 기본 ON.  FRED releases 는 날짜만
        # 주므로 이 축이 없으면 GDP/PCE 발표일이 이벤트 임박 게이트에 잡히지 않는다.  켜면
        # ``us_market_brief.read_us_event_soon`` 이 그 날을 이벤트일로 판정해 US 신규 진입이
        # 보류되고 KR 피라미딩 ADD 가 거부된다 — **보수화 방향의 거래 동작 변경**이며 그것이
        # 승인된 내용이다(취소 스위치 = env ``PUBLIC_MACRO_BEA_SCHEDULE_ENABLED=false``).
        include_bea_schedule=settings.get_bool("PUBLIC_MACRO_BEA_SCHEDULE_ENABLED", True),
        # W11-A: 보조 캘린더의 **다통화 보존**.  비-US 행은 제목 슬러그만 갖고 추적 kind·숫자
        # 컨센서스로 승격되지 않으므로(``_foreign_kind``) 미국 서프라이즈 산식에 섞이지 않고,
        # US 전용 소비자(브리핑 econ_calendar → 이벤트 게이트)는 :func:`_brief_macro_rows` 의
        # ``filter_rows_by_country`` 를 반드시 통과한다.  이 두 가드가 같은 커밋에 있어야 한다.
        supplemental_countries=_SUPPLEMENTAL_COUNTRIES,
    )
    rows, receipts = collect_macro_releases(now, config)
    MacroReleaseStore(Path(state_dir) / _MACRO_STORE_FILENAME).capture(rows, receipts)
    source_receipts = [receipt for receipt in receipts if not receipt.get("event_id")]
    source_errors = [
        receipt for receipt in source_receipts if receipt.get("status") == "ERROR"
    ]
    # A source that answered but yielded nothing is a collection loss too, so it must not be
    # reported as a healthy "OK, 0 rows" axis.  Both feed the degraded status below.
    empty_sources = [
        receipt for receipt in source_receipts if receipt.get("status") == "PARSED_NONE"
    ]
    return {
        "status": "PARTIAL" if source_errors or empty_sources else "OK",
        "row_count": len(rows),
        "last_success_at": now.isoformat(),
        "rows": rows,
        "source_errors": [str(receipt.get("source") or "UNKNOWN") for receipt in source_errors],
        "empty_sources": [
            f"{receipt.get('source') or 'UNKNOWN'}:{receipt.get('reason') or 'PARSED_NONE'}"
            for receipt in empty_sources
        ],
    }


def _utc_zulu(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def refresh_macro_predictions(
    settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """Capture finalized Polygon Polymarket fills as additive PIT context.

    Project-owner approval authorizes this repository change; it does not grant vendor data
    rights. Network access therefore requires both an explicit enable switch and the exact
    Polymarket+ICE permission acknowledgement. A missing gate is a visible, data-less normal
    result and must call neither Polygon RPC nor a fetch helper.
    """
    if not settings.get_bool("POLYMARKET_MACRO_ENABLED", False):
        return {"status": "DISABLED_BY_CONFIG", "row_count": 0}
    if settings.get("POLYMARKET_DATA_LICENSE_ACK", "") != POLYMARKET_LICENSE_ACK:
        return {"status": "DISABLED_LICENSE_NOT_ACKNOWLEDGED", "row_count": 0}

    registry_path = _PROJECT_ROOT / "config" / _POLYMARKET_MACRO_REGISTRY_FILENAME
    registry = json.loads(registry_path.read_text(encoding="utf-8"))
    mappings = parse_polymarket_registry(registry)
    if not mappings:
        return {"status": "UNAVAILABLE_NO_MARKET_MAPPING", "row_count": 0}

    cutoff = now if now.tzinfo is not None else now.replace(tzinfo=UTC)
    cutoff = cutoff.astimezone(UTC)
    store = MacroReleaseStore(Path(state_dir) / _MACRO_STORE_FILENAME)
    upcoming = store.latest(
        _utc_zulu(cutoff), _utc_zulu(cutoff + timedelta(days=45))
    )
    upcoming_ids = {
        str(row.get("event_id") or "")
        for row in upcoming
        if isinstance(row, dict) and row.get("actual") is None
    }
    eligible = tuple(
        mapping for mapping in mappings
        if mapping["macro_event_id"] in upcoming_ids
    )
    unmatched_count = len(mappings) - len(eligible)
    if not eligible:
        return {
            "status": "UNAVAILABLE_NO_UPCOMING_EVENT_MAPPING",
            "row_count": 0,
            "configured_count": len(mappings),
            "unmatched_mapping_count": unmatched_count,
        }

    checkpoint_path = Path(state_dir) / _POLYMARKET_ONCHAIN_CURSOR_FILENAME
    checkpoint = None
    if checkpoint_path.exists():
        checkpoint = json.loads(checkpoint_path.read_text(encoding="utf-8"))
    result = collect_polymarket_macro_probabilities(
        eligible,
        now=cutoff,
        config=PolymarketMacroConfig(
            license_acknowledged=True,
            rpc_url=settings.get(
                "POLYMARKET_POLYGON_RPC_URL", DEFAULT_POLYGON_RPC_URL
            ).strip(),
        ),
        checkpoint=checkpoint,
    )
    # 커서는 원장 행이 0건이어도 전진해야 같은 고밀도 Polygon 범위를 매 시각 재수집하지 않는다.
    # 반대로 실패한 chunk 앞까지만 provider가 전진시키므로 오류 구간을 건너뛰지 않는다.
    write_json(checkpoint_path, result.checkpoint)
    if result.rows:
        store.capture(result.rows, result.receipts)
    if result.errors and not result.rows:
        raise RuntimeError(
            f"Polymarket macro collection failed for {len(result.errors)} mapping(s)"
        )
    if result.errors:
        log.warning(
            "Polymarket macro collection partial: %d mapping(s) failed",
            len(result.errors),
        )
    if result.errors:
        status = "PARTIAL" if result.rows else "UNAVAILABLE_ONCHAIN_RPC_ERROR"
    elif result.has_more:
        status = "PARTIAL" if result.rows else "UNAVAILABLE_ONCHAIN_CATCHING_UP"
    elif result.rows:
        status = "OK"
    else:
        status = "UNAVAILABLE_NO_NEW_FINALIZED_FILL"
    return {
        "status": status,
        "row_count": sum(
            len(row.get("prediction_markets") or []) for row in result.rows
        ),
        "event_count": len(result.rows),
        "configured_count": len(mappings),
        "unmatched_mapping_count": unmatched_count,
        "mapping_error_count": len(result.errors),
        "finalized_block": result.finalized_block,
        "scanned_through_block": result.scanned_through_block,
        "has_more": result.has_more,
        "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
    }


def refresh_macro_reactions(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """Observe post-release cross-asset reactions for events that still lack one.

    Reads the same append-only PIT store the official collector writes, selects released events
    without a reaction capture, and folds the observation back as an immutable ``DERIVED``
    snapshot.  Transient failures leave the event unselected for the next cycle; structural
    history gaps are captured once with their reason (no eternal retry, no silent zero).
    """
    store = MacroReleaseStore(Path(state_dir) / _MACRO_STORE_FILENAME)

    # 저장 행의 시각은 "…Z" 표기다.  isoformat()의 "+00:00" 과 문자열 비교하면 같은 초의 발표가
    # 창 경계에서 어긋난다(감사 A12) — 같은 표기로 정규화해 비교한다.
    events = store.latest(_utc_zulu(now - timedelta(days=90)), _utc_zulu(now))
    pending = [
        event for event in events
        if event.get("released_at_utc") and event.get("actual") is not None
        and not event.get("reaction_captured_at_utc")
    ]
    # 최신 발표 우선 — 오래된 이벤트의 영구 실패가 per-cycle 상한을 독점해 새 발표를 굶기지
    # 않게 한다(감사 A10 head-of-line 완화).
    pending.sort(key=lambda event: str(event.get("released_at_utc") or ""), reverse=True)
    if not pending:
        return {
            "status": "OK", "row_count": 0,
            "blank_reason": "반응 관측 대기 발표 없음",
            "last_success_at": now.isoformat(),
        }
    rows, receipts = collect_macro_reactions(pending, now, MacroReactionConfig())
    skipped = [
        receipt for receipt in receipts if receipt.get("status") == "ERROR"
    ]
    # 일시 실패 시도 원장(감사 A10) — 같은 이벤트가 상한(15분×96=24시간)을 넘겨 실패하면
    # 영원히 재시도하지 않고 사유를 단 terminal 스냅샷으로 종결한다.  성공하면 원장에서 지운다.
    attempts_path = Path(state_dir) / _MACRO_REACTION_ATTEMPTS_FILENAME
    attempts: dict[str, int] = {}
    with suppress(OSError, ValueError, TypeError):
        loaded = json.loads(attempts_path.read_text(encoding="utf-8"))
        if isinstance(loaded, dict):
            attempts = {str(k): int(v) for k, v in loaded.items() if isinstance(v, int)}
    captured_ids = {str(row.get("event_id")) for row in rows}
    for event_id in list(attempts):
        if event_id in captured_ids:
            del attempts[event_id]
    terminal_rows: list[dict[str, object]] = []
    terminal_receipts: list[dict[str, object]] = []
    for receipt in skipped:
        event_id = str(receipt.get("event_id_skipped") or "")
        if not event_id:
            continue
        attempts[event_id] = attempts.get(event_id, 0) + 1
        if attempts[event_id] >= _MACRO_REACTION_MAX_TRANSIENT_ATTEMPTS:
            reason = (
                f"일시 실패 {attempts[event_id]}회(약 24시간) 초과 — 마지막 오류 "
                f"{str(receipt.get('error_type') or '미상')[:120]}"
            )
            terminal_rows.append({
                "event_id": event_id,
                "reactions": {},
                "reaction_quality": "UNAVAILABLE_SOURCE",
                "reaction_gaps": {"ALL": reason},
                "reaction_captured_at_utc": now.isoformat(),
            })
            terminal_receipts.append({
                "event_id": event_id,
                "captured_at_utc": now.isoformat(),
                "source_type": "DERIVED",
                "raw_sha256": hashlib.sha256(
                    f"UNAVAILABLE_SOURCE:{event_id}:{now.isoformat()}".encode()
                ).hexdigest(),
            })
            del attempts[event_id]
    if rows or terminal_rows:
        store.capture([*rows, *terminal_rows], [*receipts, *terminal_receipts])
    write_json(attempts_path, attempts)
    observed = sum(1 for row in rows if row.get("reactions"))
    return {
        "status": "PARTIAL" if skipped else "OK",
        "row_count": len(rows),
        "observed_count": observed,
        "terminal_count": len(terminal_rows),
        "pending_count": len(pending) - len(rows) - len(skipped),
        "skipped_errors": [str(r.get("error_type") or "") for r in skipped][:4],
        "last_success_at": now.isoformat(),
    }


def refresh_stock_ownership(
    _settings: Settings,
    _state_dir: str | Path,
    *,
    symbols: Iterable[str],
    now: datetime,
) -> dict[str, object]:
    """Register the durable input population; Surface export performs the read-only join.

    DART/SEC facts already belong to CompanyAnalysis and the derivative provider already has a
    bounded 15-minute cache.  This axis intentionally performs no second network collection.
    """
    return {
        "status": "OK",
        "row_count": len(_unique_symbols(symbols)),
        "last_success_at": now.isoformat(),
    }


def refresh_kr_market_news(
    settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """Collect a bounded KR market-impact feed using the existing Naver News contract.

    This is deliberately separate from per-symbol news velocity (``refresh_watchlist_news``): the
    Desk needs the axes that move the whole board — broad market, index, FX, rates, the Fed, oil,
    trade policy and the two leading sectors — even when no current scan candidate mentions them.
    Topic membership is decided by the standard-synonym alias table above, so the same event is
    kept regardless of spelling.  Missing credentials keep the last durable cache and are surfaced
    as unavailable; partial topic failure never erases successful rows.
    """
    path = Path(state_dir) / _KR_MARKET_NEWS_FILENAME
    existing = None
    with suppress(OSError, ValueError, TypeError):
        existing = json.loads(path.read_text(encoding="utf-8"))
    client_id = settings.get("NAVER_CLIENT_ID", "").strip()
    client_secret = settings.get("NAVER_CLIENT_SECRET", "").strip()
    if not client_id or not client_secret:
        return {
            "status": "UNAVAILABLE_NO_CREDENTIALS",
            "row_count": len((existing or {}).get("rows") or []),
        }

    rows: list[dict[str, object]] = []
    failed_topics: list[str] = []
    for topic, query, aliases in _KR_MARKET_NEWS_TOPICS:
        try:
            articles = fetch_naver_news(
                query,
                client_id=client_id,
                client_secret=client_secret,
                display=_KR_MARKET_NEWS_DISPLAY,
            )
        except Exception:
            failed_topics.append(topic)
            continue
        normalized_aliases = tuple(_normalized_headline(alias) for alias in aliases)
        for article in articles:
            title = re.sub(r"<[^>]+>", "", unescape(article.title or "")).strip()
            if not title:
                continue
            # The per-symbol provider permits a financially worded description-only match.  That
            # is useful for company velocity but too noisy for broad terms (for example a crypto
            # headline whose body merely mentions rates).  Market topics must still occur in the
            # title — the alias list only widens *how the same topic is spelled* (코스피/KOSPI,
            # 환율/원달러), so the description-only noise defence is unchanged.
            normalized_title = _normalized_headline(title)
            if not any(alias in normalized_title for alias in normalized_aliases):
                continue
            rows.append({
                "market": "KR",
                "topic": topic,
                "title": title[:300],
                "url": article.url if isinstance(article.url, str) else "",
                "published_at": article.pub_date.isoformat(),
                "source": "Naver News Search",
            })
    if not rows and failed_topics:
        raise RuntimeError(
            f"KR market news fetch failed for {len(failed_topics)}/{len(_KR_MARKET_NEWS_TOPICS)} topics"
        )

    rows.sort(key=lambda row: str(row.get("published_at") or ""), reverse=True)
    deduped: list[dict[str, object]] = []
    seen: set[str] = set()
    for row in rows:
        key = str(row.get("url") or row.get("title") or "").strip().lower()
        if not key or key in seen:
            continue
        seen.add(key)
        deduped.append(row)
        if len(deduped) >= _KR_MARKET_NEWS_MAX_ROWS:
            break
    payload = {
        "schema": "kr_market_news.v1",
        "status": "PARTIAL" if failed_topics else ("OK" if deduped else "EMPTY"),
        "generated_at_utc": now.isoformat(),
        "source": "Naver News Search API",
        "topics": [topic for topic, _query, _aliases in _KR_MARKET_NEWS_TOPICS],
        "failed_topics": failed_topics,
        "rows": deduped,
    }
    write_json(path, payload)
    return {
        "status": payload["status"],
        "row_count": len(deduped),
        "last_success_at": now.isoformat(),
    }


def _is_kr_symbol(symbol: str) -> bool:
    """KR 상장코드 판정(KRX 6자 단축코드, 숫자·영문 대문자) — ``analyze_symbol_jobs`` 와 같은 규약."""
    return re.fullmatch(r"[0-9A-Z]{6}", symbol) is not None


def _existing_watchlist_news(path: Path) -> dict[str, dict[str, object]]:
    """직전 사이클 산출을 symbol→row 로 읽는다. 부재/손상 = 빈 맵(직전 값 없음)."""
    raw = None
    with suppress(OSError, ValueError, TypeError):
        raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict) or raw.get("schema") != "watchlist_news.v1":
        return {}
    out: dict[str, dict[str, object]] = {}
    for row in raw.get("rows") or []:
        if not isinstance(row, dict):
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if symbol:
            out[symbol] = row
    return out


def _watchlist_news_items(articles: Iterable[object]) -> list[dict[str, object]]:
    items: list[dict[str, object]] = []
    for article in articles:
        raw_title = getattr(article, "title", "") or ""
        title = re.sub(r"<[^>]+>", "", unescape(str(raw_title))).strip()
        if not title:
            continue
        url = getattr(article, "url", "")
        pub = getattr(article, "pub_date", None)
        items.append({
            "title": title[:300],
            "url": url if isinstance(url, str) else "",
            "published_at": pub.isoformat() if isinstance(pub, datetime) else None,
            "source": "Naver News Search",
        })
        if len(items) >= _WATCHLIST_NEWS_ITEMS_PER_SYMBOL:
            break
    return items


def _us_watchlist_news_items(
    articles: Iterable[object], *, now: datetime,
) -> list[dict[str, object]]:
    """Finnhub ``UsNewsItem`` → KR 행과 **같은 4필드**(title/url/published_at/source) 아이템.

    분석 경로의 :func:`trade.application.finnhub_analysis_loaders.build_finnhub_news_load` 는 같은
    입력을 쓰지만 산출이 ``NewsFact`` + ``SourceEvidence``(PIT 커토프·revision 계보)라 이 캐시의
    행 형상이 아니다 — 그래서 여기서는 그 계약을 재사용하지 않고 최소 매핑만 한다.  단 위생 규칙
    (빈 제목 제거·비 HTTP(S) URL 은 링크로 만들지 않음·관측 시점 이후 기사 제외)은 같다.

    Finnhub 는 응답 정렬을 문서로 보장하지 않으므로 발행시각 내림차순으로 직접 정렬한 뒤 자른다.
    """
    now_utc = now if now.tzinfo is not None else now.replace(tzinfo=UTC)
    normalized: list[tuple[int, dict[str, object]]] = []
    for article in articles:
        title = str(getattr(article, "headline", "") or "").strip()
        ts = getattr(article, "ts_epoch", 0)
        if not title or not isinstance(ts, (int, float)) or ts <= 0:
            continue
        published = datetime.fromtimestamp(int(ts), tz=UTC)
        if published > now_utc:
            # 관측 시점 이후 발행으로 찍힌 행은 정렬 최상단을 차지해 화면을 오도한다.
            continue
        url = str(getattr(article, "url", "") or "").strip()
        source = str(getattr(article, "source", "") or "").strip()
        normalized.append((int(ts), {
            "title": title[:300],
            "url": url if url.startswith(("https://", "http://")) else "",
            "published_at": published.isoformat(),
            "source": source or "Finnhub",
        }))
    normalized.sort(key=lambda pair: pair[0], reverse=True)
    return [item for _ts, item in normalized[:_WATCHLIST_NEWS_ITEMS_PER_SYMBOL]]


def _us_watchlist_news_row(
    symbol: str,
    *,
    client: FinnhubClient | None,
    client_error: str | None,
    prior: dict[str, object],
    prior_items: list[object],
    from_date: str,
    to_date: str,
    now: datetime,
) -> tuple[dict[str, object], bool]:
    """US 관심종목 1건 수집 → (행, 성공여부).  KR 경로와 같은 행 형상·같은 실패 격리 규약.

    ``FinnhubClient.fetch_company_news`` 는 fail-soft 라(예외를 삼키고 ``[]`` + warning 로그)
    "조회 창에 기사가 없다"와 "fetch 가 실패했다"를 응답만으로 구분할 수 없다.  그래서 0건을
    ``OK`` 로 위장하지 않고 ``EMPTY`` + 구분 불가 사유로 남기며 실패 목록에 넣는다(화면이 그
    종목을 "수집 실패"로 표시해 조용한 빈칸이 정상처럼 보이지 않게 한다).  0건일 때는 직전
    기사·직전 성공 시각도 지우지 않는다 — 확인되지 않은 수집으로 기존 사실을 덮지 않는다.
    """
    base: dict[str, object] = {
        "symbol": symbol,
        # Finnhub company-news 는 회사명을 주지 않는다(profile2 는 별도 콜 = 예산 2배).
        # 티커가 곧 표시 이름이라 이름 축은 직전 값 보존만 한다.
        "name": prior.get("name"),
        "market": "US",
        "last_attempt_at_utc": now.isoformat(),
    }
    if client is None:
        return {
            **base,
            "items": prior_items,
            "fetched_at_utc": prior.get("fetched_at_utc"),
            "status": "ERROR",
            "error": client_error or "Finnhub 클라이언트를 만들지 못했습니다.",
        }, False
    try:
        articles = client.fetch_company_news(
            symbol,
            from_date=from_date,
            to_date=to_date,
            limit=_WATCHLIST_NEWS_US_FETCH_LIMIT,
        )
    except Exception as exc:
        return {
            **base,
            "items": prior_items,
            "fetched_at_utc": prior.get("fetched_at_utc"),
            "status": "ERROR",
            "error": _redacted_error(exc),
        }, False
    items = _us_watchlist_news_items(articles, now=now)
    if not items:
        return {
            **base,
            "items": prior_items,
            "fetched_at_utc": prior.get("fetched_at_utc"),
            "status": "EMPTY",
            "error": (
                f"Finnhub company-news {from_date}~{to_date} 응답에 표시 가능한 기사가 없습니다"
                " — 조회 창 기사 부재와 provider fail-soft 실패를 응답만으로 구분할 수 없습니다."
            ),
        }, False
    return {
        **base,
        "items": items,
        "fetched_at_utc": now.isoformat(),
        "status": "OK",
        "error": None,
    }, True


def refresh_watchlist_news(
    settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
    name_fn: Callable[[str], str] | None = None,
) -> dict[str, object]:
    """관심종목별 최신 기사 캐시(``watchlist_news.v1``) — 화면이 종목 옆에 붙일 헤드라인 원천.

    시장 전체 피드(:func:`refresh_kr_market_news`)와 축이 다르다: 이쪽은 **대표님이 실제로 보고
    있는 종목**의 기사만 모은다.  스캔의 news velocity 와도 다르다 — velocity 는 스캔 후보에만
    붙고 캔들 신호로 소비되며 화면에 남지 않는다.

    콜 예산: 사이클당 최대 ``_WATCHLIST_NEWS_SYMBOLS_PER_CYCLE`` 심볼(cadence 900초 → 하루
    ≤960콜)이며 **KR·US 가 이 하나의 예산을 나눠 쓴다**(축이 늘어도 콜은 늘지 않는다).  회전
    기준은 **마지막 시도 시각**이지 마지막 성공 시각이 아니다 — 성공만 기준으로 두면 영구
    실패하는 한 종목이 슬롯을 계속 차지해 나머지가 굶는다.  성공 시각은 행의 ``fetched_at_utc``
    로 따로 보존해 화면이 데이터 나이를 그대로 읽는다.

    시장별 원천: KR = 네이버 뉴스 검색(종목명 질의), US = Finnhub ``/company-news``(티커 질의 ·
    분석 경로가 이미 쓰는 무료 엔드포인트).  Finnhub 무료 한도는 60콜/분인데 이 축은 한 사이클에
    최다 10콜이고 cadence 900초라 분당 평균 0.67콜 — 한도의 1/6 이 순간 최대치다.

    자격증명은 시장별로 판정한다: 한 쪽 키만 있으면 그 시장만 수집하고 다른 시장 행은
    ``UNAVAILABLE_NO_CREDENTIALS`` 로 사유를 남긴다(예전의 ``NOT_SUPPORTED_US_V1`` = "원천이 없다"
    는 사실이 아니므로 폐기).  양쪽 다 없을 때만 수집 자체를 건너뛰고 직전 캐시를 보존한다.

    부분 실패 격리: 한 심볼의 fetch 실패는 그 심볼의 직전 기사만 유지한 채 사유를 남기고, 다른
    심볼의 갱신이나 파일 자체를 지우지 않는다.
    """
    path = watchlist_news_path(Path(state_dir))
    previous = _existing_watchlist_news(path)
    client_id = settings.get("NAVER_CLIENT_ID", "").strip()
    client_secret = settings.get("NAVER_CLIENT_SECRET", "").strip()
    finnhub_key = settings.get("FINNHUB_API_KEY", "").strip()
    kr_enabled = bool(client_id and client_secret)
    us_enabled = bool(finnhub_key)
    if not kr_enabled and not us_enabled:
        return {
            "status": "UNAVAILABLE_NO_CREDENTIALS",
            "row_count": len(previous),
        }

    records = WatchlistCurationStore(watchlist_path(Path(state_dir))).load()
    active = sorted(
        {
            str(symbol or "").strip().upper()
            for symbol, record in records.items()
            if record.active and str(symbol or "").strip()
        }
    )
    fetchable = [
        symbol for symbol in active
        if (kr_enabled if _is_kr_symbol(symbol) else us_enabled)
    ]
    # 회전: 마지막 **시도**가 오래된 순(미시도 = "" 로 가장 앞) → 같으면 심볼 순으로 결정론.
    # KR/US 를 한 목록에서 함께 정렬하므로 두 시장이 같은 예산 안에서 공평하게 돈다.
    due = sorted(
        fetchable,
        key=lambda symbol: (
            str((previous.get(symbol) or {}).get("last_attempt_at_utc") or ""),
            symbol,
        ),
    )[:_WATCHLIST_NEWS_SYMBOLS_PER_CYCLE]
    due_set = set(due)

    # 이름 해소는 실제로 조회할 KR 심볼이 있을 때만 만든다(마스터 캐시 지연 로드).  기본 구현은
    # 스캔 뉴스 provider 와 같은 KIS 마스터 lookup 이며, 자기 state dir 을 settings 로 해석한다 —
    # 이 coordinator 의 두 호출부(stockbot/app/runner.py · scripts/ops/stock_analysis_worker.py)가
    # 넘기는 state_dir 과 같은 값이다.
    resolve_name = name_fn
    if resolve_name is None and any(_is_kr_symbol(symbol) for symbol in due):
        resolve_name = build_kis_master_name_fn(settings)

    # US 클라이언트도 실제 조회할 심볼이 있을 때만 만든다. 생성 실패(빈 키 등)는 해당 심볼 행의
    # 사유로 내려가고 KR 축을 죽이지 않는다.
    us_client: FinnhubClient | None = None
    us_client_error: str | None = None
    if any(not _is_kr_symbol(symbol) for symbol in due):
        try:
            us_client = FinnhubClient(finnhub_key)
        except Exception as exc:
            us_client_error = _redacted_error(exc)
    us_to_date = (now if now.tzinfo is not None else now.replace(tzinfo=UTC)).astimezone(UTC).date()
    # UTC 날짜는 ET 날짜보다 항상 같거나 하루 앞서므로 to_date 로 당일 ET 기사를 놓치지 않는다.
    us_from_date = us_to_date - timedelta(days=_WATCHLIST_NEWS_US_LOOKBACK_DAYS)

    rows: list[dict[str, object]] = []
    refreshed: list[str] = []
    failed: list[str] = []
    for symbol in active:
        prior = previous.get(symbol) or {}
        prior_items = prior.get("items") if isinstance(prior.get("items"), list) else []
        market = "KR" if _is_kr_symbol(symbol) else "US"
        if not (kr_enabled if market == "KR" else us_enabled):
            rows.append({
                "symbol": symbol,
                "name": prior.get("name"),
                "market": market,
                "items": prior_items,
                "fetched_at_utc": prior.get("fetched_at_utc"),
                "last_attempt_at_utc": prior.get("last_attempt_at_utc"),
                "status": "UNAVAILABLE_NO_CREDENTIALS",
                "error": (
                    "NAVER_CLIENT_ID/SECRET 이 없어 국내 종목 뉴스를 조회하지 않습니다."
                    if market == "KR"
                    else "FINNHUB_API_KEY 가 없어 미국 종목 뉴스를 조회하지 않습니다."
                ),
            })
            continue
        if symbol not in due_set:
            rows.append({
                "symbol": symbol,
                "name": prior.get("name"),
                "market": market,
                "items": prior_items,
                "fetched_at_utc": prior.get("fetched_at_utc"),
                "last_attempt_at_utc": prior.get("last_attempt_at_utc"),
                "status": str(prior.get("status") or "PENDING_FIRST_FETCH"),
                "error": prior.get("error"),
            })
            continue
        if market == "US":
            row, outcome = _us_watchlist_news_row(
                symbol,
                client=us_client,
                client_error=us_client_error,
                prior=prior,
                prior_items=prior_items,
                from_date=us_from_date.isoformat(),
                to_date=us_to_date.isoformat(),
                now=now,
            )
            rows.append(row)
            (refreshed if outcome else failed).append(symbol)
            continue
        name = ""
        if resolve_name is not None:
            with suppress(Exception):
                name = str(resolve_name(symbol) or "").strip()
        if not name:
            # 종목명이 없으면 검색어가 없다 — 티커로 검색하면 사실상 0건이라(naver_news 헤더 실측)
            # 콜을 쓰지 않고 사유만 남긴다.
            failed.append(symbol)
            rows.append({
                "symbol": symbol,
                "name": None,
                "market": "KR",
                "items": prior_items,
                "fetched_at_utc": prior.get("fetched_at_utc"),
                "last_attempt_at_utc": now.isoformat(),
                "status": "NAME_UNRESOLVED",
                "error": "KIS 종목 마스터에서 종목명을 찾지 못해 검색어를 만들 수 없습니다.",
            })
            continue
        try:
            articles = fetch_naver_news(
                name,
                client_id=client_id,
                client_secret=client_secret,
                display=_WATCHLIST_NEWS_DISPLAY,
            )
        except Exception as exc:
            failed.append(symbol)
            rows.append({
                "symbol": symbol,
                "name": name,
                "market": "KR",
                "items": prior_items,
                "fetched_at_utc": prior.get("fetched_at_utc"),
                "last_attempt_at_utc": now.isoformat(),
                "status": "ERROR",
                "error": _redacted_error(exc),
            })
            continue
        refreshed.append(symbol)
        rows.append({
            "symbol": symbol,
            "name": name,
            "market": "KR",
            "items": _watchlist_news_items(articles),
            "fetched_at_utc": now.isoformat(),
            "last_attempt_at_utc": now.isoformat(),
            "status": "OK",
            "error": None,
        })

    status = "EMPTY" if not rows else ("PARTIAL" if failed else "OK")
    # 파일 전체의 원천 표기는 이번 사이클에 **실제로 쓸 수 있었던** 원천만 적는다(키 없는 축을
    # 원천으로 적으면 화면이 조회한 적 없는 축을 조회했다고 읽는다). 행별 원천은 items[].source.
    enabled_sources = [
        label for label, enabled in (
            ("Naver News Search API", kr_enabled),
            ("Finnhub company-news", us_enabled),
        ) if enabled
    ]
    payload = {
        "schema": "watchlist_news.v1",
        "status": status,
        "generated_at_utc": now.isoformat(),
        "source": " + ".join(enabled_sources),
        "symbol_count": len(rows),
        "refreshed_symbols": refreshed,
        "failed_symbols": failed,
        "rows": rows,
    }
    write_json(path, payload)
    return {
        "status": status,
        "row_count": len(rows),
        "last_success_at": now.isoformat(),
    }


def refresh_public_figures(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    registry = json.loads(
        (_PROJECT_ROOT / "config" / "public_figure_sources.json").read_text(encoding="utf-8")
    )
    if registry.get("schema") != "public_figure_sources.v1":
        raise ValueError("public figure source registry schema mismatch")
    receipt = fetch_public_figure_posts(
        registry.get("sources") or [],
        since=(now - timedelta(days=7)).isoformat(),
        collected_at_utc=now.isoformat(),
    )
    # ``capture`` 는 **이미 저장된 원문이 발행처에서 수정돼 다시 도착한 건**의 영수증을 돌려준다
    # (원본은 불변으로 두고 개정을 별도 테이블에 적재). 그 반환을 버리면 "원문이 바뀌었다"는 사실이
    # 어디에도 남지 않는다 — health 스키마에는 note 칼럼이 없으므로 결과 dict + 로그로 드러낸다.
    revisions = PublicFigureStore(
        Path(state_dir) / _PUBLIC_FIGURE_STORE_FILENAME
    ).capture(receipt.posts)
    if revisions:
        log.warning(
            "public figure source revised %d post(s): %s",
            len(revisions),
            ", ".join(sorted(str(row.get("post_id") or "") for row in revisions)[:5]),
        )
    return {
        "status": "PARTIAL" if receipt.errors else "OK",
        "row_count": len(receipt.posts),
        "last_success_at": now.isoformat(),
        "errors": [error.code for error in receipt.errors],
        "revised_count": len(revisions),
        "revised_post_ids": sorted(str(row.get("post_id") or "") for row in revisions)[:20],
    }


def refresh_public_figure_reactions(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """레이더 카드가 선언한 확인 자산의 발표 후 반응을 실관측한다(owner 2026-08-26).

    입력은 이미 수집된 post 저장소뿐이고, 네트워크는 Yahoo 공개 차트 하나다(키 0 · 주문 0).
    관측치는 표시·판정 전용이며 family score·사이징·진입 경로에 들어가지 않는다.
    """
    store = PublicFigureStore(Path(state_dir) / _PUBLIC_FIGURE_STORE_FILENAME)
    aware_now = now if now.tzinfo is not None else now.replace(tzinfo=UTC)
    horizon = aware_now - timedelta(days=REACTION_ELIGIBLE_DAYS)
    eligible: list[tuple[dict[str, object], str]] = []
    for post in store.latest(limit=100):
        interpretation = interpret_public_figure_post(post)
        category = str(interpretation.get("category") or "")
        axes, _want_kr = watch_axis_plan(category)
        if str(interpretation.get("relevance") or "").upper() == "LOW" or not axes:
            continue
        # 시각 비교는 파싱 후에만 한다 — "…Z" 와 "+00:00" 문자열 비교는 표기가 하나만 바뀌어도
        # 전 구간 오판이 된다(형제 refresh_macro_reactions 의 _zulu 정규화와 같은 결함 클래스).
        published_text = str(post.get("published_at_utc") or "").strip()
        try:
            published = datetime.fromisoformat(published_text.replace("Z", "+00:00"))
        except ValueError:
            continue
        if published.tzinfo is None:
            published = published.replace(tzinfo=UTC)
        if published < horizon:
            continue
        eligible.append((post, category))
    # 최신 발표 우선 — 오래된 이벤트의 영구 실패가 per-cycle 상한을 독점하지 않게 한다.
    eligible.sort(key=lambda item: str(item[0].get("published_at_utc") or ""), reverse=True)
    if not eligible:
        return {
            "status": "OK", "row_count": 0,
            "blank_reason": "반응 관측 대상 공식 문서 없음",
            "last_success_at": now.isoformat(),
        }
    receipt = collect_post_reactions(
        eligible, now, digest_cache_dir(state_dir), PostReactionConfig()
    )
    return {
        "status": "PARTIAL" if receipt.get("transient_errors") else "OK",
        "row_count": int(receipt.get("processed") or 0),
        "observed_sections": receipt.get("observed_sections"),
        "pending_sections": receipt.get("pending_sections"),
        "transient_errors": receipt.get("transient_errors"),
        "last_success_at": now.isoformat(),
    }


def refresh_open_gap_forecast(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    """Materialize an honest blank until a 60-session model receipt is available."""
    path = Path(state_dir) / _OPEN_GAP_FORECAST_FILENAME
    existing = None
    with suppress(OSError, ValueError, TypeError):
        existing = json.loads(path.read_text(encoding="utf-8"))
    if isinstance(existing, dict) and existing.get("schema") == "open_gap_forecast.v1":
        return {
            "status": str(existing.get("status") or "UNAVAILABLE"),
            "row_count": 1 if existing.get("forecast_pct") is not None else 0,
        }
    payload = {
        "schema": "open_gap_forecast.v1",
        "status": "UNAVAILABLE_NO_APPROVED_MODEL",
        "as_of": now.isoformat(),
        "authority": "OBSERVE_ONLY",
        "forecast_pct": None,
        "interval_low": None,
        "interval_high": None,
        "prob_gap_up": None,
        "inputs_used": {},
        "excluded_inputs": {},
        "blank_reason": "60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다.",
    }
    write_json(path, payload)
    return {"status": payload["status"], "row_count": 0}


def refresh_linked_ideas(
    _settings: Settings,
    state_dir: str | Path,
    *,
    now: datetime,
) -> dict[str, object]:
    registry = json.loads(
        (_PROJECT_ROOT / "config" / "linked_asset_registry.json").read_text(encoding="utf-8")
    )
    payload = build_linked_ideas(registry, series={})
    payload["as_of"] = now.isoformat()
    write_json(Path(state_dir) / _LINKED_IDEAS_FILENAME, payload)
    return {"status": payload["status"], "row_count": len(payload["rows"])}


def refresh_vix_term_structure(settings: Settings, *, now: datetime) -> dict[str, object]:
    """W4-P0a VIX 기간구조 일 관측 수집(무키 Yahoo caret 8종 — provider 가 6회/일·30분 간격 예의를
    강제). durable 파일 = ``vix_term_structure_path(observe_dir)``, 소비자 = 트레이더 사실시트 시장
    소축(``desk_trader_advisor``). Yahoo fetch 는 판독 SSOT(``night_market.fetch_yahoo_quotes``)를
    주입한다(이원화 금지)."""
    from stockbot.markets.kr.sources.night_market import fetch_yahoo_quotes
    from stockbot.markets.us.sources.vix_term_structure import VixTermStructureProvider

    payload = VixTermStructureProvider(
        yahoo_fetch=fetch_yahoo_quotes, observe_dir=resolve_observe_dir(settings),
    ).collect(now=now)
    available = int(payload.get("available_count") or 0)
    return {
        "status": "OK" if available else "PARTIAL",
        "row_count": available,
        "last_success_at": now.isoformat() if available else None,
        **({"error": payload["error"]} if payload.get("error") else {}),
    }


def _macro_rows(state_dir: Path) -> list[dict[str, object]]:
    """US 브리핑(econ_calendar → ``read_us_event_soon``)에 먹이는 행 — **US 행만**.

    공용 ``macro_releases.sqlite3`` 에는 KR 발표 일정(``country="KR"``, W4-P0b)도 적재된다.
    country 필터 없이 넘기면 KR CPI 발표일이 US shadow 진입 보수화 게이트를 발화시킨다.
    Polymarket 등 구 행은 ``country`` 키가 없고 같은 event_id 로 US 행에 fold 되므로 기본값 US.
    """
    path = state_dir / _MACRO_STORE_FILENAME
    if not path.exists():
        return []
    # FOMC 일정(`stockbot_io.jobs.collect_fomc_schedule`, Rust §9 매크로 창 입력)은 이 폴백에서 뺀다 —
    # 정상 회차의 econ_calendar(= 공식 수집기 회차 행)에는 FOMC 가 없으므로, 폴백에만 실리면 수집 실패한 날에만
    # FOMC 전날·당일 US 신규 진입 보류가 켜진다. 레거시 게이트에 FOMC 를 넣는 것은 owner 판정 사항이다.
    rows = [
        row for row in MacroReleaseStore(path).latest(None, None)
        if not (isinstance(row, Mapping) and row.get("schedule_source") == _FOMC_SCHEDULE_SOURCE)
    ]
    return _us_only(rows)


def _us_only(rows: list) -> list[dict[str, object]]:
    """국가 판정 SSOT(:func:`filter_rows_by_country`)로 **US 행만** 남긴다(원본 dict 보존).

    ``country`` 키가 없는 구 행(Polymarket 등 US 축 생산자)은 US 로 본다 — 그 폴백이 없으면
    구 원장 행이 통째로 사라져 이벤트 게이트가 조용히 꺼진다.  "US"/"USD" 두 표기의 동치 판정은
    provider 가 소유하므로 여기서 문자열 비교를 다시 쓰지 않는다(W11-A: 원장이 다통화가 된 뒤로는
    이 필터가 미장 캘린더의 유일한 방어선이다).
    """
    normalized = [
        {**row, "country": str(row.get("country") or "US"), "__row_index": index}
        for index, row in enumerate(rows)
        if isinstance(row, Mapping)
    ]
    kept = {int(row["__row_index"]) for row in filter_rows_by_country(normalized)}
    return [row for index, row in enumerate(rows) if index in kept]


def _brief_macro_rows(
    official_result: object, state_dir: Path
) -> list[dict[str, object]] | None:
    """Rows for the US brief, or ``None`` when this refresh did not establish a calendar.

    The brief distinguishes ``None`` (not supplied — keep the cached calendar) from ``[]``
    (verified empty calendar).  A failed or fully dropped collection must therefore never be
    handed down as ``[]``: that would blank ``econ_calendar`` and silently disarm the
    event-day gate that reads it.
    """
    if isinstance(official_result, dict) and isinstance(official_result.get("rows"), list):
        # W11-A: 원장은 다통화를 보존하지만 이 소비자는 **US 축 전용**이다(econ_calendar →
        # ``read_us_event_soon`` 이벤트 게이트).  국가 판정은 provider 의 SSOT 한 곳에서만 한다 —
        # 여기서 문자열 비교를 다시 쓰면 "USD" 와 "US" 두 표기가 곧 갈라진다.  필터가 없으면
        # 유로존·일본 지표가 미장 캘린더 카드에 국가 표기 없이 섞인다(게이트는 SUPPLEMENTAL
        # quality 제외 규칙 덕에 안전하지만 화면은 거짓말을 한다).
        rows = _us_only(official_result["rows"])
        if rows or str(official_result.get("status") or "").upper() == "OK":
            return rows
    return _macro_rows(state_dir) or None


def _write_source_health(
    state_dir: Path, *, cutoff: datetime, store: DeskSourceHealthStore
) -> None:
    write_json(state_dir / _SOURCE_HEALTH_FILENAME, store.snapshot(now=cutoff))


def _latest_completed_anchor(state_dir: Path, cutoff: datetime) -> str | None:
    """현재 지수 캐시에 존재하는 거래일 중 최신 완료세션을 고른다."""
    from stockbot.markets.kr.calendar.market_session import latest_completed_session
    from stockbot.markets.kr.market_context.krx_index_history import load_cache

    dates = set()
    for market in ("KOSPI", "KOSDAQ"):
        for raw in load_cache(index_history_cache_path(market, state_dir)):
            try:
                dates.add(datetime.strptime(raw, "%Y%m%d").date())
            except (TypeError, ValueError):
                continue
    completed = latest_completed_session(cutoff, dates)
    return completed.strftime("%Y%m%d") if completed is not None else None


def _completed_bar_cursor(cutoff: datetime) -> str:
    """Return the exclusive date cursor expected by the completed-bar source.

    ``build_krx_regime_bar_source`` deliberately fetches dates strictly earlier than its
    argument so an intraday partial bar can never enter the daily cache.  Once KIS serves the
    day's final index bar (``KR_INDEX_DAILY_FINAL``), therefore, the correct cursor is the *next*
    calendar day; before that it is the current KST date.  Weekend cursors naturally include
    Friday without a trading-calendar guess.
    """
    local = cutoff.astimezone(KST)
    cursor = local.date()
    if local.weekday() < 5 and local.time() >= KR_INDEX_DAILY_FINAL:
        cursor += timedelta(days=1)
    return cursor.strftime("%Y%m%d")


def _unique_symbols(symbols: Iterable[str]) -> list[str]:
    seen: set[str] = set()
    result: list[str] = []
    for raw in symbols:
        symbol = str(raw or "").strip().upper()
        if symbol and symbol not in seen:
            seen.add(symbol)
            result.append(symbol)
    return result


def _read_context_gate(state_dir: Path) -> str | None:
    """The cursor the last completed refresh committed in ``state_dir``; ``None`` = none or
    unreadable (an unreadable gate refreshes again — never a skipped date)."""
    try:
        payload = json.loads((state_dir / _CONTEXT_GATE_FILENAME).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    cursor = payload.get("cursor") if isinstance(payload, dict) else None
    return cursor if isinstance(cursor, str) and cursor else None


def _write_context_gate(state_dir: Path, cursor: str) -> None:
    """Commits ``cursor`` (write then rename: a reader sees the old gate or the new one)."""
    path = state_dir / _CONTEXT_GATE_FILENAME
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(json.dumps({"cursor": cursor}), encoding="utf-8")
    temporary.replace(path)


def _refresh_completed_index_context(
    settings: Settings,
    state_dir: Path,
    cutoff: datetime,
) -> None:
    """Refresh completed KOSPI/KOSDAQ bars before rebuilding the fallback context.

    The once-per-KR-date gate is committed only after both index sources and the fallback builder
    return.  A transient error therefore retries on the next surface cycle instead of freezing the
    failed date for the process lifetime.
    """
    refresh_cursor = _completed_bar_cursor(cutoff)
    key = str(state_dir.resolve())
    with _context_lock:
        # The old gate stored the currently cached anchor.  On a post-close Friday that anchor
        # was Thursday, so every later cycle returned before Friday could ever be fetched.  Gate
        # on the exclusive request cursor instead: it changes at 15:30 KST and again on the next
        # calendar day, allowing restart/weekend recovery while keeping one fetch per phase.
        if _context_dates.get(key) == refresh_cursor:
            return
        # A previous run of the one-shot job committed this cursor (``_CONTEXT_GATE_FILENAME``).
        if _read_context_gate(state_dir) == refresh_cursor:
            _context_dates[key] = refresh_cursor
            return
        if key not in _context_clients:
            _context_clients[key] = build_shared_quote_client_or_none(settings)
        client = _context_clients[key]
        sources = _context_sources.get(key)
        if sources is None:
            sources = {
                market: build_krx_regime_bar_source(
                    settings,
                    cache_path=index_history_cache_path(market, state_dir),
                    market=market,
                    idx_name=name,
                    max_fetch_per_call=5,
                    client=client,
                )
                for market, name in {"KOSPI": "코스피", "KOSDAQ": "코스닥"}.items()
            }
            _context_sources[key] = sources
        for source in sources.values():
            if callable(source):
                source(refresh_cursor)
        anchor = _latest_completed_anchor(state_dir, cutoff)
        provider = (
            build_board_context_provider(
                latest_completed_date=anchor,
                market="KR",
                client=client,
                state_dir=state_dir,
            )
            if anchor is not None
            else None
        )
        refresh_market_context_cache_fallback(
            state_dir,
            now=cutoff,
            board_context_provider=provider,
        )
        _context_dates[key] = refresh_cursor
        _write_context_gate(state_dir, refresh_cursor)


def refresh_desk_market_data(
    settings: Settings,
    *,
    state_dir: str | Path,
    earnings_symbols: Iterable[str],
    now: datetime | None = None,
    market_context_refresh: MarketContextRefresh | None = None,
    only_sources: Iterable[str] | None = None,
    force_sources: Iterable[str] = (),
    runtime_deployments: Sequence[tuple[Path, Sequence[Path]]] = (),
) -> MarketDataRefreshReceipt:
    """Refresh every shared surface input and return per-axis failures.

    Provider functions already implement durable same-day caches.  Calling this coordinator on each
    surface cycle is therefore cheap after the first successful refresh and removes caller-specific
    scheduling semantics.

    ``runtime_deployments`` = the Rust Shadow runner's ``(state dir, shadow configs)``: the held KR
    symbols are read from it (read-only, at most once per call and only when an axis that needs
    them is due) as the collection targets of ``holding_events`` and the head of ``kr_earnings``.
    """
    cutoff = now or utc_now()
    root = Path(state_dir)
    symbols = _unique_symbols(earnings_symbols)
    attempted: list[str] = []
    failures: dict[str, str] = {}
    results: dict[str, object] = {}
    health_store = DeskSourceHealthStore(root / _SOURCE_HEALTH_STORE_FILENAME)
    selected = frozenset(only_sources) if only_sources is not None else None
    forced = frozenset(force_sources)
    unknown = (selected or frozenset()) | forced
    unknown = unknown - _SOURCE_CADENCE_SECONDS.keys()
    if unknown:
        raise ValueError(f"unknown desk refresh sources: {sorted(unknown)}")
    if selected is not None and not forced.issubset(selected):
        raise ValueError("force_sources must be included in only_sources")
    held: list[HeldTargets] = []

    def held_targets() -> HeldTargets:
        if not held:
            held.append(read_held_kr_symbols(runtime_deployments))
        return held[0]

    def isolate(name: str, call: Callable[[], object]) -> object | None:
        if selected is not None and name not in selected:
            return None
        # cadence 조회는 try 밖이다: 축을 추가하면서 cadence 등록을 빠뜨리면 KeyError 가 provider
        # 예외로 위장돼 "성공을 실패로" 기록한다.  등록 누락은 여기서 즉시 터져야 한다.
        cadence_seconds = _SOURCE_CADENCE_SECONDS[name]
        token = health_store.claim(name, now=cutoff, force_due=name in forced)
        if token is None:
            return None
        attempted.append(name)
        try:
            result = call()
            results[name] = result
            row_count = result.get("row_count") if isinstance(result, dict) else None
            result_status = (
                str(result.get("status") or "OK").upper()
                if isinstance(result, dict)
                else "OK"
            )
            recorded = health_store.succeed(
                name,
                now=cutoff,
                cadence_seconds=cadence_seconds,
                token=token,
                row_count=row_count if isinstance(row_count, int) else None,
                status=result_status,
            )
        except Exception as exc:  # surface export must continue; receipt keeps the failure visible
            failures[name] = _redacted_error(exc)
            results[name] = None
            if not health_store.fail(name, now=cutoff, error=failures[name], token=token):
                log.warning("desk market refresh %s failure not recorded: lease token lost", name)
            log.warning("desk market refresh %s failed: %r", name, exc)
            return None
        if not recorded:
            # lease 가 만료돼 다른 프로세스가 재claim 한 상태다.  조용히 통과하면 이 결과가
            # 유실된 사실이 어디에도 남지 않는다.
            log.warning("desk market refresh %s result not recorded: lease token lost", name)
        return result

    official_result = isolate(
        "official_macro",
        lambda: refresh_official_macro(settings, root, now=cutoff),
    )
    isolate(
        "vix_term_structure",
        lambda: refresh_vix_term_structure(settings, now=cutoff),
    )
    isolate(
        "macro_predictions",
        lambda: refresh_macro_predictions(settings, root, now=cutoff),
    )
    isolate(
        "macro_reactions",
        lambda: refresh_macro_reactions(settings, root, now=cutoff),
    )
    official_rows = _brief_macro_rows(official_result, root)
    isolate(
        "us_market_brief",
        lambda: refresh_us_market_brief(
            settings.get("FINNHUB_API_KEY", "") or None,
            root,
            fred_api_key=settings.get("FRED_API_KEY", "") or None,
            now=cutoff,
            official_macro_rows=official_rows,
        ),
    )
    isolate(
        "kr_market_news",
        lambda: refresh_kr_market_news(settings, root, now=cutoff),
    )
    isolate(
        "watchlist_news",
        lambda: refresh_watchlist_news(settings, root, now=cutoff),
    )
    isolate(
        "kr_earnings",
        lambda: refresh_kr_earnings_calendar(
            settings.get("DART_API_KEY", "") or None,
            # The runner's holdings first: the holding-event join needs their dates.
            _unique_symbols([*held_targets().symbols, *symbols]),
            root,
            now=cutoff,
        ),
    )
    # W4-P0b: KR 경제지표 발표 캘린더(mods.go.kr) — KOGL 유형 owner 확인 전 기본 OFF(fail-closed).
    # PIT 원장 적재는 `_macro_rows`/surface 의 country 필터가 선행돼 있어 US 게이트를 오염하지 않는다.
    isolate(
        "holding_events",
        lambda: refresh_holding_events(
            settings,
            root,
            now=cutoff,
            targets=held_targets(),
        ),
    )
    isolate(
        "kr_macro_calendar",
        lambda: refresh_kr_macro_calendar(
            root,
            now=cutoff,
            enabled=settings.get_bool(KR_MACRO_CALENDAR_ENABLED_ENV, False),
            store=MacroReleaseStore(root / _MACRO_STORE_FILENAME),
        ),
    )
    context_call = market_context_refresh or (
        lambda moment: _refresh_completed_index_context(settings, root, moment)
    )
    isolate("kr_market_context", lambda: context_call(cutoff))
    isolate(
        "stock_ownership",
        lambda: refresh_stock_ownership(
            settings, root, symbols=symbols, now=cutoff
        ),
    )
    isolate(
        "public_figures",
        lambda: refresh_public_figures(settings, root, now=cutoff),
    )
    isolate(
        "public_figure_reactions",
        lambda: refresh_public_figure_reactions(settings, root, now=cutoff),
    )
    isolate(
        "open_gap_forecast",
        lambda: refresh_open_gap_forecast(settings, root, now=cutoff),
    )
    isolate(
        "linked_ideas",
        lambda: refresh_linked_ideas(settings, root, now=cutoff),
    )
    _write_source_health(root, cutoff=cutoff, store=health_store)
    return MarketDataRefreshReceipt(tuple(attempted), failures)


__all__ = [
    "MarketDataRefreshReceipt",
    "refresh_desk_market_data",
    "refresh_kr_market_news",
    "refresh_linked_ideas",
    "refresh_macro_predictions",
    "refresh_macro_reactions",
    "refresh_official_macro",
    "refresh_open_gap_forecast",
    "refresh_public_figure_reactions",
    "refresh_public_figures",
    "refresh_stock_ownership",
    "refresh_watchlist_news",
]
