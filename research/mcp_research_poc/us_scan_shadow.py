"""US scan orchestrator — full-universe (NASDAQ files + yfinance bulk) → gates → scout → file (U3b).

전면교체 (2026-07-13, owner "나스닥 전종목 스캔·전면교체"): the KIS ranking top-slice
(build_us_universe) + per-symbol KIS daily pagination (deep_limit=150) are retired. The universe is
now EVERY listed common stock (nasdaq_universe, ~thousands) and daily bars arrive in bulk from
yfinance (yf_bar_provider) — so the rate-limit that capped the deep scan at 150 no longer binds and
the cross-section percentile is computed over the WHOLE liquid market, not a turnover top-slice.
This is the US analogue of the KR full-universe scan (all KRX tickers → threshold gate → score).

The funnel downstream of the data source is UNCHANGED and reused verbatim (no dualization,
§7-8③): us_gates (quality look-ahead cut + liquidity) · us_scout (currency-neutral signals +
cross-sectional demeaned-rank) · us_candidate_writer (candidate.v1 contract). Providers are
injected (load_universe / fetch_bars) so tests run fully offline. Funnel counts are first-class
output: every drop has a reason, every silent yfinance drop is surfaced. Since DK-4 2b those
counts are also DURABLE — the same ``ScanRunEvidence`` contract KR stamps is written into the
candidate file (stage counts + provider health + per-stage reject receipts), so the desk can show
WHY only N candidates survived instead of just N.

Look-ahead discipline: bars are fetched with ~2y history; the quality gate cuts any bar dated after
the latest COMPLETED US session and requires the newest remaining bar to BE that session, so a
partial/lagging bar can never feed momentum/RVOL math.

Minute budget (U-A, 2026-09-05): the REGULAR-session KIS minute enrichment is bounded to
``intraday_probe_top_n`` symbols, and WHO gets that budget is now decided by the completed-daily
**일중 잠재력 prior** (``UsScoutResult.intraday_score``), not by ``context_score``. The old key
handed the budget to the low-volatility leaders (context_score carries risk=low-vol weight 2.0 of
8.0) — measured 2026-08-27~09-03: 36 probed symbol-days with a median low-volatility percentile of
94.5 and ZERO threshold hits, i.e. the empty US DAY sleeve was a *selection* defect, not a data or
threshold defect. Only the shortlist ordering changed: ``context_score``, sleeve selection, final
ranking and sizing are untouched (the prior carries ranking weight 0 — see us_scout).

역행 강도 축 (S11-g, 2026-09-05): after the sleeve selection is final, the written candidates get
the residual-momentum tags (``RESIDUAL_MOMENTUM_*`` / ``COUNTER_TREND_*``) plus one provenance vote
from ``UsFactorMomentumProvider`` — the SAME kernel math KR uses. Ranking weight is ZERO (the vote's
family key is absent from ``us_scout.FAMILY_WEIGHTS``, and the block runs after every score is
final), so deleting it leaves the file byte-identical except for those votes, the A/B/C grade and
the funnel receipt. The cross-section is the liquid pass ranked by ADV, cut to ``factor_top_n`` and
UNIONED with this pass's selected candidates (measured 2026-09-04: only 4 of 24 candidates sat
inside the ADV top 500, so without that union the axis was structurally missing for 83% of them).

Candidate grade (S11-g): each written row also carries the deterministic A/B/C grade with its axis
coverage. US can only measure 2 of the 4 axes (no screener layer, no support-confluence cohort), so
those two stay in ``axes_missing`` — never scored 0 (원칙 D).

Durable history (write-through): the SAME bulk this pass already received is persisted per completed
session by ``UsMarketOhlcvStore`` (``data/us/state/us_market_ohlcv_history/US_YYYYMMDD.json``, the KR
``market_ohlcv_history`` analogue) when a store is injected. Zero extra network — without it every
scan's cross-section evaporates with the process, so forward measurement (scorecard settle) and any
offline screen would have no way to recover past closes.
"""
from __future__ import annotations

import hashlib
import logging
from collections import Counter
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field, replace
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.market_data.indicators.daily_indicators import wilder_atr
from stockbot.market_data.sector_rs import SectorRsLookup, SectorRsParams
from stockbot.market_data.us_gates import check_us_bars_quality, check_us_liquidity
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import UsSessionPhase
from stockbot.markets.us.sources.nasdaq_universe import NasdaqUniverse, UsUniverseParams
from stockbot.markets.us.sources.us_breadth_provider import (
    UsBreadthDailyLedger,
    UsBreadthProvider,
)
from stockbot.markets.us.sources.us_factor_provider import (
    US_FACTOR_LEADER_TAGS,
    BenchmarkFetch,
    UsFactorMomentumProvider,
)
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.sources.us_sector_provider import (
    UsSectorMap,
    UsSectorParseError,
    UsSectorScreenerError,
    build_us_sector_members,
)
from stockbot.markets.us.sources.yf_bar_provider import BulkBarsResult
from stockbot.markets.us.us_market_clock import latest_completed_session, us_phase
from stockbot.shared.contracts.candidate_schema import DataQuality
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    RejectEvidence,
    ScanRunEvidence,
    SourceEvidence,
)
from stockbot.shared.quant.candidate_grade import compute_candidate_grade
from stockbot.shared.utils.provenance import current_git_sha, new_run_id
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.strategies.matrix import representative_playbook
from stockbot.strategies.ranking.playbook_score import PlaybookScoreInput, score_playbook
from stockbot.strategies.strategy_spec import resolve_strategy
from stockbot.strategies.us_candidate_writer import (
    US_SCAN_PROFILE,
    UsCandidateInput,
    write_us_candidate_file,
)
from stockbot.strategies.us_intraday import (
    UsIntradayEvidence,
    UsIntradayRequest,
    UsIntradayThresholds,
    intraday_candidate_types,
)
from stockbot.strategies.us_scout import (
    UsScoutThresholds,
    compute_signals,
    percentile_ranks,
    score_cross_section,
)
from stockbot.structure.swings import nearest_swing_levels

logger = logging.getLogger(__name__)

_MOMENTUM_BARS = 252
# quality floor: RVOL20 needs 21 completed bars; shorter history is not a DEFECT — deeper
# signals simply stay absent-neutral (scout discipline).
_QUALITY_MIN_BARS = 21

_PHASE_TO_SCAN_MODE = {
    UsSessionPhase.PRE: "PREMARKET",
    UsSessionPhase.REGULAR: "INTRADAY",
    UsSessionPhase.AFTER: "CLOSE",
    UsSessionPhase.CLOSED: "CLOSE",
}

_KIS_EXCD_BY_LISTING_EXCHANGE = {
    "NASDAQ": "NAS",
    "NYSE": "NYS",
    "AMEX": "AMS",
}


@dataclass(frozen=True)
class UsScanConfig:
    """Scan knobs (env-sourced by the runner; validated dataclasses downstream)."""

    universe: UsUniverseParams = field(default_factory=UsUniverseParams)
    thresholds: UsScoutThresholds = field(default_factory=UsScoutThresholds)
    top_n: int = 100000      # SHADOW POC: preserve all typed Scout candidates
    swing_top_n: int = 100000 # SHADOW POC: disable production sleeve truncation
    event_top_n: int = 100000 # SHADOW POC: disable production sleeve truncation
    intraday_probe_top_n: int = 10  # KIS minute budget — 일중 잠재력 prior 상위 N (U-A)
    intraday_top_n: int = 100000    # SHADOW POC: disable production sleeve truncation
    intraday_thresholds: UsIntradayThresholds = field(default_factory=UsIntradayThresholds)
    min_adv_usd: float = 10e6
    min_price_usd: float = 1.0
    # sector-RS return horizon (U3c): the per-symbol N-session total return that feeds each
    # sector's cap-weighted RS. 21 sessions (~1 month) = the standard sector-rotation momentum
    # window (Asness-Moskowitz-Pedersen 2013) — a 1-day return is too noisy to rank sectors.
    sector_rs_horizon_days: int = 21
    # 역행 강도(잔차 모멘텀) 횡단면 폭 — 유동성(ADV) 상위 N. KR ``KrxFactorMomentumProvider``
    # 승계값 500 이며 근거 등급은 UNMEASURED_PRIOR 다: 500 심볼 회귀가 probe 로 11.1s 였고(U-B)
    # 그 비용이 스캔 예산 안이라는 것만 실측됐지, "500 이 최적 폭"은 재지 않았다. 폭이 넓어지면
    # percentile 분모가 커져 리더 판정이 더 촘촘해지고 비용은 선형 이상으로 는다.
    factor_top_n: int = 500
    # 잔차 창(252+21+126+2 = 401 거래일)을 덮는 달력일수. yfinance 벌크가 ``2y``(≈730 달력일 ·
    # ~504 세션)라 700 은 **받은 봉 안**이면서 창을 ≈481 세션까지 넓힌다(여유 ≈80 세션). 어댑터
    # 기본 620 은 실측 426 세션이라 여유가 25 세션뿐이었고, 휴장·결측이 몰린 심볼이 need 401 을
    # 못 채워 조용히 무랭크로 빠졌다(0 이 아니라 결측이지만 그 결측이 회피 가능했다).
    factor_history_calendar_days: int = 700

    def __post_init__(self) -> None:
        for name in (
            "top_n",
            "swing_top_n",
            "event_top_n",
            "intraday_probe_top_n",
            "intraday_top_n",
            "sector_rs_horizon_days",
            "factor_top_n",
            "factor_history_calendar_days",
        ):
            value = getattr(self, name)
            if isinstance(value, bool) or not isinstance(value, int) or value < 1:
                raise ValueError(f"UsScanConfig.{name} must be a positive integer")
        for name in ("min_adv_usd", "min_price_usd"):
            value = getattr(self, name)
            if not isinstance(value, (int, float)) or value <= 0:
                raise ValueError(f"UsScanConfig.{name} must be > 0")


