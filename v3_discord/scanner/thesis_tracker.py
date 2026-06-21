"""Watchlist thesis STATE MACHINE (scanner-side, trade-inert) — W2.

Pure transition logic that turns "yesterday's thesis map + today's ranked candidates" into the
updated thesis map. The durable store (W1, ``thesis_store.py``) is the data layer; this is the
overlay that decides WATCHING→READY→RETIRED, carries theses across days, dedups by trading_date,
trims/prunes for bounded growth, and renders a deterministic ``thesis_text``.

LOAD-BEARING INVARIANTS (mirror thesis_store's contract):
  - **trade-inert (원칙 G)**: this function only READS candidates and RETURNS a thesis map. It never
    mutates candidates, ranking, or emission. State (WATCHING/READY/days_tracked) is a label/measurement
    tag with ZERO influence on ranking/entry until forward edge is proven. READY is a LABEL, not a buy
    signal. W3 calls this AFTER write_candidate_file, so the candidate file stays the SSOT.
  - **idempotent under re-scan / lost-update (퀀트 MAJOR-5)**: re-running the same scan, or two
    overlapping same-day scans (PREMARKET+INTRADAY) re-deriving from the same prior file, must not
    double-count a day or corrupt state. ``seen_trading_dates`` is a set-deriving tuple (days_tracked
    is DERIVED, never incremented) and score_history is UPSERTED by (trading_date, scan_mode). Assumes
    serialized scans (single writer) per the store's atomic-rename contract.
  - **look-ahead-safe (퀀트 MAJOR-6)**: every transition uses only today's candidate fields + the prior
    record (all past/present). ``observed_at_utc`` (= the scan's created_at_utc) is persisted as the
    cohort anchor; no future bar is consulted. M1 cohort measurement gates on these anchors downstream.

Pure: stdlib + the W1 store + the candidate contract. No upward imports, no trader coupling.
"""
from __future__ import annotations

import math
from collections.abc import Iterable
from dataclasses import dataclass, field, replace
from datetime import date, datetime

from engine.shared.contracts.candidate_schema import CandidateItem
from v3_discord.scanner.thesis_store import (
    MAX_SCORE_HISTORY,
    ThesisRecord,
    ThesisScorePoint,
    ThesisState,
)

__all__ = [
    "DEFAULT_BLOCK_RISK_TAGS",
    "DEFAULT_MATURATION_TAGS",
    "ThesisTrackerConfig",
    "build_thesis_text",
    "update_thesis_tracking",
]

# Chart-maturation vocabulary — the EXACT positive engine_votes strings a specialist emits when a
# long setup has fired/matured (pullback in, support-hold, squeeze-fire, reversal, breakout-ready).
# Confirmed verbatim from v3_discord/scanner/specialists/adapters.py (the *_DETECTED / *_NEAR_PIVOT /
# CONNORS_RSI_*OVERSOLD / ANCHORED_VWAP_* / MTF_ALIGNED votes). Excludes neutral/negative tokens
# (*_NOT_EVALUATED, *_EVALUATED_FALSE, *_OVERBOUGHT, ANCHORED_VWAP_ABOVE/BELOW_BOTH) and all
# signal_enrichment risk/lagging tags. LABEL-ONLY: this set never gates ranking/entry (원칙 G).
DEFAULT_MATURATION_TAGS = frozenset({
    "VCP_NEAR_PIVOT",
    "OVERSOLD_REVERSAL_DETECTED",
    "GAPDOWN_RECLAIM_DETECTED",
    "GAP_UP_CONTINUATION_DETECTED",
    "MOMENTUM_52W_BREAKOUT_DETECTED",
    "POCKET_PIVOT_DETECTED",
    "BB_SQUEEZE_BREAKOUT_DETECTED",
    "TTM_SQUEEZE_FIRE_DETECTED",
    "VOLUME_MONEY_SURGE_DETECTED",
    "VOLUME_DRYUP_PULLBACK_DETECTED",
    "PULLBACK_52W_DETECTED",
    "TAIL_REVERSION_DETECTED",
    "CONNORS_RSI_STRONG_OVERSOLD",
    "CONNORS_RSI_OVERSOLD",
    "ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT",
    "ANCHORED_VWAP_LOW_ANCHOR_REVERSAL",
    "ANCHORED_VWAP_RECLAIM",
    "MTF_ALIGNED",
})

