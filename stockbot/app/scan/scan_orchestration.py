"""라이브/측정 스캔 실행 오케스트레이션 — provider 조립 + 펀넬 1회 + candidate/reject/측정 영속.

scan_runner 에서 분리(W5-I2, 2026-07-17·거동보존). '스캔을 실제로 돌리는' 관심사(라이브 KRX/KIS
provider 조립·run_scan 호출·측정 코호트 산출·섹터 RS 스냅샷 export)를 CLI/스케줄러(scan_runner)와
profile 해석(scan_profile_resolver)에서 분리한다. 라이브 wiring 자체(build_*_provider)는 이미
observe/orchestration/live_providers 로 추출돼 있고, 이 모듈은 그것들을 조립·주입하는 glue 다.
성분 100% trade/*(discord 라이브러리 의존 0 — 코어 귀속).
"""
from __future__ import annotations

import socket
import time as _time
from collections.abc import Callable
from dataclasses import asdict
from datetime import datetime
from functools import wraps
from pathlib import Path
from typing import Any

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.app.runtime.shadow_lifecycle import load_shadow_sizing_context
from stockbot.app.scan.live_providers import (
    _shared_quote_client_or_none,
    build_board_context_provider,
    build_broker_provider,
    build_credit_provider,
    build_disclosure_provider,
    build_factor_momentum_provider,
    build_foreign_member_provider,
    build_fundamentals_provider,
    build_live_intraday_provider,
    build_live_provider,
    build_market_breadth_provider,
    build_market_ohlcv_cache,
    build_news_provider,
    build_order_book_provider,
    build_rs_rating_provider,
    build_sector_rs_provider,
    build_status_provider,
    build_supply_flow_provider,
)
from stockbot.app.scan.provider_bundle import ScannerProviderBundle
from stockbot.app.scan.scan_orchestrator import (
    BarProvider,
    DailyHistoryProvider,
    RejectSink,
    ScanReport,
    StockStatusProvider,
    run_scan,
)
from stockbot.app.scan.scan_profile_resolver import _holiday_downgraded_profile
from stockbot.learning.measurement.factor_snapshot import FactorSnapshot, FactorSnapshotSink
from stockbot.learning.measurement.first5m_volume import First5mVolumeRow, First5mVolumeSink
from stockbot.learning.measurement.reject_tracker.models import RejectRecord
from stockbot.market_data.market_context.board_context import BoardContextProvider
from stockbot.markets.kr.calendar.market_session import ScanProfile
from stockbot.markets.kr.scan_profile import (
    CAP_MINUTE_BARS,
    ScanProfilePolicy,
    ensure_runnable,
    policy_for,
)
from stockbot.markets.kr.sources.kis_ranking import (
    fetch_fluctuation_rank,
    fetch_volume_rank,
    realtime_seed_symbols,
)
from stockbot.markets.kr.sources.kis_supply_short_providers import (
    KisShortSaleVolumeProvider,
    KisSupplyFlowProvider,
)
from stockbot.markets.kr.sources.krx_short_balance_inbox import build_short_balance_provider
from stockbot.markets.kr.sources.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    UniverseParams,
    build_universe_fetch,
    load_kr_liquidity_floor,
    refresh_kr_liquidity_floor,
)
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.scenario.thesis_store import WatchlistStore
from stockbot.scenario.watchlist import WatchlistCurationStore, WatchlistPolicy
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.holiday_calendar import KrTradingCalendar
from stockbot.shared.paths import (
    CANDIDATES_DIRNAME,
    DATA_LEARNING_DIR,
    DATA_OBSERVE_DIR,
    candidates_dir,
    factor_snapshots_dir,
    first5m_volume_dir,
    krx_supply_short_cache_dir,
    measurement_candidates_dir,
    measurement_factor_snapshots_dir,
    measurement_reject_records_dir,
    measurement_watchlist_thesis_dir,
    reject_records_dir,
    resolve_state_dir,
    scenario_queue_path,
    sector_rs_snapshot_path,
    watchlist_path,
    watchlist_thesis_dir,
)
from stockbot.shared.utils.atomic_json import append_jsonl, write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.log_partition import dated_log_filename
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.provenance import new_run_id
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso
from stockbot.strategies.classify.candidate_type_classifier import ClassifierParams
from stockbot.strategies.engine_registry import EngineToggleConfig
from stockbot.strategies.ranking.screeners import ScreenerThresholds
from stockbot.strategies.signals.enrich import (
    BrokerFlowProvider,
    CreditBalanceProvider,
    DisclosureProvider,
    DynamicMomentumProvider,
    ForeignMemberProvider,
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
from stockbot.strategies.signals.route.cheap_scout_runner import (
    DEFAULT_SCOUT_RVOL_MIN,
    DEFAULT_SCOUT_SCORE_MIN,
)

log = get_logger(__name__)

# 외부 시세 HTTP/소켓 응답 대기 상한(초). 외부 소스가 연결을 받고도 응답을 안 주면 recv가 무한 대기해
# 스캔 전체가 멈춘다(2026-06-08 실측: RS provider가 KRX 응답대기로 73분 hang → candidate 미생성).
_SCAN_NET_TIMEOUT_S = 20.0

# 일봉 provider probe(=전종목 스윕) 실패 후 같은 프로세스에서 재시도를 억제하는 시간(초).
# 러너 슬롯 재시도는 같은 창 안에서 수십 초 간격으로 오므로 5분이면 그 3회를 1회로 접고,
# 다음 스캔 슬롯(수십 분 뒤)은 정상적으로 다시 시도한다.
_PROBE_FAILURE_COOLDOWN_S = 300.0
# {provider name: (monotonic 실패 시각, 사유)} — 프로세스 수명 한정(재기동하면 즉시 재시도).
_probe_failures: dict[str, tuple[float, str]] = {}


def _probe_daily_provider(
    provider: BarProvider, *, now_fn: Callable[[], float] = _time.monotonic
) -> str | None:
    """일봉 provider 의 최신 완료 세션 anchor 를 얻고 bulk endpoint 를 1회 검증한다.

    DK-18 S8-a(2026-09-03): 구 구현은 ``_KrxFirstFailoverProvider`` 로 **KRX-first probe →
    실패 시 KIS 전면 교체**를 했다. KRX 를 라이브 경로에서 뺐으므로 갈아탈 두 번째 소스가 없다
    — 이제 KIS provider 하나뿐이고, ``probe_latest_snapshot`` 이 던지는 예외는 **삼키지 않는다**
    (degenerate universe 를 조용히 내보내는 것보다 fail-loud 가 맞다 — ``KrxBarProvider``
    ``_validate_latest_counts`` 의 존재 이유가 그것이다).

    **재시도 억제(DK-18 S8-e · quant S2)**: 이 probe 는 KIS 멤버십 전종목 스윕(~2,700콜)을
    유발한다. 그런데 호출자 쪽에 재시도가 두 겹 있다 — ``KrxBarProvider._with_retry``(3회)와
    러너 슬롯 재시도(``runner._MAX_SCAN_TRIES`` 3회, 매번 provider 를 새로 조립). 전면 장애 때
    최대 9회 = ~24,500콜이 그대로 나간다. provider 인스턴스 안의 실패 마커가 첫 겹을 막고
    (``KisDailyBarBackend._ensure_sweep``), 이 **프로세스 단위 쿨다운**이 두 번째 겹을 막는다:
    같은 provider 이름으로 :data:`_PROBE_FAILURE_COOLDOWN_S` 안에 다시 들어오면 스윕을 태우지
    않고 **첫 실패 사유를 그대로 다시 올린다**(사유 소실 없음 · 조용한 성공으로 강등하지 않음).
    쿨다운이 지나면 다시 시도하므로 일시 장애는 다음 슬롯에서 정상 복구된다.
    """
    name = str(getattr(provider, "name", type(provider).__name__))
    failed = _probe_failures.get(name)
    if failed is not None:
        failed_at, reason = failed
        if now_fn() - failed_at < _PROBE_FAILURE_COOLDOWN_S:
            raise RuntimeError(
                f"daily provider probe suppressed for {name}: {reason} "
                f"(retry cooldown {_PROBE_FAILURE_COOLDOWN_S:.0f}s — 전종목 스윕 재폭주 방지)"
            )
        del _probe_failures[name]
    latest = provider.latest_completed_date  # type: ignore[attr-defined]
    probe = getattr(provider, "probe_latest_snapshot", None)
    if callable(probe):
        try:
            probe()
        except Exception as exc:
            _probe_failures[name] = (now_fn(), f"{type(exc).__name__}: {exc}")
            raise
    _probe_failures.pop(name, None)
    return latest


def _build_sector_rs_failsoft(
    builder: Callable[..., SectorRsProvider | None],
    ref_date_yyyymmdd: str,
    market: str,
    *,
    listed_names_out: set[str],
    settings: Settings | None = None,
) -> SectorRsProvider | None:
    try:
        return builder(
            ref_date_yyyymmdd, market, listed_names_out=listed_names_out, settings=settings
        )
    except Exception as exc:
        log.warning("sector_rs assembly skipped (scan unaffected): %s", exc)
        return None


def _build_supply_flow_provider_or_none(
    settings: Settings,
    *,
    client: KisReadOnlyClient | None = None,
) -> SupplyFlowProvider | None:
    """일별 수급 provider 조립(KIS 단일) + 공매도 **잔고** 축의 소스 부재 사유 기록.

    - 수급(``SupplyFlowProvider``): KIS ``inquire-investor`` 단일 소스. ``client`` 부재면
      ``None``(정직 실패 — 대체 소스 없음, RD-8.9 에서 KRX 폴백 삭제).
    - 공매도 **잔고**: 이 빌더 소관이 아니다(W11-C, 2026-09-06). 소스가 KIS 가 아니라 사람이 KRX
      MDC 세션으로 받아 인박스에 넣는 CSV 라서 조립 경계가 다르다 —
      :func:`_build_short_balance_provider_or_none` 이 원장을 읽어 만든다. KIS
      ``daily-short-sale`` 은 여전히 공매도 *거래량*이라 잔고의 대체재가 아니다
      (``kis_supply_short_providers`` §②).
    - 공매도 **거래량**(DK-18 S12-c): 위 잔고와 **다른 축**으로 새로 배선한다. KIS
      ``daily-short-sale`` 의 체결 비중을 ``KisShortSaleVolumeProvider`` 로 받아 수급 provider 에
      동반 능력으로 실어 보낸다(``attach_short_sale``) — ENRICH 는 ``SHORT_SALE_RATIO_HIGH/LOW``
      라는 **별 태그**로만 소비하고 ``compute_short_signal``(잔고 소비자)에는 절대 닿지 않는다.
      ⚠️ 이 배선은 잔고 축이 **아니다**. 잔고는 W11-C 에서 인박스 수집으로 따로 되살아났고
      (``_build_short_balance_provider_or_none``) 두 축은 태그·계산식·소스가 전부 다르다.
      콜 예산: 상위 N(``INTRADAY_FETCH_TOP_N``) 후보에 한해 심볼당 1콜(같은 거래일 재스캔은 일
      캐시로 0콜) — 수급이 이미 쓰는 예산과 같은 cap 안에서만 늘어난다.
    """
    if client is None:
        return None
    try:
        supply = build_supply_flow_provider(settings, client=client)
    except Exception as exc:
        log.warning("supply provider assembly skipped (scan unaffected): %s", exc)
        return None
    if isinstance(supply, KisSupplyFlowProvider):
        try:
            root = krx_supply_short_cache_dir(resolve_state_dir(settings))
            supply.attach_short_sale(
                KisShortSaleVolumeProvider(root / "short_sale", client)
            )
        except Exception as exc:
            # 공매도 거래량은 부가 측정축이다 — 조립 실패가 수급 축까지 죽이면 안 된다(fail-soft).
            log.warning("short sale volume axis skipped (supply unaffected): %s", exc)
    return supply


def _build_short_balance_provider_or_none(
    settings: Settings, *, market: str, trading_date: str
) -> ShortInterestProvider | None:
    """공매도 **순보유잔고** provider 조립 — 인박스 원장 판독(네트워크 0·API 콜 0).

    소스는 KRX MDC ``[33001]`` CSV 이고 그 화면은 로그인 세션이 있어야 열려 자동 수집이 불가하다.
    그래서 사람이 받아 ``data/inbox/krx_mdc/short_balance/`` 에 넣고 임포터가 원장으로 옮긴 것을
    여기서 읽기만 한다(수집 절차 SSOT = ``krx_short_balance_inbox`` 모듈 docstring).

    **신선도가 이 조립의 게이트다.** 원장이 있어도 마지막 공표일이 3 거래일보다 오래면 provider 를
    주입하지 않는다 — 잔고 축의 의미는 "최근 잔고가 늘었나/줄었나"라서, 수집이 멈춘 원장으로
    ``SHORT_COVER``/``SHORT_SURGE`` 를 발화하면 과거 변화를 오늘 신호로 파는 셈이 된다. STALE 원장은
    **표시 경로**(``scripts/analyze_stock.py`` 종목분석 short 섹션)에서 사유와 함께 계속 보인다 —
    숨기는 것이 아니라 판단 소비만 끊는다.

    omit 은 언제나 사유를 남긴다(``SHORT_INTEREST_<state>``) — 축이 통째로 빠진 사실이 어디에도
    안 남는 조용한 폴백은 거짓 정상이다.
    """
    if market != "KR":
        return None
    try:
        provider = build_short_balance_provider(resolve_state_dir(settings))
        freshness = provider.freshness(trading_date.replace("-", ""))
    except Exception as exc:
        log.warning("short balance provider assembly skipped (scan unaffected): %s", exc)
        return None
    if freshness.is_live:
        log.info(
            "short_interest_wired",
            extra={
                "published_for": freshness.last_published_for,
                "session_gap": freshness.session_gap,
                "symbols": provider.coverage(trading_date.replace("-", "")),
            },
        )
        return provider
    log.warning(
        "short_interest_omitted",
        extra={
            "reason": f"SHORT_INTEREST_{freshness.state}",
            "detail": freshness.reason,
            "published_for": freshness.last_published_for,
        },
    )
    return None


def _build_realtime_seed_symbols(
    client: KisReadOnlyClient | None, *, profile: ScanProfile | None, market: str
) -> frozenset[str]:
    """KIS 실시간 순위 TR 2콜 → seed 심볼 집합(SH-8.12 그룹 B). 실패 = 빈 집합(fail-soft).

    **INTRADAY_HOT · KR 전용**: 순위 TR 은 장중 실시간 스냅샷이라 완료봉 계약(장전/장후 daily
    profile)과 시간 기준이 다르다. daily profile 에서 부르면 "어제 완료봉 기준 파일에 오늘 장중
    순위로 뽑힌 종목"이 섞여 앵커가 어긋난다.

    ⚠️ 이 집합은 **seed 로만** 쓰인다 — universe/breadth 대체 금지(등락률 상위 30 은 정의상 전부
    advance 라 ad_ratio 가 영구 STRONG 으로 고정되고, min_members=20 가드에도 안 걸려 fail-loud
    없이 통과한다. 근거·회귀가드 = ``kis_ranking`` 모듈 docstring · ``TestBreadthReplacementIsUnsafe``).

    ``fetch_*`` 는 자체 fail-soft(예외를 ``blank_reason`` 으로 수렴)라 여기서 예외가 나지 않는다.
    빈 결과는 조용히 넘기지 않고 사유를 로그로 남긴다(조용한 폴백 금지).
    """
    if client is None or market != "KR" or profile is not ScanProfile.INTRADAY_HOT:
        return frozenset()
    volume = fetch_volume_rank(client)
    fluctuation = fetch_fluctuation_rank(client)
    symbols = realtime_seed_symbols(volume, fluctuation)
    if not symbols:
        log.warning(
            "realtime_rank_seed_empty",
            extra={"volume_blank_reason": volume.blank_reason,
                   "fluctuation_blank_reason": fluctuation.blank_reason},
        )
    else:
        log.info(
            "realtime_rank_seed_ready",
            extra={"seed_symbols": len(symbols), "volume_rows": len(volume.rows),
                   "fluctuation_rows": len(fluctuation.rows)},
        )
    return symbols


def _build_live_bar_provider(
    settings: Settings,
    market: str,
    *,
    client: KisReadOnlyClient | None = None,
    today_yyyymmdd: str | None = None,
) -> BarProvider:
    """라이브 일봉 provider 조립 — KIS 정규 경로(DK-18 S8-a).

    구 구현은 ``execute_live_scan`` 의 선행 KRX MDC 로그인 뒤에 bare ``KrxBarProvider``
    (MDC 스크래핑 기본 seam)를 조립했다. KRX 를 뺀 뒤로는 공유 quote client 를 그대로 물려
    ``build_live_provider`` 에 위임한다(client 재사용 = 앱키 rate-limit 단편화 방지).
    """
    return build_live_provider(
        settings, market, client=client, today_yyyymmdd=today_yyyymmdd
    )


def _install_scan_net_timeout() -> None:
    """이 독립 스캔 프로세스의 외부 네트워크 호출에 응답 대기 상한을 건다(hang → 예외 → fail-soft).

    ⚠️ ``socket.setdefaulttimeout``만으론 부족하다 — requests 를 ``timeout=None`` 으로 호출하는
    클라이언트가 전역 기본값을 무력화한다(2026-06-08 blackhole 실증, 당시 소스 = KRX MDC 스크래핑).
    그래서 ``requests.Session.request``에 기본 timeout 을 주입해야 requests 기반 외부 조회(뉴스·
    공시 등)의 hang 을 끊을 수 있다. 초과 시 requests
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


def build_jsonl_factor_snapshot_sink(path: str | Path) -> FactorSnapshotSink:
    """FactorSnapshot → jsonl append(영속·full-ranked per-factor 측정·forward-IC substrate·S4 consumer).

    reject_sink 동형. orchestrator가 now_iso 게이트 + fail-soft 격리(측정 sink 실패가 candidate
    production을 막지 않음) 안에서만 호출한다. 코호트 분리: 거래 scan 과 측정(M-INTAKE) scan 은
    호출자가 서로 다른 dir 을 줘 forward-IC 코호트가 universe basis 별로 분리된다(reject 와 동일 규율)."""

    def sink(snap: FactorSnapshot) -> None:
        append_jsonl(path, snap.to_dict())

    return sink


def build_jsonl_first5m_volume_sink(path: str | Path) -> First5mVolumeSink:
    """First5mVolumeRow → jsonl append(영속·첫5분 거래량 원장·future v2 RVOL 14d warm-up substrate).

    factor_snapshot_sink 동형. orchestrator 가 fail-soft 격리 안에서만 호출한다(측정 sink 실패가 candidate
    production 을 막지 않음). 파일명 = ``first5m_volume-<date>.jsonl``(dated_log_filename·retention 파티션)."""

    def sink(row: First5mVolumeRow) -> None:
        append_jsonl(path, row.to_dict())

    return sink


def run_scan_once(
    provider: BarProvider,
    *,
    market: str,
    scan_mode: str,
    trading_date: str,
    now_iso: str,
    output_dir: str | Path,
    reject_dir: str | Path,
    factor_snapshot_dir: str | Path | None = None,
    first5m_volume_dir: str | Path | None = None,
    top_n: int = 10,
    run_id: str | None = None,
    expires_hours_from_open: float = 7.0,
    scan_profile: str | None = None,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    status_provider: StockStatusProvider | None = None,
    expected_bar_date: str | Callable[[], str | None] | None = None,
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
    foreign_member_provider: ForeignMemberProvider | None = None,
    residual_momentum_provider: ResidualMomentumProvider | None = None,
    dynamic_momentum_provider: DynamicMomentumProvider | None = None,
    market_breadth_provider: MarketBreadthProvider | None = None,
    board_context_provider: BoardContextProvider | None = None,
    thesis_store: WatchlistStore | None = None,
    watchlist_store: WatchlistCurationStore | None = None,
    watchlist_policy: WatchlistPolicy | None = None,
    watch_marks_store: WatchlistCurationStore | None = None,
    realtime_seed_symbols: frozenset[str] | None = None,
    scenario_queue: ScenarioQueueStore | None = None,
    #: STR-13 장중 감시 슬롯 플래그 — 그대로 ``run_scan_once`` 로 전달(갱신·rescue 전용).
    enqueue_update_only: bool = False,
    universe_params: UniverseParams | None = None,
    scout_rvol_min: float | None = None,
    scout_score_min: float | None = None,
    engine_toggle: EngineToggleConfig | None = None,
    classifier_params: ClassifierParams | None = None,
    screener_thresholds: ScreenerThresholds | None = None,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
    chart_series_store: ChartSeriesStore | None = None,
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

    # flow/04 S0/S4: factor snapshot 영속(forward-IC substrate). 주입 시에만 sink 생성(미주입=None=
    # orchestrator no-op=배선 전 byte-identical). 코호트 분리 = 호출자가 거래/측정 dir 을 따로 준다.
    factor_snapshot_sink: FactorSnapshotSink | None = None
    if factor_snapshot_dir is not None:
        factor_snapshot_dir = Path(factor_snapshot_dir)
        factor_snapshot_dir.mkdir(parents=True, exist_ok=True)
        factor_snapshot_sink = build_jsonl_factor_snapshot_sink(
            factor_snapshot_dir / f"{market}_{trading_date}.jsonl"
        )

    # S01-Q3: 첫5분 거래량 원장(future v2 RVOL warm-up). 주입 시에만 sink 생성(미주입=None=orchestrator
    # no-op=배선 前 byte-identical). 파일명 = first5m_volume-<date>.jsonl(dated_log_filename·retention 파티션).
    first5m_volume_sink: First5mVolumeSink | None = None
    if first5m_volume_dir is not None:
        first5m_volume_dir = Path(first5m_volume_dir)
        first5m_volume_dir.mkdir(parents=True, exist_ok=True)
        first5m_volume_sink = build_jsonl_first5m_volume_sink(
            first5m_volume_dir / dated_log_filename("first5m_volume", trading_date)
        )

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
        factor_snapshot_sink=factor_snapshot_sink,
        first5m_volume_sink=first5m_volume_sink,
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
        foreign_member_provider=foreign_member_provider,
        residual_momentum_provider=residual_momentum_provider,
        dynamic_momentum_provider=dynamic_momentum_provider,
        market_breadth_provider=market_breadth_provider,
        board_context_provider=board_context_provider,
        thesis_store=thesis_store,
        watchlist_store=watchlist_store,
        watchlist_policy=watchlist_policy,
        watch_marks_store=watch_marks_store,
        realtime_seed_symbols=realtime_seed_symbols,
        scenario_queue=scenario_queue,
        enqueue_update_only=enqueue_update_only,
        universe_params=universe_params,
        scout_rvol_min=scout_rvol_min,
        scout_score_min=scout_score_min,
        engine_toggle=engine_toggle,
        classifier_params=classifier_params,
        screener_thresholds=screener_thresholds,
        risk_budget_krw=risk_budget_krw,
        account_equity=account_equity,
        chart_series_store=chart_series_store,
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
# → fail-closed로 차단(구조적 누수 방지). 이름은 paths.CANDIDATES_DIRNAME SSOT — historical_replay
# 의 동일 가드(_assert_not_prod_candidates_dir)와 한 정의를 공유한다.
_PROD_CANDIDATES_DIRNAME = CANDIDATES_DIRNAME


def run_measurement_scan_once(
    provider: BarProvider,
    *,
    market: str,
    trading_date: str,
    now_iso: str,
    output_dir: str | Path,
    reject_dir: str | Path,
    factor_snapshot_dir: str | Path | None = None,
    top_n: int = 30,
    run_id: str | None = None,
    scan_profile: str | None = None,
    expected_bar_date: str | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    status_provider: StockStatusProvider | None = None,
    fundamentals_provider: FundamentalsProvider | None = None,
    disclosure_provider: DisclosureProvider | None = None,
    thesis_store: WatchlistStore | None = None,
    watch_marks_store: WatchlistCurationStore | None = None,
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

    ``watch_marks_store``(SH-8.6): 거래 큐레이션 store 와 별개 — ``watchlist_store``(등록/제거·seed)는
    여전히 미주입(위 누수 방지와 동일 이유로 Q6 코호트 오염 방지). 이 인자는 **read-only 마크 갱신
    전용**(``run_scan`` 의 ``elif watch_marks_store`` 분기) — 정규 거래 스캔이 잡지 못하는 장 마감(15:30)
    후 당일 종가를 워치리스트에 반영한다. 미주입 시 동작 불변(측정 스캔이 여전히 marks 를 건드리지 않음).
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
        factor_snapshot_dir=factor_snapshot_dir,
        top_n=top_n,
        run_id=run_id,
        scan_profile=scan_profile,
        expected_bar_date=expected_bar_date,
        daily_history_provider=daily_history_provider,
        status_provider=status_provider,
        fundamentals_provider=fundamentals_provider,
        disclosure_provider=disclosure_provider,
        thesis_store=thesis_store,
        watch_marks_store=watch_marks_store,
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

    출력은 전부 측정 전용 dir(거래 dir과 분리 — 트레이더는 data/observe/candidates만 glob).
    측정 코호트 산출은 data/learning 계층 아래 measurement_* 서브디렉토리(env DATA_LEARNING_DIR
    오버라이드·paths.py SSOT): measurement_candidates·measurement_reject_records·
    measurement_factor_snapshots·measurement_watchlist_thesis.
    scan_profile="measurement_close" 스탬프 = 측정 코호트 식별자(거래 코호트와 절대 혼합 금지 —
    reject/tag 측정이 universe basis가 다른 두 코호트를 한 분모로 합치면 오염).

    ⚠️ 비용: WATCH_UNIVERSE(시총 300억/거래 10억)는 거래 universe보다 훨씬 넓어 scout 통과분
    per-symbol fetch(status 1콜·fundamentals 5콜·disclosure 1콜)가 늘어난다 — EOD 1회 cadence
    전제(러너 _SCAN_SLOTS 의 measurement 슬롯, 평일 16:10 KST). offline 테스트 불가
    (라이브 KRX/KIS 조립)라 첫 가동은 attended.

    ⚠️ 측정 코호트 무결성(2026-06-10 실측): reject jsonl은 날짜 파일에 APPEND되므로 러너 스케줄이
    이미 돈 날 ad-hoc --measurement를 다시 돌리면 두 run의 reject가 한 코호트 파일에 이중 누적
    된다(첫날 probe+16:10 정규 = 5,036줄 실측 → 정규 코호트만 남게 scan_id로 scrub). 같은 날
    재실행하지 말 것; 불가피하면 사후 scan_id 필터(레코드에 영속됨) — 미래의 측정 consumer는
    하루당 canonical 1 run(러너 스케줄) 가정 또는 scan_id 코호트 키를 쓸 것.

    SH-8.6: 이 스캔은 정규 거래 스캔(마지막 창 15:20 마감)이 잡지 못하는 **장 마감(15:30) 후 완료봉**
    을 최초로 관측하는 경로다 — 그래서 거래 워치리스트의 EOD 종가 마크(``watch_marks.json``)를
    read-only 로 최신화한다(``_build_watchlist`` 로 조립한 store 를 ``watch_marks_store`` 로만 주입 —
    등록/제거 정책은 여전히 미접촉, Q6 코호트 오염 방지 불변). 마크가 없으면 대시보드 워치리스트가
    장 마감 후에도 전일 종가에 멈춘다(실사고 2026-07-21 관측).
    """
    trading_date = market_trading_date(market)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()

    learning_root = settings.get("DATA_LEARNING_DIR", DATA_LEARNING_DIR)
    output_dir = measurement_candidates_dir(learning_root)
    reject_dir = str(measurement_reject_records_dir(learning_root))
    factor_snapshot_dir = str(measurement_factor_snapshots_dir(learning_root))
    thesis_store = WatchlistStore(str(measurement_watchlist_thesis_dir(learning_root)))
    # SH-8.6: 거래 워치리스트 큐레이션 store — read-only 마크 갱신 전용(_build_watchlist 는 등록/제거
    # 정책도 만들지만 여기선 store 만 쓴다; 등록/제거는 여전히 이 측정 스캔에서 미접촉 — Q6 동형).
    watch_marks_store, _ = _build_watchlist(settings)

    # P2-5: 측정 스캔도 단일 quote client 공유(빌더별 limiter 단편화 제거). DK-18 S8-a 이후
    # 일봉 소스 자체가 KIS 라 이 client 가 provider 조립의 전제다(KRX 로그인·failover 소멸).
    shared_quote = _shared_quote_client_or_none(settings)
    provider = _build_live_bar_provider(
        settings, market, client=shared_quote, today_yyyymmdd=trading_date.replace("-", "")
    )
    latest_dash = _probe_daily_provider(provider)
    latest_yyyymmdd = latest_dash.replace("-", "") if latest_dash is not None else None

    status_provider = build_status_provider(settings, client=shared_quote)
    fundamentals_provider = build_fundamentals_provider(
        settings, client=shared_quote, as_of_yyyymmdd=latest_yyyymmdd
    )
    disclosure_provider = (
        build_disclosure_provider(
            settings,
            as_of_yyyymmdd=latest_yyyymmdd,
            scan_yyyymmdd=trading_date.replace("-", ""),  # F 등록부 'F': 부정공시 필터는 scan-time 앵커
        )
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
        factor_snapshot_dir=factor_snapshot_dir,
        top_n=top_n,
        run_id=run_id,
        scan_profile="measurement_close",
        expected_bar_date=provider.latest_completed_date,
        daily_history_provider=provider,
        status_provider=status_provider,
        fundamentals_provider=fundamentals_provider,
        disclosure_provider=disclosure_provider,
        thesis_store=thesis_store,
        watch_marks_store=watch_marks_store,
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


def _load_universe_params(settings: Settings) -> UniverseParams:
    """P3-4: 거래 universe 하한(시총·거래대금)을 env 로드. 가격필터는 폐지(owner 2026-07-14).

    거래대금 하한의 **기본값**은 이제 고정 50억이 아니라 재교정 원장의 적용값이다
    (:func:`~trade.observe.providers.krx_universe.load_kr_liquidity_floor` — 판독 전용). env
    ``KR_MIN_TURNOVER_KRW`` 를 명시하면 그 값이 이긴다(운영자 오버라이드 보존). 원장이 없거나
    ``KR_LIQUIDITY_FLOOR_MODE=fixed`` 면 고정 50억이므로 구 동작과 같다.
    """
    d = UniverseParams()
    floor = load_kr_liquidity_floor(settings)
    return UniverseParams(
        min_market_cap=settings.get_float("KR_MIN_MARKET_CAP_KRW", d.min_market_cap),
        min_turnover=settings.get_float("KR_MIN_TURNOVER_KRW", floor.value_krw),
    )


def _load_screener_thresholds(settings: Settings) -> ScreenerThresholds:
    """숫자 게이트 검색식 floor 2종을 env 로드(기본=ScreenerThresholds prior → 동작 불변). 측정축
    cohort 태그 floor 라 trade-inert(랭킹/진입 무영향) — prior-first 로 shadow forward edge 로 조정."""
    d = ScreenerThresholds()
    return ScreenerThresholds(
        theme_leader_turnover_floor_krw=settings.get_float(
            "THEME_LEADER_TURNOVER_FLOOR_KRW", d.theme_leader_turnover_floor_krw
        ),
        limit_up_imminent_mcap_cap_krw=settings.get_float(
            "LIMIT_UP_IMMINENT_MCAP_CAP_KRW", d.limit_up_imminent_mcap_cap_krw
        ),
    )


def _build_watchlist(
    settings: Settings,
) -> tuple[WatchlistCurationStore, WatchlistPolicy]:
    """S2-c: 워치리스트 큐레이션 스토어 + 정책을 env 로 조립(생산 스캔 전용).

    스토어 파일 = data/state/watchlist.json(env DATA_STATE_DIR 오버라이드). 정책 3키:
    WATCHLIST_SCORE_CUT(기본 None=context_score 컷 비활성·컷값 근거 없음)·WATCHLIST_STALE_DAYS
    (기본 5)·WATCHLIST_RETENTION_DAYS(기본 30). env 미설정 = 기본값 동작(env 파일 수정 불필요).
    같은 store 인스턴스가 seed 로드(run_scan)와 큐레이션 갱신(_update_watchlist_curation) 양쪽에 쓰인다.
    """
    store = WatchlistCurationStore(
        watchlist_path(resolve_state_dir(settings))
    )
    score_cut = (
        settings.get_float("WATCHLIST_SCORE_CUT", 0.0)
        if settings.get("WATCHLIST_SCORE_CUT") is not None
        else None
    )
    policy = WatchlistPolicy(
        score_cut=score_cut,
        stale_days=settings.get_int("WATCHLIST_STALE_DAYS", 5),
        retention_days=settings.get_int("WATCHLIST_RETENTION_DAYS", 30),
    )
    return store, policy


def _export_sector_rs_snapshot(
    provider: Any,
    *,
    market: str,
    ref_yyyymmdd: str,
    asof_iso: str,
    observe_root: str | None,
) -> None:
    """스캔이 계산한 per-sector RS 테이블을 sector_rs.v1 스냅샷으로 atomic 영속(fail-soft).

    소스 = ``SectorRsLookup.sector_signals()``(있을 때만 — provider seam 은 get_sector_rs 만
    보장하므로 duck-check). 대시보드 섹터 우세 보드가 이 파일만 직독한다(표면 재계산 0).
    관측물이라 어떤 실패도 스캔을 중단시키지 않는다(warning 로그만).
    """
    signals_fn = getattr(provider, "sector_signals", None)
    if not callable(signals_fn):
        return
    try:
        payload = {
            "schema_version": "sector_rs.v1",
            "market": market,
            "ref_date": ref_yyyymmdd,
            "asof": asof_iso,
            "sectors": [asdict(sig) for sig in signals_fn()],
        }
        write_json(sector_rs_snapshot_path(observe_root, market=market), payload)
    except Exception as exc:  # 순수 관측물: 어떤 실패도 스캔을 죽이면 안 됨(계약)
        log.warning("sector_rs snapshot export failed (scan unaffected): %s", exc)


def _serialized_live_scan(func):
    @wraps(func)
    def wrapped(settings: Settings, *args, **kwargs):
        state_root = resolve_state_dir(settings)
        state_root.mkdir(parents=True, exist_ok=True)
        with (state_root / ".scan_execution.lock").open("a+", encoding="utf-8") as lock_file:
            if not try_lock_exclusive(lock_file, nonblocking=True):
                raise RuntimeError("another KR scan is already running")
            try:
                return func(settings, *args, **kwargs)
            finally:
                unlock(lock_file)

    return wrapped


@_serialized_live_scan
def execute_live_scan(
    settings: Settings,
    *,
    market: str = "KR",
    scan_mode: str = "PREMARKET",
    profile: ScanProfile | None = None,
    top_n: int = 10,
    capture_rejects: bool = True,
    now_iso: str | None = None,
    enqueue_update_only: bool = False,
) -> ScanReport:
    """라이브 KRX provider 조립 + 1회 스캔. launchd main()·봇 /scan refresh가 공유.

    ``enqueue_update_only``(STR-13·`STRATEGY.md` §12): 장중 감시 슬롯(09:06·10:00·11:30)이 쓰는
    플래그. 후보 파일·거절 원장·표면 산출은 동일하고 **시나리오 큐에 신규 키를 적재하지 않는다**
    (기존 시나리오 갱신·rescue 전용). 기본 False = 종전 거동 그대로.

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
    # DK-18 S8(2026-09-03): KRX MDC 로그인을 이 경로에서 제거했다. 구 배선(2026-07-21 수리)은
    # 지수 캘린더·시총·수급·공매도가 전부 MDC 엔드포인트를 쓰기 때문에 필요했지만, KRX 계정이
    # CD007 로 잠기면서 매 스캔 실패만 남기는 죽은 호출이 됐다. owner 결정으로 일봉·유니버스·
    # 캘린더의 1차 소스를 KIS 로 바꿨다(아래 provider 조립).
    trading_date = market_trading_date(market)
    # Engine on/off toggle (env SCAN_DISABLED_ENGINES) — lets an operator disable specialist engines
    # by name without code changes. None of this changes ranking/weighting (family_scores stay {});
    # it only controls whether an engine's vote/tag/level is produced (soft-tag 규율 보존).
    engine_toggle = EngineToggleConfig.from_settings(settings)
    classifier_params = ClassifierParams.from_settings(settings)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()

    # F 등록부 항목 'F13-f' (공휴일 스캔 라우팅): an on-demand /scan refresh resolves INTRADAY_HOT purely
    # from the wall clock (is_kr_continuous_session is holiday-blind), so a market holiday during
    # 09:00-15:20 KST would produce a bogus intraday scan file. Consult the KR trading calendar (KIS
    # CTCA0903R) and, if today is DEFINITIVELY closed, downgrade to CLOSE_REVIEW (daily bars from the
    # last completed session — no minute provider). Calendar unknown (None: paper key EGW02006 / API
    # down / malformed) → keep the requested profile (honest fallback, no fabrication). Only INTRADAY_HOT
    # is at risk — daily profiles already anchor to the last completed session.
    if profile == ScanProfile.INTRADAY_HOT:
        _cal_client = _shared_quote_client_or_none(settings)
        _is_open = (
            KrTradingCalendar(_cal_client).is_open_day if _cal_client is not None else None
        )
        downgraded = _holiday_downgraded_profile(profile, trading_date, _is_open)
        if downgraded is not profile:
            log.warning(
                "holiday_intraday_downgrade",
                extra={"trading_date": trading_date,
                       "from": str(profile), "to": str(downgraded)},
            )
            profile = downgraded

    # runnable=False(NXT signal funnel 미배선·OFF)는 **어떤 부작용(dir 생성·라이브 provider
    # 조립[KRX 인증·KIS quote])보다도 먼저** fail-fast한다 — NXT가 이제 minute_bars를 요구하므로
    # 아래 경로를 타면 "slice B 미배선"이 아니라 KRX/KIS 인프라 오류가 먼저 날 수 있다.
    # ensure_runnable을 빈 capability로 선호출해 not_runnable_reason을 정직하게 표면화(원칙 B).
    # frozenset() OK: runnable 체크가 capability 체크보다 앞이라 미사용.
    if profile is not None and not policy_for(profile).runnable:
        ensure_runnable(policy_for(profile), frozenset())

    output_dir = candidates_dir(settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR))
    output_dir.mkdir(parents=True, exist_ok=True)

    # P2-5: 스캔 전체가 공유하는 단일 quote client 를 **일봉 provider 조립보다 먼저** 만든다 —
    # DK-18 S8-a 이후 일봉 소스 자체가 KIS 라 client 가 provider 의 전제이기 때문이다(구 순서는
    # KRX provider 를 먼저 만들고 client 는 폴백 시에만 lazy 하게 만들었다). 자격증명 부재 →
    # None → build_live_provider 가 KisConfigError 로 fail-loud(빈 스캔 날조 금지).
    shared_quote = _shared_quote_client_or_none(settings)
    provider = _build_live_bar_provider(
        settings, market, client=shared_quote, today_yyyymmdd=trading_date.replace("-", "")
    )

    intraday_provider: IntradayBarsProvider | None = None
    order_book_provider: OrderBookProvider | None = None
    broker_provider: BrokerFlowProvider | None = None
    foreign_member_provider: ForeignMemberProvider | None = None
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
            # 외국계 거래원 순매수 추세: broker와 같은 장중 스코프·client 재사용. additive soft
            # 신호이므로 required capability/ensure_runnable 입력에는 합치지 않는다.
            foreign_member_provider = build_foreign_member_provider(
                settings, client=intraday_provider.client
            )
        ensure_runnable(policy, available)
        scan_mode = policy.legacy_scan_mode
        scan_profile = str(policy.profile)
        expires = policy.expires_hours_from_open
    # 비싼 per-symbol enrich(분봉 4-13콜, KRX 수급/공매도 각 1콜)를 후보 리스트(top_n)와 분리해
    # 독립 상한으로 bound한다. 관찰 후보군을 넓혀도 상위 INTRADAY_FETCH_TOP_N(기본 20)만 외부
    # per-symbol 데이터를 받고, rank가 더 깊은 후보는 scout_score+일봉 레벨로 후보 등재한다.
    # min(top_n+margin, cap): top_n이 작으면(<=cap-margin) 기존처럼 전 후보 enrich(하위호환), 넓히면 cap.
    intraday_fetch_cap = settings.get_int("INTRADAY_FETCH_TOP_N", 20)
    intraday_top_n = min(top_n + _INTRADAY_FETCH_MARGIN, intraday_fetch_cap)

    news_provider = build_news_provider(settings)
    news_now = datetime.fromisoformat(now_iso) if news_provider is not None else None

    # 최신 완료 세션 anchor(YYYYMMDD). provider.latest_completed_date는 str|None(완료 세션
    # 없으면 None — krx_bar_provider). 과거엔 sector_rs/disclosure가 이걸 .replace() 무가드 호출해
    # 완료 세션 0일 때 AttributeError로 라이브 스캔이 크래시했다(Codex MAJOR). None이면 세 daily-anchor
    # 신호(sector_rs/rs_rating/disclosure)를 통째로 omit(data-honest) — 앵커 1회 가드로 근본수정.
    latest_dash = _probe_daily_provider(provider)
    latest_yyyymmdd = latest_dash.replace("-", "") if latest_dash is not None else None

    # sector RS(SCAN-9): 최신 완료 세션의 업종 분류로 cross-section 1일 RS 맵 1회 구성.
    # 종목→자기섹터 RS soft 태그(family 비움). 데이터 부재/완료세션 없음→None→omit.
    _listed_names: set[str] = set()
    sector_rs_provider = (
        _build_sector_rs_failsoft(
            build_sector_rs_provider,
            latest_yyyymmdd,
            market,
            listed_names_out=_listed_names,
            settings=settings,   # SH-8.15: KIS 업종명 스윕용 quote client 조립 경로
        )
        if latest_yyyymmdd is not None
        else None
    )
    # 계열사 보정(2026-07-18): 섹터 분류 부산물(전 상장사명·추가 콜 0)을 뉴스 관련성 필터의
    # 사전으로 주입 — 확장 토큰이 실존 타 상장사명일 때만 기각(서비스명/희귀 조사 위음성 소멸).
    # sector fetch 실패 = 빈 셋 = 조사 폴백(fail-soft). news_provider 가 setter 미보유(테스트
    # 스텁)면 skip.
    # 비상장 자회사 확장(2026-07-18): DART corpCode 전 법인명(일 캐시·미스 시 1콜)을 합류 —
    # "카카오모빌리티" 류 비상장 확장 토큰도 기각. 실패/키 부재 = 상장사명만(fail-soft).
    _dart_key_for_names = settings.get("DART_API_KEY", "") or ""
    if _dart_key_for_names and latest_yyyymmdd is not None:
        try:
            import httpx as _httpx

            from stockbot.markets.kr.sources.dart_client import load_dart_corp_names
            from stockbot.shared.paths import DATA_STATE_DIR as _DSD

            _state_root = settings.get("DATA_STATE_DIR", _DSD) or _DSD
            _corp_names = load_dart_corp_names(
                lambda url, params: _httpx.get(url, params=params, timeout=30.0).content,
                _dart_key_for_names,
                Path(_state_root) / "dart_corp_names.json",
                latest_yyyymmdd,
            )
            _listed_names.update(_corp_names)
        except Exception as _exc:  # fail-soft: 사전 확장 실패가 스캔을 죽이지 않음
            log.warning("dart corp-name dictionary skipped: %s", _exc)
    if _listed_names and news_provider is not None and hasattr(
        news_provider, "set_known_listed_names"
    ):
        news_provider.set_known_listed_names(_listed_names)
    # 섹터 RS 스냅샷 영속(대시보드 섹터 우세 보드): 위 맵은 종전엔 스캔 종료와 함께 버려졌다 —
    # 이미 계산된 테이블을 atomic 1파일로 export(표면은 읽기만·재계산 0). fail-soft: 스냅샷
    # 실패가 스캔을 죽이지 않는다(관측물이지 퍼널 입력이 아님).
    if sector_rs_provider is not None:
        _export_sector_rs_snapshot(
            sector_rs_provider,
            market=market,
            ref_yyyymmdd=latest_yyyymmdd,
            asof_iso=now_iso,
            observe_root=settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR),
        )

    # per-date 전시장 OHLCV 캐시(RS+factor 공유): 두 provider 의 per-symbol by_date fetch(top_n=500
    # 콜, 180초 예산 초과·KRX reset 사고 2026-07-15)를 벌크 캐시 조립으로 대체한다. 한 번 조립해 RS·factor
    # 에 함께 주입(중복 fetch·메모리 방지). PREMARKET_DAILY 전용(RS/factor 와 동일 게이트). 콜드 캐시는
    # honest empty(빠름) — full backfill 은 warmup CLI 가 out-of-band.
    ohlcv_cache = (
        build_market_ohlcv_cache(settings, latest_completed_date=latest_yyyymmdd, market=market)
        if profile == ScanProfile.PREMARKET_DAILY and latest_yyyymmdd is not None
        else None
    )

    # IBD RS Rating(per-stock 1-99, T4/AB-0002): **PREMARKET_DAILY 전용**. top-N 유동 종목의 완료봉
    # 종가를 ohlcv_cache(벌크 per-date)에서 조립 — per-symbol fetch 대체. 종목→자기 RS soft 태그(family
    # 비움 = 가중 배선은 prior-first로 예정). legacy profile=None은 보수적 omit.
    # DK-18 S8-a: RS·factor 가 **같은 유니버스 콜러블 인스턴스**를 공유한다(메모이즈 → 스캔당
    # 서브마켓 1회 조달). 구 구조는 두 provider 가 각자 유니버스를 조달해 같은 스캔에서
    # 4회 fetch 했고, 그 두 번째 경로가 조용히 깨지면 RS 맵이 통째로 비었다(2026-09-02 실사고).
    shared_universe_fetch = (
        build_universe_fetch(resolve_state_dir(settings))
        if latest_yyyymmdd is not None
        else None
    )
    rs_rating_provider = (
        build_rs_rating_provider(
            settings, latest_completed_date=latest_yyyymmdd, market=market,
            ohlcv_cache=ohlcv_cache, universe_fetch=shared_universe_fetch,
        )
        if profile == ScanProfile.PREMARKET_DAILY and latest_yyyymmdd is not None
        else None
    )

    # residual/dynamic 모멘텀(V2 factor port): RS rating과 동일하게 top-N 유동 종목 수정주가
    # per-symbol fetch(by_date) + KOSPI 지수 1회 fetch라 비싸 — **PREMARKET_DAILY 전용**(장전 06:30/08:00 슬롯, W8).
    # 종목→자기 factor RS soft 태그(family 비움 = 가중 배선은 prior-first로 예정). legacy profile=None은 보수적 omit.
    factor_momentum_provider = (
        build_factor_momentum_provider(
            settings, latest_completed_date=latest_yyyymmdd, market=market,
            ohlcv_cache=ohlcv_cache, universe_fetch=shared_universe_fetch,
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
    if shared_quote is None:
        shared_quote = (
            intraday_provider.client if intraday_provider is not None
            else _shared_quote_client_or_none(settings)
        )

    # flow/03 F7-A board sub-state inputs (KOSPI/KOSDAQ index bars + market investor flow): scan-level
    # SOFT cohort context feeding build_market_context, same daily-profile gating as breadth. SH-8.16
    # (owner 2026-07-22): 지수 = SH-8.11 KIS 캐시 read-only 재사용, 수급 = KIS 시장 전체(FHPTJ04040000)
    # 단일 소스(RD-8.9 에서 구 KRX 폴백 삭제). 공유 quote client(shared_quote)를 주입해 가동 중
    # 러너와 같은 토큰/limiter 를 쓴다
    # (새 클라이언트 금지 — 앱키 전역 rate-limit 단편화 방지). Non-KR → None. Feeds the trend/volatility/
    # kr_flow provenance axes ONLY (trade-inert — no gate, no ranking weight).
    board_context_provider = (
        build_board_context_provider(
            latest_completed_date=latest_yyyymmdd, market=market, client=shared_quote
        )
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        and latest_yyyymmdd is not None
        and market == "KR"
        else None
    )

    # 펀더멘털(Piotroski/SUE, T6): KIS 재무는 연간 cadence·5콜/종목이라 **daily profile 명시 시만**
    # (INTRADAY_HOT 제외 — 매회 과도. legacy profile=None은 보수적으로 omit). launchd는 명시 profile 사용.
    fundamentals_provider = (
        build_fundamentals_provider(
            settings, client=shared_quote, as_of_yyyymmdd=latest_yyyymmdd
        )
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        else None
    )

    # DART 부정공시(T6): 공시는 daily-cadence라 펀더와 동일하게 **daily profile 명시 시만** 주입
    # (INTRADAY 매회 재조회 무의미). per-symbol 1콜(scout 통과분). 키/완료세션 부재→None→omit.
    disclosure_provider = (
        build_disclosure_provider(
            settings,
            as_of_yyyymmdd=latest_yyyymmdd,
            scan_yyyymmdd=trading_date.replace("-", ""),  # F 등록부 'F': 부정공시 필터는 scan-time 앵커
        )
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

    # 수급: **KIS 단일 소스**(SH-8.12 배선 · RD-8.9 폴백 삭제)라 위에서 만든 공유 quote client
    # (P2-5 limiter 공유 — 새 클라이언트를 만들면 앱키 전역 rate-limit 이 프로세스 안에서 단편화
    # 된다)를 그대로 주입한다. 공매도 **잔고**는 KIS 가 아니라 인박스 원장이 소스라 바로 아래에서
    # 따로 조립한다(W11-C · 콜 0).
    supply_provider = (
        _build_supply_flow_provider_or_none(settings, client=shared_quote)
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW) and market == "KR"
        else None
    )

    # 공매도 **순보유잔고**(W11-C): 수급과 달리 profile 로 좁히지 않는다. 소스가 로컬 원장이라
    # API 콜이 0 이고 잔고는 하루 한 번 공표라 장중에 값이 바뀌지도 않는다 — 수급의 daily 제한은
    # KIS 콜 예산 때문이었지 cadence 때문이 아니었다. 진입 판단이 실제로 일어나는 INTRADAY_HOT 에서
    # 이 축만 빠질 이유가 없다. 신선도 게이트는 빌더 안에 있다(STALE 원장 = 미주입 + 사유 로그).
    short_provider = _build_short_balance_provider_or_none(
        settings, market=market, trading_date=trading_date
    )

    # SH-8.12 그룹 B: 장중 실시간 순위 seed(거래량·등락률 상위 30). 공유 quote client 재사용
    # (P2-5 limiter — 새 클라이언트 금지). INTRADAY_HOT 에서만 2콜. seed 레인 전용이며 universe·
    # breadth 모집단에는 절대 섞이지 않는다(run_scan 의 realtime_seed_symbols 계약).
    realtime_seed = _build_realtime_seed_symbols(
        shared_quote, profile=profile, market=market
    )

    # R1 거래정지/관리/투자위험·경고/정리매매 HARD 필터: 거래불가는 시점 무관 객관사실이라 全 라이브
    # profile에 적용(PREMARKET_DAILY/CLOSE_REVIEW/INTRADAY_HOT). scout 통과분에만 KIS inquire-price
    # status 1콜. 키 부재→None→필터 omit(레거시 동작, 빈 스캔 안 만듦, 원칙 D dangling 회피).
    status_provider = build_status_provider(settings, client=shared_quote)

    # P3-3/P3-4: scout 게이트·universe 하한을 env에서 로드(scout 기본=DEFAULT_SCOUT_* 상수, 거래대금
    # 하한 기본=재교정 원장 적용값·미산출 시 고정 50억). production capture·on-demand 두 경로 공유.
    scout_rvol_min = settings.get_float("SCOUT_RVOL_MIN", DEFAULT_SCOUT_RVOL_MIN)
    scout_score_min = settings.get_float("SCOUT_SCORE_MIN", DEFAULT_SCOUT_SCORE_MIN)
    # 유동성 하한 재교정(월별): 원장이 없거나 새 달의 세션이 생겼을 때만 per-date OHLCV 원장의
    # 거래대금 분포에서 다시 산출해 영속한다(네트워크 0 · 실패는 고정 폴백을 사유와 함께 각인).
    # **쓰기는 이 한 지점뿐**이고 아래 _load_universe_params 를 포함한 소비자들은 판독만 한다.
    try:
        _liquidity_floor = refresh_kr_liquidity_floor(settings, now_iso=now_iso)
    except OSError as _floor_exc:
        # 원장 쓰기 실패(디스크·권한)는 스캔을 죽일 이유가 아니다 — **직전 원장을 그대로 쓰고**
        # 실패 사실을 남긴다. env 오타(ValueError)는 잡지 않는다: 잘못된 분위로 도는 것보다
        # boot 에서 시끄럽게 멈추는 편이 안전하다(gross cap fail-closed 규약 동형).
        log.warning("liquidity_floor_refresh_failed", extra={"error": str(_floor_exc)})
        _liquidity_floor = load_kr_liquidity_floor(settings, now_iso=now_iso)
    log.info(
        "liquidity_floor_applied",
        extra={
            "value_krw": _liquidity_floor.value_krw,
            "basis": _liquidity_floor.basis,
            "sample_days": _liquidity_floor.sample_days,
        },
    )
    universe_params = _load_universe_params(settings)
    # 숫자 게이트 검색식(SCREENER_THEME_LEADER/LIMIT_UP_IMMINENT) floor env 로드
    # (기본=prior → 동작 불변, trade-inert 측정축). capture·on-demand 두 경로가 같은 값을 공유.
    screener_thresholds = _load_screener_thresholds(settings)

    # U1: the enrichment providers assembled above, threaded as ONE bundle into both the capture
    # (run_scan_once) and on-demand (run_scan) calls below — instead of repeating the provider list
    # in each. as_run_scan_kwargs() expands to the exact *_provider kwargs they already accept (unset
    # = None, identical to the prior explicit passing). 수급·공매도 잔고 provider 도 같은 번들로 주입한다(잔고는 원장이 STALE/부재면 None).
    provider_kwargs = ScannerProviderBundle(
        supply=supply_provider,
        short=short_provider,
        daily_history=provider,
        status=status_provider,
        news=news_provider,
        intraday=intraday_provider,
        order_book=order_book_provider,
        sector_rs=sector_rs_provider,
        rs_rating=rs_rating_provider,
        fundamentals=fundamentals_provider,
        disclosure=disclosure_provider,
        credit=credit_provider,
        broker=broker_provider,
        foreign_member=foreign_member_provider,
        residual_momentum=factor_momentum_provider,
        dynamic_momentum=factor_momentum_provider,
        market_breadth=market_breadth_provider,
        board_context=board_context_provider,
    ).as_run_scan_kwargs()

    # S2-c: 워치리스트 큐레이션 스토어 + 정책(생산 스캔 전용). durable/on-demand 두 경로 모두에 주입해
    # ①universe seed(active 워치리스트 강제 합류·통점 b) ②큐레이션 갱신(등록/제거)을 활성화한다.
    # 측정 스캔(execute_measurement_scan)에는 미주입 — 코호트 오염 방지(Q6).
    watchlist_store, watchlist_policy = _build_watchlist(settings)

    # S4-6c1: 시나리오 큐 = 트레이더 입력 경계(파일경계 대체). durable/on-demand 두 프로덕션 경로에 주입해
    # 스캔이 기록한 상위 후보를 시나리오 좌표로 enqueue(주문 0·R4) → order/observe 루프가 이 큐를 rehydrate
    # 한다. 파일은 계속 export(E5). 측정 스캔은 미주입(코호트/큐 오염 방지·Q6 동형). 파일 = 두 프로세스
    # 공유이므로 DATA_STATE_DIR 은 스캐너·트레이더 env 가 동일 절대경로로 해석돼야 한다(watchlist store 동형).
    scenario_queue = ScenarioQueueStore(
        scenario_queue_path(resolve_state_dir(settings))
    )
    # 계획 투영은 mode-independent shadow nominal SSOT를 쓴다. live equity는 order_loop가 매 tick
    # KIS balance에서 별도 재소싱해 실제 진입 qty를 결정하므로, 이 값은 주문과 무관한 표시/측정용이다.
    plan_sizing = load_shadow_sizing_context(settings)
    chart_series_store = ChartSeriesStore(output_dir.parent)

    if capture_rejects:
        observe_root = settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR)
        learning_root = settings.get("DATA_LEARNING_DIR", DATA_LEARNING_DIR)
        reject_dir = str(reject_records_dir(observe_root))
        # flow/04 S4: trading-cohort factor snapshots (forward-IC substrate). Parallel to reject_dir,
        # separate cohort dir from the measurement (M-INTAKE) scan so forward-IC is not contaminated
        # across universe bases. Durable/production path only (capture_rejects); on-demand /scan stays
        # snapshot-inert (factor_snapshot_dir defaults None below = orchestrator no-op).
        factor_snapshot_dir = str(factor_snapshots_dir(observe_root))
        # S01-Q3: 첫5분 거래량 원장(future v2 RVOL 14d warm-up). factor_snapshot 동형 — durable/production
        # 경로에서만(capture_rejects) 배선. INTRADAY_HOT 스캔만 vol_5m 을 실으므로 premarket/close 는
        # dir 만 생성되고 무기록(orchestrator 가 vol_5m 있는 후보만 append). on-demand /scan 은 미주입=no-op.
        first5m_dir = str(first5m_volume_dir(observe_root))
        # W3: durable watchlist thesis layer. Scanner-private (the trader never reads it; not under
        # data/observe/candidates) — its own dir under data/learning, parallel to the measurement
        # cohort. Only on the durable/production path (capture_rejects); on-demand /scan stays thesis-inert.
        thesis_store = WatchlistStore(str(watchlist_thesis_dir(learning_root)))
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
            factor_snapshot_dir=factor_snapshot_dir,
            first5m_volume_dir=first5m_dir,
            top_n=top_n,
            run_id=run_id,
            expires_hours_from_open=expires,
            scan_profile=scan_profile,
            expected_bar_date=lambda: provider.latest_completed_date,
            news_now=news_now,
            intraday_top_n=intraday_top_n,
            thesis_store=thesis_store,
            watchlist_store=watchlist_store,
            watchlist_policy=watchlist_policy,
            realtime_seed_symbols=realtime_seed,
            scenario_queue=scenario_queue,
            enqueue_update_only=enqueue_update_only,
            universe_params=universe_params,
            scout_rvol_min=scout_rvol_min,
            scout_score_min=scout_score_min,
            screener_thresholds=screener_thresholds,
            risk_budget_krw=plan_sizing.risk_budget_krw,
            account_equity=plan_sizing.account_equity,
            chart_series_store=chart_series_store,
            **provider_kwargs,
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
            expected_bar_date=lambda: provider.latest_completed_date,
            news_now=news_now,
            intraday_top_n=intraday_top_n,
            watchlist_store=watchlist_store,
            watchlist_policy=watchlist_policy,
            realtime_seed_symbols=realtime_seed,
            scenario_queue=scenario_queue,
            enqueue_update_only=enqueue_update_only,
            universe_params=universe_params,
            scout_rvol_min=scout_rvol_min,
            scout_score_min=scout_score_min,
            engine_toggle=engine_toggle,
            classifier_params=classifier_params,
            screener_thresholds=screener_thresholds,
            risk_budget_krw=plan_sizing.risk_budget_krw,
            account_equity=plan_sizing.account_equity,
            chart_series_store=chart_series_store,
            **provider_kwargs,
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
    # W3-T4a: 절단은 실패가 아니라 **커버리지 부족**이라 위 systemic 게이트에 안 걸린다(fetch 는 성공).
    # 그런데 절단된 심볼은 ORB/VWAP 태그가 생략된 채 파일에 실려 "봤는데 없었다"로 읽힌다 — 실제로는
    # "보긴 봤는데 판정할 구간을 못 받았다"다. 건수를 한 줄로 집계해 그 차이를 운영자에게 남긴다
    # (관측 전용·스캔 무차단). 절단 0 이면 로그도 0.
    if intraday_provider is not None and getattr(
        intraday_provider, "had_truncated_series", False
    ):
        log.warning(
            "intraday_truncated_series",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "intraday_truncations": intraday_provider.truncation_summary,
                "detail": (
                    "minute series stopped before the requested session-open floor — "
                    "those symbols carry NO intraday tag ('could not judge', not 'found nothing')"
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
    # Same honesty back-stop for 외국계 순매수 추세(foreign_member, 2026-07-20 배선). provider 가
    # had_systemic_failure 를 계산하는데(kis_frgnmem_provider.py:104) 소비자가 없어, 전 종목 empty/
    # API 오류/schema drift 여도 intraday_hot 파일이 "정상 스캔"처럼 남던 갭을 닫는다(Codex 검수 HIGH-2).
    # ⚠️ 애프터아워엔 rt_cd=0 이지만 output empty 라 정상적으로 trip 한다 — 장중 프로파일에서만 조립되므로
    # (INTRADAY_HOT 전용) 이 로그가 뜨면 실제로 봐야 할 신호다.
    if foreign_member_provider is not None and getattr(
        foreign_member_provider, "had_systemic_failure", False
    ):
        log.error(
            "foreign_member_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "foreign_member_failures": foreign_member_provider.failure_summary,
                "detail": (
                    "every 외국계 순매수 fetch errored/empty post-probe (auth/endpoint outage or "
                    "after-hours/schema drift) — intraday_hot file has NO foreign-accumulation tags "
                    "despite being labeled scanned"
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
    # 수급(투자자 순매수) 축의 honesty back-stop (SH-8.12 배선 — 그 전까지 이 축만 빠져 있었다).
    # provider 가 ``had_systemic_failure`` 를 계산하는데 소비자가 없어, 소스가 전멸해도 candidate
    # 파일이 "수급 태그 없이 정상 스캔"처럼 남았다. 수급은 owner 가 "KR 정밀 트레이더 핵심 축"으로
    # 지정한 신호축이라 조용한 소실이 특히 비싸다. RD-8.9 이후 소스는 KIS 하나뿐이라 KIS 가 죽으면
    # 곧바로 trip 한다(살려줄 2차 소스 없음). 구 합성 provider 의 ``supply_flow_sources``/
    # ``blank_symbols`` 필드는 폴백이 사라져 항상 상수라 제거했다 — 상수 필드는 관측이 아니라 소음이다.
    if supply_provider is not None and getattr(
        supply_provider, "had_systemic_failure", False
    ):
        log.error(
            "supply_flow_systemic_failure",
            extra={
                "run_id": report.run_id,
                "market": market,
                "scan_profile": scan_profile,
                "supply_flow_failures": supply_provider.failure_summary,
                "detail": (
                    "every 투자자 순매수 fetch failed on KIS inquire-investor (sole source) — "
                    "file has NO supply-flow tags despite being labeled scanned"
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
