"""Data quality gate — detects STALE and CORRUPT market data.

Contract (2026-07-11, S1-W2b P11): CORRUPT and STALE symbols are collected in PARALLEL and
BOTH reported — the legacy single-status return masked STALE symbols whenever ANY corrupt
symbol existed (the scan-level ``status`` collapsed to CORRUPT and the flagged-symbol list
carried only the corrupt names, so stale symbols silently passed into scouting). ``check_quality``
now returns a :class:`QualityResult` carrying ``corrupt_symbols`` AND ``stale_symbols`` separately.
The scan-level VERDICT (``status``) is unchanged — CORRUPT > STALE > OK priority — and
``to_data_quality()`` reproduces the legacy provenance stamp byte-for-byte for any input that had
only one kind of defect (the common case), so existing candidate files are unaffected.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta

from stockbot.shared.contracts.candidate_schema import DataQuality
from stockbot.shared.contracts.scanner_models import BarData


@dataclass(frozen=True)
class QualityResult:
    """Parallel-collected data-quality report: corrupt AND stale, both surfaced (P11).

    ``status`` is the scan-level verdict (CORRUPT > STALE > OK). ``corrupt_symbols`` and
    ``stale_symbols`` are the DISJOINT per-symbol classifications (a symbol is corrupt XOR stale —
    corrupt takes per-symbol priority). ``dirty_symbols`` is their union (every symbol excluded from
    scouting). ``to_data_quality`` renders the file-stamp :class:`DataQuality` — identical to the
    legacy single-status stamp for any single-defect input.
    """

    status: str
    provider: str
    corrupt_symbols: tuple[str, ...] = field(default_factory=tuple)
    stale_symbols: tuple[str, ...] = field(default_factory=tuple)

    @property
    def dirty_symbols(self) -> tuple[str, ...]:
        """All symbols excluded from scouting (corrupt + stale union), sorted/deduped."""
        return tuple(sorted(set(self.corrupt_symbols) | set(self.stale_symbols)))

    def to_data_quality(self) -> DataQuality:
        """File-stamp DataQuality. ``stale_symbols`` carries the WINNING-status symbol list
        (corrupt when status==CORRUPT, else the stale list) — byte-identical to the legacy stamp
        for single-defect inputs (the candidate-file provenance contract is preserved)."""
        winning = self.corrupt_symbols if self.status == "CORRUPT" else self.stale_symbols
        return DataQuality(status=self.status, provider=self.provider, stale_symbols=winning)


def check_quality(
    bars: dict[str, BarData],
    trading_date: str,
    provider: str = "pykrx",
    now: datetime | None = None,
    expected_bar_date: str | None = None,
) -> QualityResult:
    """Check data quality and return a :class:`QualityResult` (corrupt + stale collected in parallel).

    CORRUPT takes priority over STALE for the scan-level ``status`` (even one corrupt symbol
    upgrades it), but stale symbols are STILL reported (``stale_symbols``) rather than masked.

    ``expected_bar_date`` (YYYY-MM-DD): the latest COMPLETED trading session the scan's
    data should reflect. When supplied, a bar is stale iff its date is strictly older
    than that session — exact, weekend/holiday-safe. This is required for a premarket
    scan, where ``trading_date`` (today) is intentionally AHEAD of the freshest completed
    bar (e.g. Monday premarket → Friday's bar), and the legacy calendar-day heuristic
    below would (incorrectly) mark the whole universe STALE over the weekend gap.
    When omitted, the legacy "more than 1 calendar day behind trading_date" rule applies
    (backward compatible).
    """
    if now is None:
        now = datetime.now(UTC)

    if not bars:
        return QualityResult(status="STALE", provider=provider)

    reference = expected_bar_date if expected_bar_date is not None else trading_date
    exact = expected_bar_date is not None

    corrupt: list[str] = []
    stale: list[str] = []

    for symbol, bar in bars.items():
        if _is_corrupt(bar):
            corrupt.append(symbol)
        elif _is_stale(bar, reference, exact=exact):
            stale.append(symbol)

    if corrupt:
        status = "CORRUPT"
    elif stale:
        status = "STALE"
    else:
        status = "OK"
    return QualityResult(
        status=status,
        provider=provider,
        corrupt_symbols=tuple(sorted(corrupt)),
        stale_symbols=tuple(sorted(stale)),
    )


def _is_corrupt(bar: BarData) -> bool:
    # 비유한(NaN/inf)도 corrupt — KRX provider는 막지만 타 provider 방어(NaN 비교는 False라
    # 아래 부등식만으론 통과해 품질 OK로 찍힐 수 있음, Codex MINOR).
    numerics = (
        bar.open, bar.high, bar.low, bar.close, bar.volume,
        bar.market_cap_krw, bar.atr_14, bar.avg_volume_20, bar.rvol,
    )
    if not all(math.isfinite(v) for v in numerics):
        return True
    return any([
        bar.open <= 0,
        bar.high <= 0,
        bar.low <= 0,
        bar.close <= 0,
        bar.volume < 0,
        bar.high < bar.low,
        bar.high < bar.open,
        bar.high < bar.close,
        bar.low > bar.open,
        bar.low > bar.close,
        bar.atr_14 < 0,
        bar.avg_volume_20 < 0,
    ])


def _is_stale(bar: BarData, reference_date: str, *, exact: bool) -> bool:
    """Return True if the bar is older than the reference session.

    exact=True  → stale iff bar date != reference (the latest completed session). 더 오래된
                  봉뿐 아니라 reference보다 미래/최신인 봉(partial leak·미래일자 오염)도 anomaly로
                  stale 처리(weekend/holiday-safe, Codex MAJOR-3).
    exact=False → legacy: stale iff bar date is more than 1 calendar day behind reference.
    """
    try:
        bar_dt = datetime.strptime(bar.trading_date, "%Y-%m-%d").replace(tzinfo=UTC)
        ref_dt = datetime.strptime(reference_date, "%Y-%m-%d").replace(tzinfo=UTC)
        if exact:
            return bar_dt != ref_dt
        return bar_dt < ref_dt - timedelta(days=1)
    except ValueError:
        return True
