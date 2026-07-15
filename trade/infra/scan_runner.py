"""장전/장중 스캔 오케스트레이터 (트레이드 코어 in-process 스케줄러 + 수동 one-shot CLI).

**스케줄 스캔의 유일 경로 = trade.infra.runner 의 in-process ``_SCAN_SLOTS`` 스케줄러**(premarket/
orb/intraday/measurement 슬롯, restart_bot.sh SCAN_SLOTS 와 byte-parity). 이 모듈은 그 스케줄러가
lazy import 로 구동하며, 수동 one-shot 실행은 CLI 로도 가능하다(구 launchd scan plist 3종은 S7-W3
에서 폐기 — 스케줄은 러너 스레드가 흡수). 성분은 100% trade/* — discord 라이브러리 의존 0(코어 귀속).

Usage(수동 one-shot):
    python -m trade.infra.scan_runner --env-file env/trade.env

Boot(CLI):
    1. load_env(--env-file)  — 기본 env/trade.env(계좌 보유 trade 프로세스 env)
    2. TraderEnvGuard.check() — KIS_ENV·prod+ENABLE_TRADING 정합(D1: 스캐너-키 방화벽 폐지)
    3. 러너 heartbeat 신선 감지 시 CLI 거부 — 가동 중 러너와의 큐레이션 레이스 차단(--force 로 우회)
    4. build_live_provider() → run_scan_once() — 펀넬 1회 + candidate 파일 + reject jsonl 영속
"""
from __future__ import annotations