# Block-grade negative disclosure (DART): delisting / embezzlement / audit-refusal / default /
# trading-halt. Verbatim from signal_enrichment.TAG_DISCLOSURE_BLOCK_RISK. A live trading-halt /
# 관리종목 is already removed upstream by the R1 KIS-status HARD filter (kis_stock_status_provider)
# BEFORE the candidate file is written, so it never reaches this store — this tag is the
# per-candidate hard-negative that survives into engine_votes and retires a thesis.
DEFAULT_BLOCK_RISK_TAGS = frozenset({"DISCLOSURE_BLOCK_RISK"})


@dataclass(frozen=True)
class ThesisTrackerConfig:
    """Thresholds for the thesis state machine. All label-only — no order-path effect (원칙 G).

    Day deltas are CALENDAR days between ISO trading_dates (pure stdlib, no trading-calendar
    dependency); defaults tolerate a normal weekend gap. ``retention_days`` MUST be >= ``stale_days``
    so a record is RETIRED (stale) before it is pruned.
    """

    ready_min_days: int = 3        # distinct trading days tracked before READY is reachable
    stale_days: int = 5            # calendar days since last_seen → RETIRED (≈ a weekend + 3 sessions)
    retention_days: int = 30       # calendar days since last_seen → prune RETIRED record entirely
    maturation_tags: frozenset[str] = field(default_factory=lambda: DEFAULT_MATURATION_TAGS)
    block_risk_tags: frozenset[str] = field(default_factory=lambda: DEFAULT_BLOCK_RISK_TAGS)
    max_score_history: int = MAX_SCORE_HISTORY   # score_history trim cap (single source = store)

    def __post_init__(self) -> None:
        if self.ready_min_days < 1:
            raise ValueError(f"ready_min_days must be >= 1, got {self.ready_min_days}")
        if self.stale_days < 1:
            raise ValueError(f"stale_days must be >= 1, got {self.stale_days}")
        if self.retention_days < self.stale_days:
            raise ValueError(
                f"retention_days ({self.retention_days}) must be >= stale_days ({self.stale_days}) "
                "— a thesis must RETIRE before it is pruned"
            )
        if self.max_score_history < 1:
            raise ValueError(f"max_score_history must be >= 1, got {self.max_score_history}")
        if not self.maturation_tags:
            raise ValueError("maturation_tags must be non-empty — an empty set makes READY unreachable")


_DEFAULT_CONFIG = ThesisTrackerConfig()


def _dedup_preserve_order(items: Iterable[str]) -> tuple[str, ...]:
    """Order-preserving dedup (dict.fromkeys), matching candidate_ranker's engine_votes contract."""
    return tuple(dict.fromkeys(items))


def build_thesis_text(
    candidate: CandidateItem, days_tracked: int, maturation_present: frozenset[str] | set[str]
) -> str:
    """Deterministic, honest-None thesis line. No LLM, no fabrication.

    Renders only segments that are actually present (omit absent ones): archetype (candidate_types),
    support level (key_levels.support), the matured tags seen, and days tracked. Sorted where a set
    is involved so the same candidate always renders the same string (idempotent).
    """
    segments: list[str] = []
    if candidate.candidate_types:
        segments.append("/".join(candidate.candidate_types))
    support = candidate.key_levels.support
    if support is not None and math.isfinite(support):
        # KR-won price (integer tick). ``:.0f`` not ``:g`` — :g loses won-level precision and emits
        # scientific notation for prices >= 1,000,000 won (real KR names trade above 1M). isfinite
        # guard: the candidate schema's _opt_price admits NaN/inf (NaN<=0, inf<=0 are both False), so
        # without it "honest-None" would render a fabricated "support nan"/"support inf" segment.
        segments.append(f"support {support:.0f}")
    if maturation_present:
        segments.append("+".join(sorted(maturation_present)))
    segments.append(f"tracked {days_tracked}d")
    return "; ".join(segments)


