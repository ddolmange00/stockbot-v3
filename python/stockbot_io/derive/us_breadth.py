"""US market internals (advance/decline, share above the 20/50/200-session mean, 52-week new highs/lows)
→ lake ``features`` ``MKT:US`` — the replacement of ``data/us/state/us_breadth_daily.json``.

The numbers are the breadth kernel's (`stock_data::breadth`, the port of
``stockbot/market_data/breadth_internals.py``) over the lake's US ``D1`` bars
(``stockcore.bars_breadth_internals`` — Rust reads the month partitions and folds the panel; no bar
crosses into Python). The caller owns the two things this module does not decide:

* the trading-day axis (``sessions``, ascending ISO dates, the judged session last — the exchange
  calendar belongs to the caller, as it did for the ledger);
* the corporate-action limit (``ca_log_return_limit`` — the US screen's
  ``CORPORATE_ACTION_LOG_RETURN_LIMIT``; no copy here).

One session → one row per measured field, ``feature_id`` = ``us_breadth_<field>``, ``ts_ns`` = the
session's regular open, ``available_at_ns`` = the computation instant (the panel was read then).
Counts are ``QTY``; percentages and ratios are ``RATIO``; a percentage's ``sample_n`` is its own
denominator. A field the kernel left blank (fewer than ``min_members`` measured) is **no row** — a
``MISSING`` row would take the first-receipt slot and refuse the value a later, fuller panel
produces; the blank reasons go to ``skipped``.

``feature_version``: :data:`FEATURE_VERSION` = the lake panel (KIS exchange prints, this module);
``1.0.0`` = the yfinance ledger rows the one-shot migration copied (``scripts/ops/migrate_us_ledgers.py``).
At one session the higher version is the reader's value (``session_brief_inputs.latest_features``).

Judgment authority 0: market-level numbers only — no label, no gate, no weight.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import stockcore

from ..normalize.bars import session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row

MARKET = "US"
FEATURE_PREFIX = "us_breadth_"
#: The lake-panel method. ``LEDGER_VERSION`` = the migrated yfinance ledger.
FEATURE_VERSION = "2.0.0"
LEDGER_VERSION = "1.0.0"
#: Counts of the flat record → ``QTY`` rows.
COUNT_FIELDS: tuple[str, ...] = (
    "member_count",
    "advances",
    "declines",
    "unchanged",
    "smoothing_sessions_used",
    "above_ma20_counted",
    "above_ma50_counted",
    "above_ma200_counted",
    "new_high_count",
    "new_low_count",
    "new_high_low_counted",
    "symbols_seen",
    "absent_at_session",
    "ad_missing_prior",
    "ad_corporate_action_suspect",
    "corporate_action_suspect",
)
#: Ratios and percentages → ``RATIO`` rows, with the field that is their denominator.
RATIO_FIELDS: Mapping[str, str] = {
    "advance_decline_ratio": "member_count",
    "net_advance_pct": "member_count",
    "net_advance_pct_ma": "smoothing_sessions_used",
    "above_ma20_pct": "above_ma20_counted",
    "above_ma50_pct": "above_ma50_counted",
    "above_ma200_pct": "above_ma200_counted",
    "new_high_pct": "new_high_low_counted",
    "new_low_pct": "new_high_low_counted",
    "net_new_high_pct": "new_high_low_counted",
    "nh_nl_ratio": "new_high_low_counted",
}


def feature_id(field: str) -> str:
    return f"{FEATURE_PREFIX}{field}"


def snapshot_rows(
    record: Mapping[str, Any],
    *,
    ts_ns: int,
    available_at_ns: int,
    version: str = FEATURE_VERSION,
) -> NormalizedFeatures:
    """One kernel record (``BreadthInternalsSnapshot.to_dict`` shape) → feature rows."""
    report = NormalizedFeatures()
    session = str(record.get("session") or "")
    for field in COUNT_FIELDS:
        value = record.get(field)
        if isinstance(value, bool) or not isinstance(value, int):
            report.skipped.append(f"{session} {field}: 값 없음 — 행을 쓰지 않음")
            continue
        report.rows.append(
            feature_row(
                MARKET, feature_id(field), ts_ns, available_at_ns,
                kind="QTY", raw=value, scale=0, version=version,
            )
        )
    for field, denominator in RATIO_FIELDS.items():
        value = record.get(field)
        if value is None or isinstance(value, bool) or not isinstance(value, (int, float)):
            report.skipped.append(f"{session} {field}: 값 없음(표본 미달) — 행을 쓰지 않음")
            continue
        sample = record.get(denominator)
        report.rows.append(
            feature_row(
                MARKET, feature_id(field), ts_ns, available_at_ns,
                kind="RATIO", value=float(value),
                sample_n=sample if isinstance(sample, int) and not isinstance(sample, bool) else None,
                version=version,
            )
        )
    for reason in record.get("blank_reasons") or ():
        report.skipped.append(f"{session} {reason}")
    return report


def derive_rows(
    lake_root: Path,
    sessions: Sequence[str],
    now_ns: int,
    *,
    ca_log_return_limit: float,
    symbols: Sequence[str] | None = None,
) -> tuple[NormalizedFeatures, dict[str, Any]]:
    """Breadth of ``sessions[-1]`` over the lake's US ``D1`` → (rows, the kernel's counts).

    ``sessions`` = ascending ISO trading days, the judged session last (at least 2). Rows are read
    as known at ``now_ns``.
    """
    if len(sessions) < 2:
        raise ValueError(f"세션 축이 2 거래일보다 짧다({len(sessions)})")
    out = stockcore.bars_breadth_internals(
        str(lake_root),
        MARKET,
        list(sessions),
        symbols=list(symbols) if symbols is not None else None,
        known_at_ns=now_ns,
        ca_log_return_limit=ca_log_return_limit,
    )
    counts = {
        "symbols_seen": out["symbols_seen"],
        "invalid_bars": out["invalid_bars"],
        "generations": len(out["generations"]),
        "session_rows": out["session_rows"].get(sessions[-1].replace("-", ""), 0),
    }
    record = out["snapshot"]
    if record is None:
        report = NormalizedFeatures()
        report.skipped.append(
            f"{sessions[-1]}: 그날 체결된 종목이 하한(min_members) 미만 — 시장 폭을 내지 않음 "
            f"(패널 {out['symbols_seen']} 종목)"
        )
        return report, counts
    report = snapshot_rows(
        record, ts_ns=session_open_ns(MARKET, sessions[-1]), available_at_ns=now_ns
    )
    if out["invalid_bars"]:
        report.skipped.append(f"{sessions[-1]}: 봉 계약을 어긴 lake 행 {out['invalid_bars']}개는 넣지 않음")
    return report, counts


__all__ = [
    "COUNT_FIELDS",
    "FEATURE_PREFIX",
    "FEATURE_VERSION",
    "LEDGER_VERSION",
    "MARKET",
    "RATIO_FIELDS",
    "derive_rows",
    "feature_id",
    "snapshot_rows",
]