@dataclass
class UsScanSummary:
    """Funnel observability — one line per stage, reasons for every drop."""

    trading_date: str = ""
    scan_mode: str = ""
    phase: str = ""
    universe_size: int = 0
    bars_fetched: int = 0
    bars_empty: int = 0
    quality_passed: int = 0
    liquidity_passed: int = 0
    typed: int = 0
    written: int = 0
    output_path: str | None = None
    run_id: str | None = None
    universe_counts: dict = field(default_factory=dict)
    sector_counts: dict = field(default_factory=dict)   # provider coverage + RS members/ranked
    history_counts: dict = field(default_factory=dict)  # per-date OHLCV 원장 write-through 결과
    # 시장 내부지표(W4-P0c) 관측 카운트 — A/D 분모·이평 분모·신고저 건수. 랭킹/사이징 무영향이며
    # 산출 실패는 ``{"sessions": n, "members": 0}`` 로만 남고 **사유**는 breadth SourceEvidence 가
    # 든다(카운터에 사유를 섞지 않는다 = provider 규약).
    breadth_counts: dict = field(default_factory=dict)
    intraday_requested: int = 0
    intraday_loaded: int = 0
    intraday_typed: int = 0
    # 분봉 예산을 받은 종목과 그 선택 근거(심볼·prior·저변동/RVOL percentile) — "왜 이 10 개였나"
    intraday_shortlist: list = field(default_factory=list)
    # 역행 강도(잔차 모멘텀) 축 카운트 — 횡단면 규모·rated·태그 건수(관측만·랭킹 무영향).
    factor_counts: dict = field(default_factory=dict)
    # 최종 선별 코호트의 섹터 분포(U-E 관측 카운터 — **차단 아님**). 섹터 라벨 자체는 후보 파일의
    # 행마다 이미 durable 하므로 여기서는 그 집계를 운영 카운터로 노출만 한다.
    selected_sector_counts: dict = field(default_factory=dict)
    drop_reasons: Counter = field(default_factory=Counter)
    # The funnel receipt stamped into the candidate file (None on the abort paths, which write
    # no file). Same shared contract as KR — see _build_scan_run_evidence.
    scan_run_evidence: ScanRunEvidence | None = None


def _completed_return_pct(bars: tuple[DailyBar, ...]) -> float | None:
    """Last completed session close-to-close return; never an opening-gap fact."""
    if len(bars) < 2 or bars[-2].close <= 0:
        return None
    return (bars[-1].close / bars[-2].close - 1.0) * 100.0


def _bar_revision(symbol: str, bar: DailyBar) -> str:
    payload = (
        f"{symbol}|{bar.date}|{bar.open}|{bar.high}|{bar.low}|{bar.close}|{bar.volume}"
    )
    return "us-eod-yf-" + hashlib.sha256(payload.encode()).hexdigest()[:24]


@dataclass(frozen=True)
class UsSleeveSelection:
    """슬리브 선별 1회 결과 — 어느 상한이 실제로 잘랐는지 분리 계상(quant 감사 U-7).

    구 코드는 슬리브 상한 컷과 최종 top_n 컷을 둘 다 ``top_n_cut`` 하나로 세어, 폭을 넓히려면
    무엇을 올려야 하는지가 운영 카운터로 보이지 않았다(2026-09-02 실측 = 후보 25 는 슬리브
    20+5 라 top_n 은 바인딩하지 않았다 — 그 사실이 카운터에 없었다).
    """

    selected: list
    sleeve_cap_cut: int   # 슬리브별 상한(swing/event/intraday top_n)에 잘린 수
    no_sleeve_type: int   # 어느 슬리브 타입에도 속하지 않아 선별 대상이 아니었던 수
    top_n_cut: int        # 슬리브 합집합을 최종 top_n 이 자른 수


def _select_strategy_top_k(results, config: UsScanConfig) -> UsSleeveSelection:
    """Select EOD swing, event, and real intraday cohorts with independent caps."""
    swing_types = {"SWING_TREND", "SWING_BREAKOUT"}
    swing = sorted(
        (r for r in results if swing_types & set(r.candidate_types)),
        key=lambda r: (-r.swing_score, -r.context_score, r.symbol),
    )[: config.swing_top_n]
    event = sorted(
        (r for r in results if "EVENT_DRIVEN" in r.candidate_types),
        key=lambda r: (-r.event_score, -r.context_score, r.symbol),
    )[: config.event_top_n]
    # STR-3(2026-09-15): ``INTRADAY_MOMENTUM`` 폐기 후 장중 코호트는 갭 지속(GAP_FOLLOW) 하나다.
    intraday_types = {"GAP_FOLLOW"}
    intraday = sorted(
        (r for r in results if intraday_types & set(r.candidate_types)),
        key=lambda r: (-r.intraday_score, -r.context_score, r.symbol),
    )[: config.intraday_top_n]
    selected_by_symbol = {r.symbol: r for r in (*swing, *event, *intraday)}
    sleeve_all = swing_types | {"EVENT_DRIVEN"} | intraday_types
    no_sleeve_type = sum(1 for r in results if not (sleeve_all & set(r.candidate_types)))
    selected = sorted(
        selected_by_symbol.values(),
        key=lambda r: (-r.context_score, r.symbol),
    )[: config.top_n]
    return UsSleeveSelection(
        selected=selected,
        sleeve_cap_cut=len(results) - no_sleeve_type - len(selected_by_symbol),
        no_sleeve_type=no_sleeve_type,
        top_n_cut=len(selected_by_symbol) - len(selected),
    )


def _intraday_shortlist(results, config: UsScanConfig):
    """분봉 예산(``intraday_probe_top_n``)을 받을 종목 — **일중 잠재력 prior 순**(U-A).

    구 코드는 완료일봉 ``context_score`` 순으로 골랐는데 그 점수의 8.0 가중 중 4.0 이
    ``risk``(저변동 역순, us_scout ``FAMILY_WEIGHTS``)+``trend`` 라서 **저변동 상위**가 분봉을
    받았다 — 2026-08-27~09-03 실측 36 심볼-일의 저변동 percentile 중앙 94.5(JNJ·RY·TD·PAA 류),
    gap 최대 1.77% · projected_rvol 최대 1.67 · from-open 최대 1.38% 로 S01/S04 임계
    (gap 2% · rvol 2 · from-open 2%) 도달 0/36. 즉 US DAY 슬리브 공백의 근본은 임계값도
    데이터 소스도 아니라 **누구에게 분봉을 받는가**였다.

    정렬 키만 바꾼다: ``context_score``·슬리브 선별·최종 랭킹·사이징은 손대지 않는다
    (``intraday_score`` 는 랭킹 가중 0이고 슬리브 정렬에는 분봉 증거가 있는 종목만 들어간다).
    """
    return sorted(
        results,
        key=lambda r: (-r.intraday_score, -r.context_score, r.symbol),
    )[: config.intraday_probe_top_n]


def _shortlist_receipt(shortlist) -> list[dict]:
    """왜 이 10 종목인지 사후 확인 가능한 근거 — 심볼·prior·저변동 percentile."""
    return [
        {
            "symbol": result.symbol,
            "rank": index,
            "intraday_prior": round(result.intraday_score, 2),
            "context_score": round(result.context_score, 2),
            "low_vol_pctile": (
                round(result.family_pctiles["risk"], 2)
                if "risk" in result.family_pctiles else None
            ),
            "rvol_pctile": (
                round(result.family_pctiles["volume"], 2)
                if "volume" in result.family_pctiles else None
            ),
        }
        for index, result in enumerate(shortlist, start=1)
    ]