def _upsert_score_history(
    history: tuple[ThesisScorePoint, ...], point: ThesisScorePoint, cap: int
) -> tuple[ThesisScorePoint, ...]:
    """Upsert today's observation, keyed by (trading_date, scan_profile or scan_mode): a later scan with
    the same key REPLACES the prior point — so re-running a scan is idempotent, and the 4 same-day
    INTRADAY_HOT re-scans (all scan_profile="intraday_hot") collapse to the LATEST intraday snapshot.
    The key uses scan_PROFILE (falling back to scan_mode when "") NOT bare scan_mode: NXT_AFTER and
    CLOSE_REVIEW both fold to scan_mode="CLOSE", so a mode-only key would let a same-day NXT scan overwrite
    the regular CLOSE point (cohort corruption); the finer profile key keeps distinct profiles distinct
    while still collapsing same-profile re-scans. PREMARKET/INTRADAY/CLOSE profiles stay distinct (<=N
    points/day). This DELIBERATELY trades intraday density for multi-day depth: the watchlist's unit is the
    trading DAY and M1 cohorts measure day-level forward returns, so under ``cap`` we keep more DAYS of
    history rather than more intraday snapshots. The result is sorted by ``observed_at_utc`` and trimmed to
    the chronologically NEWEST ``cap`` points — so "most recent" is true even when an older trading_date is
    backfilled out of order, and a downstream M1 trajectory consumer can read it positionally w/o re-sorting."""
    new_key = (point.trading_date, point.scan_profile or point.scan_mode)
    kept = [p for p in history if (p.trading_date, p.scan_profile or p.scan_mode) != new_key]
    kept.append(point)
    # Sort by the tz-aware observed_at_utc (validated on construction) so order is genuine chronology,
    # not insertion order; then keep the newest ``cap`` (bounds file growth without dropping recent days).
    kept.sort(key=lambda p: datetime.fromisoformat(p.observed_at_utc))
    if len(kept) > cap:
        kept = kept[-cap:]
    return tuple(kept)


def _decide_state_seen_today(
    merged: ThesisRecord, tags: frozenset[str], config: ThesisTrackerConfig
) -> ThesisState:
    """State for a symbol present in TODAY's candidates (precedence is load-bearing).

    1. block-risk tag → RETIRED (thesis broken; outranks everything, even a prior READY).
    2. already READY → stay READY (READY is an achieved milestone; not demoted by one tag-less day).
    3. prior state was RETIRED → WATCHING only (a re-emerged thesis must RE-MATURE; never jumps straight
       back to READY). This gives a cool-down so a name RETIRED by a block-risk disclosure cannot flash
       READY the day its DART tag rolls off the 90-day window — keeping recently-impaired names out of
       the M1 READY cohort.
    4. days_tracked >= ready_min_days AND a maturation tag present → READY (promotion).
    5. otherwise → WATCHING (fresh, continued, or RETIRED→WATCHING revival).

    Rules 2 (sticky READY) and 3 (RETIRED→WATCHING-only revival) extend the design's literal transition
    table to avoid a re-emerging symbol being stuck RETIRED forever, to avoid noisy READY flapping, and
    to keep impaired names out of the READY cohort — all label-only (원칙 G), flagged for the M1 gate.
    """
    if tags & config.block_risk_tags:
        return ThesisState.RETIRED
    if merged.state is ThesisState.READY:
        return ThesisState.READY
    if merged.state is ThesisState.RETIRED:
        return ThesisState.WATCHING
    if merged.days_tracked >= config.ready_min_days and (tags & config.maturation_tags):
        return ThesisState.READY
    return ThesisState.WATCHING


