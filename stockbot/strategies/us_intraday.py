"""Pure US regular-session evidence for bounded intraday scan enrichment.

The full US universe remains a cheap completed-daily-bar scan.  This module only evaluates the
small shortlist selected by that pass, and it accepts already-fetched KIS minute bars so tests and
signal math have no network side effects.

KIS labels overseas minute bars on the exchange-local ET axis.  The newest row can still be
forming, therefore every calculation below first removes rows whose minute has not completed at
``now``.  Missing opening bars or insufficient history produce a refusal (``UsIntradayBuild``
with a ``reason``) rather than a guessed opening price or time-adjusted volume.

U-D adds the observation ledger at the bottom of this module.  The scan only keeps the symbols
that cleared the thresholds, and the candidate file is overwritten by every REGULAR slot, so the
raw measurements behind the DAY lane used to vanish.  ``append_us_intraday_evidence`` persists one
row per probed symbol per slot -- including the ones that produced no evidence at all -- which is
the only first-party basis for recalibrating the thresholds later.  The signal kernel above stays
pure; the append is deliberately isolated in its own section and never called from it.
"""
from __future__ import annotations

import hashlib
import math
from dataclasses import asdict, dataclass
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.us.calendar.us_session import ET, US_REGULAR_OPEN
from stockbot.markets.us.sources.kis_us_quote_feed import UsMinuteBar
from stockbot.shared.contracts.bar_integrity import (
    CODE_INCOMPLETE_OPENING_RANGE,
    CODE_INSUFFICIENT_COMPLETED_BARS,
    CODE_MISSING_OPENING_BAR,
)
from stockbot.shared.paths import us_intraday_evidence_log_path
from stockbot.shared.utils.atomic_json import append_jsonl
from stockbot.shared.utils.log_partition import dated_log_filename

_REGULAR_SESSION_MINUTES = 390
_MIN_COMPLETED_BARS = 15


@dataclass(frozen=True)
class UsIntradayRequest:
    """Completed-session context required to evaluate one live US symbol."""

    symbol: str
    prior_close: float
    prior_high: float
    prior_low: float
    average_daily_volume20: float
    excd: str | None = None


@dataclass(frozen=True)
class UsIntradayThresholds:
    """Prior-first shadow thresholds; all values are observable raw-unit cuts."""

    gap_up_pct: float = 2.0
    gap_hold_buffer_pct: float = 1.0
    momentum_from_open_pct: float = 2.0
    projected_rvol: float = 2.0
    near_session_high_pct: float = 1.0

    def __post_init__(self) -> None:
        for name in (
            "gap_up_pct",
            "gap_hold_buffer_pct",
            "momentum_from_open_pct",
            "projected_rvol",
            "near_session_high_pct",
        ):
            value = getattr(self, name)
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(value)
                or value < 0
            ):
                raise ValueError(f"UsIntradayThresholds.{name} must be finite and >= 0")


@dataclass(frozen=True)
class UsIntradayEvidence:
    """One symbol's complete-minute regular-session facts."""

    symbol: str
    as_of: str
    open: float
    last: float
    session_high: float
    session_low: float
    volume: float
    vwap: float | None
    orb_high: float
    orb_low: float
    orb_high_15m: float
    orb_low_15m: float
    gap_pct: float
    return_from_open_pct: float
    projected_rvol: float
    near_session_high_pct: float
    completed_bars: int
    bar_revision: str


def _minute_start(bar: UsMinuteBar) -> datetime | None:
    try:
        return datetime.strptime(bar.date + bar.time, "%Y%m%d%H%M%S").replace(tzinfo=ET)
    except ValueError:
        return None


def _completed_regular_bars(
    bars: list[UsMinuteBar] | tuple[UsMinuteBar, ...], *, now: datetime,
) -> list[tuple[datetime, UsMinuteBar]]:
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("US intraday evidence requires a timezone-aware now")
    et_now = now.astimezone(ET)
    today = et_now.strftime("%Y%m%d")
    current_minute = et_now.replace(second=0, microsecond=0)
    out: list[tuple[datetime, UsMinuteBar]] = []
    for bar in bars:
        start = _minute_start(bar)
        if start is None or bar.date != today or start.time() < US_REGULAR_OPEN:
            continue
        # A label denotes that minute's start.  It is complete only after the next minute starts.
        if start + timedelta(minutes=1) > current_minute:
            continue
        out.append((start, bar))
    out.sort(key=lambda row: row[0])
    return out


