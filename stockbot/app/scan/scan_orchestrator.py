"""스캔 펀넬 오케스트레이터 (Phase 1-B, 스캔 계층 배선).

부품(순수 함수)들을 하나의 스캔 실행으로 엮는다. 데이터소스는 BarProvider seam으로
주입 — 라이브 KIS 어댑터(월요일 probe 후 배선)와 fake/test 공급자가 같은 계약 구현.
오케스트레이터 자체는 주입형 bar로 휴장에도 end-to-end 테스트 가능.

체인(아키텍처 funnel 순서):
  provider.get_universe_bars
  → filter_universe(시총·거래대금)
  → check_quality(STALE/CORRUPT 스탬프 + 불량 심볼 scout서 제외)
  → run_scout(RVOL+레벨)
  → per scout: classify → route → run_all_specialists → ScoredCandidate
  → rank
  → write_candidate_file (provenance 각인, atomic)

데이터품질 정책: check_quality가 flag한 심볼(stale+corrupt = QualityResult.dirty_symbols)은 scout
대상서 제외(쓰레기 미분석), 단 전체 품질 status는 파일에 스탬프(소비자가 최종 판단). check_quality는
이제 corrupt·stale를 **병렬 수집**(P11 계약)하므로 corrupt 존재 시에도 stale이 가려지지 않는다 —
DATA_QUALITY reject도 corrupt("CORRUPT")·stale("STALE") 둘 다 사유별로 기록. 파일 스탬프는
to_data_quality()가 winning-status 심볼 목록을 실어 단일-결함 입력에 대해 legacy와 byte-identical.
"""
from __future__ import annotations

import hashlib
import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from datetime import date, datetime
from pathlib import Path
from typing import Any, Protocol, runtime_checkable

