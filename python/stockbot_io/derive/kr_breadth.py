"""KR market internals per board (advance/decline, share above the 20/50/200-session mean, 52-week new
highs/lows), the KR-wide one-session breadth (open vs close, top-10 cap share) and the cap concentration
→ lake ``features`` ``MKT:KR`` — the replacement of the per-date JSON ledger
(``data/state/market_ohlcv_history/KR_<date>.json``) as the input of the desk's market internals.

The numbers are Rust's (``stockcore.bars_kr_breadth`` → ``stock_analysis::market_breadth``): the lake's
KR ``D1`` read as known at the computation instant, each lane through its corporate-action view
(back-adjusted where the ledger holds a knowable factor; a window crossing a cut the view cannot
explain — a close no KRX session on that date can produce under the dated price limit, an action
without a factor — leaves that axis only), board membership and caps from the analysis lake's
``instrument_reference``. No bar crosses into Python.

Feature naming — one scheme for the KR daily values derived at the close, the one the KRX close counts
and the 52-week highs/lows already use (``kr_breadth_<scope>_<metric>_close``):

* ``kr_breadth_<board>_<field>_close`` — ``board`` = ``kospi`` | ``kosdaq``, ``field`` = the kernel's flat
  record (the same field names as ``us_breadth_<field>``, :data:`~stockbot_io.derive.us_breadth.COUNT_FIELDS`
  / :data:`~stockbot_io.derive.us_breadth.RATIO_FIELDS`) plus ``concentration_hhi`` (``RATIO``, ``sample_n`` =
  members with a cap that session);
* ``kr_breadth_all_<field>_close`` — the KR-wide snapshot: ``advance_count`` · ``decline_count`` ·
  ``unchanged_count`` · ``member_count`` (``QTY``), ``advance_decline_ratio`` (rounded to 3, as the snapshot
  states it) and ``top_n_concentration_pct`` (``RATIO``, **unrounded** — the label reads the unrounded
  share; a reader displays it rounded to 2). The four-level label is not a feature: it is the kernel's
  function of these values (``market_breadth._classify_health``).

The ``_close`` suffix also tells the desk's market-context reader (``stock-host`` ``market_context.rs``) that
these are daily closes, not values that move in the session. Same names as the KRX counts they sit
beside but other definitions: ``kr_breadth_kospi_advances_close`` compares each close with the previous
session's close (adjusted), ``kr_breadth_kospi_adv_close`` is KRX's own count; ``new_high_count`` is the
kernel's 252-session window with 90 % coverage, ``high52w_close`` the 364-day board rule.

One session → its rows at ``ts_ns`` = the session's regular open, ``available_at_ns`` = the computation
instant. A field the kernel left blank is **no row** (a ``MISSING`` row would take the first-receipt slot).

``feature_version`` :data:`FEATURE_VERSION`. Judgment authority 0: numbers only.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import stockcore

from ..normalize.bars import session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row
from .us_breadth import COUNT_FIELDS, RATIO_FIELDS

MARKET = "KR"
FEATURE_VERSION = "1.0.0"
BOARDS: tuple[str, ...] = ("KOSPI", "KOSDAQ")
#: Scope of the KR-wide snapshot.
ALL_SCOPE = "all"
#: KR-wide counts → ``QTY``.
MARKET_COUNT_FIELDS: tuple[str, ...] = (
    "advance_count",
    "decline_count",
    "unchanged_count",
    "member_count",
)
#: The feature whose presence says "this session's KR breadth is in the lake".
MARKER_SCOPE, MARKER_FIELD = ALL_SCOPE, "member_count"


def feature_id(scope: str, field: str) -> str:
    """``kr_breadth_<scope>_<field>_close`` (``scope`` = a board or :data:`ALL_SCOPE`)."""
    return f"kr_breadth_{scope.lower()}_{field}_close"


def _int(value: Any) -> int | None:
    return value if isinstance(value, int) and not isinstance(value, bool) else None


def _float(value: Any) -> float | None:
    if value is None or isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)


def _fields(record: Mapping[str, Any]) -> tuple[list[str], dict[str, str]]:
    """The record's count fields and ratio fields (→ denominator): the kernel's fixed names plus one
    ``above_ma<N>_counted`` / ``above_ma<N>_pct`` pair per mean window the reading used."""
    windows = sorted(
        int(key[len("above_ma"):-len("_counted")])
        for key in record
        if key.startswith("above_ma") and key.endswith("_counted") and key[8:-8].isdigit()
    )
    counts = [f for f in COUNT_FIELDS if not f.startswith("above_ma")]
    ratios = {f: d for f, d in RATIO_FIELDS.items() if not f.startswith("above_ma")}
    for window in windows:
        counts.append(f"above_ma{window}_counted")
        ratios[f"above_ma{window}_pct"] = f"above_ma{window}_counted"
    return counts, ratios


def board_rows(
    board: str, record: Mapping[str, Any], *, ts_ns: int, available_at_ns: int
) -> NormalizedFeatures:
    """One board's kernel record (the flat ``to_dict`` shape) → its rows."""
    report = NormalizedFeatures()
    session = str(record.get("session") or "")
    count_fields, ratio_fields = _fields(record)
    for field in count_fields:
        value = _int(record.get(field))
        if value is None:
            report.skipped.append(f"{session} {board} {field}: 값 없음 — 행을 쓰지 않음")
            continue
        report.rows.append(feature_row(
            MARKET, feature_id(board, field), ts_ns, available_at_ns,
            kind="QTY", raw=value, scale=0, version=FEATURE_VERSION,
        ))
    for field, denominator in ratio_fields.items():
        value = _float(record.get(field))
        if value is None:
            report.skipped.append(f"{session} {board} {field}: 값 없음(표본 미달) — 행을 쓰지 않음")
            continue
        report.rows.append(feature_row(
            MARKET, feature_id(board, field), ts_ns, available_at_ns,
            kind="RATIO", value=value, sample_n=_int(record.get(denominator)),
            version=FEATURE_VERSION,
        ))
    for reason in record.get("blank_reasons") or ():
        report.skipped.append(f"{session} {board} {reason}")
    return report


