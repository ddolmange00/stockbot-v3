"""Network-free corrections of immutable, pinned company research in the analysis lake.

Legacy analyses without a completed daily basis must use
``reprocess_completed_daily_analyses``. This appends a retrospective child, recalculates
indicators/levels/drawdown, archives completed inputs without moving chart pointers, and
preserves the parent verbatim. Its benchmark remains unavailable without a PIT receipt.

``refill_company_technicals`` fills only missing technicals of completed-basis documents.
Any supplied benchmark must be historical evidence whose availability the caller verified;
joining dates alone does not prove that a current cache was available at the old cutoff.
Rejected documents remain unchanged with explicit reasons. Neither path trades or runs a bot.
"""
from __future__ import annotations

import collections
import hashlib
import json
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field, replace
from datetime import datetime
from pathlib import Path

from stockbot.analysis.build_company_analysis import (
    compute_drawdown_from_high,
    content_analysis_id,
    derive_technicals,
    with_derived_technicals,
)
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import SessionResolver, completed_daily_series
from stockbot.shared.contracts.chart_series import ChartSeries, ChartSeriesContractError
from stockbot.shared.contracts.company_analysis import (
    AnalysisReprocessingReceipt,
    CompanyAnalysis,
    CompanyAnalysisContractError,
    DerivedMetrics,
    parse_company_analysis,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence

#: ``symbol -> (benchmark_label, {date: close})`` — the analysis producer's benchmark choice.
BenchmarkFor = Callable[[str], tuple[str | None, Mapping[str, float] | None]]

SKIP_UNREADABLE = "unreadable_json"
SKIP_CONTRACT = "analysis_contract_error"
SKIP_NOT_ROUND_TRIP = "analysis_not_round_trip"
SKIP_PATH_IDENTITY = "stored_identity_mismatch"
SKIP_NO_MARKET_SNAPSHOT = "no_market_snapshot"
SKIP_CHART_MISSING = "chart_revision_missing"
SKIP_CHART_UNREADABLE = "chart_revision_unreadable"
SKIP_CHART_IDENTITY = "chart_identity_mismatch"
SKIP_CHART_AFTER_CUTOFF = "chart_after_pit_cutoff"
SKIP_NOT_DERIVABLE = "no_technicals_derivable"
SKIP_NOT_PINNED = "technicals_not_pinned_by_usable_evidence"
SKIP_CHANGED = "changed_during_refill"
SKIP_DAILY_BASIS_REQUIRED = "completed_daily_reprocessing_required"
DAILY_REPROCESS_POLICY = "completed_daily_reprocessing.v1"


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
    for texts in store.bucket_texts(market):
        updates: list[CompanyAnalysis] = []
        for symbol, text in texts:
            examined += 1
            try:
                raw = json.loads(text)
            except ValueError:
                raw = None
            if not isinstance(raw, dict):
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
            if (analysis.identity.market, analysis.identity.symbol) != (market, symbol):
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
            if snapshot.daily_basis is None:
                # The legacy path cannot silently derive indicators from forming daily bars.
                skipped[SKIP_DAILY_BASIS_REQUIRED].append(symbol)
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
                # A producer run may have stored a newer analysis meanwhile: nothing to refill then
                # (the refill keeps the old ``pit_cutoff``, so it would not be current anyway).
                current = store.load_text(market, symbol)
                if current is None or json.loads(current).get("analysis_id") != analysis.analysis_id:
                    skipped[SKIP_CHANGED].append(symbol)
                    continue
                updates.append(updated)
            refilled.append(symbol)
        if updates:
            # One commit per bucket (a bucket's documents are one partition), never one per document.
            store.save_many(updates)
    # A bucket at a time reads the symbols bucket by bucket: the result is stated in symbol order.
    return TechnicalsRefillResult(
        examined=examined,
        already_present=already,
        refilled=tuple(sorted(refilled)),
        skipped={reason: tuple(sorted(symbols)) for reason, symbols in skipped.items()},
    )


def with_completed_daily_basis(
    analysis: CompanyAnalysis, raw: ChartSeries, *, reprocessed_at: str,
    resolve_session: SessionResolver | None = None, calendar_revision: str | None = None,
) -> tuple[CompanyAnalysis, ChartSeries | None]:
    """Recalculate only bar-dependent research, keeping the parent and its cutoff immutable.

    A cached benchmark without a historical availability receipt is deliberately not reused.
    This correction is labelled retrospective and must not impersonate a past decision.
    """
    snapshot = analysis.market_snapshot
    if (snapshot is None or raw.bar_set_id != snapshot.bar_revision
            or (raw.market, raw.symbol) != (analysis.identity.market, analysis.identity.symbol)
            or _utc(raw.as_of) > _utc(analysis.pit_cutoff)):
        raise CompanyAnalysisContractError("reprocessing input is not the parent's pinned PIT chart")
    child, basis = completed_daily_series(
        raw, resolve_session=resolve_session, calendar_revision=calendar_revision
    )
    bar_revision = child.bar_set_id if child else raw.bar_set_id
    snapshot = replace(snapshot, bar_revision=bar_revision, daily_basis=basis)
    technicals = derive_technicals(child, snapshot, benchmark_label=None, benchmark_closes=None)
    old_metrics = analysis.derived_metrics
    reasons = dict(old_metrics.blank_reasons) if old_metrics else {
        "preferred_spread": "original_analysis_missing_preferred_spread",
        "market_cap": "original_analysis_missing_market_cap",
    }
    reasons.pop("drawdown", None)
    drawdown = compute_drawdown_from_high(child, snapshot.price) if child else None
    if drawdown is None:
        reasons["drawdown"] = basis.blank_reason or "completed_daily_bars_unavailable"
    metrics_revision = "daily_metrics_" + hashlib.sha256(json.dumps(
        [analysis.analysis_id, basis.revision, DAILY_REPROCESS_POLICY], separators=(",", ":")
    ).encode()).hexdigest()[:24]
    metrics = DerivedMetrics(
        as_of=old_metrics.as_of if old_metrics else raw.as_of,
        source_revision=metrics_revision, bar_revision=bar_revision, drawdown=drawdown,
        preferred_spread=old_metrics.preferred_spread if old_metrics else None,
        market_cap=old_metrics.market_cap if old_metrics else None,
        blank_reasons=tuple(sorted(reasons.items())),
    )
    pins = (raw.bar_set_id, bar_revision, basis.calendar_revision, basis.revision)
    sections = []
    price_pinned = False
    metrics_pinned = False
    for item in analysis.evidence.sections:
        if (item.section in {"price_bars", "price_supply"}
                and item.health in {EvidenceHealth.LIVE, EvidenceHealth.STALE}
                and raw.bar_set_id in (item.revision, *item.member_revisions)):
            price_pinned = True
            sections.append(replace(item, member_revisions=tuple(dict.fromkeys((*item.member_revisions, *pins)))))
        elif item.section == "derived_metrics":
            metrics_pinned = True
            sections.append(SourceEvidence(
                source=DAILY_REPROCESS_POLICY, section="derived_metrics", revision=metrics_revision,
                as_of=metrics.as_of, health=EvidenceHealth.STALE,
                member_revisions=tuple(dict.fromkeys(
                    (*((item.revision,) if item.revision else ()), *item.member_revisions, *pins)
                )), blank_reason=basis.blank_reason,
            ))
        else:
            sections.append(item)
    if not price_pinned:
        raise CompanyAnalysisContractError("reprocessing raw chart is not pinned by usable evidence")
    if not metrics_pinned:
        sections.append(SourceEvidence(
            source=DAILY_REPROCESS_POLICY, section="derived_metrics", revision=metrics_revision,
            as_of=metrics.as_of, health=EvidenceHealth.STALE,
            member_revisions=tuple(dict.fromkeys(pins)), blank_reason=basis.blank_reason,
        ))
    manifest_hash = hashlib.sha256(json.dumps(
        [item.to_dict() for item in sections], sort_keys=True, ensure_ascii=False, separators=(",", ":")
    ).encode()).hexdigest()[:24]
    evidence = replace(analysis.evidence, evidence_set_id=f"evidence_{manifest_hash}", sections=tuple(sections))
    missing = tuple(dict.fromkeys((*analysis.missing_capabilities,
                                  "benchmark_pit_receipt_for_reprocessing",
                                  *(("completed_daily_technicals",) if technicals is None else ()))))
    updated = replace(
        analysis, revision=analysis.revision + "+" + DAILY_REPROCESS_POLICY,
        evidence=evidence, market_snapshot=snapshot, technicals=technicals, derived_metrics=metrics,
        missing_capabilities=missing,
        reprocessing=AnalysisReprocessingReceipt(
            parent_analysis_id=analysis.analysis_id, reprocessed_at=reprocessed_at,
            policy_revision=DAILY_REPROCESS_POLICY, basis_revision=basis.revision,
        ),
        # The contract requires a distinct child even before its final content address is known.
        analysis_id="pending_reprocessed_analysis",
    )
    body = updated.to_dict()
    body.pop("schema_version")
    body.pop("analysis_id")
    return replace(updated, analysis_id=content_analysis_id(body)), child


def reprocess_completed_daily_analyses(
    observe_dir: str | Path, market: str, *, reprocessed_at: str,
    symbols: tuple[str, ...] | None = None, dry_run: bool = False,
) -> TechnicalsRefillResult:
    """Network-free correction of current legacy research; archive children, then append analyses.

    Publishing is not globally atomic. Old scores must be rejected by their analysis-id pin until
    regenerated. No chart latest pointer or original analysis is changed by this operation.
    """
    store, charts = CompanyAnalysisStore(observe_dir), ChartSeriesStore(observe_dir)
    market = market.upper()
    selected = set(symbols) if symbols is not None else None
    examined = already = 0
    skipped: dict[str, list[str]] = collections.defaultdict(list)
    refilled: list[str] = []
    for texts in store.bucket_texts(market):
        updates: list[CompanyAnalysis] = []
        children: list[ChartSeries] = []
        for symbol, text in texts:
            if selected is not None and symbol not in selected:
                continue
            examined += 1
            try:
                analysis = parse_company_analysis(json.loads(text))
                if (analysis.identity.market, analysis.identity.symbol) != (market, symbol):
                    skipped[SKIP_PATH_IDENTITY].append(symbol)
                    continue
                if not _round_trips(analysis):
                    skipped[SKIP_NOT_ROUND_TRIP].append(symbol)
                    continue
                snapshot = analysis.market_snapshot
                if snapshot is None:
                    skipped[SKIP_NO_MARKET_SNAPSHOT].append(symbol)
                    continue
                if snapshot.daily_basis is not None:
                    already += 1
                    continue
                raw = charts.load_by_id(snapshot.bar_revision)
                if raw is None:
                    skipped[SKIP_CHART_MISSING].append(symbol)
                    continue
                updated, child = with_completed_daily_basis(analysis, raw, reprocessed_at=reprocessed_at)
            except (CompanyAnalysisContractError, ChartSeriesContractError, ValueError, TypeError) as exc:
                skipped[f"reprocessing_refused:{type(exc).__name__}:{exc}"].append(symbol)
                continue
            if not dry_run:
                # Exact text comparison preserves concurrent producer changes, including same-cutoff versions.
                if store.load_text(market, symbol) != text:
                    skipped[SKIP_CHANGED].append(symbol)
                    continue
                updates.append(updated)
                if child is not None:
                    children.append(child)
            refilled.append(symbol)
        if updates:
            charts.archive_many(tuple(children))
            store.save_many(updates)
    # A bucket at a time reads the symbols bucket by bucket: the result is stated in symbol order.
    return TechnicalsRefillResult(examined, already, tuple(sorted(refilled)),
                                 {reason: tuple(sorted(items)) for reason, items in skipped.items()})


__all__ = [
    "TechnicalsRefillResult",
    "refill_company_technicals",
    "reprocess_completed_daily_analyses",
    "with_completed_daily_basis",
]