def _enrich_intraday_results(
    results,
    evidence_by_symbol: dict[str, UsIntradayEvidence],
    *,
    meta: dict[str, dict],
    thresholds: UsIntradayThresholds,
):
    """Add actual-session types/scores/votes without changing completed-daily context scores."""
    projected_rvol_ranks = percentile_ranks([
        evidence_by_symbol.get(result.symbol).projected_rvol
        if result.symbol in evidence_by_symbol else None
        for result in results
    ])
    return_ranks = percentile_ranks([
        evidence_by_symbol.get(result.symbol).return_from_open_pct
        if result.symbol in evidence_by_symbol else None
        for result in results
    ])
    enriched = []
    typed_count = 0
    for index, result in enumerate(results):
        evidence = evidence_by_symbol.get(result.symbol)
        if evidence is None:
            enriched.append(result)
            continue
        additions = intraday_candidate_types(
            evidence,
            prior_high=meta[result.symbol]["prior_high"],
            corporate_action_suspected=(
                result.signals.corporate_action_suspected
                if result.signals is not None else False
            ),
            thresholds=thresholds,
        )
        types = tuple(dict.fromkeys((*result.candidate_types, *additions)))
        if additions:
            typed_count += 1
        score_parts = [
            value
            for value in (projected_rvol_ranks[index], return_ranks[index])
            if value is not None
        ]
        intraday_score = sum(score_parts) / len(score_parts) if score_parts else 50.0
        votes = (
            *result.votes,
            {
                "engine": "US_ACTUAL_OPEN_GAP",
                "family": "intraday",
                "raw": round(evidence.gap_pct, 6),
                "open": evidence.open,
                "prior_close": meta[result.symbol]["prior_close"],
            },
            {
                "engine": "US_TIME_ADJUSTED_RVOL",
                "family": "intraday",
                "raw": round(evidence.projected_rvol, 6),
                "elapsed_bars": evidence.completed_bars,
            },
            {
                "engine": "US_INTRADAY_MOMENTUM",
                "family": "intraday",
                "raw": round(evidence.return_from_open_pct, 6),
                "near_high_pct": round(evidence.near_session_high_pct, 6),
            },
        )
        enriched.append(replace(
            result,
            intraday_score=intraday_score,
            candidate_types=types,
            votes=votes,
            evidence_health="COMPLETE",
        ))
        meta[result.symbol].update({
            "capture_price": evidence.last,
            "capture_volume": int(evidence.volume),
            "bar_revision": evidence.bar_revision,
            "vwap": evidence.vwap,
            "orb_high": evidence.orb_high,
            "orb_low": evidence.orb_low,
            "orb_high_15m": evidence.orb_high_15m,
            "orb_low_15m": evidence.orb_low_15m,
            "origin": "US_INTRADAY_SCAN",
            "feature_revision": "us_intraday_actual_open_rvol_v1",
            "missing_capabilities": (
                ("premarket_bars",)
                if evidence.vwap is not None
                else ("premarket_bars", "vwap")
            ),
        })
    return enriched, typed_count


def _return_pct_nday(bars: tuple[DailyBar, ...], n: int) -> float | None:
    """N-session total return % over COMPLETED bars (look-ahead-safe: bars are already cut to
    completed sessions by us_gates). None on insufficient history / non-positive base — the
    sector-RS member builder omits such symbols (neutral, never fabricated)."""
    if n < 1 or len(bars) < n + 1:
        return None
    base = bars[-1 - n].close
    if base <= 0:
        return None
    return (bars[-1].close / base - 1.0) * 100.0


def _build_sector_rs_pctiles(
    sector_map: UsSectorMap,
    return_pct_by_symbol: dict[str, float],
    summary: UsScanSummary,
) -> dict[str, float]:
    """Cross-sectional sector RS for the liquid pass → {symbol: sector_rs_pctile 0-100}.

    Reuses the pure KR RS engine (``SectorRsLookup``): members aggregate by sector (cap-weighted
    N-day return), each sector's RS is ranked, and every member inherits its SECTOR's percentile
    (rank 1 = strongest → 100). A symbol whose sector is unranked (too few members) → omitted
    (neutral). Empty on no usable members. Surfaces member/ranked counts (observability)."""
    members = build_us_sector_members(sector_map, return_pct_by_symbol)
    lookup = SectorRsLookup(members)
    signals = lookup.sector_signals()
    summary.sector_counts = {
        **sector_map.counts,
        "rs_members": len(members),
        "rs_sectors_ranked": len(signals),
    }
    # Emit a sector_rs pctile ONLY when the cross-section is genuinely rankable per the shared
    # engine's own contract (``min_sectors_for_rank``, default 3 = also the is_leading/is_lagging
    # floor). Below that, one sector at 100 vs another at 0 is noise, and the engine considers the
    # cross-section unrankable — so we omit (neutral), never feed a degenerate binary into the
    # ranking. Production US (~12 sectors) always clears this; the guard bites only on a collapsed
    # universe (screener-coverage failure), where sector RS SHOULD go quiet. §3-J alignment.
    min_rank = SectorRsParams().min_sectors_for_rank
    out: dict[str, float] = {}
    for m in members:
        sig = lookup.get_sector_rs(m.symbol)
        if sig is None or sig.n_sectors < min_rank or not (1 <= sig.rank <= sig.n_sectors):
            continue
        out[m.symbol] = (sig.n_sectors - sig.rank) / (sig.n_sectors - 1) * 100.0
    return out


# ── funnel evidence (DK-4 2b) ────────────────────────────────────────────────────────────────
# The US funnel is stamped into the candidate file with the SAME shared contract as KR
# (``ScanRunEvidence``) so ONE desk strip renders both markets. Stage mapping (honest, no
# invented numbers):
#   universe_count  = listing symbols this pass requested bars for (post ETF/exchange filter)
#   filtered_count  = symbols that passed BOTH gates (quality look-ahead/staleness + liquidity)
#                     = ``liquidity_passed``. KR's filtered_count is likewise "survived the
#                     pre-scoring gates"; the US gates run as one per-symbol pass, and the
#                     per-stage losses stay individually visible in ``rejects``, so collapsing
#                     them into one funnel number hides nothing.
#   scout_count     = scored symbols that carry >=1 candidate type (``typed``) — the US scout
#                     pass, mirroring KR's scout_symbols.
#   candidate_count = rows actually written (the writer finalizes it from the file content).
# Ordering universe >= filtered >= scout is structural here (each stage is a subset of the
# previous one), which is exactly the contract's invariant.
_REJECT_STAGE_BY_PREFIX = {"quality": "DATA_QUALITY", "liquidity": "LIQUIDITY"}
_REJECT_ROUTES: dict[str, tuple[str, str]] = {
    "bars_missing": ("DATA_QUALITY", "MISSING_BARS"),
    "untyped_no_setup": ("SCOUT_SCORE", "NOT_PASSED"),
    "top_n_cut": ("RANKING", "TOP_N_CUT"),
    # 슬리브별 상한(swing/event/intraday)과 최종 top_n 은 서로 다른 운영 knob 이라 영수증도
    # 분리한다(quant 감사 U-7). stage/reason_code 는 자유 문자열 계약이고 데스크는 미등록
    # 코드를 verbatim 렌더한다 — 스키마 변경 없음.
    "sleeve_cap_cut": ("RANKING", "SLEEVE_CAP_CUT"),
    "no_sleeve_type": ("RANKING", "NO_SLEEVE_TYPE"),
    "intraday_evidence_missing": ("INTRADAY_ENRICHMENT", "SOURCE_UNAVAILABLE"),
    # 분봉 예산(intraday_probe_top_n)에 밀려 1분봉을 아예 못 받은 종목 수. 예산을 올릴지
    # 판단하려면 "몇 개가 후보였는데 예산에 잘렸나"가 보여야 한다.
    "intraday_not_shortlisted": ("INTRADAY_SHORTLIST", "MINUTE_BUDGET_CUT"),
    # 분봉은 받았지만 S01/S04 임계(gap·projected_rvol·from-open)에 못 미쳐 타입이 안 붙은 수.
    # 이 값이 없어서 "임계에 몇 개가 걸렸나"가 사후 확인 불가였다(2026-09-05 U-A 관측 구멍).
    "intraday_below_thresholds": ("INTRADAY_ENRICHMENT", "BELOW_THRESHOLDS"),
}
# us_gates reason heads → the desk's shared reason vocabulary (unknown codes render verbatim).
_REJECT_REASON_ALIASES = {"stale_tail": "STALE", "short_history": "INSUFFICIENT_HISTORY"}
# Counters that are NOT per-symbol drops must never become reject counts (unit mixing):
#   yf_failed_batches    = batches, not symbols (their symbols already land in bars_missing)
#   sector_rs_unavailable = a provider flag → surfaced as the sector SourceEvidence health
#   history_store_unavailable = a durable-write side effect failing; no symbol left the funnel
#   factor_momentum_unavailable = the residual-momentum observation axis failed to assemble; the
#                                 symbols stayed in the funnel (only the tags are absent, and the
#                                 factor SourceEvidence carries the reason)
#   *_abort / empty_*     = paths that return before any file is written
#   breadth_unavailable  = the market-internals observation axis failed to assemble; no symbol left
#                          the funnel (only provenance.market_context is absent, and the breadth
#                          SourceEvidence carries the reason)
_NON_SYMBOL_DROP_KEYS = frozenset({
    "yf_failed_batches",
    "breadth_unavailable",
    "factor_momentum_unavailable",
    "sector_rs_unavailable",
    "history_store_unavailable",
    "intraday_provider_unavailable",
    "empty_universe",
    "no_quality_bars_abort",
    "no_completed_session_in_window",
})