import argparse
import socket
from collections.abc import Callable
from dataclasses import asdict
from datetime import datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from trade.entry.scenario_queue import ScenarioQueueStore
from trade.infra.runtime.heartbeat import (
    HEARTBEAT_LOOPS,
    RUNNING,
    heartbeat_age_seconds,
    read_heartbeat,
)
from trade.learn.measurement.factor_snapshot import FactorSnapshot, FactorSnapshotSink
from trade.learn.measurement.first5m_volume import First5mVolumeRow, First5mVolumeSink
from trade.learn.measurement.reject_tracker.models import RejectRecord
from trade.learn.thesis_store import WatchlistStore
from trade.observe.classify.candidate_type_classifier import ClassifierParams
from trade.observe.gates.cheap_scout_runner import (
    DEFAULT_SCOUT_RVOL_MIN,
    DEFAULT_SCOUT_SCORE_MIN,
)
from trade.observe.market_context.board_context import BoardContextProvider
from trade.observe.orchestration.live_providers import (
    _shared_quote_client_or_none,
    build_board_context_provider,
    build_broker_provider,
    build_credit_provider,
    build_disclosure_provider,
    build_factor_momentum_provider,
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
)
from trade.observe.orchestration.provider_bundle import ScannerProviderBundle
from trade.observe.orchestration.scan_orchestrator import (
    BarProvider,
    DailyHistoryProvider,
    RejectSink,
    ScanReport,
    StockStatusProvider,
    run_scan,
)
from trade.observe.providers.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    UniverseParams,
)
from trade.observe.scan_profile import (
    CAP_MINUTE_BARS,
    ScanProfilePolicy,
    ensure_runnable,
    policy_for,
)
from trade.shared.kis.holiday_calendar import KrTradingCalendar
from trade.shared.market_session import KR_CONTINUOUS_OPEN, ScanProfile
from trade.shared.paths import (
    DATA_LEARNING_DIR,
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    factor_snapshots_dir,
    first5m_volume_dir,
    measurement_candidates_dir,
    measurement_factor_snapshots_dir,
    measurement_reject_records_dir,
    measurement_watchlist_thesis_dir,
    reject_records_dir,
    scenario_queue_path,
    sector_rs_snapshot_path,
    watchlist_path,
    watchlist_thesis_dir,
)
from trade.shared.utils.atomic_json import append_jsonl, write_json
from trade.shared.utils.env_loader import (
    Settings,
    TraderEnvGuard,
    load_env,
    reject_legacy_shared_dirs,
)
from trade.shared.utils.log_partition import dated_log_filename
from trade.shared.utils.logging import configure_logging, get_logger
from trade.shared.utils.provenance import new_run_id
from trade.shared.utils.time_utils import (
    is_kr_continuous_session,
    market_trading_date,
    utc_now,
    utc_now_iso,
)
from trade.strategy.engine_registry import EngineToggleConfig
from trade.strategy.ranking.screeners import ScreenerThresholds
from trade.strategy.signals.enrich import (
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
from trade.strategy.watchlist import WatchlistCurationStore, WatchlistPolicy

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
    board_context_provider: BoardContextProvider | None = None,
    thesis_store: WatchlistStore | None = None,
    watchlist_store: WatchlistCurationStore | None = None,
    watchlist_policy: WatchlistPolicy | None = None,
    scenario_queue: ScenarioQueueStore | None = None,
    universe_params: UniverseParams | None = None,
    scout_rvol_min: float | None = None,
    scout_score_min: float | None = None,
    engine_toggle: EngineToggleConfig | None = None,
    classifier_params: ClassifierParams | None = None,
    screener_thresholds: ScreenerThresholds | None = None,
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
        residual_momentum_provider=residual_momentum_provider,
        dynamic_momentum_provider=dynamic_momentum_provider,
        market_breadth_provider=market_breadth_provider,
        board_context_provider=board_context_provider,
        thesis_store=thesis_store,
        watchlist_store=watchlist_store,
        watchlist_policy=watchlist_policy,
        scenario_queue=scenario_queue,
        universe_params=universe_params,
        scout_rvol_min=scout_rvol_min,
        scout_score_min=scout_score_min,
        engine_toggle=engine_toggle,
        classifier_params=classifier_params,
        screener_thresholds=screener_thresholds,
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
    """
    trading_date = market_trading_date(market)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()

    learning_root = settings.get("DATA_LEARNING_DIR", DATA_LEARNING_DIR)
    output_dir = measurement_candidates_dir(learning_root)
    reject_dir = str(measurement_reject_records_dir(learning_root))
    factor_snapshot_dir = str(measurement_factor_snapshots_dir(learning_root))
    thesis_store = WatchlistStore(str(measurement_watchlist_thesis_dir(learning_root)))

    provider = build_live_provider(settings, market)
    latest_dash = provider.latest_completed_date
    latest_yyyymmdd = latest_dash.replace("-", "") if latest_dash is not None else None

    # P2-5: 측정 스캔도 단일 quote client 공유(빌더별 limiter 단편화 제거)
    shared_quote = _shared_quote_client_or_none(settings)
    status_provider = build_status_provider(settings, client=shared_quote)
    fundamentals_provider = build_fundamentals_provider(settings, client=shared_quote)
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
    parser = argparse.ArgumentParser(description="트레이드 코어 장전 스캔 1회 실행")
    parser.add_argument("--env-file", default="env/trade.env",
                        help="Path to the trade env (default: env/trade.env)")
    parser.add_argument(
        "--force", action="store_true",
        help="러너 가동 중(heartbeat 신선)에도 수동 스캔 강행 — 큐레이션 레이스 위험 감수(owner 수동 판단).",
    )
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
        "측정 dir(data/learning/measurement_*)로만 — 거래 candidates와 구조적 분리(누수 fail-closed). "
        "--profile은 무시(EOD CLOSE 고정). 러너 measurement 슬롯 평일 16:10 KST 1회.",
    )
    parser.add_argument("--log-json", action="store_true")
    return parser.parse_args(argv)


def _holiday_downgraded_profile(
    profile: ScanProfile,
    trading_date: str,
    is_open_day: Callable[[str], bool | None] | None,
) -> ScanProfile:
    """F 등록부 항목 'F13-f': INTRADAY_HOT을 **확정 휴장일**(is_open_day==False)에는 CLOSE_REVIEW로 강등.

    is_open_day is None(캘린더 미가용 — paper 키 EGW02006/API 장애) 또는 True/None 반환(개장/모름)이면
    요청 profile을 그대로 유지(honest fallback, 날조 없음). INTRADAY_HOT 외 profile은 강등하지 않는다
    (일봉 profile은 이미 최신 완료세션에 앵커).
    """
    if profile is not ScanProfile.INTRADAY_HOT or is_open_day is None:
        return profile
    if is_open_day(trading_date.replace("-", "")) is False:
        return ScanProfile.CLOSE_REVIEW
    return profile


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
# (1) trade.env KIS 앱키 필수(부재 시 build_quote_client가 KisConfigError로 fail-loud, 빈 스캔
# 날조 대신 정직 실패; trade.env엔 KIS 키 주입됨) (2) scout 통과분 분봉 fetch로 일봉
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
    """P3-4: 거래 universe 하한(시총·거래대금)을 env 로드(기본=krx_universe 상수 → 동작 불변).
    가격필터는 폐지(owner 2026-07-14) → 시총/거래대금만."""
    d = UniverseParams()
    return UniverseParams(
        min_market_cap=settings.get_float("KR_MIN_MARKET_CAP_KRW", d.min_market_cap),
        min_turnover=settings.get_float("KR_MIN_TURNOVER_KRW", d.min_turnover),
    )


def _load_screener_thresholds(settings: Settings) -> ScreenerThresholds:
    """A1~A3·B3 숫자 게이트 검색식 floor 5종을 env 로드(기본=ScreenerThresholds prior → 동작 불변). 측정축
    cohort 태그 floor 라 trade-inert(랭킹/진입 무영향) — prior-first 로 shadow forward edge 로 조정."""
    d = ScreenerThresholds()
    return ScreenerThresholds(
        theme_leader_turnover_floor_krw=settings.get_float(
            "THEME_LEADER_TURNOVER_FLOOR_KRW", d.theme_leader_turnover_floor_krw
        ),
        day_scalp_turnover_floor_krw=settings.get_float(
            "DAY_SCALP_TURNOVER_FLOOR_KRW", d.day_scalp_turnover_floor_krw
        ),
        day_scalp_atr_pct_min=settings.get_float(
            "DAY_SCALP_ATR_PCT_MIN", d.day_scalp_atr_pct_min
        ),
        limit_up_imminent_mcap_cap_krw=settings.get_float(
            "LIMIT_UP_IMMINENT_MCAP_CAP_KRW", d.limit_up_imminent_mcap_cap_krw
        ),
        close_bet_turnover_floor_krw=settings.get_float(
            "CLOSE_BET_TURNOVER_FLOOR_KRW", d.close_bet_turnover_floor_krw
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
        watchlist_path(settings.get("DATA_STATE_DIR", DATA_STATE_DIR))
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
    rs_rating_provider = (
        build_rs_rating_provider(
            settings, latest_completed_date=latest_yyyymmdd, market=market, ohlcv_cache=ohlcv_cache
        )
        if profile == ScanProfile.PREMARKET_DAILY and latest_yyyymmdd is not None
        else None
    )

    # residual/dynamic 모멘텀(V2 factor port): RS rating과 동일하게 top-N 유동 종목 수정주가
    # per-symbol fetch(by_date) + KOSPI 지수 1회 fetch라 비싸 — **PREMARKET_DAILY 전용**(08:30 배치).
    # 종목→자기 factor RS soft 태그(family 비움 = 가중 배선은 prior-first로 예정). legacy profile=None은 보수적 omit.
    factor_momentum_provider = (
        build_factor_momentum_provider(
            settings, latest_completed_date=latest_yyyymmdd, market=market, ohlcv_cache=ohlcv_cache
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

    # flow/03 F7-A board sub-state inputs (KOSPI/KOSDAQ index bars + market investor flow): scan-level
    # SOFT cohort context feeding build_market_context, same daily-profile gating as breadth (index/
    # flow are daily-cadence; index/flow keyless pykrx, one call per board). Non-KR → None. Feeds the
    # trend/volatility/kr_flow provenance axes ONLY (trade-inert — no gate, no ranking weight).
    board_context_provider = (
        build_board_context_provider(latest_completed_date=latest_yyyymmdd, market=market)
        if profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.CLOSE_REVIEW)
        and latest_yyyymmdd is not None
        and market == "KR"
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

    # R1 거래정지/관리/투자위험·경고/정리매매 HARD 필터: 거래불가는 시점 무관 객관사실이라 全 라이브
    # profile에 적용(PREMARKET_DAILY/CLOSE_REVIEW/INTRADAY_HOT). scout 통과분에만 KIS inquire-price
    # status 1콜. 키 부재→None→필터 omit(레거시 동작, 빈 스캔 안 만듦, 원칙 D dangling 회피).
    status_provider = build_status_provider(settings, client=shared_quote)

    # P3-3/P3-4: scout 게이트·universe 하한을 env에서 로드(기본=DEFAULT_SCOUT_*/krx_universe 상수 →
    # 동작 불변, 원칙 G). production capture·on-demand 두 경로가 같은 값을 공유.
    scout_rvol_min = settings.get_float("SCOUT_RVOL_MIN", DEFAULT_SCOUT_RVOL_MIN)
    scout_score_min = settings.get_float("SCOUT_SCORE_MIN", DEFAULT_SCOUT_SCORE_MIN)
    universe_params = _load_universe_params(settings)
    # A1~A3: 숫자 게이트 검색식(SCREENER_THEME_LEADER/DAY_SCALP/LIMIT_UP_IMMINENT) floor env 로드
    # (기본=prior → 동작 불변, trade-inert 측정축). capture·on-demand 두 경로가 같은 값을 공유.
    screener_thresholds = _load_screener_thresholds(settings)

    # U1: the enrichment providers assembled above, threaded as ONE bundle into both the capture
    # (run_scan_once) and on-demand (run_scan) calls below — instead of repeating the provider list
    # in each. as_run_scan_kwargs() expands to the exact *_provider kwargs they already accept (unset
    # = None, identical to the prior explicit passing). supply/short stay None (not wired in live).
    provider_kwargs = ScannerProviderBundle(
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
        scenario_queue_path(settings.get("DATA_STATE_DIR", DATA_STATE_DIR))
    )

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
            expected_bar_date=provider.latest_completed_date,
            news_now=news_now,
            intraday_top_n=intraday_top_n,
            thesis_store=thesis_store,
            watchlist_store=watchlist_store,
            watchlist_policy=watchlist_policy,
            scenario_queue=scenario_queue,
            universe_params=universe_params,
            scout_rvol_min=scout_rvol_min,
            scout_score_min=scout_score_min,
            screener_thresholds=screener_thresholds,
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
            expected_bar_date=provider.latest_completed_date,
            news_now=news_now,
            intraday_top_n=intraday_top_n,
            watchlist_store=watchlist_store,
            watchlist_policy=watchlist_policy,
            scenario_queue=scenario_queue,
            universe_params=universe_params,
            scout_rvol_min=scout_rvol_min,
            scout_score_min=scout_score_min,
            engine_toggle=engine_toggle,
            classifier_params=classifier_params,
            screener_thresholds=screener_thresholds,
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


# 러너 heartbeat 가 이보다 신선하면 트레이드 러너가 '가동 중'으로 판정(5분). 정상 루프는 2~5초마다
# 틱하므로 5분 무갱신이면 크래시/정지로 본다(heartbeat_check 의 180s stale 임계와 같은 계열).
_RUNNER_LIVE_THRESHOLD_SEC = 300.0


def _runner_is_live(settings: Settings) -> str | None:
    """가동 중인 트레이드 러너를 heartbeat 로 감지 — 신선한 running loop 가 있으면 판별 문자열, 없으면 None.

    러너(trade.infra.runner)의 트레이드 tick(shadow=observe / live=order)은 매틱마다 heartbeat 를 찍는다
    (HEARTBEAT_LOOPS). status=='running' 이고 나이 <= 임계면 프로세스가 살아 있다 — 이때 수동 CLI 스캔이
    같은 시나리오 큐/후보/reject 원장에 동시 기록하면 cross-process 큐레이션 레이스가 난다(S6 잔여 2).
    clean stop(status=='stopped') 이나 stale(크래시로 running 인 채 나이 초과) heartbeat 는 '가동 중' 이
    아니다(오탐 차단 — heartbeat 모듈의 실제 status·나이 판정을 그대로 재사용, mtime 추측 아님)."""
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    for loop in HEARTBEAT_LOOPS:
        hb = read_heartbeat(state_root, loop)
        if hb is None or hb.get("status") != RUNNING:
            continue
        age = heartbeat_age_seconds(hb)
        # 손상 타임스탬프(status==running 인데 나이 파싱 불가) = MISSING 이 아니라 UNREADABLE —
        # 러너가 실제 가동 중일 수 있으므로 보수 방향(차단)으로 취급(kill_switch MISSING≠UNREADABLE
        # 교훈과 동형). 콜드 부재(hb None)·clean stop·stale 만이 정당한 not-live.
        if age is None:
            return f"{loop} loop, running but timestamp unreadable (conservative)"
        if age <= _RUNNER_LIVE_THRESHOLD_SEC:
            return f"{loop} loop, {age:.0f}s ago"
    return None


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    settings = load_env(args.env_file)

    try:
        TraderEnvGuard.check(settings)
        reject_legacy_shared_dirs(settings)  # D5: SHARED_* env 폐기 — fail-loud
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        return 1

    configure_logging(level="INFO", json_output=args.log_json)

    # cross-process 큐레이션 레이스 마감(S7-W3): 러너가 가동 중이면 수동 CLI 스캔을 거부한다 —
    # 스케줄 스캔은 러너 _SCAN_SLOTS 가, on-demand 는 /scan refresh 마커가 유일 경로. --force 로 우회.
    live = _runner_is_live(settings)
    if live is not None and not args.force:
        log.critical(
            "러너 가동 중 (%s) — 수동 스캔 대신 /scan refresh 마커를 사용하라. "
            "강행하려면 --force (큐레이션 레이스 위험 감수).", live,
        )
        return 2
    if live is not None:
        log.warning("러너 가동 중 (%s)이나 --force 로 강행 — 큐레이션 레이스 위험", live)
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
