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

데이터품질 정책: check_quality가 flag한 심볼(stale/corrupt)은 scout 대상서 제외(쓰레기
미분석), 단 전체 품질 status는 파일에 스탬프(소비자가 최종 판단). ⚠️check_quality는
corrupt 있으면 early-return이라 corrupt만 나열(stale 가려짐) — coarse 한계, scout/classify
자체 가드에 의존. 근본수정은 check_quality 계약 변경 필요(별도).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import datetime
from pathlib import Path
from typing import Protocol, runtime_checkable

from common.contracts.candidate_schema import DataQuality, parse_candidate_file
from common.market_data.daily_bar import DailyBar
from common.utils.atomic_json import read_json_or_none
from common.utils.logging import get_logger
from common.utils.provenance import current_git_sha, new_run_id
from v3_discord.scanner.close_strength import compute_close_strength
from v3_discord.scanner.datasources.krx_universe import UniverseParams
from v3_discord.scanner.engine_registry import EngineToggleConfig
from v3_discord.scanner.gates.cheap_scout_runner import run_scout
from v3_discord.scanner.gates.data_quality_gate import check_quality
from v3_discord.scanner.gates.stock_status import StockStatus
from v3_discord.scanner.gates.universe_filter import filter_universe
from v3_discord.scanner.models import BarData, RankedCandidate, ScoredCandidate
from v3_discord.scanner.pipeline.candidate_ranker import SELECTION_POLICY, rank
from v3_discord.scanner.pipeline.candidate_type_classifier import ClassifierParams, classify
from v3_discord.scanner.pipeline.candidate_writer import write_candidate_file
from v3_discord.scanner.pipeline.engine_router import route
from v3_discord.scanner.pipeline.specialist_runner import run_all_specialists
from v3_discord.scanner.reject_tracker.models import (
    Gate,
    RejectRecord,
    UniverseBaseline,
    resolve_turnover_krw,
)
from v3_discord.scanner.reject_tracker.recorder import GateChainRecorder
from v3_discord.scanner.signal_enrichment import (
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
    enrich_broker_flow,
    enrich_credit_balance,
    enrich_disclosure,
    enrich_factor_momentum,
    enrich_foreign_member,
    enrich_fundamentals,
    enrich_intraday,
    enrich_news,
    enrich_obi,
    enrich_rs_rating,
    enrich_sector,
    enrich_supply_short,
)
from v3_discord.scanner.thesis_store import WatchlistStore
from v3_discord.scanner.thesis_tracker import update_thesis_tracking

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


