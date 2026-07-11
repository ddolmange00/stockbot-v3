"""스캔 펀넬 오케스트레이터 (Phase 1-B, 스캔 계층 배선).

부품(순수 함수)들을 하나의 스캔 실행으로 엮는다. 데이터소스는 BarProvider seam으로
주입 — 라이브 KIS 어댑터(월요일 probe 후 배선)와 fake/test 공급자가 같은 계약 구현.
오케스트레이터 자체는 주입형 bar로 휴장에도 end-to-end 테스트 가능.

체인(아키텍처 funnel 순서):
  provider.get_universe_bars
  → filter_universe(시총·거래대금·가격)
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

import math
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import datetime
from pathlib import Path
from typing import Protocol, runtime_checkable

from engine.boundary.candidate_writer import write_candidate_file
from engine.measurement.factor_snapshot import FactorSnapshot, FactorSnapshotSink
from engine.measurement.first5m_volume import (
    KR_AUCTION_IN_FIRST_BAR,
    First5mVolumeRow,
    First5mVolumeSink,
)
from engine.measurement.reject_tracker.models import (
    Gate,
    RejectRecord,
    UniverseBaseline,
    resolve_turnover_krw,
)
from engine.measurement.reject_tracker.recorder import GateChainRecorder
from engine.orchestration.engine_registry import EngineToggleConfig
from engine.ranking.candidate_ranker import SELECTION_POLICY, rank
from engine.ranking.thesis_store import WatchlistStore
from engine.ranking.thesis_tracker import update_thesis_tracking
from engine.signals.enrich import (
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
from engine.signals.enrich.enrich_runner import EnrichContext, run_enrichers
from engine.signals.flow_signals.close_strength import compute_close_strength
from engine.signals.route.engine_router import route
from engine.signals.route.specialist_runner import run_all_specialists
from engine.signals.specialists.swing_measurement import swing_measurement_vote
from trade.observe.classify.candidate_type_classifier import ClassifierParams, classify
from trade.observe.gates.cheap_scout_runner import run_scout
from trade.observe.gates.data_quality_gate import QualityResult, check_quality
from trade.observe.gates.stock_status import StockStatus
from trade.observe.gates.universe_filter import filter_universe
from trade.observe.market_context.board_context import BoardContextProvider
from trade.observe.market_context.market_context_builder import build_market_context
from trade.observe.market_data.daily_bar import DailyBar
from trade.observe.providers.krx_universe import UniverseParams
from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.contracts.scanner_models import BarData, RankedCandidate, ScoredCandidate
from trade.shared.utils.atomic_json import read_json_or_none
from trade.shared.utils.logging import get_logger
from trade.shared.utils.provenance import current_git_sha, new_run_id
from trade.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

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
    foreign_member_provider: ForeignMemberProvider | None = None,
    residual_momentum_provider: ResidualMomentumProvider | None = None,
    dynamic_momentum_provider: DynamicMomentumProvider | None = None,
    market_breadth_provider: MarketBreadthProvider | None = None,
    board_context_provider: BoardContextProvider | None = None,
    thesis_store: WatchlistStore | None = None,
    universe_params: UniverseParams | None = None,
    scout_rvol_min: float | None = None,
    scout_score_min: float | None = None,
    engine_toggle: EngineToggleConfig | None = None,
    classifier_params: ClassifierParams | None = None,
) -> ScanReport:
    """펀넬을 1회 실행하고 candidate 파일을 생산.

    데이터소스는 provider 주입(네트워크 격리 테스트 가능). 빈 결과도 정직하게
    품질 스탬프된 빈 candidate 파일을 쓴다(스캔은 돌았으나 통과 0).

    reject_tracker: now_iso(ISO8601 스캔시각=forward window 기준점) 주입 시 거른 종목을
    RejectRecord로 캡처(short-circuit). reject_sink 주입 시 영속(없으면 reject_count로만 집계).
    now_iso 미주입 시 캡처 생략 — 기존 호출부 호환 + hidden-clock 금지(시각은 호출자 주입).

    supply_provider/short_provider: 주입 시 scout 통과분에 수급/공매도 soft 신호를 engine_votes
    태그로 부착(family_scores 비움 → 랭킹 무영향, 가중 배선은 prior-first로 예정). 미주입 시 omit(data-honest).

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

    intraday_top_n: 분봉 fetch는 종목당 ~4-13 KIS 콜(페이지네이션)이라 1콜/종목인 daily history와
    달리 전체 scout(~66)에 돌리면 수 분·rate-limit. scout_score 상위 N개에만 enrich → 그 N개는
    candidate_ranker가 정렬하는 바로 그 키(-round(scout_score,2), symbol)의 prefix이므로 ranked
    top_n의 superset. ⚠️writer가 quarantine된 후보를 건너뛰고 backfill하면 written 후보가 rank>top_n에
    올 수 있으므로 호출자는 writer top_n보다 margin 큰 N을 준다(scan_runner). None=cap 없음(전체
    scout enrich, 기존 호출부 호환).

    expected_bar_date(YYYY-MM-DD): 스캔 데이터가 반영해야 할 최신 완료 세션. 주입 시 그보다
    오래된 봉만 STALE(주말/공휴일 안전). 라이브 premarket(trading_date=오늘 > 최신 완료봉)에서
    필수 — 미주입 시 레거시(trading_date 대비 1캘린더일) 규칙(기존 호출부 호환).
    """
    if run_id is None:
        run_id = new_run_id()

    raw = provider.get_universe_bars(market, trading_date)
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
            min_price=universe_params.min_price,
            max_price=universe_params.max_price,
        )
    quality = check_quality(
        universe, trading_date, provider=provider.name, expected_bar_date=expected_bar_date,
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
        or order_book_provider is not None
        or broker_provider is not None
        or foreign_member_provider is not None
    ) and (intraday_top_n is not None):
        ordered = sorted(scouts, key=lambda s: (-round(s.scout_score, 2), s.symbol))
        intraday_symbols = {s.symbol for s in ordered[:intraday_top_n]}

    scored: list[ScoredCandidate] = []
    for sc in scouts:
        classified = classify(sc, classifier_params)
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
                    news=news_provider,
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
            )
        except Exception as exc:   # soft enrichment must never abort candidate production
            log.warning(
                "soft_enrichment_failed",
                extra={"symbol": sc.symbol, "error_type": type(exc).__name__, "error": str(exc)},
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
        scored.append(ScoredCandidate(classified=classified, specialist_votes=votes))

    ranked = rank(scored)  # 전체 랭킹; writer가 top_n으로 절단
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
                if board_context_provider is not None:
                    kospi_bars = board_context_provider.get_index_bars("KOSPI")
                    kosdaq_bars = board_context_provider.get_index_bars("KOSDAQ")
                    kospi_flow = board_context_provider.get_investor_flow("KOSPI")
                    kosdaq_flow = board_context_provider.get_investor_flow("KOSDAQ")
                market_context_dict = build_market_context(
                    snap,
                    asof_session=trading_date,
                    computed_at_utc=now_iso or utc_now_iso(),
                    kospi_index_bars=kospi_bars,
                    kosdaq_index_bars=kosdaq_bars,
                    kospi_flow_days=kospi_flow,
                    kosdaq_flow_days=kosdaq_flow,
                ).to_dict()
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

    write_result = write_candidate_file(
        ranked,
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
        thesis_store=thesis_store,     # 1b-2: prior thesis(state/days/text)를 후보에 stamp(쓰기 후 W3 갱신)
    )
    path = write_result.path  # §5b-C: written_count는 ScanReport.candidate_count(파일 기록 수)에 사용

    # §5b-C2 (F 등록부 항목 '5'): reject_tracker 캡처 — write 후 실제 written set 기준(now_iso 주입 시에만,
    # 결정론 시각). accepted_count = 파일에 실제 기록된 수(quarantine∧backfill 반영), RANK_QUOTA reject =
    # 모든 gate 통과했으나 written set에 없는 ranked 후보(위치 무관). write는 ranked를 변형하지 않으므로
    # 이 이동은 reject 산출을 실제 결과와 정합화할 뿐 다른 부작용이 없다.
    if now_iso is not None:
        written_symbols = frozenset(write_result.written_symbols)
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
        },
    )
    return report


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
