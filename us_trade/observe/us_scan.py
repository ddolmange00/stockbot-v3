"""US scan orchestrator v1 — universe → gates → scout → candidate file (U3).

One pass, injected dependencies only (client/calendar/clock) — every stage is a pure
module this file wires, mirroring the KR funnel ROLE (scan_orchestrator) without its
namespace (layer boundary). Funnel counts are first-class output: every drop has a
reason and every cap is surfaced (no silent caps).

Look-ahead discipline: daily history is requested UP TO the latest COMPLETED session and
the quality gate enforces that the newest bar IS that session — a partial today-bar can
never feed momentum/RVOL math.
"""
from __future__ import annotations

import logging
from collections import Counter
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from trade.shared.contracts.candidate_schema import DataQuality
from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import UsSessionPhase
from trade.shared.utils.time_utils import market_trading_date

from us_trade.observe.providers.kis_us_quote_feed import (
    US_EXCHANGE_CODES,
    fetch_us_daily_bars_paged,
)
from us_trade.observe.us_candidate_writer import (
    UsCandidateInput,
    write_us_candidate_file,
)
from us_trade.observe.us_gates import check_us_bars_quality, check_us_liquidity
from us_trade.observe.us_market_clock import latest_completed_session, us_phase
from us_trade.observe.us_scout import (
    UsScoutThresholds,
    compute_signals,
    score_cross_section,
)
from us_trade.observe.us_universe import UsUniverseParams, build_us_universe

logger = logging.getLogger(__name__)

_MOMENTUM_BARS = 252
# history request floor: momentum(252) + skip-month margin — 3 BYMD pages (~100 bars each)
_HISTORY_MIN_BARS = 260
_HISTORY_MAX_PAGES = 4
# quality floor: RVOL20 needs 21 completed bars; shorter history is not a data DEFECT,
# deeper signals simply stay absent-neutral (scout discipline)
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

    universe: UsUniverseParams
    thresholds: UsScoutThresholds = field(default_factory=UsScoutThresholds)
    deep_limit: int = 150   # symbols given the 3-page history budget (rate-limit conscious)
    top_n: int = 25         # candidate pass width (wide net — research §1)
    min_adv_usd: float = 10e6
    min_price_usd: float = 1.0


@dataclass
class UsScanSummary:
    """Funnel observability — one line per stage, reasons for every drop."""

    trading_date: str = ""
    scan_mode: str = ""
    phase: str = ""
    universe_size: int = 0
    deep_scanned: int = 0
    deep_skipped_by_cap: int = 0
    quality_passed: int = 0
    liquidity_passed: int = 0
    typed: int = 0
    written: int = 0
    output_path: str | None = None
    run_id: str | None = None
    drop_reasons: Counter = field(default_factory=Counter)