from stockbot.analysis.build_chart_series import build_chart_series
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.app.scan.candidate_writer import write_candidate_file
from stockbot.learning.measurement.factor_snapshot import FactorSnapshot, FactorSnapshotSink
from stockbot.learning.measurement.first5m_volume import (
    KR_AUCTION_IN_FIRST_BAR,
    First5mVolumeRow,
    First5mVolumeSink,
)
from stockbot.learning.measurement.reject_tracker.models import (
    Gate,
    RejectRecord,
    UniverseBaseline,
    resolve_turnover_krw,
)
from stockbot.learning.measurement.reject_tracker.recorder import GateChainRecorder
from stockbot.market_data.bar_integrity import (
    daily_series_integrity,
    expected_sessions_between,
)
from stockbot.market_data.gates.data_quality_gate import QualityResult, check_quality
from stockbot.market_data.market_context.board_context import BoardContextProvider
from stockbot.market_data.market_context.theme_cluster import (
    THEME_CLUSTER_MEMBER,
    THEME_LEADER_CANDIDATE,
    THEME_MIN_CLUSTER_SIZE,
    ThemeClusterParams,
    assign_theme_membership,
    detect_theme_clusters,
)
from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
from stockbot.markets.kr.gates.stock_status import StockStatus
from stockbot.markets.kr.gates.universe_filter import filter_universe
from stockbot.markets.kr.market_context.market_context_builder import (
    breadth_internals_payload,
    build_market_context,
)
from stockbot.markets.kr.sources.krx_universe import UniverseParams
from stockbot.scenario.scenario_intake import scenarios_from_candidates
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioStoreError
from stockbot.scenario.thesis_store import WatchlistStore
from stockbot.scenario.thesis_tracker import update_thesis_tracking
from stockbot.scenario.watchlist import (
    CURATION_WRITE_LOCK,
    REALTIME_RANK_OBSERVED_TAG,
    REALTIME_SEED_TAG,
    WATCHLIST_SEED_TAG,
    WatchlistCurationStore,
    WatchlistPolicy,
    WatchlistRecord,
    add_registration,
    auto_action_state_for_reason,
    evaluate_auto_registration,
    evaluate_removal,
    prune,
    remove_registration,
)
from stockbot.shared.contracts.candidate_schema import (
    SCENARIO_BASES,
    CandidateItem,
    DataQuality,
    parse_candidate_file,
)
from stockbot.shared.contracts.chart_series import ChartSeriesContractError
from stockbot.shared.contracts.company_analysis import SupplySnapshot
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import (
    CandidateEvidence,
    EvidenceHealth,
    RejectEvidence,
    ScanRunEvidence,
    SourceEvidence,
)
from stockbot.shared.contracts.scanner_models import (
    BarData,
    RankedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.shared.contracts.watchlist import WatchlistRegistrationProvenance
from stockbot.shared.paths import watch_marks_path
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.provenance import current_git_sha, new_run_id
from stockbot.shared.utils.time_utils import parse_iso_or_none as _parse_iso
from stockbot.shared.utils.time_utils import utc_now_iso
from stockbot.strategies.classify.candidate_type_classifier import ClassifierParams, classify
from stockbot.strategies.engine_registry import EngineToggleConfig
from stockbot.strategies.ranking.candidate_ranker import (
    SELECTION_POLICY,
    prioritize_family_balanced_candidates,
    rank,
)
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
from stockbot.strategies.signals.enrich.enrich_runner import (
    EnrichContext,
    EnricherError,
    run_enrichers,
)
from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER
from stockbot.strategies.signals.event.news_velocity import NewsArticleRow, extract_theme_keywords
from stockbot.strategies.signals.flow_signals.close_strength import compute_close_strength
from stockbot.strategies.signals.route.cheap_scout_runner import run_scout
from stockbot.strategies.signals.route.engine_router import route
from stockbot.strategies.signals.route.specialist_runner import run_all_specialists
from stockbot.strategies.signals.specialists.swing_measurement import swing_measurement_vote

log = get_logger(__name__)

ExpectedBarDate = str | None | Callable[[], str | None]

# DK-2: 차트 표시용 일봉 심도(캘린더일 ≈ 750거래일 = 분석 경로와 동급). funnel 신호 입력
# (provider 기본 history_lookback_days=420)과 분리해 **랭킹 통과 후보만** 깊게 재조회한다 —
# 기본 lookback 을 올리면 스카우트/레벨 점수의 입력이 전 종목에서 드리프트하므로(§G 측정
# 없는 파라미터 변경 금지) 표시 심도는 이 상수로만 확장한다. pykrx per-symbol 1콜이라
# 스캔당 추가 콜 = 랭킹 후보 수(~100)뿐.
_CHART_HISTORY_LOOKBACK_DAYS = 1_100

# reject_tracker 배선 = short-circuit(서브에이전트 합의, 2026-05-31). 첫 BLOCK에서 정지,
# 하류는 NOT_EVALUATED. over-filter 1차 진단(게이트별 MISSED 분포)에 충분. evaluate-all은
# 라이브 측정이 특정 soft 게이트 병목을 지목할 때 recorder 플래그로 0-스키마-변경 확장(E2).
# ⚠️현 펀넬에서 실제 BLOCK 게이트는 UNIVERSE_FILTER(시총/거래대금/가격 통합)·DATA_QUALITY·
# SCOUT_SCORE·RANK_QUOTA뿐. LIQUIDITY/SPREAD는 미분리(통합 predicate)→날조 금지로 NOT_EVALUATED
# 유지. CLASSIFIER/SPECIALIST는 현 구조상 항상 통과(reject 0)이나 quota 탈락분의 chain엔 PASS로 기록.
RejectSink = Callable[[RejectRecord], None]


@runtime_checkable
class BarProvider(Protocol):
    """universe bar 데이터소스 seam.

    라이브 KIS 어댑터(월요일)·fake/test 공급자가 구현. name은 provenance/품질 스탬프용.
    capabilities는 SCAN-2 ScanProfile 게이팅용(advertise하는 데이터 능력 집합:
    daily_bars/daily_history/minute_bars). 게이팅은 라이브 dispatch 경로에서만
    읽으므로(run_scan은 미참조) capabilities 없는 fake/test 공급자도 run_scan 직접호출엔 무영향.
    """

    name: str
    capabilities: frozenset[str]

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        ...


@runtime_checkable
class DailyHistoryProvider(Protocol):
    """완료 일봉 history seam (A-0 daily-structure specialists).

    scout 통과 심볼에만 호출(rate-limit 보호). 라이브 KIS 어댑터(A-1)·fake/test 공급자가
    구현. history 없음/조회불가는 None — 그 심볼은 daily-structure 엔진이 routed 안 됨
    (engine_router). chronological(oldest-first) 완료 일봉만(오늘 부분봉 제외는 공급자 책임).
    """

    def get_daily_history(self, symbol: str, trading_date: str) -> tuple[DailyBar, ...] | None:
        ...


@runtime_checkable
class StockStatusProvider(Protocol):
    """종목 거래상태 HARD-filter seam (R1: 거래정지/관리/투자위험·경고/정리매매).

    scout 통과 심볼에만 호출(rate-limit: KIS inquire-price 1콜/종목). 라이브 KisStockStatusProvider
    (또는 fake/test)가 구현. 반환 StockStatus.tradeable=False = 거래불가 객관사실 → 후보서 HARD 제외
    (원칙 D '쓰레기 거르기', 측정불요 — laggard 등 soft 음성신호와 다른 층위). None = 상태불명(KIS
    실패/envelope 부재) → 차단하지 않음(고recall, 책임경계 A — 일시장애로 정상종목 안 막음).
    """

    def get_status(self, symbol: str) -> StockStatus | None:
        ...


@dataclass(frozen=True)
class ScanReport:
    """스캔 1회 실행 요약(파일 생산 후)."""

    path: Path | None
    market: str
    scan_mode: str
    trading_date: str
    run_id: str
    data_quality: str
    universe_count: int      # provider가 준 전체
    filtered_count: int      # filter_universe 통과
    clean_count: int         # 품질 flag 제외 후 scout 대상
    scout_count: int         # scout 통과
    candidate_count: int     # 파일에 기록(top_n)
    reject_count: int        # reject_tracker 캡처한 거른 종목(now_iso 미주입 시 0)


def _collect_provider_evidence(providers: Sequence[object]) -> tuple[SourceEvidence, ...]:
    """``source_evidence()`` 를 노출하는 provider 의 계보를 모은다(중복 source 는 1회).

    옵트인 seam 이다 — 미노출 provider 는 아무것도 내지 않으므로 기존 후보 파일과 byte 동일하다.
    evidence 생산 자체가 스캔을 죽이면 안 되므로 개별 실패는 로그만 남기고 건너뛴다.
    """
    collected: dict[str, SourceEvidence] = {}
    for candidate in providers:
        emit = getattr(candidate, "source_evidence", None)
        if not callable(emit):
            continue
        try:
            evidence = emit()
        except Exception as exc:
            log.warning(
                "provider_evidence_failed",
                extra={"provider": type(candidate).__name__, "error": repr(exc)[:200]},
            )
            continue
        if isinstance(evidence, SourceEvidence):
            collected.setdefault(evidence.source, evidence)
    return tuple(collected.values())


def _warm_breadth_build(anchor_session: str):
    """이미 조립된 시장 내부지표 build 를 **재사용만** 한다 — 여기서 새로 조립하지 않는다.

    W6-e 가 `above_ma200_pct`·`concentration_hhi`·`index_up_breadth_down` 3축의 생산자를
    만들었지만, 그 조립은 전 종목 253세션 시계열이라 실측 4.6~6.0s · traced peak 213MB 다.
    같은 프로세스의 폴백 데몬(``runner._MarketContextFallbackScheduler`` — 러너가 항상 켠다)이
    이미 세션당 1회 조립해 ``market_context_builder`` 의 단일 memo 에 넣어 두므로, 스캔은 그
    **warm 인스턴스를 집어 쓰기만** 한다: 신규 디스크 판독 0 · 메모리 스파이크 0 · memo 2벌 금지.

    아직 조립 전(부팅 직후)이면 ``None`` — 그 패스의 3축만 종전처럼 비고, 다음 패스가 채운다
    (없는 값을 스캔이 대신 지어내지 않는다). 테스트는 memo 가 비어 있어 항상 ``None`` 이므로
    이 배선은 hermetic 하고, 명시 검증은 ``breadth_build`` 주입으로 한다.

    선택 규칙 = ``effective_anchor <= anchor_session`` 중 최신 — 판정 세션보다 뒤의 캐시를
    쓰지 않는다(look-ahead 금지).
    """
    from stockbot.markets.kr.market_context.market_context_builder import iter_breadth_builds

    best = None
    for build in iter_breadth_builds():
        effective = getattr(build, "effective_anchor", None)
        if not isinstance(effective, str) or effective > anchor_session:
            continue
        if best is None or effective > best.effective_anchor:
            best = build
    return best


def run_scan(
    provider: BarProvider,
    market: str,
    scan_mode: str,
    trading_date: str,
    output_dir: Path,
    *,
    top_n: int = 10,
    run_id: str | None = None,
    expires_hours_from_open: float = 7.0,
    scan_profile: str | None = None,
    now_iso: str | None = None,
    reject_sink: RejectSink | None = None,
    factor_snapshot_sink: FactorSnapshotSink | None = None,
    first5m_volume_sink: First5mVolumeSink | None = None,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    status_provider: StockStatusProvider | None = None,
    expected_bar_date: ExpectedBarDate = None,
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
    breadth_build: object | None = None,
    thesis_store: WatchlistStore | None = None,
    watchlist_store: WatchlistCurationStore | None = None,
    watchlist_policy: WatchlistPolicy | None = None,
    watch_marks_store: WatchlistCurationStore | None = None,
    realtime_seed_symbols: frozenset[str] | None = None,
    scenario_queue: ScenarioQueueStore | None = None,
    # STR-13(§12): 장중 감시 슬롯은 "신규 후보 추가"가 아니라 **기존 시나리오 갱신·rescue** 다.
    # True 면 큐에 **이미 활성인 (symbol, playbook) 키만** 갱신하고 신규 키는 적재하지 않는다
    # (후보 파일·측정·표면 산출은 그대로 — 바뀌는 것은 진입 권위인 큐뿐).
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
    """펀넬을 1회 실행하고 candidate 파일을 생산.

    데이터소스는 provider 주입(네트워크 격리 테스트 가능). 빈 결과도 정직하게
    품질 스탬프된 빈 candidate 파일을 쓴다(스캔은 돌았으나 통과 0).

    reject_tracker: now_iso(ISO8601 스캔시각=forward window 기준점) 주입 시 거른 종목을
    RejectRecord로 캡처(short-circuit). reject_sink 주입 시 영속(없으면 reject_count로만 집계).
    now_iso 미주입 시 캡처 생략 — 기존 호출부 호환 + hidden-clock 금지(시각은 호출자 주입).

    supply_provider/short_provider: 주입 시 scout_score 상위 ``intraday_top_n`` 범위에 수급/공매도
    soft 신호를 engine_votes 태그로 부착(family_scores 비움 → 랭킹 무영향). 미주입 시 omit(data-honest).

    daily_history_provider: 주입 시 scout 통과분에 완료 일봉 history를 부착 → VCP/oversold/
    gapdown daily-structure 엔진 평가(engine_votes/key_levels/playbooks 태그, family_scores 비움
    = 랭킹 무영향). 미주입 시 daily-structure 엔진은 routed 안 됨(behavior 불변).

    intraday_provider(SCAN-6 슬라이스4): 주입 시 scout 통과분에 당일 분봉 ORB/VWAP soft 태그를
    engine_votes로 부착(family_scores 비움 → 랭킹 무영향). INTRADAY_HOT profile에서
    KIS 분봉 provider 주입(scan_runner). 미주입 시 omit(behavior 불변).

    order_book_provider("OFI" gate, T4/AB-0002): 주입 시 scout 통과분에 호가 큐 임밸런스(OBI) soft
    태그를 engine_votes로 부착(family_scores 비움 → 랭킹 무영향). INTRADAY_HOT
    profile에서 KIS 호가 provider 주입(scan_runner) — intraday 미시구조라 장전/장후엔 무의미.
    per-symbol 1콜(단일 스냅샷, 분봉 페이지네이션 없음) → intraday와 같은 top-N cap을 공유. 미주입
    시 omit(behavior 불변).

    breadth_build(W6-e, ``CachedBreadthBuild``): 보드별 시장 내부지표 조립 결과를 **명시 주입**
    하는 seam. 미주입이면 같은 프로세스의 폴백 데몬이 이미 만들어 둔 warm build 를 집는다
    (:func:`_warm_breadth_build` — 조립 0·판독 0). 둘 다 없으면 3축(above_ma200_pct·
    concentration_hhi·index_up_breadth_down)은 종전처럼 None 이고 나머지 market_context 는
    byte-identical 이다. 랭킹·게이트 무영향(provenance 전용 soft cohort 축).

    intraday_top_n: 분봉(~4-13 KIS콜/종목)과 KRX 수급/공매도(각 1콜/종목) 등 비싼 per-symbol
    enrichment를 전체 scout(~66)에 돌리지 않고 scout_score 상위 N개에만 제한한다. 그 N개는
    candidate_ranker가 정렬하는 바로 그 키(-round(scout_score,2), symbol)의 prefix이므로 ranked
    top_n의 superset. ⚠️writer가 quarantine된 후보를 건너뛰고 backfill하면 written 후보가 rank>top_n에
    올 수 있으므로 호출자는 writer top_n보다 margin 큰 N을 준다(scan_runner). None=cap 없음(전체
    scout enrich, 기존 호출부 호환).

    expected_bar_date(YYYY-MM-DD): 스캔 데이터가 반영해야 할 최신 완료 세션. 주입 시 그보다
    오래된 봉만 STALE(주말/공휴일 안전). 라이브 premarket(trading_date=오늘 > 최신 완료봉)에서
    필수 — 미주입 시 레거시(trading_date 대비 1캘린더일) 규칙(기존 호출부 호환).

    realtime_seed_symbols(SH-8.12 그룹 B): KIS 실시간 순위 TR(거래량·등락률 상위 30)에서 온 심볼
    집합. 워치리스트 seed 와 **같은 seed 레인**으로 흘러 REALTIME_SEED 태그를 달고 candidate 파일에만
    실린다. ⚠️ universe/quality/scouts/ranked/reject 모집단에는 **절대 섞이지 않는다** — 이 표본은
    오늘의 등락률/거래량으로 선택된 것이라 모집단에 섞으면 시장 통계(breadth·태그 edge)가 조용히
    거짓이 된다. 미주입/빈 집합 = 기존 동작 byte-identical.
    """
    if run_id is None:
        run_id = new_run_id()
    scan_started_at = now_iso or utc_now_iso()

    raw = provider.get_universe_bars(market, trading_date)
    resolved_expected_bar_date = (
        expected_bar_date() if callable(expected_bar_date) else expected_bar_date
    )
    # universe_params 미주입(기본 None) = 생산 KR 하한(1000억/50억, krx_universe.KR_MIN_*) — 회귀 0.
    # 주입 = 측정-전용 스캔이 낮은 하한(WATCH_UNIVERSE)으로 소형주를 펀넬에 영입(M-INTAKE). 단일
    # filter_universe라 lowered universe는 write/thesis/reject 전부에 적용 — 누수 방지는 호출자가
    # output_dir를 shared/candidates 밖으로 두어 보장(measurement_scan_runner).
    if universe_params is None:
        universe = filter_universe(raw)
    else:
        universe = filter_universe(
            raw,
            min_market_cap=universe_params.min_market_cap,
            min_turnover_krw=universe_params.min_turnover,
        )
    quality = check_quality(
        universe,
        trading_date,
        provider=provider.name,
        expected_bar_date=resolved_expected_bar_date,
    )

    # 품질 flag된 심볼(corrupt+stale)은 scout 대상서 제외(쓰레기 미분석). 전체 status는 파일에 스탬프.
    # dirty_symbols = 병렬 수집된 corrupt·stale 합집합 → corrupt 존재해도 stale이 scout로 새지 않음(P11).
    dirty = set(quality.dirty_symbols)
    clean = {sym: bar for sym, bar in universe.items() if sym not in dirty}

    # P3-3: scout 게이트 임계 env 주입(None=run_scout 기본값 DEFAULT_SCOUT_* 유지 → 동작 불변).
    scout_kwargs: dict[str, float] = {}
    if scout_rvol_min is not None:
        scout_kwargs["min_rvol"] = scout_rvol_min
    if scout_score_min is not None:
        scout_kwargs["min_scout_score"] = scout_score_min
    scouts_all = run_scout(clean, **scout_kwargs)
    # scout_symbols = scout 점수 통과 전체(status 필터 前) — SCOUT_SCORE reject 귀속의 기준.
    scout_symbols = {sc.symbol for sc in scouts_all}

    # R1: 거래정지/관리/투자위험·경고/정리매매 HARD 필터. scout 통과분 전체에 KIS inquire-price
    # status 1콜(~수십종목, rate-limit OK). tradeable=False(거래불가 객관사실)는 후보서 제외
    # (원칙 D '쓰레기 거르기', 측정불요 — laggard 등 soft 음성과 다른 층위). status_provider 미주입
    # (레거시/테스트)·get_status None(상태불명)은 통과(고recall). 상위 N cap을 두지 않는 이유:
    # N+1째가 거래정지면 후보가 됨 → 전 scout 통과분에 적용해야 거래불가가 후보서 사라진다.
    status_blocked: dict[str, list[str]] = {}
    if status_provider is not None:
        kept = []
        for sc in scouts_all:
            status = status_provider.get_status(sc.symbol)
            if status is not None and not status.tradeable:
                status_blocked[sc.symbol] = list(status.block_reasons)
                continue
            kept.append(sc)
        scouts = kept
    else:
        scouts = scouts_all

    # S2-c (D2): watchlist universe SEED. active 워치리스트 심볼 중 universe 필터에 탈락한 종목
    # (예: 소형 성장주)을 raw 스냅샷에서 다시 끌어와 펀넬에 강제 합류시킨다(통점 b). 게이트 =
    # store-injection(opt-in). 측정 스캔(WATCH_UNIVERSE small-cap·Q6)은 STRUCTURAL 스킵 —
    # run_measurement_scan_once 가 watchlist_store 를 아예 스레드하지 않아 store 가 None 이다(그래서
    # 소형주가 워치리스트로 seed 되지 않는다). 완전 fail-soft: seed 로드/처리 실패가 후보 산출을 절대
    # 막지 않는다(_BrokenStore 등). ⚠️측정 무결(핵심): seed 는 universe(불변)에 섞이지 않는다 —
    # ``universe``/``quality``/``clean``/``scouts``/``scout_symbols``/``ranked``/reject 모집단은 전부
    # universe-only 그대로다. seed 는 별도 scored_seed 로 처리돼 랭킹 뒤에 이어붙고 파일에만 실린다.
    # SH-8.12 그룹 B: 여기에 **실시간 순위 seed**(KIS 거래량/등락률 상위 30)가 합류한다. 어제 완료봉
    # universe 는 "지금 터지고 있는 종목"을 정의상 못 본다 — 그 축을 additive 로 얹는 유일한 지점이
    # 이 seed seam 이다(universe 를 순위 TR 로 **대체**하는 것은 금지 — 30종목 universe 로 쪼그라들고
    # breadth 는 영구 STRONG 거짓값이 된다. 근거 = kis_ranking 모듈 docstring·TestBreadthReplacementIsUnsafe
    # — 둘 다 구 KR 라이브 스캔과 함께 삭제됨(STR-25 1-D2, git 이력)).
    seed_scouts: list[ScoutResult] = []
    seed_symbol_set: frozenset[str] = frozenset()
    seed_watchlist_symbols: frozenset[str] = frozenset()
    seed_realtime_symbols: frozenset[str] = frozenset()
    if watchlist_store is not None or realtime_seed_symbols:
        try:
            seed_scouts, seed_watchlist_symbols, seed_realtime_symbols = _prepare_seed_scouts(
                watchlist_store,
                raw=raw,
                universe=universe,
                trading_date=trading_date,
                provider_name=provider.name,
                expected_bar_date=resolved_expected_bar_date,
                status_provider=status_provider,
                realtime_symbols=realtime_seed_symbols or frozenset(),
                existing_scout_symbols=frozenset(sc.symbol for sc in scouts),
            )
            seed_symbol_set = seed_watchlist_symbols | seed_realtime_symbols
        except Exception as exc:  # seed 는 파생 감시 층 — 절대 후보 산출 abort 금지(fail-soft)
            log.warning(
                "seed_preparation_failed",
                extra={"error_type": type(exc).__name__, "error": str(exc)},
            )
            seed_scouts = []
            seed_symbol_set = seed_watchlist_symbols = seed_realtime_symbols = frozenset()

    # intraday rate-limit cap: only the top scouts get the expensive minute-bar fetch. The key
    # MUST match candidate_ranker.rank exactly — (-round(scout_score, 2), symbol) — so this prefix
    # is a true superset of the ranked top_n (intraday tags don't affect ranking). Using raw
    # scout_score instead would diverge at a rounding tie straddling the cap boundary and could
    # drop a written candidate's enrichment. Note the WRITER may backfill past quarantined
    # candidates (written set can reach rank > top_n), so the caller passes intraday_top_n with a
    # margin above writer top_n to cover that (scan_runner._INTRADAY_FETCH_MARGIN).
    # Both the minute-bar fetch and the order-book snapshot are per-symbol KIS calls, so the same
    # top-N cap gates both (the order book is 1 call/symbol — cheaper than minute pagination — but
    # still skips the long quota-reject tail). One cap set covers both intraday families.
    intraday_symbols: set[str] | None = None
    if (
        intraday_provider is not None
        or supply_provider is not None
        or short_provider is not None
        or order_book_provider is not None
        or broker_provider is not None
        or foreign_member_provider is not None
    ) and (intraday_top_n is not None):
        ordered = sorted(scouts, key=lambda s: (-round(s.scout_score, 2), s.symbol))
        # Explicit watchlist/realtime seeds are already a small, operator-selected priority lane.
        # They must not be silently excluded merely because they were de-duplicated out of the
        # ordinary scout ranking before this cap was built.
        intraday_symbols = {
            *(s.symbol for s in ordered[:intraday_top_n]),
            *seed_symbol_set,
        }

    # A1: cross-symbol 뉴스 테마 클러스터링. per-symbol 뉴스 표제를 keyword set 으로 모아(루프 중) 스캔
    # 끝에서 클러스터·대장주 판정 → THEME_* cohort 태그(측정축·trade-inert). news_provider·news_now 없으면
    # 전량 skip(테마 substrate off·byte-identical). scan-scoped 캐시로 velocity enrich 와 같은 Naver fetch
    # 를 공유(이중 호출 0). fail-soft: 표제 fetch/토큰화 실패가 후보 산출을 절대 막지 않는다.
    theme_news = (
        _ScanNewsCache(news_provider)
        if (news_provider is not None and news_now is not None) else None
    )
    news_for_enrich = theme_news if theme_news is not None else news_provider
    symbol_keywords: dict[str, set[str]] = {}
    turnover_by_symbol: dict[str, float | None] = {}

    # scored = universe-origin(측정/랭킹 basis, byte-identical) · scored_seed = seed-origin(파일 전용).
    # seed 는 universe 뒤에 이어 처리(iteration 순서상 universe 먼저 → universe scored 불변). seed 는
    # 없으면(측정/미주입) 빈 리스트라 루프가 종전과 동일(byte-identical).
    scored: list[ScoredCandidate] = []
    scored_seed: list[ScoredCandidate] = []
    enrichment_failures: dict[str, tuple[tuple[str, str], ...]] = {}
    for sc in [*scouts, *seed_scouts]:
        classified = classify(sc, classifier_params)
        # A1: theme leader 판정용 당일 거래대금(reject/universe 와 동일 basis) + fresh 뉴스 키워드 수집.
        # theme_news 캐시 경유 → 아래 velocity enrich 와 fetch 공유. fail-soft(테마는 파생 측정층).
        turnover_by_symbol[sc.symbol] = resolve_turnover_krw(
            sc.bar.turnover_krw, float(sc.bar.close), float(sc.bar.volume)
        )
        if theme_news is not None and news_now is not None:
            try:
                symbol_keywords[sc.symbol] = extract_theme_keywords(
                    theme_news.get_articles(sc.symbol), news_now
                )
            except Exception as exc:  # 테마 키워드 수집 실패가 candidate 산출을 막지 않게(fail-soft)
                log.warning(
                    "theme_keywords_failed",
                    extra={"symbol": sc.symbol, "error_type": type(exc).__name__, "error": str(exc)},
                )
        # 완료 일봉 history 부착(scout 통과분만 = rate-limit 보호). 공급자 미주입 →
        # attempted=False → daily-structure 엔진 routed 안 됨(behavior 불변). 공급자 주입 시
        # attempted=True를 각인 → history가 None이어도 엔진이 NO_DAILY_HISTORY로 정직 기록
        # (시도했으나 평가불가 ≠ 패턴없음). present-but-unusable은 detector None → 엔진
        # UNUSABLE_DAILY_HISTORY.
        if daily_history_provider is not None:
            history = daily_history_provider.get_daily_history(sc.symbol, trading_date)
            classified = replace(
                classified,
                completed_daily_history=history,
                daily_history_attempted=True,
            )
        engines = route(classified, engine_toggle)
        votes = run_all_specialists(engines, classified)
        # Per-symbol soft enrichment (provider-backed) is ISOLATED (Codex 종합감사 MAJOR + GAP A):
        # every enricher reads an external provider, and a single symbol's unexpected non-KIS
        # exception (KeyError/TypeError from a wiring/parse bug, or anything not already mapped to
        # KisApiError) must NEVER abort the whole scan and drop ALL candidate output. Soft tags are
        # optional (family_scores={} = 측정후가중 0가중) → on failure we keep the core candidate +
        # whatever votes accumulated and move on. A persistent wiring bug surfaces as repeated
        # warnings (every symbol), not a single silent crash.
        enricher_errors: list[EnricherError] = []
        try:
            run_enrichers(
                votes,
                EnrichContext(
                    symbol=sc.symbol,
                    trading_date=trading_date,
                    news_now=news_now,
                    intraday_eligible=(intraday_symbols is None or sc.symbol in intraday_symbols),
                    supply=supply_provider,
                    short=short_provider,
                    news=news_for_enrich,
                    intraday=intraday_provider,
                    order_book=order_book_provider,
                    broker=broker_provider,
                    foreign_member=foreign_member_provider,
                    sector_rs=sector_rs_provider,
                    rs_rating=rs_rating_provider,
                    residual_momentum=residual_momentum_provider,
                    dynamic_momentum=dynamic_momentum_provider,
                    fundamentals=fundamentals_provider,
                    disclosure=disclosure_provider,
                    credit=credit_provider,
                ),
                engine_toggle,
                errors=enricher_errors,
            )
        except Exception as exc:   # soft enrichment must never abort candidate production
            enricher_errors.append(EnricherError("unknown", exc))
        if enricher_errors:
            enrichment_failures[sc.symbol] = tuple(
                (error.enricher_name, error.cause_type) for error in enricher_errors
            )
        for error in enricher_errors:
            log.warning(
                "soft_enrichment_failed",
                extra={
                    "symbol": sc.symbol,
                    "enricher": error.enricher_name,
                    "error_type": error.cause_type,
                    "error": str(error),
                },
            )
        # S3b-1: swing measurement vote(완료 일봉 → connors_rsi 등 raw·votes 무관·unconditional·편향 차단).
        # votes=[]·랭킹 무기여(byte-identity)·snapshot 측정 채널이 소비. fail-soft(측정이 production 막지 않게).
        try:
            smv = swing_measurement_vote(classified)
            if smv is not None:
                votes.append(smv)
        except Exception as exc:
            log.warning(
                "swing_measurement_failed",
                extra={"symbol": sc.symbol, "error_type": type(exc).__name__, "error": str(exc)},
            )
        # S2-c: seed-origin 후보엔 provenance 태그 부착(engine_votes 채널·측정 층화용).
        # family_scores/raw_factors 비움 → 랭킹·factor snapshot 무영향. seed 는 별도 리스트로 분리해
        # universe 측정/랭킹(scored·ranked)에 유입되지 않게 한다.
        # 소스별로 **다른 태그**를 붙인다(SH-8.12): 워치리스트 seed 는 큐레이션이 올린 것이고 실시간
        # 순위 seed 는 스캔이 장중에 발견한 것이라 계보가 다르다 — 하나로 합치면 scenario_intake 의
        # lane 축이 "워치리스트에 등록된 적 없는 종목을 watchlist 로" 보고하는 거짓이 된다.
        # 두 소스에 동시에 걸린 심볼은 태그가 둘 다 붙는다(사실 그대로).
        if sc.symbol in seed_symbol_set:
            if sc.symbol in seed_watchlist_symbols:
                votes.append(_watchlist_seed_vote())
            if sc.symbol in seed_realtime_symbols:
                votes.append(_realtime_seed_vote())
            scored_seed.append(ScoredCandidate(classified=classified, specialist_votes=votes))
        else:
            if realtime_seed_symbols and sc.symbol in realtime_seed_symbols:
                votes.append(_realtime_rank_observed_vote())
            scored.append(ScoredCandidate(classified=classified, specialist_votes=votes))

    # A1: cross-symbol 테마 멤버십 → per-candidate cohort 태그 주입(rank 전 = SCREENER_THEME_LEADER 가
    # 통합 votes 를 읽게). 클러스터(size>=THEME_MIN_CLUSTER_SIZE) 멤버=THEME_CLUSTER_MEMBER, 리더(클러스터
    # 내 turnover rank<=2 OR RS_LEADER)=THEME_LEADER_CANDIDATE. universe·seed 양쪽 태그(측정축·trade-inert).
    _tag_theme_membership(scored, scored_seed, symbol_keywords, turnover_by_symbol)

    # universe-only 전체 랭킹(측정 basis·byte-identical); writer가 top_n으로 절단. screener_thresholds =
    # A1~A3 숫자 게이트 검색식 floor(env·미주입 시 prior 기본, trade-inert 측정축).
    ranked = rank(scored, screener_thresholds=screener_thresholds)
    # §5b-C2 (F 등록부 항목 '5'): reject_tracker의 accepted 집합·RANK_QUOTA 분류는 이제 위치(ranked[top_n:])가
    # 아니라 **writer가 실제 파일에 기록한 written set**(write 후 확정) 기준으로 계산한다 —
    # whitelist-quarantine drop∧backfill이 있어도 accepted_hit_rate 분모/quota 분류가 왜곡되지 않게
    # (measure-integrity). 따라서 reject 캡처는 write_candidate_file 이후로 이동(아래).
    reject_records: list[RejectRecord] = []

    # flow/04 S0: factor snapshot — full ranked(top_n 절단 전)의 per-factor 측정값을 scanner-private
    # 채널로 캡처(forward-IC substrate 토대). candidate.v1 JSON·랭킹·reject 무영향(가산·측정 전용·trade-inert).
    # accepted(top_n 안)도 quota-cut과 동일 snapshot을 실어 full ranked가 일관 측정되게 한다(reject record
    # snapshot은 quota-cut만 담고 accepted는 candidate 파일에 scout 성분 분해가 없음).
    # ⚠️now_iso 게이트(reject_tracker 동형·hidden-clock 금지·Codex MAJOR-2): asof=forward window 기준점이라
    # wall clock fallback은 replay 시 과거 trading_date에 현재 시각을 찍어 join을 오염시킨다 → now_iso 없으면 skip.
    # ⚠️fail-soft(market_breadth·thesis 선례·Codex MAJOR-1): 측정 sink 실패가 candidate production(아래
    # write_candidate_file)을 절대 막지 않게 격리 — trade-inert 주장의 실코드 보증.
    if factor_snapshot_sink is not None and now_iso is not None:
        try:
            for rc in ranked:
                sc = rc.scored.classified.scout
                cs = compute_close_strength(sc.bar)
                # S1: 후보의 specialist_votes raw_factors를 dict union 병합(키=신호명·정규화 X·랭킹 무영향).
                merged_raw: dict[str, float] = {}
                for vote in rc.scored.specialist_votes:
                    merged_raw.update(vote.raw_factors)
                factor_snapshot_sink(
                    FactorSnapshot(
                        symbol=sc.symbol,
                        rank=rc.rank,
                        run_id=run_id,
                        asof=now_iso,
                        selection_policy=SELECTION_POLICY,
                        scout_score=sc.scout_score,
                        rvol_score=sc.rvol_score,
                        level_proximity_score=sc.level_proximity_score,
                        scan_profile=scan_profile,
                        close_range_position=cs.close_range_position if cs is not None else None,
                        range_expansion_atr=cs.range_expansion_atr if cs is not None else None,
                        raw_factors=merged_raw,
                    )
                )
        except Exception as exc:  # 측정 sink 실패가 candidate production을 막지 않게(trade-inert·breadth 선례)
            log.warning(
                "factor_snapshot_failed",
                extra={"run_id": run_id, "error_type": type(exc).__name__, "error": str(exc)},
            )

    # S01-Q3: 첫5분 거래량 원장(future v2 RVOL 14d warm-up·writer-only). intraday enricher 가 vol_5m 을
    # raw_factors 로 실어오므로 vol_5m 이 있는 후보(=intraday-eligible·첫5분 봉 존재)만 심볼당 1줄 persist.
    # auction_in_first_bar = KR_AUCTION_IN_FIRST_BAR(2026-07-06 장중 probe 실측 True — 정의부 주석 참조).
    # factor_snapshot 과 동형 fail-soft 격리(측정 sink 실패가 candidate production 을 막지 않게)·
    # trade-inert(랭킹/write/reject 무영향).
    if first5m_volume_sink is not None:
        try:
            for rc in ranked:
                merged_raw: dict[str, float] = {}
                for vote in rc.scored.specialist_votes:
                    merged_raw.update(vote.raw_factors)
                vol_5m = merged_raw.get("vol_5m")
                if vol_5m is None:
                    continue  # intraday 봉 없음/스카웃 하위 — 원장에 날조 0줄(honest omit)
                first5m_volume_sink(
                    First5mVolumeRow(
                        symbol=rc.scored.classified.scout.symbol,
                        vol_5m=vol_5m,
                        run_id=run_id,
                        auction_in_first_bar=KR_AUCTION_IN_FIRST_BAR,
                    )
                )
        except Exception as exc:  # 측정 sink 실패가 candidate production 을 막지 않게(factor_snapshot 동형)
            log.warning(
                "first5m_volume_failed",
                extra={"run_id": run_id, "error_type": type(exc).__name__, "error": str(exc)},
            )

    # Market breadth = SCAN-LEVEL regime (one value per scan, identical for every candidate). It is
    # NOT attached as a per-candidate engine_vote (Codex MAJOR): tag_verdict treats every engine_vote
    # tag as a per-candidate Bernoulli trial and improvement_loop can auto-promote a significant tag,
    # but a market-wide tag's "lift" measures market TIMING (day-clustered), not stock SELECTION —
    # promoting it would misread a regime as a per-stock edge. So breadth is surfaced as scan-level
    # CONTEXT — structured log + file-level provenance (RG-M1: provenance.market_regime cohort axis,
    # read by a future tag_verdict regime stratify), NEVER a per-candidate engine_vote — keeping it
    # out of the per-tag promotion path entirely. The provider computes it once (build-once cache);
    # a non-finite/insufficient snapshot is omitted (breadth_health stays None → provenance omits it).
    breadth_health: str | None = None
    market_context_dict: dict | None = None  # flow/03: breadth → MarketContext superset (provenance)
    if market_breadth_provider is not None:
        try:
            snap = market_breadth_provider.get_market_breadth()
            if snap is not None:
                breadth_health = snap.health
                # flow/03 F7-A: drive the board sub-states live. The provider methods are fail-soft
                # (return None, never raise), so a board fetch failure leaves that sub-state None and
                # NEVER loses the breadth cohort. board_context_provider=None → all four inputs None
                # → build_market_context output is byte-identical to the breadth-only stage.
                kospi_bars = kosdaq_bars = kospi_flow = kosdaq_flow = None
                kospi_flow_source = kosdaq_flow_source = None
                if board_context_provider is not None:
                    kospi_bars = board_context_provider.get_index_bars("KOSPI")
                    kosdaq_bars = board_context_provider.get_index_bars("KOSDAQ")
                    kospi_flow = board_context_provider.get_investor_flow("KOSPI")
                    kosdaq_flow = board_context_provider.get_investor_flow("KOSDAQ")
                    flow_provenance = getattr(board_context_provider, "provenance", {})
                    if isinstance(flow_provenance, dict):
                        kospi_flow_source = flow_provenance.get("KOSPI")
                        kosdaq_flow_source = flow_provenance.get("KOSDAQ")
                # W6-e: 보드별 시장 내부지표(위 warm build). 주입/warm 둘 다 없으면 종전과
                # byte-identical — 3축은 None 으로 남고 사유는 build 쪽 provenance 가 든다.
                internals_build = breadth_build or _warm_breadth_build(
                    trading_date.replace("-", "")
                )
                market_context_dict = build_market_context(
                    snap,
                    asof_session=trading_date,
                    computed_at_utc=now_iso or utc_now_iso(),
                    kospi_index_bars=kospi_bars,
                    kosdaq_index_bars=kosdaq_bars,
                    kospi_flow_days=kospi_flow,
                    kosdaq_flow_days=kosdaq_flow,
                    kospi_flow_source=kospi_flow_source,
                    kosdaq_flow_source=kosdaq_flow_source,
                    breadth_internals=(
                        internals_build.internals if internals_build is not None else None
                    ),
                    concentration_hhi=(
                        internals_build.concentration_hhi
                        if internals_build is not None else None
                    ),
                ).to_dict()
                if internals_build is not None:
                    # 폴백 산출물과 **같은 키·같은 모양**(형제 키 — BoardContext 계약에 자리가
                    # 없는 20/50일선·52주 신고저·평활 A/D 가 여기 실린다).
                    market_context_dict["breadth_internals"] = breadth_internals_payload(
                        internals_build
                    )
                log.info(
                    "market_breadth_regime",
                    extra={
                        "run_id": run_id,
                        "market": market,
                        "scan_mode": scan_mode,
                        "breadth_health": snap.health,
                        "advance_decline_ratio": snap.advance_decline_ratio,
                        "top_n_concentration_pct": snap.top_n_concentration_pct,
                        "breadth_members": snap.member_count,
                    },
                )
        except Exception as exc:  # scan-level context must never abort candidate production
            log.warning(
                "market_breadth_failed",
                extra={"error_type": type(exc).__name__, "error": str(exc)},
            )

    # S2-c: seed 후보를 universe 랭킹 뒤에 이어붙여 candidate 파일에만 포함(랭킹/측정은 universe-only
    # ``ranked`` 불변). seed rank 는 universe 다음 번호로 재부여(중복 rank 방지). universe 가 항상 앞
    # 위치라 writer 가 top_n 을 채울 때 universe 선택은 seed 유무와 무관하게 동일(측정 written set byte-
    # identical). seed 없으면 ranked_for_write == ranked(byte-identical).
    prioritized_ranked = prioritize_family_balanced_candidates(ranked, top_n)
    if scored_seed:
        ranked_seed = rank(scored_seed, screener_thresholds=screener_thresholds)
        for i, rc in enumerate(ranked_seed):
            rc.rank = len(ranked) + i + 1
        ranked_for_write = [*prioritized_ranked, *ranked_seed]
    else:
        ranked_for_write = prioritized_ranked

    scan_completed_at = now_iso or utc_now_iso()
    pit_cutoff = now_iso or scan_completed_at
    git_revision = current_git_sha()
    generator_revision = f"git:{git_revision}" if git_revision else "git:unavailable"
    health = {
        "OK": EvidenceHealth.LIVE,
        "WARN": EvidenceHealth.STALE,
        "STALE": EvidenceHealth.STALE,
        "CORRUPT": EvidenceHealth.BROKEN,
    }.get(quality.status, EvidenceHealth.BROKEN)
    source_revision = None
    bar_dates = sorted({bar.trading_date for bar in raw.values() if bar.trading_date})
    if bar_dates:
        source_revision = f"bars:{provider.name}:{bar_dates[-1]}"
    source_error = None if health is not EvidenceHealth.BROKEN else f"DATA_QUALITY_{quality.status}"
    source_blank = None if health is not EvidenceHealth.BROKEN else "provider data failed quality validation"
    provider_evidence = SourceEvidence(
        source=provider.name,
        revision=source_revision,
        as_of=pit_cutoff,
        health=health,
        coverage=(len(clean) / len(universe)) if universe else 0.0,
        blank_reason=source_blank,
        error_code=source_error,
    )
    reject_evidence: list[RejectEvidence] = []
    for stage, count in (
        ("UNIVERSE_FILTER", len(raw) - len(universe)),
        ("DATA_QUALITY", len(dirty)),
        ("SCOUT_SCORE", len(clean) - len(scout_symbols)),
    ):
        if count > 0:
            reject_evidence.append(
                RejectEvidence(stage=stage, reason_code="NOT_PASSED", count=count)
            )
    failure_counts: dict[tuple[str, str], int] = {}
    for failures in enrichment_failures.values():
        for enricher_name, reason_code in failures:
            key = (enricher_name, reason_code)
            failure_counts[key] = failure_counts.get(key, 0) + 1
    for (enricher_name, reason_code), count in sorted(failure_counts.items()):
        reject_evidence.append(RejectEvidence(
            stage=f"ENRICHER:{enricher_name}", reason_code=reason_code, count=count
        ))
    # DK-18 S8-a: enrichment provider 가 자기 계보를 직접 실어 보낸다. 지금까지 evidence 는
    # bar provider 한 줄뿐이라, RS 유니버스가 죽어 전 종목 태그가 사라져도 후보 파일에는 아무
    # 흔적이 없었다(2026-09-02 실사고 — 11일 중 9일 RS_LEADER 0). ``source_evidence()`` 를
    # 노출하는 provider 는 자동으로 포함된다(미노출 provider 는 종전과 byte 동일).
    extra_provider_evidence = _collect_provider_evidence((
        provider,
        rs_rating_provider,
        residual_momentum_provider,
        dynamic_momentum_provider,
        market_breadth_provider,
        sector_rs_provider,
    ))
    scan_run_evidence = ScanRunEvidence(
        scan_run_id=run_id,
        market=market,
        scan_profile=scan_profile or scan_mode.lower(),
        pit_cutoff=pit_cutoff,
        started_at=scan_started_at,
        completed_at=scan_completed_at,
        generator_revision=generator_revision,
        universe_count=len(raw),
        filtered_count=len(universe),
        scout_count=len(scout_symbols),
        candidate_count=len(ranked_for_write),  # writer가 quarantine/seed 반영 실제 count로 finalize
        providers=(provider_evidence, *extra_provider_evidence),
        rejects=tuple(reject_evidence),
    )
    candidate_evidence_by_symbol: dict[str, CandidateEvidence] = {}
    capabilities = getattr(provider, "capabilities", frozenset())
    for ranked_item in ranked_for_write:
        item_bar = ranked_item.scored.classified.scout.bar
        symbol = ranked_item.scored.classified.scout.symbol
        history = ranked_item.scored.classified.completed_daily_history
        chart_series = None
        chart_failure_reason: str | None = None
        if chart_series_store is not None and history:
            # DK-2 표시용 deep 재조회: funnel history(420일≈283봉)로 차트를 쓰면 분석 750봉
            # latest 가 얕아진다(실사고 — 10종목 중 8종목 회귀). provider 가 lookback override
            # 를 지원하면 깊게 다시 받고, 미지원(TypeError)/실패는 funnel history 폴백 —
            # 얕은 폴백이 깊은 latest 를 덮는 건 ChartSeriesStore.save 가드가 막는다.
            chart_bars = history
            if daily_history_provider is not None:
                try:
                    deep = daily_history_provider.get_daily_history(
                        symbol, trading_date, lookback_days=_CHART_HISTORY_LOOKBACK_DAYS
                    )
                except TypeError:
                    deep = None  # provider 가 lookback override 미지원(옵션 능력)
                except Exception as exc:  # per-symbol 실패 격리 — 스캔 중단 금지
                    deep = None
                    log.warning(
                        "chart_deep_history_failed",
                        extra={"symbol": symbol, "error_type": type(exc).__name__},
                    )
                if deep is not None and len(deep) > len(chart_bars):
                    chart_bars = deep
            # W3-T3: 결번 계량(관측 전용). 기대 거래일은 KR 캘린더가 소유하고, 다른 시장은 이
            # 경로에 캘린더가 없어 **미상**이다 — 그때 gap_count 는 None 으로 남고(0 이 아니다)
            # 소비자는 "결번 미상"을 그대로 읽는다(없는 사실을 0 으로 지어내지 않는다).
            chart_integrity = daily_series_integrity(
                [bar.date for bar in chart_bars],
                expected_sessions=(
                    expected_sessions_between(
                        chart_bars[0].date, chart_bars[-1].date, kr_is_open_day
                    )
                    if market == "KR" and chart_bars else None
                ),
            )
            try:
                chart_series = build_chart_series(
                    symbol=symbol,
                    market=market,
                    interval="1d",
                    adjusted=True,
                    timezone="Asia/Seoul" if market == "KR" else "UTC",
                    session="KRX_REGULAR" if market == "KR" else f"{market}_REGULAR",
                    source=f"{provider.name}_daily_history",
                    as_of=pit_cutoff,
                    gap_count=chart_integrity.gap_count,
                    bars=chart_bars,
                )
            except (ChartSeriesContractError, ValueError) as exc:
                # 차트는 표시용 부가 산출물이다. 한 종목의 손상 봉이 후보 원장 전체를 막으면
                # 후보·브리핑까지 연쇄 정지한다. 후보는 보존하고 chart_series 결손을 명시한다.
                chart_failure_reason = (
                    "CHART_OHLC_RANGE_IMPOSSIBLE"
                    if "OHLC range is impossible" in str(exc)
                    else "CHART_SERIES_INVALID"
                )
                log.warning(
                    "chart_series_rejected",
                    extra={
                        "symbol": symbol,
                        "reason_code": chart_failure_reason,
                        "error_type": type(exc).__name__,
                    },
                )
            if chart_series is not None:
                try:
                    chart_series_store.save(chart_series)
                except (OSError, TypeError, ValueError) as exc:
                    # 표시용 차트 저장 실패가 정본 candidate/briefing 발행을 막지 않게 격리한다.
                    # 참조할 수 없는 bar_set_id를 후보에 남기지 않고 결손 사유를 명시한다.
                    chart_failure_reason = "CHART_SERIES_PERSIST_FAILED"
                    chart_series = None
                    log.warning(
                        "chart_series_persist_failed",
                        extra={"symbol": symbol, "error_type": type(exc).__name__},
                    )
        votes = frozenset(ranked_item.engine_votes)
        if WATCHLIST_SEED_TAG in votes:
            origin = "WATCHLIST_SEED"
        elif REALTIME_SEED_TAG in votes:
            origin = "REALTIME_SEED"
        else:
            origin = "UNIVERSE_SCAN"
        missing: list[str] = []
        if "minute_bars" not in capabilities and intraday_provider is None:
            missing.append("minute_bars")
        if fundamentals_provider is None:
            missing.append("fundamentals")
        if disclosure_provider is None:
            missing.append("disclosures")
        failures = enrichment_failures.get(
            ranked_item.scored.classified.scout.symbol, ()
        )
        candidate_rejects: list[RejectEvidence] = []
        if chart_failure_reason is not None:
            missing.append("chart_series")
            candidate_rejects.append(RejectEvidence(
                stage="CHART_SERIES", reason_code=chart_failure_reason, count=1
            ))
        for enricher_name, reason_code in failures:
            capability = {
                "fundamentals": "fundamentals",
                "dart_disclosure": "disclosures",
                "intraday_signals": "minute_bars",
            }.get(enricher_name, f"enricher:{enricher_name}")
            missing.append(capability)
            candidate_rejects.append(RejectEvidence(
                stage=f"ENRICHER:{enricher_name}", reason_code=reason_code, count=1
            ))
        supply_snapshot = None
        peek_supply = getattr(supply_provider, "peek_investor_flows", None)
        cached_supply = peek_supply(symbol, trading_date) if callable(peek_supply) else None
        if cached_supply is not None:
            supply_rows, supply_source = cached_supply
            usable_rows = [
                row
                for row in supply_rows
                if isinstance(getattr(row, "date", None), str)
                and len(row.date) == 8
                and row.date.isdigit()
                and row.date <= trading_date.replace("-", "")
            ]
            if usable_rows:
                latest_supply = max(usable_rows, key=lambda row: row.date)
                foreign = (
                    float(latest_supply.foreign_net)
                    if math.isfinite(latest_supply.foreign_net)
                    else None
                )
                institution = (
                    float(latest_supply.inst_net)
                    if math.isfinite(latest_supply.inst_net)
                    else None
                )
                if foreign is not None or institution is not None:
                    source_unit = "KIS_TR_PBMN" if supply_source == "kis" else "KRW"
                    supply_revision = "candidate_supply_" + hashlib.sha256(
                        (
                            f"{symbol}|{latest_supply.date}|{supply_source}|"
                            f"{foreign}|{institution}|{source_unit}"
                        ).encode()
                    ).hexdigest()[:24]
                    supply_snapshot = SupplySnapshot(
                        data_date=(
                            f"{latest_supply.date[:4]}-{latest_supply.date[4:6]}-"
                            f"{latest_supply.date[6:8]}"
                        ),
                        observed_at=scan_completed_at,
                        source_unit=source_unit,
                        source_revision=supply_revision,
                        foreign_net_buy=foreign,
                        institution_net_buy=institution,
                    )
        candidate_evidence_by_symbol[symbol] = CandidateEvidence(
            candidate_id=f"{run_id}:{symbol}",
            scan_run_id=run_id,
            symbol=symbol,
            market=market,
            selection_rank=ranked_item.rank,
            display_rank=ranked_item.rank,  # writer가 실제 기록 순서로 finalize
            origin=origin,
            pit_cutoff=pit_cutoff,
            feature_revision=generator_revision,
            bar_revision=(
                chart_series.bar_set_id if chart_series is not None
                else f"{provider.name}:{item_bar.symbol}:{item_bar.trading_date}"
            ),
            supply_snapshot=(supply_snapshot.to_dict() if supply_snapshot is not None else None),
            missing_capabilities=tuple(dict.fromkeys(missing)),
            rejects=tuple(candidate_rejects),
        )

    write_result = write_candidate_file(
        ranked_for_write,
        trading_date,
        market,
        scan_mode,
        quality.to_data_quality(),  # winning-status 스탬프(단일-결함 입력에 legacy byte-identical)
        output_dir,
        top_n=top_n,
        expires_hours_from_open=expires_hours_from_open,
        run_id=run_id,
        scan_profile=scan_profile,
        market_regime=breadth_health,  # RG-M1: scan-time regime → file-level provenance cohort axis
        market_context=market_context_dict,  # flow/03: breadth superset (market_regime 병행 유지)
        news_digest=build_news_digest(theme_news, ranked_for_write),  # W2: 봇이 실참조한 뉴스 기록
        thesis_store=thesis_store,     # 1b-2: prior thesis(state/days/text)를 후보에 stamp(쓰기 후 W3 갱신)
        scan_run_evidence=scan_run_evidence,
        candidate_evidence_by_symbol=candidate_evidence_by_symbol,
    )
    path = write_result.path  # §5b-C: written_count는 ScanReport.candidate_count(파일 기록 수)에 사용

    # S4-6b (④-1): 파일에 기록된 상위 후보를 시나리오 큐에 적재(주문 0·R4 — 좌표는 진입 계획일 뿐).
    # opt-in(scenario_queue 주입 시에만)·now_iso 결정론 시각 필요(hidden-clock 금지). enqueue 가
    # C7/C8(data_quality)·쿨다운·중복을 자체 게이트한다. export 파일은 계속 산출(E5) — 이 enqueue 는
    # 별 축(트레이더 입력 경계를 파일→큐로 옮기는 producer). 미주입(테스트/기존 호출부)이면 byte-identical.
    if scenario_queue is not None and now_iso is not None:
        _enqueue_written_scenarios(
            scenario_queue,
            write_result.items,
            quality.to_data_quality(),
            scan_profile=scan_profile,
            trading_date=trading_date,
            now_iso=now_iso,
            market=market,
            scan_mode=scan_mode,
            file_expires_at=write_result.expires_at,
            risk_budget_krw=risk_budget_krw,
            account_equity=account_equity,
            update_only=enqueue_update_only,
            # W6-S4: candidate 파일 dir(observe/candidates) 의 부모 = env-오버라이드된 observe 루트.
            # 전환 요약 durable write 대상(fail-soft·enqueue 경로에서만 = 실 트레이드 스캔).
            observe_dir=output_dir.parent,
        )

    # §5b-C2 (F 등록부 항목 '5'): reject_tracker 캡처 — write 후 실제 written set 기준(now_iso 주입 시에만,
    # 결정론 시각). accepted_count = 파일에 실제 기록된 수(quarantine∧backfill 반영), RANK_QUOTA reject =
    # 모든 gate 통과했으나 written set에 없는 ranked 후보(위치 무관). write는 ranked를 변형하지 않으므로
    # 이 이동은 reject 산출을 실제 결과와 정합화할 뿐 다른 부작용이 없다.
    if now_iso is not None:
        # S2-c 측정 무결: reject baseline·RANK_QUOTA 는 universe-only written set 기준(seed-origin 제외).
        # universe 가 ranked_for_write 앞에 있어 writer 의 universe 선택은 seed 유무와 무관하게 동일 →
        # ``written_symbols & universe`` = seed 없을 때와 byte-identical(코호트 오염 0). seed 없으면
        # 전량 universe 라 종전과 동일.
        written_symbols = frozenset(
            s for s in write_result.written_symbols if s in universe
        )
        baseline = UniverseBaseline(
            universe_size=len(raw),
            accepted_count=len(written_symbols),
            rejected_count=len(raw) - len(written_symbols),
        )
        reject_records = _collect_reject_records(
            raw=raw,
            universe=universe,
            quality=quality,
            clean=clean,
            scout_symbols=scout_symbols,
            status_blocked=status_blocked,
            ranked=ranked,
            written_symbols=written_symbols,
            market=market,
            scan_mode=scan_mode,
            scan_profile=scan_profile,
            scan_id=run_id,
            now_iso=now_iso,
            baseline=baseline,
        )
        if reject_sink is not None:
            for rec in reject_records:
                reject_sink(rec)

    # W3: update the durable watchlist thesis layer FROM the just-written candidate file (the SSOT),
    # strictly AFTER emission. Opt-in (thesis_store=None → skip). Fail-soft + trade-inert (원칙 G):
    # never touches ranking/emission and never aborts candidate production.
    if thesis_store is not None:
        _update_thesis_tracking(thesis_store, path, run_id=run_id)

    # S2 (D2): update the durable watchlist CURATION SSOT from the just-written candidate file.
    # Gate = store-injection (opt-in). The MEASUREMENT scan (WATCH_UNIVERSE small-caps, Q6) is
    # skipped STRUCTURALLY for registration/removal: run_measurement_scan_once never threads a
    # watchlist_store, so store is None there (prevents small-cap measurement candidates from
    # auto-registering into the trading watchlist). (⚠️S2-c: the earlier ``and universe_params is
    # None`` guard would leave curation DORMANT in production — execute_live_scan passes non-None
    # universe_params via P3-4 env tuning [_load_universe_params]; the store-injection gate is the
    # correct production discriminator and decouples curation from threshold tuning.) Fail-soft +
    # trade-inert: writes a scanner-private curation store only.
    if watchlist_store is not None:
        _update_watchlist_curation(
            watchlist_store, path, policy=watchlist_policy, run_id=run_id,
            bars=raw,  # universe bulk 스냅샷 — 워치 EOD 마크·capture_price 폴백(추가 콜 0)
            observe_dir=output_dir.parent,  # intake_summary(line 668) 동형 — 테스트 tmp 격리
        )
    elif watch_marks_store is not None:
        # SH-8.6: MEASUREMENT 슬롯(16:10-23:59 KST)이 그날의 완료봉을 최초로 잡는 경로다(정규 거래
        # 스캔은 15:20 창 마감이라 당일 종가가 아직 미완료봉). 등록/제거(위 분기)는 여전히 스킵하되
        # (코호트 오염 방지 — 위 주석), 이미 등록된 워치 심볼의 EOD 마크만 read-only 로 최신화한다.
        _refresh_watch_marks(
            watch_marks_store, raw, trading_date=trading_date, observe_dir=output_dir.parent,
            run_id=run_id,
        )

    report = ScanReport(
        path=path,
        market=market,
        scan_mode=scan_mode,
        trading_date=trading_date,
        run_id=run_id,
        data_quality=quality.status,
        universe_count=len(raw),
        filtered_count=len(universe),
        clean_count=len(clean),
        scout_count=len(scout_symbols),  # scout 점수 통과 수(status 필터 前 — 순수 scout 성능)
        candidate_count=write_result.written_count,  # §5b-C: 파일에 실제 기록된 수(quarantine 반영)
        reject_count=len(reject_records),
    )
    log.info(
        "scan_complete",
        extra={
            "run_id": run_id,
            "market": market,
            "scan_mode": scan_mode,
            "data_quality": quality.status,
            "universe": report.universe_count,
            "filtered": report.filtered_count,
            "scouts": report.scout_count,
            "candidates": report.candidate_count,
            "rejects": report.reject_count,
            "breadth_health": breadth_health,  # scan-level regime context (not a per-candidate tag)
            # W3-4: 접근 성격 fact 별 라이브 발화율(non-None 비율) — W3 검수의 "그룹A 조건부 필드
            # 라이브 발화율 미확인" 잔여를 평일 shadow 에서 자동 계측(파일 기록 후보 기준).
            "approach_facts_coverage": _approach_facts_coverage(write_result.items),
            # A-2(2026-07-17): 상위 N 시나리오의 basis 분포(setup별/generic 점유율). _build_generic_plan
            # basis="structure_generic" 정직 표기는 있으나 "대부분 generic" 주석은 미검증 자인이었다 —
            # 이 카운터가 평일 shadow 에서 generic 실점유율을 계측(축소는 미실행·측정 후 판단·plan A-2 후속).
            "scenario_basis_distribution": _scenario_basis_distribution(write_result.items),
        },
    )
    return report


# A-2 계측: 상위 N 후보의 시나리오 basis(진입 산식 근거) 점유율. structure_generic vs setup(3 archetype)
# vs none(좌표 미산출). generic 점유율이 headline — "대부분 generic" 자인을 실측으로 확정/반증한다.
_SETUP_BASES: frozenset[str] = SCENARIO_BASES - {"structure_generic"}


def _scenario_basis_distribution(items: Sequence[CandidateItem]) -> dict[str, float | int]:
    """A-2 카운터: 파일에 기록된 후보의 scenario_basis 점유율(관측 전용·trade-inert).

    분모 ``n`` = 기록 후보 수(0 이면 비율 0.0). ``generic`` = structure_generic(셋업-독립 지지-눌림) 비율,
    ``setup`` = 3 archetype(breakout_level/pullback_zone/vwap_reclaim) 합산 비율, ``none`` = basis 미산출
    (좌표 부재) 비율. ``generic_count`` = 절대 수(점유율 축소 판단 입력). SCENARIO_BASES SSOT 파생(드리프트 0)."""
    n = len(items)
    if n == 0:
        return {"n": 0, "generic": 0.0, "setup": 0.0, "none": 0.0, "generic_count": 0}
    generic = sum(1 for it in items if it.scenario_basis == "structure_generic")
    setup = sum(1 for it in items if it.scenario_basis in _SETUP_BASES)
    none_ = sum(1 for it in items if it.scenario_basis is None)
    return {
        "n": n,
        "generic": round(generic / n, 3),
        "setup": round(setup / n, 3),
        "none": round(none_ / n, 3),
        "generic_count": generic,
    }


def _approach_facts_coverage(items: Sequence[CandidateItem]) -> dict[str, float | int]:
    """W3-4 커버리지 카운터: 파일에 기록된 후보 중 각 접근 성격 fact 의 non-None 비율(관측 전용).

    분모 ``n`` = 기록 후보 수(0 이면 비율 0.0). buy_strength_pct 는 INTRADAY 프로파일 + top-N 게이팅이라
    낮은 발화율이 정상(honest) — 이 카운터가 평일 shadow 에서 실제 발화율을 드러낸다."""
    n = len(items)
    if n == 0:
        return {"n": 0, "rvol": 0.0, "buy_strength_pct": 0.0, "nearest_level_dist_atr": 0.0}
    keys = ("rvol", "buy_strength_pct", "nearest_level_dist_atr")
    cov: dict[str, float | int] = {"n": n}
    for k in keys:
        hits = sum(1 for it in items if getattr(it.approach_facts, k) is not None)
        cov[k] = round(hits / n, 3)
    return cov


def _enqueue_written_scenarios(
    store: ScenarioQueueStore,
    items: Sequence[CandidateItem],
    data_quality: DataQuality,
    *,
    scan_profile: str | None,
    trading_date: str | None,
    now_iso: str,
    market: str,
    scan_mode: str,
    file_expires_at: str,
    observe_dir: Path | None = None,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
    update_only: bool = False,
) -> None:
    """S4-6b (④-1): 파일에 기록된 후보를 시나리오 큐에 적재(주문 0·R4). fail-soft·trade-inert.

    ``candidate_to_scenario`` 변환 실패 후보는 이미 생략됨(honest-skip). enqueue 는 C7/C8·쿨다운·
    중복을 자체 게이트한다. now_iso 파싱 실패 = 적재 생략(결정론 시각 필수). 큐 파일 전체 corrupt =
    fail-loud(:class:`ScenarioStoreError`) 이나 스캔 export 를 abort 하지 않고 로그 후 중단.

    S4-6c1: 각 후보에 파일 루트 ``file_expires_at`` 를 per-item stamp 한 뒤 변환한다 — candidate_view
    (opaque 임베드)가 트레이더 루프의 per-tick 만료 드롭 좌표를 실어 나른다(구 loader C1 승계·게이트
    충실도 100%)."""
    now = _parse_iso(now_iso)
    if now is None:
        log.warning("scenario_enqueue_bad_now_iso", extra={"now_iso": now_iso})
        return
    stamped = [replace(it, expires_at=file_expires_at) for it in items]
    scenarios = scenarios_from_candidates(
        stamped, scan_profile=scan_profile, trading_date=trading_date,
        risk_budget_krw=risk_budget_krw, account_equity=account_equity,
        observe_dir=observe_dir,  # W6-S4: 주입 시 전환 요약 durable write(fail-soft·surface 퍼널)
    )
    enqueued = 0
    reconciled = 0
    # STR-13: 갱신 전용 슬롯이면 **enqueue 前** 활성 키를 찍어둔다. 판정을 루프 안에서 하면
    # 같은 파일의 앞 레코드가 방금 만든 키가 "이미 활성"으로 읽혀 신규가 새어 들어간다.
    active_keys = frozenset(store.state_map().keys()) if update_only else frozenset()
    skipped_new = 0
    # 새 가설을 먼저 내구화하고 구 가설을 뒤에서 정리한다. 아직 단일 파일 트랜잭션 API는 아니지만,
    # 중간 장애 때 "구 가설 제거 후 신규 0건"이라는 무시나리오 창 대신 잠시 과포함되는 안전한
    # 방향으로 실패한다. reloader는 최신 PIT revision을 선택하므로 정상 소비는 신규를 우선한다.
    for rec in scenarios:
        if update_only and (rec.symbol, rec.playbook) not in active_keys:
            skipped_new += 1
            continue
        try:
            if store.enqueue(rec, data_quality=data_quality, now=now) is not None:
                enqueued += 1
        except ScenarioStoreError:
            log.warning("scenario_enqueue_store_corrupt", exc_info=True)
            break
    try:
        # Exhaustive latest match sets retire rejected/disappeared pre-entry hypotheses.
        # This also sweeps true TTL expiry even when ``scenarios`` is empty.
        # STR-13: 갱신 전용 슬롯의 후보 파일은 그날 가설의 **전수 재진술이 아니다**(장중 스캔은
        # 07:00 과 다른 유니버스·필터를 통과한 집합이다). 그것을 권위로 읽으면 07:00 에 적재된
        # 키가 장중 파일에서 빠졌다는 이유만으로 큐에서 사라진다 — 갱신 슬롯이 큐를 깎는다.
        # 제거 축만 끄고 TTL 만료 정리는 그대로 돈다.
        reconciled = store.reconcile_candidate_hypotheses(
            stamped, data_quality=data_quality, now=now,
            retire_unsupported=not update_only,
        )
    except ScenarioStoreError:
        log.warning("scenario_reconcile_store_corrupt", exc_info=True)
    log.info(
        "scenario_queue_enqueued",
        extra={
            "enqueued": enqueued,
            "reconciled": reconciled,
            "converted": len(scenarios),
            "written": len(items),
            "market": market,
            "scan_mode": scan_mode,
            "update_only": update_only,
            "skipped_new": skipped_new,
        },
    )


def _update_thesis_tracking(store: WatchlistStore, candidate_path: Path, *, run_id: str) -> None:
    """Derive the durable watchlist thesis map FROM the just-written candidate file, fail-soft (W3).

    The candidate file is the SSOT and is already persisted before this runs, so thesis is a PURE
    DERIVATIVE: we re-read the file (giving the authoritative ``created_at_utc`` look-ahead anchor),
    merge it into the scanner-private thesis store via the W2 state machine, and save. A failure here
    is swallowed (logged) — exactly like ``market_breadth`` — so a corrupt/locked thesis store can
    never abort candidate production. Crash-window self-heal: the next scan re-derives from its file.

    Trade-inert (원칙 G): this reads the candidate file and writes a scanner-private store; it touches
    neither ranking nor emission. The trader never reads this store (process boundary, scanner-private).
    """
    try:
        raw = read_json_or_none(candidate_path)
        if raw is None:
            return
        candidate_file = parse_candidate_file(raw)
        updated = update_thesis_tracking(
            store.load(),
            candidate_file.candidates,
            trading_date=candidate_file.trading_date,
            observed_at_utc=candidate_file.created_at_utc,
            scan_mode=candidate_file.scan_mode,
            # finer ScanProfile id keeps same-day NXT vs regular scans from overwriting each other's
            # score point (both fold to scan_mode="CLOSE"/"PREMARKET"); "" for files without a profile.
            scan_profile=candidate_file.scan_profile or "",
        )
        store.save(updated)
    except Exception as exc:  # thesis is a derived measurement layer — never abort candidate production
        log.warning(
            "thesis_tracking_failed",
            extra={"run_id": run_id, "error_type": type(exc).__name__, "error": str(exc)},
        )


def _update_watchlist_curation(
    store: WatchlistCurationStore,
    candidate_path: Path,
    *,
    policy: WatchlistPolicy | None,
    run_id: str,
    bars: dict[str, BarData] | None = None,
    observe_dir: Path | None = None,
) -> None:
    """워치리스트 큐레이션 SSOT(D2)를 방금 쓴 candidate 파일에서 갱신, fail-soft (S2).

    ``bars`` = 이번 스캔의 universe bulk 스냅샷(symbol→BarData·이미 fetch 완료 — 추가 API 콜 0).
    주입되면 ①등록 capture_price 폴백 채움 ②active 워치 심볼 전체의 EOD 종가 마크를
    ``watch_marks_path()`` 에 영속(surface_export 가 current_price 폴백으로 조인 — 워치 전용
    심볼도 시세·등락률 표시. 라이브 마크 아님 = price_basis "eod_close" 로 정직 표기).

    candidate 파일이 SSOT이고 이미 영속됐으므로 큐레이션은 PURE 파생: 파일을 재독 → 등록 자격
    후보를 add(active면 last_seen touch) → active 레코드 중 block-risk/stale을 remove → retention
    경과분 prune → save. 실패는 삼킨다(logged — ``_update_thesis_tracking`` 과 동형) → 손상/락된
    스토어가 후보 산출을 절대 못 막는다(fail-soft).

    trade-inert (원칙 G): 랭킹/emission 무접촉. 워치리스트는 감시 대상 확대만 담당하며, 이 훅은
    스캐너-사설 큐레이션 스토어만 쓴다(트레이더는 이 파일을 읽지 않음).
    """
    try:
        raw = read_json_or_none(candidate_path)
        if raw is None:
            return
        candidate_file = parse_candidate_file(raw)
        pol = policy or WatchlistPolicy()
        trading_date = candidate_file.trading_date
        base_date = date.fromisoformat(trading_date)
        # 큐레이션 load→변형→save 전체 사이클을 락으로 직렬화 — watchlist-intake 스레드(수동 /watch
        # 마커 집행)와의 lost-update 방지(stockbot/scenario/watchlist.py CURATION_WRITE_LOCK 참조).
        with CURATION_WRITE_LOCK:
            records = store.load()
            # 오늘 후보의 심볼→후보 뷰(block-risk 판정 + 자동 등록 자격 평가).
            today = {c.symbol: c for c in candidate_file.candidates}

            # 1) 자동 등록: 자격 후보를 add(active면 last_seen 갱신 = 자격 재확인 touch).
            #    capture_price 폴백: 후보 스탬프가 없으면 오늘 universe bulk 종가(bars)로 채움
            #    (등록시점 관측가 = 그날 완료 종가 — 날조 아님·같은 스캔 산출). scan_strategy 도 스탬프.
            for cand in candidate_file.candidates:
                reason = evaluate_auto_registration(cand, pol)
                if reason is not None:
                    cap = getattr(cand, "capture_price", None)
                    if cap is None and bars is not None:
                        bar = bars.get(cand.symbol)
                        cap = bar.close if bar is not None else None
                    candidate_evidence = getattr(cand, "candidate_evidence", None)
                    registration_provenance = (
                        WatchlistRegistrationProvenance(
                            source_context="AUTO_SCAN",
                            symbol=candidate_evidence.symbol,
                            market=candidate_evidence.market,
                            candidate_id=candidate_evidence.candidate_id,
                            scan_run_id=candidate_evidence.scan_run_id,
                            bar_revision=candidate_evidence.bar_revision,
                            feature_revision=candidate_evidence.feature_revision,
                        )
                        if candidate_evidence is not None else None
                    )
                    records = add_registration(
                        records, cand.symbol, "auto", reason, on_date=trading_date,
                        capture_price=cap,
                        scan_strategy=getattr(cand, "scan_strategy", None),
                        action_state=auto_action_state_for_reason(reason),
                        registration_provenance=registration_provenance,
                    )

            # 2) 제거: block-risk(source 무관 즉시) / stale(자동만). stale_days = 오늘 - last_seen.
            for sym, rec in list(records.items()):
                if not rec.active:
                    continue
                cand = today.get(sym)
                fired_tags = (
                    sorted(frozenset(cand.engine_votes) & pol.block_risk_tags) if cand else []
                )
                stale_days = (base_date - date.fromisoformat(rec.last_seen)).days
                reason = evaluate_removal(
                    rec,
                    block_risk_fired=bool(fired_tags),
                    calendar_stale_days=stale_days,
                    block_risk_reason=",".join(fired_tags),
                    policy=pol,
                )
                if reason is not None:
                    records = remove_registration(records, sym, reason, on_date=trading_date)

            # 3) retention 경과한 removed 레코드 prune.
            records = prune(records, pol.retention_days, on_date=trading_date)
            store.save(records)

        # 4) 워치 심볼 EOD 종가 마크 영속(락 밖·read-only 파생) — universe bulk(bars)에서 조인.
        #    추가 API 콜 0: bars 는 이번 스캔이 이미 fetch 한 스냅샷. active 심볼만·bulk 에 없는
        #    심볼(정지·상폐 등)은 정직 생략(날조 금지). surface_export 가 current_price 폴백 소비.
        if bars is not None:
            _write_watch_marks(records, bars, trading_date=trading_date, observe_dir=observe_dir)
    except Exception as exc:  # curation is a derived layer — never abort candidate production
        log.warning(
            "watchlist_curation_failed",
            extra={"run_id": run_id, "error_type": type(exc).__name__, "error": str(exc)},
        )


def _compute_eod_marks(
    records: dict[str, WatchlistRecord], bars: dict[str, BarData]
) -> dict[str, dict[str, Any]]:
    """활성 워치 심볼 x universe bulk(bars) 조인 → {symbol: {close, trading_date}}. bulk 에 없는
    심볼(정지·상폐 등)은 정직 생략(날조 금지). ``_update_watchlist_curation``·``_refresh_watch_marks``
    공유(SSOT — 이원화 금지)."""
    return {
        sym: {"close": bar.close, "trading_date": bar.trading_date}
        for sym, rec in records.items()
        if rec.active and (bar := bars.get(sym)) is not None
        and isinstance(bar.close, (int, float)) and math.isfinite(bar.close) and bar.close > 0
    }


def _write_watch_marks(
    records: dict[str, WatchlistRecord],
    bars: dict[str, BarData],
    *,
    trading_date: str,
    observe_dir: Path | None,
) -> None:
    """``watch_marks_path`` 에 {schema_version, generated_at_utc, trading_date, marks} 영속(atomic
    overwrite). raise 하지 않음 — 호출자(둘 다 fail-soft try 블록 안)가 감싼다."""
    eod_marks = _compute_eod_marks(records, bars)
    write_json(
        watch_marks_path(observe_dir),  # None = 전역 기본·테스트는 tmp 주입(intake_summary 동형)
        {
            "schema_version": "watch_marks.v1",
            "generated_at_utc": utc_now_iso(),
            "trading_date": trading_date,
            "marks": eod_marks,
        },
    )


def _refresh_watch_marks(
    watchlist_store: WatchlistCurationStore,
    bars: dict[str, BarData],
    *,
    trading_date: str,
    observe_dir: Path | None,
    run_id: str,
) -> None:
    """워치 EOD 종가 마크만 갱신 — 큐레이션(등록/제거) 무접촉(SH-8.6·측정 스캔 전용 경로).

    ``watchlist_store`` 는 read-only(``store.load()`` 만 — 등록/제거는 정규 거래 스캔의
    ``_update_watchlist_curation`` 에서만 일어난다). 측정 스캔(MEASUREMENT 슬롯, 평일 16:10-23:59
    KST)이 그날의 완료봉을 최초로 잡는 경로다: 정규 거래 스캔(premarket/intraday)은 마지막 창이
    15:20 마감이라 당일 종가가 아직 미완료봉이고, 측정 스캔의 ``watchlist_store`` 는 코호트 오염
    방지(Q6 — WATCH_UNIVERSE 소형주가 거래 큐레이션에 자동등록되는 것 차단)를 위해 구조적으로
    미주입이었다 — 이 함수는 등록/제거는 건드리지 않고 마크만 최신화해 "장 마감 후 워치리스트가
    당일 종가를 보여야 한다"를 만족시킨다. ``bars`` 의 ``trading_date`` 정확성은 provider 층
    (``KrxBarProvider`` → ``trade.shared.market_session.latest_completed_session``)이 이미 보장하므로
    여기서 날짜 판정을 재구현하지 않는다(이원화 금지) — 실패는 삼킨다(``_update_watchlist_curation``
    과 동형 fail-soft: 마크 갱신 실패가 측정 스캔 산출을 절대 막지 않음).
    """
    try:
        records = watchlist_store.load()
        _write_watch_marks(records, bars, trading_date=trading_date, observe_dir=observe_dir)
    except Exception as exc:  # marks refresh is a derived layer — never abort scan production
        log.warning(
            "watch_marks_refresh_failed",
            extra={"run_id": run_id, "error_type": type(exc).__name__, "error": str(exc)},
        )


class _ScanNewsCache:
    """Scan-scoped memoization of ``NewsVelocityProvider.get_articles`` (A1). theme keyword collection
    and velocity enrichment both read one symbol's news → cache dedups the Naver fetch (no double call).
    Implements the ``NewsVelocityProvider`` protocol (get_articles). Short-lived (one run_scan)."""

    def __init__(self, provider: NewsVelocityProvider) -> None:
        self._provider = provider
        self._cache: dict[str, Sequence[NewsArticleRow]] = {}

    def get_articles(self, symbol: str) -> Sequence[NewsArticleRow]:
        if symbol not in self._cache:
            self._cache[symbol] = self._provider.get_articles(symbol)
        return self._cache[symbol]

    def cached_articles(self, symbol: str) -> Sequence[NewsArticleRow]:
        """W2: 이 스캔이 **이미 fetch 한** 기사만(없으면 [] — 추가 API 콜 0). news_digest 전용:
        digest 는 "봇이 실제 참조한 것"의 기록이라 새로 가져오면 그 자체가 red line 위반이다."""
        return self._cache.get(symbol, ())


_NEWS_DIGEST_TOP_N = 20
_NEWS_DIGEST_TAG_PREFIXES = ("NEWS_", "CATALYST_", "THEME_")


def _clean_news_title(raw: str) -> str:
    """NAVER 검색 응답의 하이라이트 마크업(<b></b>)·HTML 엔티티(&quot; 등) 제거 — 실데이터 실측
    (2026-07-18 첫 digest 에 태그가 그대로 실림). 표시·영속 양쪽에서 깨끗한 평문 제목만."""
    import html as _html
    import re as _re

    return _html.unescape(_re.sub(r"</?b>", "", raw)).strip()


def build_news_digest(
    news_cache: _ScanNewsCache | None,
    ranked: Sequence[Any],
    *,
    top_n: int = _NEWS_DIGEST_TOP_N,
) -> list[dict[str, Any]] | None:
    """W2: 이 스캔이 **실제 참조한** 뉴스의 기록 — 대시보드 "주요 뉴스"의 유일 원천.

    후보 votes 에 뉴스/촉매/테마 태그가 붙은 심볼 한정, 캐시된(=이미 fetch 한) 기사 중 **최신 1건**
    의 제목·시각을 후보 rank 순으로 상위 N 까지. 추가 API 콜 0(``cached_articles`` — fetch 금지).
    provider 미배선(None)·참조 0건 → None(honest 부재 — 구파일/무키 스캔과 byte-identity).
    제목은 표시용 200자 클램프(스냅샷 비대 방지). 판정 태그를 동봉해 "왜 이 기사가 여기 있나"
    (봇의 분류 결과)를 표면이 그대로 보여줄 수 있게 한다 — 표면 재해석 금지.
    """
    if news_cache is None:
        return None
    out: list[dict[str, Any]] = []
    for c in ranked:
        votes = tuple(getattr(c, "engine_votes", ()) or ())
        tags = [v for v in votes if isinstance(v, str) and v.startswith(_NEWS_DIGEST_TAG_PREFIXES)]
        if not tags:
            continue
        # 심볼 = RankedCandidate 체인(writer 관례: ranked.scored.classified.scout.bar.symbol).
        # 직접 .symbol 속성(테스트 스텁/향후 평탄화) 폴백 — 어느 쪽도 없으면 행 skip(fail-soft).
        symbol = getattr(c, "symbol", None)
        if symbol is None:
            try:
                symbol = c.scored.classified.scout.bar.symbol
            except AttributeError:
                continue
        articles = news_cache.cached_articles(symbol)
        if not articles:
            continue
        latest = max(articles, key=lambda a: a.pub_date)
        title = _clean_news_title(latest.title or "")
        if not title:
            continue
        out.append(
            {
                "symbol": symbol,
                "rank": getattr(c, "rank", None),
                "title": title[:200],
                "published_at": latest.pub_date.isoformat(),
                "tags": tags[:6],
                # 클릭 이동(owner 2026-07-19 "제목만 띡 = 알 수 없다") — 봇이 참조한 원문 URL 그대로.
                "url": latest.url or None,
            }
        )
        if len(out) >= top_n:
            break
    return out or None


def _theme_vote(tags: list[str]) -> SpecialistVote:
    """theme 멤버십 cohort 태그(THEME_CLUSTER_MEMBER[/THEME_LEADER_CANDIDATE])를 싣는 specialist vote(A1).

    family_scores/raw_factors/key_levels 전부 비움 → 랭킹·factor snapshot 무영향(측정 층화용 engine_votes
    태그일 뿐·``_watchlist_seed_vote`` 동형). ⚠️테마 태그는 day-cluster 상관이 강해 forward 측정은 반드시
    day-stratified(CMH)로(signal_unit_registry theme 패밀리 규율·A1-5).
    """
    return SpecialistVote(
        engine_name="theme_cluster",
        family_scores={},
        votes=list(tags),
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={},
    )


def _tag_theme_membership(
    scored: list[ScoredCandidate],
    scored_seed: list[ScoredCandidate],
    symbol_keywords: dict[str, set[str]],
    turnover_by_symbol: dict[str, float | None],
) -> None:
    """cross-symbol 뉴스 테마 클러스터 → per-candidate THEME_* cohort 태그 in-place 부착(A1). fail-soft.

    클러스터(size>=THEME_MIN_CLUSTER_SIZE)의 멤버에 THEME_CLUSTER_MEMBER, 리더(클러스터 내 turnover rank
    <=2 OR RS_LEADER)에 THEME_LEADER_CANDIDATE. universe·seed 후보 양쪽에 부착(측정축·trade-inert — 랭킹
    점수/정렬/진입 게이트 무영향). 뉴스 없음/클러스터 0/예외 = 태그 0(스캔 무중단·byte-identical).
    """
    if not symbol_keywords:
        return
    try:
        clusters = detect_theme_clusters(
            symbol_keywords, ThemeClusterParams(min_symbols=THEME_MIN_CLUSTER_SIZE)
        )
        if not clusters:
            return
        candidates = [*scored, *scored_seed]
        rs_leaders = {
            c.classified.scout.symbol
            for c in candidates
            if any(TAG_RS_LEADER in v.votes for v in c.specialist_votes)
        }
        memberships = assign_theme_membership(clusters, turnover_by_symbol, rs_leaders)
        for cand in candidates:
            membership = memberships.get(cand.classified.scout.symbol)
            if membership is None:
                continue
            tags = [THEME_CLUSTER_MEMBER]
            if membership.is_leader:
                tags.append(THEME_LEADER_CANDIDATE)
            cand.specialist_votes.append(_theme_vote(tags))
    except Exception as exc:  # 테마는 파생 측정층 — 후보 산출을 절대 막지 않는다(fail-soft)
        log.warning(
            "theme_membership_failed",
            extra={"error_type": type(exc).__name__, "error": str(exc)},
        )


def _watchlist_seed_vote() -> SpecialistVote:
    """seed-origin 후보에 WATCHLIST_SEED provenance 태그를 싣는 specialist vote(S2-c).

    family_scores/raw_factors/key_levels 전부 비움 → 랭킹·factor snapshot 무영향(측정 층화/제외용
    engine_votes 태그일 뿐). candidate_ranker 가 votes 합집합을 engine_votes 로 흘려 candidate 아이템에
    각인한다(candidate_schema 신필드 없이 기존 채널 재사용).
    """
    return SpecialistVote(
        engine_name="watchlist_seed",
        family_scores={},
        votes=[WATCHLIST_SEED_TAG],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={},
    )


def _realtime_seed_vote() -> SpecialistVote:
    """실시간 순위 seed 후보에 REALTIME_SEED provenance 태그를 싣는 specialist vote(SH-8.12 그룹 B).

    ``_watchlist_seed_vote`` 동형(family_scores/raw_factors/key_levels 비움 → 랭킹·factor snapshot
    무영향). 별도 태그인 이유 = 두 seed 의 계보가 다르고, 측정 소비자가 "오늘 등락률로 선택된 표본"
    (selection bias 축)을 따로 식별할 수 있어야 하기 때문이다(tag_verdict 가 forward 모집단에서 제외).
    """
    return SpecialistVote(
        engine_name="realtime_rank_seed",
        family_scores={},
        votes=[REALTIME_SEED_TAG],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={},
    )


def _realtime_rank_observed_vote() -> SpecialistVote:
    """정상 scout 후보가 실시간 순위에도 포착됐다는 계보만 부착(선정점수/seed semantics 무관)."""
    return SpecialistVote(
        engine_name="realtime_rank_observed",
        family_scores={},
        votes=[REALTIME_RANK_OBSERVED_TAG],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={},
    )


def _prepare_seed_scouts(
    store: WatchlistCurationStore | None,
    *,
    raw: dict[str, BarData],
    universe: dict[str, BarData],
    trading_date: str,
    provider_name: str,
    expected_bar_date: str | None,
    status_provider: StockStatusProvider | None,
    realtime_symbols: frozenset[str] = frozenset(),
    existing_scout_symbols: frozenset[str] = frozenset(),
) -> tuple[list[ScoutResult], frozenset[str], frozenset[str]]:
    """universe 탈락분 중 **감시할 이유가 있는 심볼**을 seed scout 로 준비(S2-c·통점 b).

    두 seed 소스가 같은 파이프라인을 공유한다(이원화 0):

    - ``store``(워치리스트 큐레이션 active 심볼) — S2-c·통점 b
    - ``realtime_symbols``(KIS 실시간 순위 TR 상위 30 = "지금 터지고 있는 종목", SH-8.12 그룹 B)

    반환 ``(seed_scouts, watchlist_seed_symbols, realtime_seed_symbols)`` — provenance 태그가 소스마다
    달라야 하므로(WATCHLIST_SEED vs REALTIME_SEED) 집합을 **분리해서** 돌려준다. 두 소스에 동시에
    걸린 심볼은 양쪽 집합에 모두 들어가고 태그도 둘 다 붙는다(사실 그대로 — 어느 하나를 지우면
    계보가 거짓이 된다).

    파이프라인: seed 후보 심볼 → 정상 scout 이미 통과분 제외 → raw 스냅샷 조인(부재 = honest-skip
    로그) → quality gate(corrupt/stale 손상 데이터로 시나리오 산출 금지) → scout 스코어링
    (**임계 없음** min_rvol=0/min_score=0 — 오늘 hotness 무관 감시가 목적이므로 점수만 산출하고
    게이트하지 않음) → 거래불가 HARD 제외(거래정지/관리·universe 동형).

    ⚠️ **측정 무결(불변식)**: universe(측정 모집단)는 전혀 건드리지 않는다 — seed 는 별도 리스트로만
    흐른다. 특히 실시간 순위 seed 는 **오늘의 등락률/거래량으로 선택된 표본**이라 universe/breadth
    모집단에 섞이면 selection bias 로 시장 통계가 조용히 거짓이 된다(삭제된 ``kis_ranking`` 모듈
    docstring · ``TestBreadthReplacementIsUnsafe`` — STR-25 1-D2, git 이력). 호출부가 fail-soft 로 감싼다.
    """
    watchlist_wanted: frozenset[str] = frozenset()
    if store is not None:
        # 같은 store 인스턴스에서 로드(러너가 주입·파일 이중 읽기 최소화).
        #
        # ``active_symbols`` 가 아니라 ``seed_eligible_symbols`` 를 쓴다(owner 2026-09-04
        # "매매 주문이 관심종목 노이즈에서 발생 안 하게끔 근본 철저하게 분리"). 관심종목 원장에는
        # **선별 등록**(screener·maturation·deep_entry·수동·시나리오 미체결)과 **일괄 등록**(그날
        # 스캔 전량을 담아 둔 관측 풀)이 섞여 있고, seed 는 "노리는 종목을 universe 탈락에서 구제"하는
        # 장치다. 일괄 등록분까지 seed 로 올리면 등록 정책이 곧 매매 정책이 되고, 후보→등록→seed→후보
        # 피드백까지 생긴다. 관측 용도(시세 폴·외부 컨텍스트·화면)는 여전히 active 전체를 본다.
        watchlist_wanted = frozenset(store.seed_eligible_symbols(store.load()))
    seed_extra: dict[str, BarData] = {}
    for sym in sorted(watchlist_wanted | realtime_symbols):
        if sym in existing_scout_symbols:
            continue  # 이미 정상 scout 통과(중복 처리·seed 계보 참칭 방지)
        # 워치리스트 seed는 기존 계약대로 universe 필터 탈락분만 구제한다. 실시간 순위 seed는
        # 완료봉 universe를 통과했더라도 scout 임계에서 탈락한 장중 hot symbol을 구제해야 한다.
        needs_watchlist_seed = sym in watchlist_wanted and sym not in universe
        needs_realtime_seed = sym in realtime_symbols
        if not (needs_watchlist_seed or needs_realtime_seed):
            continue
        bar = raw.get(sym)
        if bar is None:
            # honest-skip: raw 스냅샷에 없음(상장폐지·데이터 결손·정지·순위 TR 에만 있는 신규상장)
            # → BarData 합성 불가. 어느 층이 왜 떨궜는지 로그로 남긴다(조용한 drop 금지).
            log.info(
                "seed_skipped_absent_from_raw",
                extra={"symbol": sym, "watchlist": sym in watchlist_wanted,
                       "realtime": sym in realtime_symbols},
            )
            continue
        seed_extra[sym] = bar
    if not seed_extra:
        return [], frozenset(), frozenset()
    seed_quality = check_quality(
        seed_extra, trading_date, provider=provider_name, expected_bar_date=expected_bar_date,
    )
    seed_dirty = set(seed_quality.dirty_symbols)
    seed_clean = {s: b for s, b in seed_extra.items() if s not in seed_dirty}
    # scout 점수만 산출(임계 0 = 게이트 없음): seed 는 오늘 RVOL/레벨 근접과 무관하게 감시한다.
    seed_scouts = run_scout(seed_clean, min_rvol=0.0, min_scout_score=0.0)
    if status_provider is not None:
        kept: list[ScoutResult] = []
        for sc in seed_scouts:
            status = status_provider.get_status(sc.symbol)
            if status is not None and not status.tradeable:
                continue  # 거래정지/관리/정리매매 seed 는 감시 시나리오 무의미(universe HARD 필터 동형)
            kept.append(sc)
        seed_scouts = kept
    kept_symbols = frozenset(sc.symbol for sc in seed_scouts)
    return seed_scouts, kept_symbols & watchlist_wanted, kept_symbols & realtime_symbols


def _collect_reject_records(
    *,
    raw: dict[str, BarData],
    universe: dict[str, BarData],
    quality: QualityResult,
    clean: dict[str, BarData],
    scout_symbols: set[str],
    status_blocked: dict[str, list[str]],
    ranked: list[RankedCandidate],
    written_symbols: frozenset[str],
    market: str,
    scan_mode: str,
    scan_profile: str | None,
    scan_id: str,
    now_iso: str,
    baseline: UniverseBaseline,
) -> list[RejectRecord]:
    """펀넬 중간 상태 → 거른 종목별 RejectRecord(short-circuit chain).

    각 종목은 통과 게이트 PASS + 탈락 게이트 BLOCK까지만 기록(이후 build가 NOT_EVALUATED 채움).
    reference_price=bar.close가 유한·양수여야 forward 측정 가능 → 무효면 정직하게 생략(날조 금지).
    LIQUIDITY/SPREAD는 현 펀넬서 미분리(통합 predicate)→기록 안 함(NOT_EVALUATED 유지).
    """
    records: list[RejectRecord] = []
    # 코드버전(git_sha)+랭킹정책+scan_mode를 매 reject에 각인 → Track2 forward verdict가
    # 오염/구버전/모드혼합 레코드를 격리(예: pre-Stage-1 날조 reject 제외, PREMARKET vs INTRADAY
    # 분리). git_sha 1회 계산. git 불가 시 None→"unknown" sentinel(dict[str,str] 보장+Track2
    # fail-closed 가능, Codex).
    git_sha = current_git_sha() or "unknown"

    def emit(
        bar: BarData,
        build_chain: Callable[[GateChainRecorder], None],
        *,
        snapshot: dict[str, float] | None = None,
    ) -> None:
        ref = bar.close
        if not (isinstance(ref, (int, float)) and math.isfinite(ref) and ref > 0):
            return  # forward 기준가 무효 → 측정 불가, 생략
        # scan-time 유동성(look-ahead-safe) → forward verdict의 size-aware 왕복비용 denominator.
        # 공식 거래대금(bar.turnover_krw) 우선, 무효면 close*volume proxy, 둘 다 무효면 None(flat fallback).
        # universe/tag 경로와 동일 helper로 basis 통일(resolve_turnover_krw).
        turnover = resolve_turnover_krw(bar.turnover_krw, float(ref), float(bar.volume))
        rec = GateChainRecorder(
            bar.symbol, market, scan_id, float(ref), turnover_krw=turnover
        )
        build_chain(rec)
        # selection_policy + git_sha 각인 → forward verdict가 "어느 랭킹 정책/코드버전 하의
        # reject인지" 구분. RANK_QUOTA reject엔 scout 점수 스냅샷도 실어 효용 상관분석 가능.
        records.append(
            rec.build(
                now_iso,
                soft_score_snapshot=snapshot,
                reject_context={
                    "selection_policy": SELECTION_POLICY,
                    "git_sha": git_sha,
                    "scan_mode": scan_mode,
                    # scan_profile 각인 → Track2 cohort를 profile별로 분리(NXT_PRE vs
                    # PREMARKET_DAILY가 같은 legacy "PREMARKET"이어도 구분). 미주입(레거시
                    # 호출)은 legacy scan_mode로 폴백(기존 reject 호환).
                    "scan_profile": scan_profile if scan_profile is not None else scan_mode,
                },
                universe_baseline=baseline,
            )
        )

    # 1) UNIVERSE_FILTER: raw에 있으나 universe 탈락(시총/거래대금/가격 통합 predicate)
    for sym, bar in raw.items():
        if sym not in universe:
            emit(bar, lambda r: r.blocked(Gate.UNIVERSE_FILTER, "market_cap/turnover/price"))

    # 2) DATA_QUALITY: universe 통과했으나 CORRUPT 또는 STALE. corrupt·stale를 병렬로 각각 기록
    #    (P11 계약) — corrupt 존재 시 stale이 가려지지 않는다. 사유는 per-symbol("CORRUPT"/"STALE")로,
    #    단일-결함 입력에서는 legacy(reject 사유=quality.status)와 byte-identical(corrupt만 있으면 전부
    #    "CORRUPT", stale만 있으면 전부 "STALE"). 우선순위 유지: corrupt 먼저.
    for reason, symbols in (("CORRUPT", quality.corrupt_symbols), ("STALE", quality.stale_symbols)):
        for sym in symbols:
            bar = universe.get(sym)
            if bar is not None:
                emit(
                    bar,
                    lambda r, _reason=reason: r.passed(Gate.UNIVERSE_FILTER).blocked(
                        Gate.DATA_QUALITY, _reason
                    ),
                )

    # 3) SCOUT_SCORE: clean(품질 OK) 통과했으나 rvol/level 점수 미달
    for sym, bar in clean.items():
        if sym not in scout_symbols:
            emit(
                bar,
                lambda r: r.passed(Gate.UNIVERSE_FILTER)
                .passed(Gate.DATA_QUALITY)
                .blocked(Gate.SCOUT_SCORE, "below rvol/score threshold"),
            )

    # 3.5) STOCK_STATUS: scout 통과했으나 거래불가(거래정지/관리/정리매매) HARD 차단(R1). SCOUT_SCORE
    #      까지 PASS로 기록하고 STOCK_STATUS에서 BLOCK → forward verdict가 "거래불가로 거른 종목"을
    #      quota-cut과 구분 측정. status_blocked = {symbol: block_reasons}(run_scan이 status_provider로 채움).
    for sym, reasons in status_blocked.items():
        bar = clean.get(sym)
        if bar is not None:
            reason = "; ".join(reasons) if reasons else "non-tradeable"
            emit(
                bar,
                lambda r, _reason=reason: r.passed(Gate.UNIVERSE_FILTER)
                .passed(Gate.DATA_QUALITY)
                .passed(Gate.SCOUT_SCORE)
                .blocked(Gate.STOCK_STATUS, _reason),
            )

    # 4) RANK_QUOTA: 모든 gate 통과(CLASSIFIER·SPECIALIST)했으나 **파일에 기록되지 않은** ranked 후보
    #    (§5b-C2·F 등록부 항목 '5'): 위치(ranked[top_n:])가 아니라 실제 written set 기준 — writer가
    #    top_n valid만 기록하고 quarantine drop은 뒤 후보로 backfill하므로, written set에 없는 후보 =
    #    quota-cut(또는 희귀 quarantine). accept/reject를 written 결과와 정합화(accepted_hit_rate 분모
    #    무결). archetype quota는 측정 후 Stage-2서 집행(미확정 quota로 accept/reject를 바꾸지 않음).
    for rc in ranked:
        if rc.scored.classified.scout.symbol in written_symbols:
            continue  # 파일에 기록됨 = accepted(reject 아님)
        scout = rc.scored.classified.scout
        snapshot = {
            "scout_score": scout.scout_score,
            "rvol_score": scout.rvol_score,
            "level_proximity_score": scout.level_proximity_score,
        }
        # SCAN-9 종가강도를 quota-cut reject에 실어 forward verdict가 "강하게 마감했는데 quota로
        # 거른 종목이 실제 익일 움직였나"를 측정 가능케 한다(측정후가중 루프 완성, Codex MEDIUM-2).
        # 신호 부재(레인지/ATR 없음)는 omit(날조 금지, soft_score_snapshot은 dict[str,float]).
        cs = compute_close_strength(scout.bar)
        if cs is not None:
            snapshot["close_range_position"] = cs.close_range_position
            snapshot["range_expansion_atr"] = cs.range_expansion_atr
        emit(
            scout.bar,
            lambda r: r.passed(Gate.UNIVERSE_FILTER)
            .passed(Gate.DATA_QUALITY)
            .passed(Gate.SCOUT_SCORE)
            .passed(Gate.CLASSIFIER)
            .passed(Gate.SPECIALIST)
            .blocked(Gate.RANK_QUOTA, "outside top_n"),
            snapshot=snapshot,
        )

    return records