# 깊은(2y) 백필을 허용하는 최소 품질 통과율 = quality_passed / universe_size. 미만이면 그 패스는
# 열화로 보고 최신 1세션만 쓴다(감사 A7ⓐ). 0.5 = 원장 커버리지 floor(``MIN_ROW_COVERAGE``)와 같은
# 판정선 — floor 미만이면 어차피 날짜 파일이 만들어지지 않으므로 두 값을 갈라 두면 "쓰려고 했는데
# 안 써지는" 구간이 생긴다.
_HISTORY_MIN_PASS_RATE = 0.5


def _reject_receipts(drop_reasons: Counter) -> tuple[RejectEvidence, ...]:
    """Per-symbol funnel drops → durable stage/reason receipts (count>0 only, deterministic order)."""
    receipts: list[RejectEvidence] = []
    for key, count in sorted(drop_reasons.items()):
        if count <= 0 or key in _NON_SYMBOL_DROP_KEYS:
            continue
        if ":" in key:
            prefix, _, reason = key.partition(":")
            stage = _REJECT_STAGE_BY_PREFIX.get(prefix)
            if stage is None:
                continue
            reason_code = _REJECT_REASON_ALIASES.get(reason, reason).upper()
        else:
            route = _REJECT_ROUTES.get(key)
            if route is None:
                continue
            stage, reason_code = route
        receipts.append(RejectEvidence(stage=stage, reason_code=reason_code, count=count))
    return tuple(receipts)


def _build_scan_run_evidence(
    summary: UsScanSummary,
    *,
    run_id: str,
    pit_cutoff: str,
    candidate_count: int,
    data_quality: DataQuality,
    latest_completed_iso: str,
    sector_requested: bool,
    sector_map: UsSectorMap | None,
    intraday_requested: bool,
    factor_evidence: SourceEvidence | None = None,
    breadth_evidence: SourceEvidence | None = None,
) -> ScanRunEvidence:
    """Assemble the funnel receipt for one written scan pass.

    ``pit_cutoff`` also serves as started_at/completed_at: this pass has ONE injected clock
    instant (``now``) and inventing a second timestamp from the wall clock would both fake a
    duration and make reruns non-reproducible (KR does the same when given ``now_iso``)."""
    git_revision = current_git_sha()
    # yfinance status is produced as OK / WARN only (WARN = failed batches or stale tails) —
    # a hard outage aborts the scan before this point, so BROKEN is unreachable here.
    yf_stale = len(data_quality.stale_symbols)
    yf_degraded = data_quality.status != "OK"
    providers = [SourceEvidence(
        source=data_quality.provider or "yfinance",
        revision=f"bars:{data_quality.provider or 'yfinance'}:{latest_completed_iso}",
        as_of=pit_cutoff,
        health=EvidenceHealth.STALE if yf_degraded else EvidenceHealth.LIVE,
        # coverage = share of the universe that yielded fresh, usable completed bars; the
        # stale/missing symbols are exactly what is absent from it.
        coverage=(
            summary.quality_passed / summary.universe_size if summary.universe_size else 0.0
        ),
        blank_reason=(
            f"partial bar coverage: stale={yf_stale} missing_bars={summary.bars_empty} "
            f"failed_batches={summary.drop_reasons.get('yf_failed_batches', 0)}"
            if yf_degraded else None
        ),
    )]
    if sector_requested:
        rs_members = summary.sector_counts.get("rs_members", 0)
        providers.append(SourceEvidence(
            source="nasdaq_screener",
            revision=None,
            as_of=pit_cutoff if sector_map is not None else None,
            health=EvidenceHealth.LIVE if sector_map is not None else EvidenceHealth.BROKEN,
            coverage=(
                (rs_members / summary.liquidity_passed if summary.liquidity_passed else 0.0)
                if sector_map is not None else None
            ),
            blank_reason=(
                None if sector_map is not None
                else "sector screener fetch/parse failed — sector RS omitted (fail-soft)"
            ),
            error_code=None if sector_map is not None else "US_SECTOR_PROVIDER_UNAVAILABLE",
        ))
    # 역행 강도 축(S11-g) — 이 패스에서 잔차 모멘텀 횡단면이 실제로 살아 있었는지. 생산자가
    # 만든 evidence 를 **그대로** 싣는다(재판정 0): BROKEN=못 잼 · EMPTY=표본 미달 · STALE=벤치마크
    # spine 지연 · LIVE. 축이 죽어도 스캔은 계속되므로 이 사실이 파일에 남지 않으면 "오늘 리더가
    # 없었다"와 "오늘 못 쟀다"가 구분되지 않는다.
    if factor_evidence is not None:
        providers.append(factor_evidence)
    # 시장 내부지표 축(W4-P0c) — 생산자가 만든 evidence 를 **그대로** 싣는다(재판정 0):
    # BROKEN=못 잼 · EMPTY=표본 미달 · STALE=원장이 앵커보다 뒤 · LIVE. 이 사실이 파일에 없으면
    # "오늘 시장 폭이 좁았다"와 "오늘 못 쟀다"가 구분되지 않는다(factor 축과 같은 규약).
    if breadth_evidence is not None:
        providers.append(breadth_evidence)
    if intraday_requested:
        requested = summary.intraday_requested
        loaded = summary.intraday_loaded
        coverage = loaded / requested if requested else 0.0
        if loaded == requested and requested > 0:
            health = EvidenceHealth.LIVE
            blank_reason = None
            error_code = None
        elif loaded > 0:
            health = EvidenceHealth.STALE
            blank_reason = f"partial minute coverage: loaded={loaded} requested={requested}"
            error_code = "US_INTRADAY_PARTIAL"
        else:
            health = EvidenceHealth.BROKEN
            blank_reason = "no shortlisted symbol yielded complete regular-session minute bars"
            error_code = "US_INTRADAY_UNAVAILABLE"
        providers.append(SourceEvidence(
            source="kis_overseas_minute",
            revision="HHDFS76950200:1m:complete-only",
            as_of=pit_cutoff if loaded > 0 else None,
            health=health,
            coverage=coverage,
            blank_reason=blank_reason,
            error_code=error_code,
        ))
    return ScanRunEvidence(
        scan_run_id=run_id,
        market="US",
        scan_profile=US_SCAN_PROFILE,
        pit_cutoff=pit_cutoff,
        started_at=pit_cutoff,
        completed_at=pit_cutoff,
        generator_revision=f"git:{git_revision}" if git_revision else "git:unavailable",
        universe_count=summary.universe_size,
        filtered_count=summary.liquidity_passed,
        scout_count=summary.typed,
        candidate_count=candidate_count,
        providers=tuple(providers),
        rejects=_reject_receipts(summary.drop_reasons),
    )