def run_us_scan(
    client: KisReadOnlyClient,
    calendar: UsTradingCalendar,
    config: UsScanConfig,
    *,
    now: datetime,
    output_dir: Path,
) -> UsScanSummary:
    """One full scan pass. Returns the funnel summary; the candidate file is the artifact."""
    summary = UsScanSummary()
    phase = us_phase(now, calendar)
    summary.phase = str(phase)
    summary.scan_mode = _PHASE_TO_SCAN_MODE[phase]
    summary.trading_date = market_trading_date("US", now)

    latest_completed = latest_completed_session(now, calendar)
    if latest_completed is None:
        summary.drop_reasons["no_completed_session_in_window"] += 1
        logger.warning("us_scan aborted: no completed US session in lookback window")
        return summary
    end_yyyymmdd = latest_completed.strftime("%Y%m%d")

    universe = build_us_universe(client, config.universe)
    summary.universe_size = len(universe.rows)
    for excd in universe.truncated_exchanges:
        summary.drop_reasons[f"universe_truncated:{excd}"] += 1
    for excd in universe.empty_exchanges:
        summary.drop_reasons[f"universe_empty:{excd}"] += 1
    if universe.funds_excluded:
        summary.drop_reasons["universe_fund_etp"] += universe.funds_excluded

    deep_rows = universe.rows[: config.deep_limit]
    summary.deep_scanned = len(deep_rows)
    summary.deep_skipped_by_cap = max(0, len(universe.rows) - len(deep_rows))
    if summary.deep_skipped_by_cap:
        logger.info(
            "us_scan deep cap: %d of %d universe rows get history (US_SCAN_DEEP_LIMIT)",
            len(deep_rows), len(universe.rows),
        )

    signal_sets = []
    adv_map: dict[str, float] = {}
    meta: dict[str, dict] = {}
    stale_symbols: list[str] = []
    for row in deep_rows:
        bars = fetch_us_daily_bars_paged(
            client,
            row.symbol,
            end_yyyymmdd=end_yyyymmdd,
            min_bars=_HISTORY_MIN_BARS,
            max_pages=_HISTORY_MAX_PAGES,
            # a row without a KNOWN venue must fall back to the NAS→NYS→AMS scan, not
            # pin a junk EXCD (검수 #2: "?" pin은 KIS error → 심볼 통째 드롭이 됐다)
            excd=row.excd if row.excd in US_EXCHANGE_CODES else None,
        )
        quality = check_us_bars_quality(
            bars, latest_completed=latest_completed, min_bars=_QUALITY_MIN_BARS
        )
        if not quality.ok:
            summary.drop_reasons[f"quality:{(quality.reason or 'unknown').split(':')[0]}"] += 1
            if quality.reason and quality.reason.startswith("stale_tail"):
                stale_symbols.append(row.symbol)
            continue
        summary.quality_passed += 1
        liquidity = check_us_liquidity(
            quality.bars,
            min_price_usd=config.min_price_usd,
            min_adv_usd=config.min_adv_usd,
        )
        if not liquidity.ok:
            summary.drop_reasons[f"liquidity:{(liquidity.reason or 'unknown').split(':')[0]}"] += 1
            continue
        summary.liquidity_passed += 1
        adv_map[row.symbol] = liquidity.adv20_usd or 0.0
        signal_sets.append(
            compute_signals(row.symbol, quality.bars, gap_pct=row.rate)
        )
        last_bar = quality.bars[-1]
        meta[row.symbol] = {
            "capture_price": row.last,
            "capture_volume": int(row.tvol),
            "prior_high": last_bar.high,
            "prior_low": last_bar.low,
            "resistance_52w": (
                max(b.high for b in quality.bars[-_MOMENTUM_BARS:])
                if len(quality.bars) >= _MOMENTUM_BARS
                else None
            ),
        }

    results = score_cross_section(signal_sets, adv_map, thresholds=config.thresholds)
    typed = [r for r in results if r.candidate_types]
    summary.typed = len(typed)
    summary.drop_reasons["untyped_no_setup"] += len(results) - len(typed)
    typed.sort(key=lambda r: (-r.context_score, r.symbol))
    selected = typed[: config.top_n]
    if len(typed) > len(selected):  # 검수 #3: top_n 컷도 사유 카운트(관측 대칭)
        summary.drop_reasons["top_n_cut"] += len(typed) - len(selected)

    status = "WARN" if (universe.truncated_exchanges or universe.empty_exchanges or stale_symbols) else "OK"
    data_quality = DataQuality(
        status=status, provider="kis_us", stale_symbols=tuple(stale_symbols)
    )
    inputs = [
        UsCandidateInput(
            result=r,
            capture_price=meta[r.symbol]["capture_price"],
            capture_volume=meta[r.symbol]["capture_volume"],
            prior_high=meta[r.symbol]["prior_high"],
            prior_low=meta[r.symbol]["prior_low"],
            resistance_52w=meta[r.symbol]["resistance_52w"],
        )
        for r in selected
    ]
    dest, run_id = write_us_candidate_file(
        inputs,
        output_dir=output_dir,
        trading_date=summary.trading_date,
        scan_mode=summary.scan_mode,
        data_quality=data_quality,
    )
    summary.written = len(inputs)
    summary.output_path = str(dest)
    summary.run_id = run_id
    logger.info(
        "us_scan done: universe=%d deep=%d quality=%d liquidity=%d typed=%d written=%d -> %s",
        summary.universe_size, summary.deep_scanned, summary.quality_passed,
        summary.liquidity_passed, summary.typed, summary.written, dest.name,
    )
    return summary