@dataclass(frozen=True)
class UsIntradayBuild:
    """Evidence or the exact reason it could not be built (never both, never neither).

    The reason is what makes a dropped symbol auditable: a bare ``None`` collapses six distinct
    refusals into one verdict, which is fine for the scan (it just skips the symbol) but useless
    for recalibration -- "no evidence" and "the provider only returned 12 bars" are different
    facts.  ``reason`` is ``None`` exactly when ``evidence`` is present.
    """

    evidence: UsIntradayEvidence | None
    reason: str | None


def build_us_intraday_evidence(
    request: UsIntradayRequest,
    bars: list[UsMinuteBar] | tuple[UsMinuteBar, ...],
    *,
    now: datetime,
) -> UsIntradayBuild:
    """Derive actual-open and time-adjusted-volume facts from completed regular bars.

    The 09:30 bar is mandatory: without it ``open`` and opening gap are unsupported.  At least
    15 complete rows are required so the 5m/15m opening ranges and a non-trivial elapsed-volume
    denominator exist.  Sparse later rows are allowed, but elapsed time rather than row count is
    used in the RVOL denominator so a halt cannot inflate projected volume.

    Returns a :class:`UsIntradayBuild` -- callers that only want the evidence read ``.evidence``,
    and the observation ledger reads ``.reason`` so a refusal is auditable instead of silent.

    The three bar-integrity refusals (insufficient completed bars / missing opening bar /
    incomplete opening range) are declared once in ``trade.shared.contracts.bar_integrity``
    (W3-T3) -- the same vocabulary the KR/US integrity kernel emits.  The string VALUES are
    unchanged so ledger rows written since U-D stay comparable.
    """
    for value in (
        request.prior_close,
        request.prior_high,
        request.prior_low,
        request.average_daily_volume20,
    ):
        if not math.isfinite(value) or value <= 0:
            return UsIntradayBuild(None, "INVALID_PRIOR_SESSION_INPUT")
    completed = _completed_regular_bars(bars, now=now)
    if len(completed) < _MIN_COMPLETED_BARS:
        return UsIntradayBuild(None, CODE_INSUFFICIENT_COMPLETED_BARS)
    if completed[0][0].strftime("%H%M%S") != "093000":
        return UsIntradayBuild(None, CODE_MISSING_OPENING_BAR)

    first_start = completed[0][0]
    latest_start = completed[-1][0]
    first5 = [bar for start, bar in completed if start < first_start + timedelta(minutes=5)]
    first15 = [bar for start, bar in completed if start < first_start + timedelta(minutes=15)]
    # ORB fields are exact wall-clock ranges, not "first N rows". A missing opening minute makes
    # the opening-range evidence incomplete, so the symbol is omitted from this enrichment pass.
    if len(first5) != 5 or len(first15) != 15:
        return UsIntradayBuild(None, CODE_INCOMPLETE_OPENING_RANGE)
    rows = [bar for _, bar in completed]
    elapsed_minutes = min(
        _REGULAR_SESSION_MINUTES,
        max(1, int((latest_start - first_start).total_seconds() // 60) + 1),
    )
    session_volume = math.fsum(max(0.0, bar.volume) for bar in rows)
    expected_volume = (
        request.average_daily_volume20 * elapsed_minutes / _REGULAR_SESSION_MINUTES
    )
    if session_volume <= 0 or expected_volume <= 0:
        return UsIntradayBuild(None, "NON_POSITIVE_VOLUME")

    opening = rows[0].open
    last = rows[-1].close
    if opening <= 0 or last <= 0:
        return UsIntradayBuild(None, "NON_POSITIVE_PRICE")
    session_high = max(bar.high for bar in rows)
    session_low = min(bar.low for bar in rows)
    amounts = [
        bar.amount
        for bar in rows
        if bar.amount is not None and math.isfinite(bar.amount) and bar.amount >= 0
    ]
    # KIS eamt is the executed-notional numerator.  If any minute lacks it, do not stamp a
    # close-price proxy as VWAP; candidate type detection does not require VWAP.
    notional = math.fsum(amounts)
    vwap = (
        notional / session_volume
        if len(amounts) == len(rows) and notional > 0
        else None
    )
    gap_pct = (opening / request.prior_close - 1.0) * 100.0
    return_from_open_pct = (last / opening - 1.0) * 100.0
    near_high_pct = (session_high - last) / session_high * 100.0

    revision_payload = "|".join(
        f"{bar.date}{bar.time}:{bar.open}:{bar.high}:{bar.low}:{bar.close}:{bar.volume}"
        for bar in rows
    )
    return UsIntradayBuild(UsIntradayEvidence(
        symbol=request.symbol,
        as_of=latest_start.isoformat(),
        open=opening,
        last=last,
        session_high=session_high,
        session_low=session_low,
        volume=session_volume,
        vwap=vwap,
        orb_high=max(bar.high for bar in first5),
        orb_low=min(bar.low for bar in first5),
        orb_high_15m=max(bar.high for bar in first15),
        orb_low_15m=min(bar.low for bar in first15),
        gap_pct=gap_pct,
        return_from_open_pct=return_from_open_pct,
        projected_rvol=session_volume / expected_volume,
        near_session_high_pct=near_high_pct,
        completed_bars=len(rows),
        bar_revision="us-intraday-kis-" + hashlib.sha256(
            revision_payload.encode()
        ).hexdigest()[:24],
    ), None)


def intraday_threshold_hits(
    evidence: UsIntradayEvidence,
    *,
    prior_high: float,
    thresholds: UsIntradayThresholds,
) -> dict[str, bool]:
    """Per-condition verdicts behind the two intraday candidate types (single SSOT).

    :func:`intraday_candidate_types` and the observation ledger both read these booleans, so a
    row can never disagree with the typing that actually happened.  NaN inputs compare False on
    every branch -- an unknown level is not a met condition.
    """
    return {
        "gap_up": evidence.gap_pct >= thresholds.gap_up_pct,
        "above_prior_high": evidence.last >= prior_high,
        "gap_hold": evidence.last
        >= evidence.open * (1.0 - thresholds.gap_hold_buffer_pct / 100.0),
        "momentum_from_open": (
            evidence.return_from_open_pct >= thresholds.momentum_from_open_pct
        ),
        "projected_rvol": evidence.projected_rvol >= thresholds.projected_rvol,
        "near_session_high": (
            evidence.near_session_high_pct <= thresholds.near_session_high_pct
        ),
    }


def intraday_candidate_types(
    evidence: UsIntradayEvidence,
    *,
    prior_high: float,
    corporate_action_suspected: bool,
    thresholds: UsIntradayThresholds,
) -> tuple[str, ...]:
    """Map complete-minute facts to the shared candidate-type vocabulary."""
    hits = intraday_threshold_hits(
        evidence, prior_high=prior_high, thresholds=thresholds,
    )
    types: list[str] = []
    if corporate_action_suspected:
        return ()
    if hits["gap_up"] and hits["above_prior_high"] and hits["gap_hold"]:
        types.append("GAP_FOLLOW")
    # STR-3(2026-09-15): ``INTRADAY_MOMENTUM`` 타입과 그 시드(US-S04_VOLUME_SURGE)는 단타 폐기로
    # 삭제됐다. ``momentum_from_open``/``projected_rvol``/``near_session_high`` 임계 히트는 계속
    # 산출·원장에 적재되지만(관측·임계 재교정 원료 = ``intraday_threshold_hits``) 후보 유형을
    # 부여하지 않는다.
    return tuple(types)


# ══════════════════════════════════════════════════════════════════════════════════════
# U-D observation ledger — one durable row per probed symbol per REGULAR slot
# ══════════════════════════════════════════════════════════════════════════════════════
#
# The candidate file keeps only what survived (and is overwritten by the next slot), so without
# this ledger the DAY lane has no measured history: nobody can tell whether 2026-09-02 produced
# zero intraday types because nothing gapped or because ``projected_rvol >= 2.0`` is the wrong
# cut.  Rows are append-only, one US-trading-date partition per file, and trade-inert.

US_INTRADAY_EVIDENCE_SCHEMA = "us_intraday_evidence.v1"


def build_us_intraday_evidence_record(
    request: UsIntradayRequest,
    build: UsIntradayBuild,
    *,
    thresholds: UsIntradayThresholds,
    trading_date: str,
    slot: str | None,
    at_utc: str,
    pit_cutoff: str,
    provider_error: str | None = None,
) -> dict[str, Any]:
    """One observation row (pure).  Threshold misses are rows too -- silent drops are the defect.

    ``candidate_types`` is the **pre-veto** typing: the corporate-action veto lives in the scan
    layer (``us_scan._enrich_intraday_results`` feeds ``signals.corporate_action_suspected``),
    which this producer does not see, so ``corporate_action_veto_applied`` is stamped ``False``
    and a row may list a type the candidate file legitimately withheld.  Stating that beats
    guessing the veto or dropping the row.
    """
    evidence = build.evidence
    row: dict[str, Any] = {
        "schema_version": US_INTRADAY_EVIDENCE_SCHEMA,
        "at_utc": at_utc,          # 이 행을 쓴 시각
        "pit_cutoff": pit_cutoff,  # 완료봉을 자른 시각(look-ahead 경계 — 이 이후 봉은 미사용)
        "trading_date": trading_date,
        "slot": slot,
        "symbol": request.symbol,
        "excd": request.excd,
        "outcome": "OBSERVED" if evidence is not None else "NO_EVIDENCE",
        "reason": provider_error or build.reason,
        "prior_close": request.prior_close,
        "prior_high": request.prior_high,
        "prior_low": request.prior_low,
        "average_daily_volume20": request.average_daily_volume20,
        "thresholds": asdict(thresholds),
    }
    if evidence is None:
        return row
    hits = intraday_threshold_hits(
        evidence, prior_high=request.prior_high, thresholds=thresholds,
    )
    row.update({
        "as_of": evidence.as_of,
        "completed_bars": evidence.completed_bars,
        "bar_revision": evidence.bar_revision,
        "open": evidence.open,
        "last": evidence.last,
        "session_high": evidence.session_high,
        "session_low": evidence.session_low,
        "volume": evidence.volume,
        "vwap": evidence.vwap,
        "gap_pct": evidence.gap_pct,
        "return_from_open_pct": evidence.return_from_open_pct,
        "projected_rvol": evidence.projected_rvol,
        "near_session_high_pct": evidence.near_session_high_pct,
        "threshold_hits": hits,
        "candidate_types": list(intraday_candidate_types(
            evidence,
            prior_high=request.prior_high,
            corporate_action_suspected=False,
            thresholds=thresholds,
        )),
        "corporate_action_veto_applied": False,
    })
    return row


def append_us_intraday_evidence(base_dir: str | Path, record: dict[str, Any]) -> None:
    """Append one row to ``<base_dir>/us_intraday_evidence-<US trading date>.jsonl``.

    Partitioned by the row's own ``trading_date`` rather than by wall-clock KST
    (``append_dated_jsonl``): a 14:00 ET slot is already the next KST day, and a session split
    across two files would silently halve every later slot count.
    """
    base = us_intraday_evidence_log_path(base_dir)
    filename = dated_log_filename(base.stem, str(record["trading_date"]))
    append_jsonl(base.parent / filename, record)


__all__ = [
    "US_INTRADAY_EVIDENCE_SCHEMA",
    "UsIntradayBuild",
    "UsIntradayEvidence",
    "UsIntradayRequest",
    "UsIntradayThresholds",
    "append_us_intraday_evidence",
    "build_us_intraday_evidence",
    "build_us_intraday_evidence_record",
    "intraday_candidate_types",
    "intraday_threshold_hits",
]
