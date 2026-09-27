"""Re-apply the technicals derivation to stored CompanyAnalysis revisions that lack it (no network).

Until 2026-09-27 the candidate-pinned analysis path (``scripts/analyze_stock.py``
``_candidate_market_loader``) read and checked the pinned ``ChartSeries`` but did not hand it to
``produce_company_analysis``, so those analyses stored ``technicals=null`` (662 of 682 KR analyses)
while the KIS-direct path's carried RSI/Bollinger/levels/beta. Producing them again would repeat
the DART/news/KIS calls; the technicals depend only on the analysis' pinned bar revision (plus the
market benchmark closes on those bars' dates), which the chart store keeps immutably
(``by_id/<bar_set_id>.json``).

For each stored analysis of a market whose ``technicals`` is null this reads the series its
``market_snapshot.bar_revision`` pins, derives the block with
:func:`stockbot.analysis.build_company_analysis.derive_technicals` (the producer's own chain) and
saves a new revision (:func:`with_derived_technicals`: same evidence and ``pit_cutoff``, revision
marked ``+technicals_refill.v1``, ``analysis_id`` recomputed from the new content). No future
information enters: the bars are the pinned ones (a series whose ``as_of`` is after the analysis'
``pit_cutoff`` is refused) and the benchmark is joined on those bars' dates only.

A document that cannot be refilled is left as it is and counted under a reason.
"""
from __future__ import annotations

import collections
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from stockbot.analysis.build_company_analysis import (
    content_analysis_id,
    with_derived_technicals,
)
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.shared.contracts.chart_series import ChartSeriesContractError
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysis,
    CompanyAnalysisContractError,
    parse_company_analysis,
)
from stockbot.shared.paths import company_analysis_dir, company_analysis_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state

#: ``symbol -> (benchmark_label, {date: close})`` — the analysis producer's benchmark choice.
BenchmarkFor = Callable[[str], tuple[str | None, Mapping[str, float] | None]]

SKIP_UNREADABLE = "unreadable_json"
SKIP_CONTRACT = "analysis_contract_error"
SKIP_NOT_ROUND_TRIP = "analysis_not_round_trip"
SKIP_PATH_IDENTITY = "file_name_identity_mismatch"
SKIP_NO_MARKET_SNAPSHOT = "no_market_snapshot"
SKIP_CHART_MISSING = "chart_revision_missing"
SKIP_CHART_UNREADABLE = "chart_revision_unreadable"
SKIP_CHART_IDENTITY = "chart_identity_mismatch"
SKIP_CHART_AFTER_CUTOFF = "chart_after_pit_cutoff"
SKIP_NOT_DERIVABLE = "no_technicals_derivable"
SKIP_NOT_PINNED = "technicals_not_pinned_by_usable_evidence"
SKIP_CHANGED = "changed_during_refill"


@dataclass(frozen=True)
class TechnicalsRefillResult:
    examined: int
    already_present: int
    refilled: tuple[str, ...]
    skipped: Mapping[str, tuple[str, ...]] = field(default_factory=dict)

    def summary(self) -> str:
        reasons = " ".join(
            f"{reason}={len(symbols)}" for reason, symbols in sorted(self.skipped.items())
        )
        return (
            f"examined={self.examined} already_present={self.already_present} "
            f"refilled={len(self.refilled)} skipped={sum(map(len, self.skipped.values()))}"
            + (f" ({reasons})" if reasons else "")
        )


def _utc(value: str) -> datetime:
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def _round_trips(analysis: CompanyAnalysis) -> bool:
    """The parsed document re-serialises to the content its ``analysis_id`` addresses."""
    body = analysis.to_dict()
    body.pop("schema_version")
    body.pop("analysis_id")
    return content_analysis_id(body) == analysis.analysis_id


def refill_company_technicals(
    observe_dir: str | Path,
    market: str,
    *,
    benchmark_for: BenchmarkFor,
    dry_run: bool = False,
) -> TechnicalsRefillResult:
    """Refill ``technicals`` of every stored ``market`` analysis that lacks it (see module doc)."""
    observe = Path(observe_dir)
    store = CompanyAnalysisStore(observe)
    charts = ChartSeriesStore(observe)
    market = market.upper()
    examined = already = 0
    refilled: list[str] = []
    skipped: dict[str, list[str]] = collections.defaultdict(list)
    for path in sorted(company_analysis_dir(observe).glob(f"{market}_*.json")):
        symbol = path.stem[len(market) + 1 :]
        examined += 1
        raw = read_json_state(path)
        if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE or not isinstance(
            raw, dict
        ):
            skipped[SKIP_UNREADABLE].append(symbol)
            continue
        if raw.get("technicals") is not None:
            already += 1
            continue
        try:
            analysis = parse_company_analysis(raw)
        except (CompanyAnalysisContractError, ValueError, TypeError):
            skipped[SKIP_CONTRACT].append(symbol)
            continue
        if company_analysis_path(
            observe, analysis.identity.market, analysis.identity.symbol
        ) != path:
            skipped[SKIP_PATH_IDENTITY].append(symbol)
            continue
        if not _round_trips(analysis):
            # Rewriting would also change blocks this job does not own.
            skipped[SKIP_NOT_ROUND_TRIP].append(symbol)
            continue
        snapshot = analysis.market_snapshot
        if snapshot is None:
            skipped[SKIP_NO_MARKET_SNAPSHOT].append(symbol)
            continue
        try:
            series = charts.load_by_id(snapshot.bar_revision)
        except (ChartSeriesContractError, ValueError, TypeError):
            skipped[SKIP_CHART_UNREADABLE].append(symbol)
            continue
        if series is None:
            skipped[SKIP_CHART_MISSING].append(symbol)
            continue
        if series.symbol != analysis.identity.symbol or series.market != analysis.identity.market:
            skipped[SKIP_CHART_IDENTITY].append(symbol)
            continue
        if _utc(series.as_of) > _utc(analysis.pit_cutoff):
            skipped[SKIP_CHART_AFTER_CUTOFF].append(symbol)
            continue
        label, closes = benchmark_for(analysis.identity.symbol)
        try:
            updated = with_derived_technicals(
                analysis, series, benchmark_label=label, benchmark_closes=closes
            )
        except CompanyAnalysisContractError:
            skipped[SKIP_NOT_PINNED].append(symbol)
            continue
        if updated is None:
            skipped[SKIP_NOT_DERIVABLE].append(symbol)
            continue
        if not dry_run:
            # A producer run may have replaced the file meanwhile: never overwrite a newer one.
            current = read_json_state(path)
            if not isinstance(current, dict) or current.get("analysis_id") != analysis.analysis_id:
                skipped[SKIP_CHANGED].append(symbol)
                continue
            store.save(updated)
        refilled.append(symbol)
    return TechnicalsRefillResult(
        examined=examined,
        already_present=already,
        refilled=tuple(refilled),
        skipped={reason: tuple(symbols) for reason, symbols in skipped.items()},
    )


__all__ = ["TechnicalsRefillResult", "refill_company_technicals"]