def update_thesis_tracking(
    prior: dict[str, ThesisRecord],
    candidates: Iterable[CandidateItem],
    *,
    trading_date: str,
    observed_at_utc: str,
    scan_mode: str,
    scan_profile: str = "",
    config: ThesisTrackerConfig = _DEFAULT_CONFIG,
) -> dict[str, ThesisRecord]:
    """Merge today's ranked candidates into the durable thesis map and run the state machine.

    Args:
        prior: thesis map loaded from WatchlistStore (cold boot → ``{}``).
        candidates: today's ranked CandidateItems (read-only; never mutated).
        trading_date: the scan's trading_date (ISO YYYY-MM-DD) — the day key (NOT created_at).
        observed_at_utc: the scan's created_at_utc (tz-aware ISO) — the look-ahead cohort anchor.
        scan_mode: legacy candidate.v1 enum (PREMARKET / INTRADAY / CLOSE).
        scan_profile: finer ScanProfile id (e.g. "nxt_after" vs "close_review", both scan_mode="CLOSE").
            The score-history upsert key is (trading_date, scan_profile or scan_mode) — so same-day NXT
            and regular scans don't overwrite each other. "" (legacy/on-demand) falls back to scan_mode.
        config: thresholds (label-only).

    Returns:
        The NEW thesis map to persist. Carries over prior theses not seen today (retire when stale,
        prune when past retention). Pure and deterministic: same inputs → byte-identical output.
    """
    today = date.fromisoformat(trading_date)
    new_records: dict[str, ThesisRecord] = {}
    seen_symbols: set[str] = set()

    for cand in candidates:
        sym = cand.symbol
        seen_symbols.add(sym)
        tags = frozenset(cand.engine_votes)
        point = ThesisScorePoint(
            trading_date=trading_date,
            observed_at_utc=observed_at_utc,
            scan_mode=scan_mode,
            rank=cand.rank,
            context_score=cand.context_score,
            intraday_potential_score=cand.intraday_potential_score,
            engine_votes_summary=_dedup_preserve_order(cand.engine_votes),
            scan_profile=scan_profile,
        )
        prior_rec = prior.get(sym)
        if prior_rec is None:
            merged = ThesisRecord(
                symbol=sym,
                first_seen=trading_date,
                first_seen_at_utc=observed_at_utc,
                last_seen=trading_date,
                seen_trading_dates=(trading_date,),
                state=ThesisState.WATCHING,
                thesis_text="",
                score_history=(point,),
                last_updated_utc=observed_at_utc,
            )
        else:
            merged = replace(
                prior_rec,
                # last_seen: ISO-date lexicographic order == chronological → string max is correct
                # and robust even if an older trading_date is re-scanned (backfill).
                last_seen=max(prior_rec.last_seen, trading_date),
                seen_trading_dates=_dedup_preserve_order(
                    (*prior_rec.seen_trading_dates, trading_date)
                ),
                score_history=_upsert_score_history(
                    prior_rec.score_history, point, config.max_score_history
                ),
                last_updated_utc=observed_at_utc,
            )

        state = _decide_state_seen_today(merged, tags, config)
        thesis_text = build_thesis_text(cand, merged.days_tracked, tags & config.maturation_tags)
        new_records[sym] = replace(merged, state=state, thesis_text=thesis_text)

    # Carry over prior theses NOT in today's scan. A thesis must always pass THROUGH the RETIRED
    # measurement state before it is pruned (thesis_store keeps RETIRED records for M1 cohorts), so we
    # prune only a record that is ALREADY RETIRED (from a prior scan) and past retention. This is
    # robust to retention_days == stale_days and to gappy scan schedules: a stale WATCHING/READY record
    # is first flipped to RETIRED (and kept), then dropped on a later scan — never pruned without
    # having been observed RETIRED at least once.
    for sym, rec in prior.items():
        if sym in seen_symbols:
            continue
        delta_days = (today - date.fromisoformat(rec.last_seen)).days
        if delta_days <= config.stale_days:
            new_records[sym] = rec  # within stale window → unchanged
        elif rec.state is ThesisState.RETIRED and delta_days > config.retention_days:
            continue  # prune: already retired AND past retention → drop entirely (bound growth)
        elif rec.state is ThesisState.RETIRED:
            new_records[sym] = rec  # retired but within retention → kept for measurement cohorts
        else:
            new_records[sym] = replace(rec, state=ThesisState.RETIRED)  # stale → retire (kept)

    return new_records