def _build_sec_8k_event_axis(
    selected: list, event_index: Mapping[str, Any], *, now: datetime,
) -> dict[str, Any]:
    """선별 후보 × 8-K 사건 색인 → 파일 레벨 관측 축(가중 0 · 신규 콜 0).

    한 행 = 한 후보의 **가장 최근 관측가능한** 제출이며, ``filed_at_basis`` 가 그 시각의 성질을
    말한다(``SEC_ACCEPTANCE_EXACT`` = submissions 정본 · ``FILE_DATE_DISSEMINATION_CLOSE_BOUND``
    = 제출일 22:00 ET 보수 상한 → ``age_hours`` 과소평가). 사건이 없는 후보는 행을 만들지 않고,
    전원 무사건이면 **사유 문자열**을 남긴다(조용한 빈 배열 금지).
    """
    from stockbot.markets.us.sources.us_edgar_fts import (
        project_events_for_facts,
        read_8k_events,
    )

    rows: list[dict[str, Any]] = []
    for rank, result in enumerate(selected, start=1):
        events = read_8k_events("", result.symbol, now=now, payload=event_index)
        if not events:
            continue
        projection = project_events_for_facts(events)
        projection.pop("note", None)   # 계약 문구는 축 레벨에 한 번만 싣는다(행 반복 금지)
        projection.pop("analysis_unit", None)
        projection.pop("decision_weight", None)
        rows.append({"symbol": result.symbol, "rank": rank, **projection})
    generated_at = event_index.get("generated_at_utc") if isinstance(event_index, Mapping) else None
    health = event_index.get("health") if isinstance(event_index, Mapping) else None
    return {
        "rows": rows,
        "candidates_checked": len(selected),
        "index_generated_at_utc": generated_at if isinstance(generated_at, str) else None,
        "index_health": health.get("status") if isinstance(health, Mapping) else None,
        "blank_reason": (
            None if rows
            else "선별 후보 중 관측가능한 8-K 제출이 없다(색인 창 밖이거나 발행 자체가 없음)."
        ),
        "note": (
            "발행처 자기분류 사건유형이며 방향 정보가 없다(Item 2.02 = 실적을 냈다이지 "
            "좋았다가 아니다). 가중 0 — 랭킹·진입·사이징에 들어가지 않는다."
        ),
        "analysis_unit": "SYMBOL_EVENT",
        "decision_weight": 0.0,
    }