def derive_rows(
    lake_root: Path,
    analysis_root: Path,
    sessions: Sequence[str],
    now_ns: int,
    *,
    membership_date: str | None = None,
    params: Mapping[str, Any] | None = None,
) -> tuple[NormalizedFeatures, dict[str, Any]]:
    """KR breadth of ``sessions[-1]`` → (rows, the reading's counts).

    ``sessions`` = ascending ISO trading days, the judged session last (at least 2). ``membership_date``
    = read the board as of that date instead of the session (a measurement, not point in time).
    ``params`` = the kernel's windows and floors (``ma_windows`` · ``high_low_window`` ·
    ``ad_smoothing_sessions`` · ``min_members`` · ``min_window_coverage``; default = the kernel's).
    """
    if len(sessions) < 2:
        raise ValueError(f"세션 축이 2 거래일보다 짧다({len(sessions)})")
    out = stockcore.bars_kr_breadth(
        str(lake_root), str(analysis_root), list(sessions),
        known_at_ns=now_ns, membership_date=membership_date, **dict(params or {}),
    )
    judged = sessions[-1]
    ts_ns = session_open_ns(MARKET, judged)
    membership = out["membership"]
    counts = {
        "members": membership["members"],
        "board_as_of": membership["board_as_of"],
        "symbols_with_anchor_bar": out["symbols_with_anchor_bar"],
        "caps_used": out["caps_used"],
        "lanes_adjusted": out["lanes_adjusted"],
        "lanes_cut": out["lanes_cut"],
        "invalid_bars": out["invalid_bars"],
        "session_rows": out["session_rows"].get(judged.replace("-", ""), 0),
    }
    report = NormalizedFeatures()
    if not membership["members"]:
        report.skipped.append(
            f"{judged}: 보드 소속(instrument_reference kis_sector_master)이 그날 기준으로 없다 — "
            "시장 폭을 내지 않음(소속을 추측하지 않는다)"
        )
        return report, counts
    for board in BOARDS:
        record = out["boards"].get(board)
        if record is None:
            report.skipped.append(f"{judged} {board}: 그날 체결된 종목이 하한 미만 — 내부지표 없음")
            continue
        part = board_rows(board, record, ts_ns=ts_ns, available_at_ns=now_ns)
        report.rows.extend(part.rows)
        report.skipped.extend(part.skipped)
        hhi = _float(out["hhi"].get(board))
        if hhi is None:
            report.skipped.append(f"{judged} {board} concentration_hhi: 쓸 수 있는 시총 없음 — 행을 쓰지 않음")
        else:
            report.rows.append(feature_row(
                MARKET, feature_id(board, "concentration_hhi"), ts_ns, now_ns,
                kind="RATIO", value=hhi, sample_n=_int(out["caps_used_by_board"].get(board)),
                version=FEATURE_VERSION,
            ))
    market = out["market"]
    if market is None:
        report.skipped.append(f"{judged}: KR 전체 스냅샷 없음(그날 봉이 있는 종목이 하한 미만이거나 보합뿐)")
    else:
        for field in MARKET_COUNT_FIELDS:
            report.rows.append(feature_row(
                MARKET, feature_id(ALL_SCOPE, field), ts_ns, now_ns,
                kind="QTY", raw=int(market[field]), scale=0, version=FEATURE_VERSION,
            ))
        report.rows.append(feature_row(
            MARKET, feature_id(ALL_SCOPE, "advance_decline_ratio"), ts_ns, now_ns,
            kind="RATIO", value=float(market["advance_decline_ratio"]),
            sample_n=int(market["member_count"]), version=FEATURE_VERSION,
        ))
        exact = _float(market.get("top_n_concentration_exact"))
        if exact is None:
            report.skipped.append(f"{judged} all top_n_concentration_pct: 쓸 수 있는 시총 없음 — 행을 쓰지 않음")
        else:
            report.rows.append(feature_row(
                MARKET, feature_id(ALL_SCOPE, "top_n_concentration_pct"), ts_ns, now_ns,
                kind="RATIO", value=exact, sample_n=out["caps_used"], version=FEATURE_VERSION,
            ))
    if out["invalid_bars"]:
        report.skipped.append(f"{judged}: 봉 계약을 어긴 lake 행 {out['invalid_bars']}개는 넣지 않음")
    return report, counts


__all__ = [
    "ALL_SCOPE",
    "BOARDS",
    "FEATURE_VERSION",
    "MARKER_FIELD",
    "MARKER_SCOPE",
    "MARKET",
    "MARKET_COUNT_FIELDS",
    "board_rows",
    "derive_rows",
    "feature_id",
]