def _enrich_on(toggle: EngineToggleConfig | None, name: str) -> bool:
    """ENRICH 엔진 토글 게이트. None(미설정)이면 on(동작 불변), 아니면 registry is_enabled.

    대표님 비전: ORB/VWAP(intraday_signals)·수급·뉴스 등 provider-게이팅 엔진도 SCAN_DISABLED_ENGINES로
    함수 꼬임 없이 끌 수 있게. 끄면 그 enrich 호출만 skip — vote/태그 생성 안 함(랭킹·가중 무변경, 원칙 G).
    """
    return toggle is None or toggle.is_enabled(name)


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
    태그로 부착(family_scores 비움 → 랭킹 무영향, V3 ⑤ 측정 후 가중). 미주입 시 omit(data-honest).

    daily_history_provider: 주입 시 scout 통과분에 완료 일봉 history를 부착 → VCP/oversold/
    gapdown daily-structure 엔진 평가(engine_votes/key_levels/playbooks 태그, family_scores 비움
    = 랭킹 무영향). 미주입 시 daily-structure 엔진은 routed 안 됨(behavior 불변).

    intraday_provider(SCAN-6 슬라이스4): 주입 시 scout 통과분에 당일 분봉 ORB/VWAP soft 태그를
    engine_votes로 부착(family_scores 비움 → 랭킹 무영향, 측정 후 가중). INTRADAY_HOT profile에서
    KIS 분봉 provider 주입(scan_runner). 미주입 시 omit(behavior 불변).

    order_book_provider("OFI" gate, T4/AB-0002): 주입 시 scout 통과분에 호가 큐 임밸런스(OBI) soft
    태그를 engine_votes로 부착(family_scores 비움 → 랭킹 무영향, 측정 후 가중). INTRADAY_HOT
    profile에서 KIS 호가 provider 주입(scan_runner) — intraday 미시구조라 장전/장후엔 무의미.
    per-symbol 1콜(단일 스냅샷, 분봉 페이지네이션 없음) → intraday와 같은 top-N cap을 공유. 미주입
    시 omit(behavior 불변).

    intraday_top_n: 랭킹 무영향 expensive per-symbol enrichment cap. 분봉 fetch는 종목당 ~4-13
    KIS 콜(페이지네이션), 신용잔고도 1 KIS 콜/종목이라 전체 scout(~66)에 돌리면 수 분·rate-limit.
    scout_score 상위 N개에만 enrich → 그 N개는 candidate_ranker가 정렬하는 바로 그 키
    (-round(scout_score,2), symbol)의 prefix이므로 ranked top_n의 superset. ⚠️writer가 quarantine된
    후보를 건너뛰고 backfill하면 written 후보가 rank>top_n에 올 수 있으므로 호출자는 writer top_n보다
    margin 큰 N을 준다(scan_runner). None=cap 없음(전체 scout enrich, 기존 호출부 호환).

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

    # 품질 flag된 심볼은 scout 대상서 제외(쓰레기 미분석). 전체 status는 파일에 스탬프.
    dirty = set(quality.stale_symbols)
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

    # Expensive per-symbol enrichment cap: only the top scouts get KIS/Naver calls that do not
    # affect ranking (family_scores empty). The key MUST match candidate_ranker.rank exactly —
    # (-round(scout_score, 2), symbol) — so this prefix is a true superset of the ranked top_n.
    # Using raw scout_score would diverge at a rounding tie straddling the cap boundary and could
    # drop a written candidate's enrichment. Note the WRITER may backfill past quarantined
    # candidates (written set can reach rank > top_n), so the caller passes intraday_top_n with a
    # margin above writer top_n to cover that (scan_runner._INTRADAY_FETCH_MARGIN).
    capped_enrichment_symbols: set[str] | None = None
    if (
        intraday_provider is not None
        or order_book_provider is not None
        or broker_provider is not None
        or foreign_member_provider is not None
        or credit_provider is not None
    ) and (intraday_top_n is not None):
        ordered = sorted(scouts, key=lambda s: (-round(s.scout_score, 2), s.symbol))
        capped_enrichment_symbols = {s.symbol for s in ordered[:intraday_top_n]}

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
            if _enrich_on(engine_toggle, "supply_short"):
                votes.extend(
                    enrich_supply_short(
                        sc.symbol,
                        trading_date,
                        supply_provider=supply_provider,
                        short_provider=short_provider,
                    )
                )
            if (news_provider is not None and news_now is not None
                    and _enrich_on(engine_toggle, "news_velocity")):
                votes.extend(enrich_news(sc.symbol, news_now, news_provider=news_provider))
            if (intraday_provider is not None
                    and (capped_enrichment_symbols is None
                         or sc.symbol in capped_enrichment_symbols)
                    and _enrich_on(engine_toggle, "intraday_signals")):
                votes.extend(enrich_intraday(sc.symbol, intraday_provider=intraday_provider))
            # OBI 호가 임밸런스(per-symbol 1콜) — intraday와 같은 top-N cap을 공유(둘 다 KIS per-symbol).
            if (order_book_provider is not None
                    and (capped_enrichment_symbols is None
                         or sc.symbol in capped_enrichment_symbols)
                    and _enrich_on(engine_toggle, "order_book_imbalance")):
                votes.extend(enrich_obi(sc.symbol, order_book_provider=order_book_provider))
            # 거래원 외국계 우위(per-symbol 1콜, intraday-ish 스냅샷) — OBI와 같은 top-N cap을 공유.
            if (broker_provider is not None
                    and (capped_enrichment_symbols is None
                         or sc.symbol in capped_enrichment_symbols)
                    and _enrich_on(engine_toggle, "broker_flow")):
                votes.extend(enrich_broker_flow(sc.symbol, broker_provider=broker_provider))
            # 외국계 회원사 순매수 추세(per-symbol 1콜, intraday 시계열) — broker/OBI와 같은 top-N cap 공유.
            if (foreign_member_provider is not None
                    and (capped_enrichment_symbols is None
                         or sc.symbol in capped_enrichment_symbols)
                    and _enrich_on(engine_toggle, "foreign_member")):
                votes.extend(
                    enrich_foreign_member(
                        sc.symbol, foreign_member_provider=foreign_member_provider
                    )
                )
            # sector RS = cross-sectional 룩업(provider가 스캔당 1회 map 계산, per-symbol fetch 없음)
            # → rate-limit 무관, 전 scout 통과분에 적용.
            if sector_rs_provider is not None and _enrich_on(engine_toggle, "sector_rs"):
                votes.extend(enrich_sector(sc.symbol, sector_rs_provider=sector_rs_provider))
            # IBD RS Rating = per-stock cross-sectional 룩업(provider가 스캔당 1회 map 계산, lazy build
            # 1회뒤 캐시) → rate-limit 무관, 전 scout 통과분에 적용(sector RS와 동형).
            if rs_rating_provider is not None and _enrich_on(engine_toggle, "rs_rating"):
                votes.extend(enrich_rs_rating(sc.symbol, rs_rating_provider=rs_rating_provider))
            # residual/dynamic factor momentum = per-stock cross-sectional 룩업(provider가 스캔당 1회
            # map 계산, lazy build 1회뒤 캐시) → rate-limit 무관, 전 scout 통과분에 적용(RS rating 동형).
            if (
                (residual_momentum_provider is not None
                 or dynamic_momentum_provider is not None)
                and _enrich_on(engine_toggle, "factor_momentum")
            ):
                votes.extend(
                    enrich_factor_momentum(
                        sc.symbol,
                        residual_momentum_provider=residual_momentum_provider,
                        dynamic_momentum_provider=dynamic_momentum_provider,
                    )
                )
            if fundamentals_provider is not None and _enrich_on(engine_toggle, "fundamentals"):
                votes.extend(
                    enrich_fundamentals(sc.symbol, fundamentals_provider=fundamentals_provider)
                )
            if disclosure_provider is not None and _enrich_on(engine_toggle, "dart_disclosure"):
                votes.extend(enrich_disclosure(sc.symbol, disclosure_provider=disclosure_provider))
            # 신용잔고 급감(per-symbol 1콜, daily cadence) — 랭킹 무영향 soft tag라 expensive cap 공유.
            if (credit_provider is not None
                    and (capped_enrichment_symbols is None
                         or sc.symbol in capped_enrichment_symbols)
                    and _enrich_on(engine_toggle, "credit_balance")):
                votes.extend(
                    enrich_credit_balance(
                        sc.symbol, trading_date, credit_provider=credit_provider
                    )
                )
        except Exception as exc:   # soft enrichment must never abort candidate production
            log.warning(
                "soft_enrichment_failed",
                extra={"symbol": sc.symbol, "error_type": type(exc).__name__, "error": str(exc)},
            )
        scored.append(ScoredCandidate(classified=classified, specialist_votes=votes))

    ranked = rank(scored)  # 전체 랭킹; writer가 top_n으로 절단
    accepted_count = min(len(ranked), top_n)

    # reject_tracker: 거른 종목 캡처(now_iso 주입 시에만 — 결정론 시각).
    reject_records: list[RejectRecord] = []
    if now_iso is not None:
        baseline = UniverseBaseline(
            universe_size=len(raw),
            accepted_count=accepted_count,
            rejected_count=len(raw) - accepted_count,
        )
        reject_records = _collect_reject_records(
            raw=raw,
            universe=universe,
            quality=quality,
            clean=clean,
            scout_symbols=scout_symbols,
            status_blocked=status_blocked,
            ranked=ranked,
            top_n=top_n,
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
    if market_breadth_provider is not None:
        try:
            snap = market_breadth_provider.get_market_breadth()
            if snap is not None:
                breadth_health = snap.health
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

    path = write_candidate_file(
        ranked,
        trading_date,
        market,
        scan_mode,
        quality,
        output_dir,
        top_n=top_n,
        expires_hours_from_open=expires_hours_from_open,
        run_id=run_id,
        scan_profile=scan_profile,
        market_regime=breadth_health,  # RG-M1: scan-time regime → file-level provenance cohort axis
        thesis_store=thesis_store,     # 1b-2: prior thesis(state/days/text)를 후보에 stamp(쓰기 후 W3 갱신)
    )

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
        candidate_count=accepted_count,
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
    quality: DataQuality,
    clean: dict[str, BarData],
    scout_symbols: set[str],
    status_blocked: dict[str, list[str]],
    ranked: list[RankedCandidate],
    top_n: int,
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

    # 2) DATA_QUALITY: universe 통과했으나 STALE/CORRUPT
    for sym in quality.stale_symbols:
        bar = universe.get(sym)
        if bar is not None:
            emit(
                bar,
                lambda r: r.passed(Gate.UNIVERSE_FILTER).blocked(
                    Gate.DATA_QUALITY, quality.status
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

    # 4) RANK_QUOTA: scored 통과했으나 top_n 절단(현 구조=scout_score 정렬 단순 top_n;
    #    archetype quota는 측정 후 Stage-2서 집행 — 미확정 quota로 accept/reject를 바꾸면
    #    forward verdict가 "scout 성능"이 아닌 "임의 quota 정책 성능"을 재게 됨, Codex).
    for rc in ranked[top_n:]:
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