def run_us_scan(
    config: UsScanConfig,
    *,
    now: datetime,
    output_dir: Path,
    load_universe: Callable[[], NasdaqUniverse],
    fetch_bars: Callable[[list[str]], BulkBarsResult],
    load_sectors: Callable[[], UsSectorMap] | None = None,
    load_intraday: Callable[
        [list[UsIntradayRequest]], dict[str, UsIntradayEvidence]
    ] | None = None,
    calendar: UsTradingCalendar | None = None,
    history_store: UsMarketOhlcvStore | None = None,
    breadth_ledger: UsBreadthDailyLedger | None = None,
    load_benchmark: BenchmarkFetch | None = None,
    shortlist_receipt_out: dict[str, dict] | None = None,
    event_index: Mapping[str, Any] | None = None,
) -> UsScanSummary:
    """One full-universe scan pass. Returns the funnel summary; the candidate file is the artifact.

    ``load_sectors`` (optional, U3c) supplies the NASDAQ-screener sector + market-cap map for the
    cross-sectional sector RS family and the ``market_cap_usd`` stamp. It is FAIL-SOFT: if omitted
    or if the fetch/parse raises, the scan proceeds with no sector RS (byte-identical ranking to
    before) — sector context must never be able to block a scan (KR scan_runner discipline).

    ``load_intraday`` is invoked only in REGULAR phase and only with the bounded shortlist
    ranked by the completed-daily 일중 잠재력 prior (U-A — see ``_intraday_shortlist``). It is fail-soft: an unavailable KIS quote source leaves the daily scan intact.

    ``history_store`` (optional) persists THIS pass's already-fetched bulk into the per-date OHLCV
    ledger (no extra network, completed sessions only). Also FAIL-SOFT for the same reason: a disk
    problem in a durable side effect must never destroy the candidate output. Omitted → nothing is
    persisted and the scan is byte-identical to before.

    ``breadth_ledger`` (optional, W4-P0c) persists ONE immutable row per completed session for the
    market-internals snapshot this pass computed (``data/us/state/us_breadth_daily.json``). The
    snapshot itself is computed whenever the pass reaches the write-through point (재료 = 이미 받은
    벌크 = 신규 콜 0) and rides out on ``provenance.market_context``; the ledger only adds the
    forward-measurement substrate. Omitted → nothing is persisted, provenance is unchanged.

    ``load_benchmark`` (optional, S11-g) is the residual-momentum market series seam. Omitted → the
    factor adapter reads the SPY daily cache from disk (network 0). Tests inject a stub so the pass
    stays hermetic.

    ``shortlist_receipt_out`` (optional, S11-g) is filled with ``{symbol: shortlist receipt}``
    BEFORE ``load_intraday`` is called, so the caller's minute-fetch closure can stamp WHY each
    symbol got the budget into its own observation ledger (the summary only exists after the pass
    returns — too late for the per-symbol rows).

    ``event_index`` (optional, W11-A) is the already-collected ``us_8k_event_index.v1`` payload
    (``us_edgar_fts.refresh_us_8k_event_index`` writes it from the worker slot). Passing the
    PAYLOAD, not a fetcher, is the contract: this pass makes ZERO network calls for it, and the
    reader drops rows whose ``pit_observable_at_utc`` is still in the future (look-ahead lock).
    The projection lands on file-level ``provenance.sec_8k_event`` with ``decision_weight = 0.0`` —
    ranking, scores, sleeve selection and sizing are byte-identical with or without it. Omitted →
    the key is absent and the candidate file is byte-identical to before."""
    calendar = calendar or UsTradingCalendar()
    summary = UsScanSummary()
    phase = us_phase(now, calendar)
    summary.phase = str(phase)
    summary.scan_mode = _PHASE_TO_SCAN_MODE[phase]

    latest_completed = latest_completed_session(now, calendar)
    if latest_completed is None:
        summary.drop_reasons["no_completed_session_in_window"] += 1
        logger.warning("us_scan aborted: no completed US session in lookback window")
        return summary
    # 열린 거래일의 PRE/REGULAR/AFTER 스캔은 오늘 행동할 후보라 오늘 날짜를 쓴다. CLOSED는 휴일·주말
    # catch-up일 수 있으므로 현재 달력일을 쓰면 완료봉(직전 거래일)과 파일 날짜가 갈라진다.
    summary.trading_date = (
        latest_completed.isoformat()
        if phase is UsSessionPhase.CLOSED
        else market_trading_date("US", now)
    )

    universe = load_universe()
    summary.universe_size = len(universe.symbols)
    summary.universe_counts = dict(universe.counts)
    if not universe.symbols:
        summary.drop_reasons["empty_universe"] += 1
        logger.warning("us_scan aborted: empty universe (listing files unavailable?)")
        return summary

    bulk = fetch_bars([s.yf_symbol for s in universe.symbols])
    summary.bars_fetched = bulk.returned
    summary.bars_empty = len(bulk.empty_symbols)
    if bulk.failed_batches:
        summary.drop_reasons["yf_failed_batches"] += bulk.failed_batches
    summary.drop_reasons["bars_missing"] += len(bulk.empty_symbols)

    signal_sets = []
    adv_map: dict[str, float] = {}
    # 역행 강도 축(S11-g)의 횡단면 재료 = 이 패스가 **이미 들고 있는** 완료 일봉(신규 콜 0).
    # 값은 ``quality.bars`` tuple 을 그대로 참조한다(복사 0 — 6천 심볼 × 2y 를 두 벌 들면 메모리가
    # 배로 뛴다). 모집단은 유동성까지 통과한 종목이며 ADV 상위 ``factor_top_n`` 으로 다시 잘린다.
    factor_panel: dict[str, tuple[DailyBar, ...]] = {}
    meta: dict[str, dict] = {}
    ret_by_symbol: dict[str, float] = {}   # sector-RS horizon return per liquid symbol (U3c)
    stale_symbols: list[str] = []
    for sym in universe.symbols:
        bars = list(bulk.bars.get(sym.yf_symbol, ()))
        if not bars:
            continue
        quality = check_us_bars_quality(
            bars, latest_completed=latest_completed, min_bars=_QUALITY_MIN_BARS
        )
        if not quality.ok:
            summary.drop_reasons[f"quality:{(quality.reason or 'unknown').split(':')[0]}"] += 1
            if quality.reason and quality.reason.startswith("stale_tail"):
                stale_symbols.append(sym.symbol)
            continue
        summary.quality_passed += 1
        liquidity = check_us_liquidity(
            quality.bars, min_price_usd=config.min_price_usd, min_adv_usd=config.min_adv_usd
        )
        if not liquidity.ok:
            summary.drop_reasons[f"liquidity:{(liquidity.reason or 'unknown').split(':')[0]}"] += 1
            continue
        summary.liquidity_passed += 1
        adv_map[sym.symbol] = liquidity.adv20_usd or 0.0
        factor_panel[sym.symbol] = quality.bars
        completed_return = _completed_return_pct(quality.bars)
        # ATR14 는 후보 계약(atr_at_scan)과 일중 잠재력 prior 둘 다 쓴다 — 한 번만 계산해 나눠 쓴다.
        atr_at_scan = wilder_atr(quality.bars, 14)
        last_close = quality.bars[-1].close
        signal_sets.append(compute_signals(
            sym.symbol,
            quality.bars,
            completed_return_pct=completed_return,
            corporate_action_suspected=(
                completed_return is not None
                and abs(completed_return)
                >= config.thresholds.corporate_action_abs_return_pct
            ),
            atr_pct_14=(
                atr_at_scan / last_close * 100.0
                if atr_at_scan is not None and last_close > 0
                else None
            ),
        ))
        ret_n = _return_pct_nday(quality.bars, config.sector_rs_horizon_days)
        if ret_n is not None:
            ret_by_symbol[sym.symbol] = ret_n
        last_bar = quality.bars[-1]
        swing_support, _swing_resistance = nearest_swing_levels(
            quality.bars, last_bar.close
        )
        meta[sym.symbol] = {
            "capture_price": last_bar.close,
            "capture_volume": int(last_bar.volume),
            "bar_revision": _bar_revision(sym.symbol, last_bar),
            "prior_close": last_bar.close,
            "prior_high": last_bar.high,
            "prior_low": last_bar.low,
            "average_daily_volume20": (
                sum(bar.volume for bar in quality.bars[-20:]) / 20.0
            ),
            "excd": _KIS_EXCD_BY_LISTING_EXCHANGE.get(sym.exchange.upper()),
            "swing_support": swing_support,
            "atr_at_scan": atr_at_scan,
            "resistance_52w": (
                max(b.high for b in quality.bars[-_MOMENTUM_BARS:])
                if len(quality.bars) >= _MOMENTUM_BARS
                else None
            ),
            "vwap": None,
            "orb_high": None,
            "orb_low": None,
            "orb_high_15m": None,
            "orb_low_15m": None,
            "origin": "US_EOD_SCAN",
            "feature_revision": "us_eod_reliability_v2",
            "missing_capabilities": (
                "premarket_bars",
                "opening_price",
                "time_adjusted_volume",
            ),
        }

    # Low quality coverage on a NON-EMPTY universe is a source outage/degradation, not a real
    # "no setups today".  A single fresh ticker must never authorize replacement of an earlier
    # healthy same-date candidate file.
    pass_rate = summary.quality_passed / summary.universe_size
    if pass_rate < _HISTORY_MIN_PASS_RATE:
        summary.drop_reasons["low_quality_coverage_abort"] += 1
        if summary.quality_passed == 0:
            summary.drop_reasons["no_quality_bars_abort"] += 1
        logger.warning(
            "us_scan aborted: quality coverage %.1f%% (%d/%d) is below %.1f%% "
            "— preserving any prior candidate file",
            pass_rate * 100.0, summary.quality_passed, summary.universe_size,
            _HISTORY_MIN_PASS_RATE * 100.0,
        )
        return summary

    # write-through: the bulk this pass ALREADY holds becomes the durable per-date ledger. It runs
    # AFTER the quality loop (not before) for one reason only — the depth trigger below needs this
    # pass's quality pass-rate. The ledger content is unaffected: it is still keyed off ``bulk``
    # and still carries the WHOLE cross-section, gates included or not (the gates' job is to pick
    # today's candidates, not to decide what history is worth keeping). Keyed by the canonical
    # listing symbol (candidates/analysis/scorecard axis), NOT the yfinance form. Completed
    # sessions only (``latest_completed`` = the same look-ahead cut us_gates applies).
    # 이 패스의 완료-일봉 패널(canonical 심볼 축). 원장 write-through 와 시장 내부지표가 **같은**
    # dict 를 공유한다 — 두 번 만들면 5,500 심볼 × 500 봉짜리 사본이 둘이 된다.
    market_panel = {
        sym.symbol: bars
        for sym in universe.symbols
        if (bars := bulk.bars.get(sym.yf_symbol))
    }
    if history_store is not None:
        # 열화 패스에서는 깊은 백필 금지 — 불변 원장이라 더러운 첫 백필이 그 심볼들을 2y 전
        # 구간 영구 결측으로 동결한다. 최신 1세션만 쓰고, 깊은 백필은 깨끗한 패스가 온 날 마저
        # 채운다. 열화 판정을 ``failed_batches`` 하나로만 두었던 것이 감사 A7ⓐ 의 구멍이었다:
        # 2026-08-18 실측은 batch 실패 0(=깨끗 판정) 인데 stale 6,143/6,174 로 품질 통과율이
        # 0.5% 였다 — yfinance 가 **성공적으로** 낡은 봉을 돌려주는 열화 모드다. 그래서 배치
        # 실패와 **품질 통과율** 둘 중 하나라도 걸리면 얕은 백필로 내려간다.
        degraded = bool(bulk.failed_batches) or pass_rate < _HISTORY_MIN_PASS_RATE
        try:
            summary.history_counts = history_store.write_through(
                market_panel,
                latest_completed=latest_completed,
                fetched_at=now,
                requested_symbols=summary.universe_size,
                max_backfill_dates=(1 if degraded else None),
            ).as_counts()
        except (OSError, ValueError) as exc:
            summary.drop_reasons["history_store_unavailable"] += 1
            logger.warning("us_scan history write-through failed (fail-soft): %s", exc)

    # 시장 내부지표(W4-P0c) — DAY_LEVEL·가중 0·신규 콜 0. 재료는 방금 원장에 쓴 그 패널이고, 세션
    # 축은 원장 파일명(캘린더 소유자가 만든 사실)이다. 값은 후보 **행**이 아니라 **파일 레벨**
    # provenance 로만 나간다: 시장 전체 값을 후보별 축에 실으면 모든 행이 같은 값이 되고,
    # signal_unit_registry 가 금지한 "시장 타이밍의 종목 선별 edge 둔갑" 경로가 열린다.
    # FAIL-SOFT: 관측 축의 실패가 후보 생산을 막지 않는다(factor·sector 축과 같은 경계).
    breadth_evidence: SourceEvidence | None = None
    market_context: dict | None = None
    try:
        breadth = UsBreadthProvider(
            latest_completed.strftime("%Y%m%d"),
            bars_by_symbol=market_panel,
            store=history_store,
            computed_at_utc=now.astimezone(UTC).isoformat(),
        )
        breadth_snapshot = breadth.get_breadth_internals()
        breadth_evidence = breadth.source_evidence()
        market_context = breadth.market_context()
        summary.breadth_counts = breadth.counts()
        if breadth_snapshot is not None and breadth_ledger is not None:
            breadth_ledger.record(
                breadth_snapshot, panel_source=breadth.panel_source or ""
            )
    except (AttributeError, OSError, TypeError, ValueError) as exc:
        # 조립 경계는 factor 축(OSError/ValueError)보다 **한 칸 넓다**: 이 블록은 주입된
        # ``history_store`` 를 판독 seam 으로도 쓰므로, 그 seam 을 갖추지 않은 store 가 들어오면
        # AttributeError/TypeError 가 난다. 관측 축의 seam 불일치가 후보 생산을 죽이는 것은
        # 어떤 경우에도 허용되지 않으므로(=이 파일의 fail-soft red line) 사유를 남기고 넘어간다.
        summary.drop_reasons["breadth_unavailable"] += 1
        logger.warning("us_scan market breadth unavailable (fail-soft): %s", exc)

    # sector RS (U3c) — FAIL-SOFT: a screener fetch/parse failure or an injected-provider error
    # leaves sector RS absent (ranking byte-identical to before), never aborts the scan.
    sector_map: UsSectorMap | None = None
    sector_rs_pctiles: dict[str, float] = {}
    if load_sectors is not None:
        try:
            sector_map = load_sectors()
            sector_rs_pctiles = _build_sector_rs_pctiles(sector_map, ret_by_symbol, summary)
        except (UsSectorScreenerError, UsSectorParseError, OSError, ValueError) as exc:
            summary.drop_reasons["sector_rs_unavailable"] += 1
            logger.warning("us_scan sector RS unavailable (fail-soft): %s", exc)
            sector_map = None
            sector_rs_pctiles = {}

    results = score_cross_section(
        signal_sets, adv_map, thresholds=config.thresholds,
        sector_rs_pctiles=sector_rs_pctiles,
    )
    intraday_requested = phase is UsSessionPhase.REGULAR and load_intraday is not None
    if intraday_requested:
        shortlist = _intraday_shortlist(results, config)
        summary.intraday_shortlist = _shortlist_receipt(shortlist)
        if len(results) > len(shortlist):
            summary.drop_reasons["intraday_not_shortlisted"] += len(results) - len(shortlist)
        # 선택 근거를 후보 파일까지 durable 하게 — 요약(summary)은 프로세스와 함께 사라지므로
        # 파일에 남지 않으면 "왜 이 종목이 분봉을 받았나"는 사후 확인이 불가능하다. 이 vote 는
        # provider 성공 여부와 무관하게 찍힌다(실패해도 선택 사실은 남는다).
        receipt_by_symbol = {row["symbol"]: row for row in summary.intraday_shortlist}
        if shortlist_receipt_out is not None:
            # 호출자(러너)의 분봉 fetch 클로저가 자기 관측 원장 행에 선택 근거를 각인할 수 있도록
            # **load_intraday 호출 전에** 넘긴다.
            shortlist_receipt_out.clear()
            shortlist_receipt_out.update(receipt_by_symbol)
        results = [
            replace(result, votes=(*result.votes, {
                "engine": "US_INTRADAY_SHORTLIST",
                "family": "intraday",
                "pctile": receipt_by_symbol[result.symbol]["intraday_prior"],
                "raw": None,
                "shortlist_rank": receipt_by_symbol[result.symbol]["rank"],
                "low_vol_pctile": receipt_by_symbol[result.symbol]["low_vol_pctile"],
            }))
            if result.symbol in receipt_by_symbol else result
            for result in results
        ]
        requests = [
            UsIntradayRequest(
                symbol=result.symbol,
                prior_close=meta[result.symbol]["prior_close"],
                prior_high=meta[result.symbol]["prior_high"],
                prior_low=meta[result.symbol]["prior_low"],
                average_daily_volume20=meta[result.symbol]["average_daily_volume20"],
                excd=meta[result.symbol]["excd"],
            )
            for result in shortlist
        ]
        summary.intraday_requested = len(requests)
        try:
            evidence_by_symbol = load_intraday(requests)
        except Exception as exc:  # provider boundary: daily scan must remain available
            summary.drop_reasons["intraday_provider_unavailable"] += 1
            logger.warning("us_scan intraday provider unavailable (fail-soft): %s", exc)
            evidence_by_symbol = {}
        # A provider may return an unrelated symbol by mistake.  Do not let it enter the scan.
        requested_symbols = {request.symbol for request in requests}
        evidence_by_symbol = {
            symbol: evidence
            for symbol, evidence in evidence_by_symbol.items()
            if symbol in requested_symbols and evidence.symbol == symbol
        }
        summary.intraday_loaded = len(evidence_by_symbol)
        if len(evidence_by_symbol) < len(requests):
            summary.drop_reasons["intraday_evidence_missing"] += (
                len(requests) - len(evidence_by_symbol)
            )
        results, summary.intraday_typed = _enrich_intraday_results(
            results,
            evidence_by_symbol,
            meta=meta,
            thresholds=config.intraday_thresholds,
        )
        if summary.intraday_loaded > summary.intraday_typed:
            summary.drop_reasons["intraday_below_thresholds"] += (
                summary.intraday_loaded - summary.intraday_typed
            )
    typed = [r for r in results if r.candidate_types]
    summary.typed = len(typed)
    summary.drop_reasons["untyped_no_setup"] += len(results) - len(typed)
    selection = _select_strategy_top_k(typed, config)
    selected = selection.selected
    # 어느 상한이 바인딩했는지 분리 계상(quant 감사 U-7) — 0 인 축은 카운터에 넣지 않는다.
    if selection.sleeve_cap_cut:
        summary.drop_reasons["sleeve_cap_cut"] += selection.sleeve_cap_cut
    if selection.no_sleeve_type:
        summary.drop_reasons["no_sleeve_type"] += selection.no_sleeve_type
    if selection.top_n_cut:
        summary.drop_reasons["top_n_cut"] += selection.top_n_cut

    # ── 역행 강도(잔차 모멘텀 + 하락일 파티션) 배선 — S11-g ────────────────────────────────
    # **선별이 끝난 뒤**에 붙는다. 두 가지를 동시에 만족해야 하기 때문이다:
    #   ① 랭킹 무접촉 — family_pctiles·context_score·슬리브 선별·최종 top_n·사이징은 이 블록을
    #      지워도 byte-identical 이다(가중 0 · 아직 forward 미검증 · 원칙 E/G).
    #   ② 후보 커버리지 — 횡단면 모집단은 ADV 상위 ``factor_top_n`` 인데 **후보 대부분이 그 밖에
    #      있다**(2026-09-04 실측: 후보 24 중 ADV 상위 500 안은 4). 선별 후에 붙이면 그 25 종목을
    #      ``must_include`` 로 모집단에 넣어 "리더 아님"과 "못 쟀다"를 실제로 가를 수 있다.
    # 비선별 행은 파일에 쓰이지 않으므로 여기서 태그를 붙여도 durable 산출은 동일하다.
    # 어댑터는 fail-soft 지만(빌드 실패 = 빈 맵 + 사유) 조립도 한 번 더 감싼다 — 관측 축 하나가
    # 스캔을 죽이면 안 된다.
    factor_evidence: SourceEvidence | None = None
    rated_symbols: frozenset[str] = frozenset()
    try:
        factor_provider = UsFactorMomentumProvider(
            latest_completed.strftime("%Y%m%d"),
            bars_by_symbol=factor_panel,
            rank_by=adv_map,
            must_include=[r.symbol for r in selected],
            top_n=config.factor_top_n,
            history_calendar_days=config.factor_history_calendar_days,
            benchmark_fetch=load_benchmark,
        )
        selected = [
            replace(result, votes=(
                *result.votes,
                *factor_provider.tags(result.symbol),
                *(
                    (vote,)
                    if (vote := factor_provider.provenance_vote(result.symbol)) is not None
                    else ()
                ),
            ))
            for result in selected
        ]
        rated_symbols = frozenset(
            r.symbol for r in selected
            if factor_provider.get_residual_momentum(r.symbol) is not None
        )
        factor_evidence = factor_provider.source_evidence()
        summary.factor_counts = factor_provider.counts()
    except (OSError, ValueError) as exc:   # 조립 경계: 관측 축이 스캔을 막지 않는다
        summary.drop_reasons["factor_momentum_unavailable"] += 1
        logger.warning("us_scan residual momentum unavailable (fail-soft): %s", exc)

    status = "WARN" if (bulk.failed_batches or bulk.empty_symbols or stale_symbols) else "OK"
    data_quality = DataQuality(
        status=status, provider="yfinance", stale_symbols=tuple(stale_symbols)
    )
    def _cap_usd(symbol: str) -> float | None:
        if sector_map is None:
            return None
        row = sector_map.rows.get(symbol)
        return row.market_cap_usd if row is not None else None

    def _sector(symbol: str) -> str | None:
        """NASDAQ 스크리너 섹터 라벨을 그대로(사실값) — 미제공/공란은 None(날조 금지).

        provider 부재(fail-soft)·미수록 심볼·공란 셀 셋 다 None 이며, 소비처(계획 계층 섹터
        집중도 캡)는 None 을 "캡 미적용"으로 정직하게 처리한다 — 여기서 "UNKNOWN" 같은 합성
        라벨을 만들면 무관한 종목들이 한 버킷으로 묶여 캡이 엉뚱한 곳에서 바인딩한다.
        """
        if sector_map is None:
            return None
        row = sector_map.rows.get(symbol)
        if row is None or not row.sector.strip():
            return None
        return row.sector.strip()

    # U-E 섹터 편중 관측(차단 아님) — 선별 코호트가 한 섹터로 쏠렸는지 운영 카운터로 남긴다.
    # 라벨 자체는 후보 행마다 이미 durable 하므로 여기서는 집계만 하고 선별을 바꾸지 않는다.
    selected_sectors = Counter(
        label for label in (_sector(r.symbol) for r in selected) if label is not None
    )
    summary.selected_sector_counts = {
        "selected": len(selected),
        "labeled": sum(selected_sectors.values()),
        "unlabeled": len(selected) - sum(selected_sectors.values()),
        "distinct_sectors": len(selected_sectors),
        "top_sector": selected_sectors.most_common(1)[0][0] if selected_sectors else None,
        "top_sector_count": (
            selected_sectors.most_common(1)[0][1] if selected_sectors else 0
        ),
        "by_sector": dict(sorted(selected_sectors.items())),
    }

    def _us_playbook_score(result):
        """US 후보의 플레이북 채점(STR-17) — **KR 과 같은 채점기·같은 축 어휘**.

        차이는 어휘가 아니라 **입력 커버리지**다. US 에는 검색식/엔진 부여 층이 없어 후보에
        ``allowed_playbooks`` 가 비고(``us_candidate_writer`` 가 ``()`` 로 쓴다), confluence zone
        산출기도 없다 → 셋업은 ``matrix.representative_playbook`` 으로 고르고, 입력이 없는 축은
        전부 ``absent_data`` 로 분모에서 빠진다(0 점 강등 아님·원칙 D). 실제로 채점되는 축은
        대체로 거래량(rvol)·레벨 근접(level_distance)·섹터 RS 다 — 그 사실이 ``score_breakdown``
        에 그대로 남아 US 축 보강(DAT)이 무엇을 채워야 하는지 후보 파일에서 읽힌다.
        """
        playbook = next(
            (
                pb
                for ct in result.candidate_types
                if (pb := representative_playbook(ct)) is not None
            ),
            None,
        )
        if playbook is None:
            return None
        spec = resolve_strategy(playbook)
        if spec is None or not spec.score_axes:
            return None
        m = meta.get(result.symbol) or {}
        key_levels = {
            name: float(value)
            for name, value in (
                ("prior_high", m.get("prior_high")),
                ("prior_low", m.get("prior_low")),
                ("support", m.get("swing_support")),
                ("resistance", m.get("resistance_52w")),
                ("vwap", m.get("vwap")),
                ("orb_high", m.get("orb_high")),
                ("orb_low", m.get("orb_low")),
            )
            if isinstance(value, (int, float)) and not isinstance(value, bool)
        }
        raw_factors: dict[str, float] = {}
        srs = result.family_pctiles.get("sector_rs")
        if isinstance(srs, (int, float)) and not isinstance(srs, bool):
            raw_factors["sector_rs_pctile"] = float(srs)
        signals = result.signals
        return score_playbook(
            spec.score_axes,
            PlaybookScoreInput(
                playbook=playbook,
                archetype=spec.archetype,
                price=m.get("capture_price"),
                atr=m.get("atr_at_scan"),
                rvol=(signals.rvol_20 if signals is not None else None),
                raw_factors=raw_factors,
                votes=frozenset(v for v in result.votes if isinstance(v, str)),
                key_levels=key_levels,
                trigger_chain=spec.trigger_chain,
                # US 는 confluence zone 산출기가 없다 → level_strength 축은 결측(0 아님).
                support_zone_count=None,
                resistance_zone_count=None,
            ),
        )

    def _grade(result, playbook_score):
        """US 후보 등급(A/B/C) — 커널 산출기에 **US 어휘**를 먹인다(계산 이원화 0).

        5축(STR-17 플레이북 점수 축 포함) 중 미장에서 잴 수 있는 것은 3축이다: ①검색식 층이 US 엔
        없고(``screener_tags=None``) ②지지 confluence cohort 산출기도 없다(``support_zone_count=
        None``). 둘 다 0 점이 아니라 ``axes_missing`` 이며(원칙 D), 남는 축은 candidate_types·
        leadership·playbook_score 다 — 셋을 다 적중해야 절대 컷(A>=3축)에 닿으므로 A 는 여전히
        희소하지만 **구조적 불가는 아니다**(플레이북 점수 축이 생기기 전의 서술을 정정한다).
        커버리지 정규화를 하지 않는 이유는 커널 도크스트링이 소유한다(측정 안 된 축이 프리미엄이
        되는 것을 막는다). 리더십 축은 이 패스의 잔차 rating 유무로 "못 쟀다/미적중"을 가른다.
        """
        return compute_candidate_grade(
            [v for v in result.votes if isinstance(v, str)],
            result.candidate_types,
            support_zone_count=None,
            leadership_measured=result.symbol in rated_symbols,
            screener_tags=None,
            leader_tags=US_FACTOR_LEADER_TAGS,
            playbook_score=playbook_score.score if playbook_score is not None else None,
        )

    playbook_scores = {r.symbol: _us_playbook_score(r) for r in selected}
    inputs = [
        UsCandidateInput(
            result=r,
            candidate_grade=_grade(r, playbook_scores[r.symbol]),
            playbook_score=(
                playbook_scores[r.symbol].score if playbook_scores[r.symbol] is not None else None
            ),
            score_breakdown=(
                playbook_scores[r.symbol].to_dict()
                if playbook_scores[r.symbol] is not None
                else None
            ),
            capture_price=meta[r.symbol]["capture_price"],
            capture_volume=meta[r.symbol]["capture_volume"],
            bar_revision=meta[r.symbol]["bar_revision"],
            prior_close=meta[r.symbol]["prior_close"],
            prior_high=meta[r.symbol]["prior_high"],
            prior_low=meta[r.symbol]["prior_low"],
            swing_support=meta[r.symbol]["swing_support"],
            atr_at_scan=meta[r.symbol]["atr_at_scan"],
            resistance_52w=meta[r.symbol]["resistance_52w"],
            vwap=meta[r.symbol]["vwap"],
            orb_high=meta[r.symbol]["orb_high"],
            orb_low=meta[r.symbol]["orb_low"],
            orb_high_15m=meta[r.symbol]["orb_high_15m"],
            orb_low_15m=meta[r.symbol]["orb_low_15m"],
            origin=meta[r.symbol]["origin"],
            feature_revision=meta[r.symbol]["feature_revision"],
            missing_capabilities=meta[r.symbol]["missing_capabilities"],
            market_cap_usd=_cap_usd(r.symbol),
            sector=_sector(r.symbol),
        )
        for r in selected
    ]
    # ── 8-K 사건유형 축(W11-A) — **선별 후 · 랭킹 무접촉 · 신규 콜 0** ────────────────────
    # 재료는 워커 슬롯이 이미 모아 둔 durable 색인 payload 다. 판독기가 look-ahead 를 잠그므로
    # (``pit_observable_at_utc > now`` 행 폐기) 이 자리에서 미래 정보가 새어 들어올 수 없다.
    # 값은 후보 **행**이 아니라 파일 레벨 provenance 로 간다: 행에 실으면 rank/score 계산 입력과
    # 시각적으로 같은 층이 되고, 사건유형에는 방향 정보가 없어(Item 2.02 = 실적을 냈다) 그 자체가
    # edge 로 오독된다. FAIL-SOFT: 색인 손상·형식 이탈이 후보 생산을 막지 않는다.
    sec_8k_event: dict[str, Any] | None = None
    if event_index is not None:
        try:
            sec_8k_event = _build_sec_8k_event_axis(selected, event_index, now=now)
        except (AttributeError, KeyError, TypeError, ValueError) as exc:
            summary.drop_reasons["sec_8k_event_unavailable"] += 1
            logger.warning("us_scan 8-K event axis unavailable (fail-soft): %s", exc)
            sec_8k_event = {
                "rows": [],
                "blank_reason": f"8-K 사건 색인 투영 실패: {type(exc).__name__}",
                "analysis_unit": "SYMBOL_EVENT",
                "decision_weight": 0.0,
            }

    pit_cutoff = now.astimezone(UTC).isoformat()
    run_id = new_run_id()
    scan_run_evidence = _build_scan_run_evidence(
        summary,
        run_id=run_id,
        pit_cutoff=pit_cutoff,
        candidate_count=len(inputs),
        data_quality=data_quality,
        latest_completed_iso=latest_completed.isoformat(),
        sector_requested=load_sectors is not None,
        sector_map=sector_map,
        intraday_requested=intraday_requested,
        factor_evidence=factor_evidence,
        breadth_evidence=breadth_evidence,
    )
    dest, run_id = write_us_candidate_file(
        inputs,
        output_dir=output_dir,
        trading_date=summary.trading_date,
        scan_mode=summary.scan_mode,
        data_quality=data_quality,
        run_id=run_id,
        pit_cutoff=pit_cutoff,
        scan_run_evidence=scan_run_evidence,
        market_context=market_context,
        sec_8k_event=sec_8k_event,
    )
    summary.scan_run_evidence = scan_run_evidence
    summary.written = len(inputs)
    summary.output_path = str(dest)
    summary.run_id = run_id
    logger.info(
        "us_scan done: universe=%d bars=%d quality=%d liquidity=%d typed=%d written=%d -> %s",
        summary.universe_size, summary.bars_fetched, summary.quality_passed,
        summary.liquidity_passed, summary.typed, summary.written, dest.name,
    )
    if summary.intraday_shortlist:
        logger.info(
            "us_scan intraday shortlist (일중잠재력 prior 순, loaded=%d typed=%d): %s",
            summary.intraday_loaded, summary.intraday_typed, summary.intraday_shortlist,
        )
    logger.info("us_scan selected sector mix: %s", summary.selected_sector_counts)
    if summary.factor_counts:
        logger.info("us_scan residual momentum: %s", summary.factor_counts)
    if summary.breadth_counts:
        logger.info("us_scan market breadth: %s", summary.breadth_counts)
    return summary
