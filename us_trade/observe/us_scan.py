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
output: every drop has a reason, every silent yfinance drop is surfaced.

Look-ahead discipline: bars are fetched with ~2y history; the quality gate cuts any bar dated after
the latest COMPLETED US session and requires the newest remaining bar to BE that session, so a
partial/lagging bar can never feed momentum/RVOL math.
"""
from __future__ import annotations

import hashlib
import logging
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path

from trade.shared.contracts.candidate_schema import DataQuality
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.quant.sector_rs import SectorRsLookup, SectorRsParams
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import UsSessionPhase
from trade.shared.utils.time_utils import market_trading_date

from us_trade.observe.providers.nasdaq_universe import NasdaqUniverse, UsUniverseParams
from us_trade.observe.providers.us_sector_provider import (
    UsSectorMap,
    UsSectorParseError,
    UsSectorScreenerError,
    build_us_sector_members,
)
from us_trade.observe.providers.yf_bar_provider import BulkBarsResult
from us_trade.observe.us_candidate_writer import UsCandidateInput, write_us_candidate_file
from us_trade.observe.us_gates import check_us_bars_quality, check_us_liquidity
from us_trade.observe.us_market_clock import latest_completed_session, us_phase
from us_trade.observe.us_scout import (
    UsScoutThresholds,
    compute_signals,
    score_cross_section,
)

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


@dataclass(frozen=True)
class UsScanConfig:
    """Scan knobs (env-sourced by the runner; validated dataclasses downstream)."""

    universe: UsUniverseParams = field(default_factory=UsUniverseParams)
    thresholds: UsScoutThresholds = field(default_factory=UsScoutThresholds)
    top_n: int = 25          # candidate pass width (wide net — research §1)
    swing_top_n: int = 20    # EOD trend/52w/sector sleeve cap
    event_top_n: int = 5     # completed-session continuation observation cap
    min_adv_usd: float = 10e6
    min_price_usd: float = 1.0
    # sector-RS return horizon (U3c): the per-symbol N-session total return that feeds each
    # sector's cap-weighted RS. 21 sessions (~1 month) = the standard sector-rotation momentum
    # window (Asness-Moskowitz-Pedersen 2013) — a 1-day return is too noisy to rank sectors.
    sector_rs_horizon_days: int = 21

    def __post_init__(self) -> None:
        for name in ("top_n", "swing_top_n", "event_top_n", "sector_rs_horizon_days"):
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
    drop_reasons: Counter = field(default_factory=Counter)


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


def _select_strategy_top_k(results, config: UsScanConfig):
    """Select EOD swing and completed-session event cohorts with independent caps."""
    swing_types = {"SWING_TREND", "SWING_BREAKOUT"}
    swing = sorted(
        (r for r in results if swing_types & set(r.candidate_types)),
        key=lambda r: (-r.swing_score, -r.context_score, r.symbol),
    )[: config.swing_top_n]
    event = sorted(
        (r for r in results if "EVENT_DRIVEN" in r.candidate_types),
        key=lambda r: (-r.event_score, -r.context_score, r.symbol),
    )[: config.event_top_n]
    selected_by_symbol = {r.symbol: r for r in (*swing, *event)}
    return sorted(
        selected_by_symbol.values(),
        key=lambda r: (-r.context_score, r.symbol),
    )[: config.top_n]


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


def run_us_scan(
    config: UsScanConfig,
    *,
    now: datetime,
    output_dir: Path,
    load_universe: Callable[[], NasdaqUniverse],
    fetch_bars: Callable[[list[str]], BulkBarsResult],
    load_sectors: Callable[[], UsSectorMap] | None = None,
    calendar: UsTradingCalendar | None = None,
) -> UsScanSummary:
    """One full-universe scan pass. Returns the funnel summary; the candidate file is the artifact.

    ``load_sectors`` (optional, U3c) supplies the NASDAQ-screener sector + market-cap map for the
    cross-sectional sector RS family and the ``market_cap_usd`` stamp. It is FAIL-SOFT: if omitted
    or if the fetch/parse raises, the scan proceeds with no sector RS (byte-identical ranking to
    before) — sector context must never be able to block a scan (KR scan_runner discipline)."""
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
        completed_return = _completed_return_pct(quality.bars)
        signal_sets.append(compute_signals(
            sym.symbol,
            quality.bars,
            completed_return_pct=completed_return,
            corporate_action_suspected=(
                completed_return is not None
                and abs(completed_return)
                >= config.thresholds.corporate_action_abs_return_pct
            ),
        ))
        ret_n = _return_pct_nday(quality.bars, config.sector_rs_horizon_days)
        if ret_n is not None:
            ret_by_symbol[sym.symbol] = ret_n
        last_bar = quality.bars[-1]
        meta[sym.symbol] = {
            "capture_price": last_bar.close,
            "capture_volume": int(last_bar.volume),
            "bar_revision": _bar_revision(sym.symbol, last_bar),
            "prior_high": last_bar.high,
            "prior_low": last_bar.low,
            "resistance_52w": (
                max(b.high for b in quality.bars[-_MOMENTUM_BARS:])
                if len(quality.bars) >= _MOMENTUM_BARS
                else None
            ),
        }

    # ZERO quality bars on a NON-EMPTY universe = a data-source failure (yfinance outage, or
    # the EOD daily bar not yet posted so every symbol reduces to stale_tail), NOT a real "no
    # setups today" — a live market always has liquid, fresh names. Writing an honest-empty file
    # here would os.replace over an earlier GOOD same-date scan, destroying it. Abort, preserve.
    if summary.quality_passed == 0:
        summary.drop_reasons["no_quality_bars_abort"] += 1
        logger.warning(
            "us_scan aborted: 0 quality bars on a %d-symbol universe (data outage / EOD not posted) "
            "— preserving any prior candidate file", summary.universe_size,
        )
        return summary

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
    typed = [r for r in results if r.candidate_types]
    summary.typed = len(typed)
    summary.drop_reasons["untyped_no_setup"] += len(results) - len(typed)
    selected = _select_strategy_top_k(typed, config)
    if len(typed) > len(selected):
        summary.drop_reasons["top_n_cut"] += len(typed) - len(selected)

    status = "WARN" if (bulk.failed_batches or stale_symbols) else "OK"
    data_quality = DataQuality(
        status=status, provider="yfinance", stale_symbols=tuple(stale_symbols)
    )
    def _cap_usd(symbol: str) -> float | None:
        if sector_map is None:
            return None
        row = sector_map.rows.get(symbol)
        return row.market_cap_usd if row is not None else None

    inputs = [
        UsCandidateInput(
            result=r,
            capture_price=meta[r.symbol]["capture_price"],
            capture_volume=meta[r.symbol]["capture_volume"],
            bar_revision=meta[r.symbol]["bar_revision"],
            prior_high=meta[r.symbol]["prior_high"],
            prior_low=meta[r.symbol]["prior_low"],
            resistance_52w=meta[r.symbol]["resistance_52w"],
            market_cap_usd=_cap_usd(r.symbol),
        )
        for r in selected
    ]
    dest, run_id = write_us_candidate_file(
        inputs,
        output_dir=output_dir,
        trading_date=summary.trading_date,
        scan_mode=summary.scan_mode,
        data_quality=data_quality,
        pit_cutoff=now.astimezone(UTC).isoformat(),
    )
    summary.written = len(inputs)
    summary.output_path = str(dest)
    summary.run_id = run_id
    logger.info(
        "us_scan done: universe=%d bars=%d quality=%d liquidity=%d typed=%d written=%d -> %s",
        summary.universe_size, summary.bars_fetched, summary.quality_passed,
        summary.liquidity_passed, summary.typed, summary.written, dest.name,
    )
    return summary
