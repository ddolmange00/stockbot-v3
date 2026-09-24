"""Regenerate ``intraday_parity.json`` — the legacy RVOL answers that
``stock_data::intraday`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_intraday_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``session_elapsed_frac`` / ``compute_rvol_pace``
  — stockbot/strategies/signals/specialists/intraday_signals.py:399-458
* ``KisIndicatorFeed._session_elapsed_frac`` / ``get_rvol`` (the X-1 ``tick_rvol``
  source; its daily baseline is pre-seeded, so no KIS call is made)
  — stockbot/markets/kr/feed/kis_indicator_feed.py:432-482
* ``RvolBandClassifier.classify`` on an empty percentile pool (cold start)
  — stockbot/entry/activation/rvol_band.py:141-153,197-238

The two legacy RVOL paths must agree with each other; the generator asserts it.
``expected`` is the legacy float rounded the way CPython ``round(x, 4)`` rounds
(the exact binary value, half to even), as an integer at scale 4.

Instants are KST wall clock. 2026-09-22 (Tue) is a KR trading day, 2026-09-19 a
Saturday, 2026-09-24 Chuseok (closed; the stub calendar below says so, as the
XKRX table does).
"""
from __future__ import annotations

import json
import sys
import tempfile
from datetime import datetime
from decimal import ROUND_HALF_EVEN, Decimal
from pathlib import Path
from types import SimpleNamespace
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.entry.activation.rvol_band import RvolBandClassifier  # noqa: E402
from stockbot.markets.kr.feed.kis_indicator_feed import (  # noqa: E402
    KisIndicatorFeed,
    _Baseline,
)
from stockbot.strategies.signals.specialists.intraday_signals import (  # noqa: E402
    compute_rvol_pace,
    session_elapsed_frac,
)

OUT = HERE / "intraday_parity.json"
KST = ZoneInfo("Asia/Seoul")
CLOSED = {"20260924", "20260925"}


class ChuseokCalendar:
    """``TradingDayCalendar`` stub: the two Chuseok weekdays are closed."""

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        return yyyymmdd not in CLOSED


def kst(stamp: str) -> datetime:
    return datetime.fromisoformat(stamp).replace(tzinfo=KST)


def feed_at(now: datetime) -> KisIndicatorFeed:
    client = SimpleNamespace(
        config=SimpleNamespace(tr_ids=SimpleNamespace(daily_chart="-", price="-"))
    )
    return KisIndicatorFeed(client, now_fn=lambda: now, calendar=ChuseokCalendar())


def quantize4(value: float) -> int:
    rounded = Decimal(value).quantize(Decimal("0.0001"), rounding=ROUND_HALF_EVEN)
    assert rounded == Decimal(repr(round(value, 4))), (value, rounded)
    return int(rounded * 10_000)


# (KST instant, kind). ``kind`` names what the instant is, for the Rust assertions:
#   in_session  — minute-aligned, at least one minute after the open, before 15:30
#   open_minute — inside the 09:00 minute (legacy counts one minute, Rust the exact time)
#   sub_minute  — seconds past a minute inside the session (legacy truncates them)
#   pre_open / post_close — legacy has no fraction ("do not normalize")
#   closed_day  — Saturday or Chuseok
FRACTION_INSTANTS = [
    ("2026-09-22T08:59:00", "pre_open"),
    ("2026-09-22T09:00:00", "open_minute"),
    ("2026-09-22T09:00:30", "open_minute"),
    ("2026-09-22T09:01:00", "in_session"),
    ("2026-09-22T09:05:00", "in_session"),
    ("2026-09-22T09:19:00", "in_session"),
    ("2026-09-22T09:19:30", "sub_minute"),
    ("2026-09-22T09:20:00", "in_session"),
    ("2026-09-22T10:00:00", "in_session"),
    ("2026-09-22T10:00:59", "sub_minute"),
    ("2026-09-22T12:15:00", "in_session"),
    ("2026-09-22T13:30:00", "in_session"),
    ("2026-09-22T15:20:00", "in_session"),
    ("2026-09-22T15:29:00", "in_session"),
    ("2026-09-22T15:29:59", "sub_minute"),
    ("2026-09-22T15:30:00", "post_close"),
    ("2026-09-22T18:00:00", "post_close"),
    ("2026-09-19T12:00:00", "closed_day"),
    ("2026-09-24T12:00:00", "closed_day"),
]

# (KST instant, session volume, avg_volume_20 raw, avg scale, note). Instants whose
# legacy and Rust fractions differ in value but not in pace (the 0.05 floor) are
# included; pre-open and mid-session sub-minute instants are not (module doc of
# ``stock_data::intraday``).
RVOL_CASES = [
    ("2026-09-22T10:00:00", 600_000, 1_000_000, 0, "0.6 / (60/390) = 3.9"),
    ("2026-09-22T12:15:00", 1_000_000, 1_000_000, 0, "half a session"),
    ("2026-09-22T09:05:00", 100_000, 1_000_000, 0, "5/390 < 0.05: floored"),
    ("2026-09-22T09:00:00", 50_000, 2_000_000, 0, "open minute: floored either way"),
    ("2026-09-22T09:19:00", 77_777, 1_234_567, 0, "19/390 < 0.05: floored"),
    ("2026-09-22T09:19:30", 100_000, 1_000_000, 0, "Rust 19.5/390 = 0.05 = the floor"),
    ("2026-09-22T09:20:00", 100_000, 1_000_000, 0, "20/390 > 0.05: first unfloored minute"),
    ("2026-09-22T13:30:00", 1, 3, 0, "(1/3) / (270/390) = 13/27"),
    ("2026-09-22T14:45:00", 123_456_789, 9_876_543, 0, "large volumes"),
    ("2026-09-22T12:15:00", 1_500_000, 123_456_789, 2, "average at scale 2"),
    ("2026-09-22T11:00:00", 0, 1_000_000, 0, "zero volume is a zero pace"),
    ("2026-09-22T15:29:00", 2_000_000, 1_000_000, 0, "389/390"),
    ("2026-09-22T15:30:00", 33, 32, 0, "post-close raw ratio 1.03125: tie to even 1.0312"),
    ("2026-09-22T18:00:00", 35, 32, 0, "post-close raw ratio 1.09375: tie to even 1.0938"),
]

BAND_READINGS = [None, 0.0, 0.0001, 1.1999, 1.2, 1.4999, 1.5, 2.0, 3.9]


def fraction_rows() -> list[dict]:
    rows = []
    for stamp, kind in FRACTION_INSTANTS:
        now = kst(stamp)
        legacy = session_elapsed_frac(now, calendar=ChuseokCalendar())
        feed = feed_at(now)._session_elapsed_frac(calendar=ChuseokCalendar())
        assert legacy == feed, (stamp, legacy, feed)
        rows.append({"kst": stamp, "kind": kind, "legacy": legacy})
    return rows


def rvol_rows() -> list[dict]:
    rows = []
    for stamp, volume, avg_raw, avg_scale, note in RVOL_CASES:
        now = kst(stamp)
        average = avg_raw / 10**avg_scale
        fraction = session_elapsed_frac(now, calendar=ChuseokCalendar())
        pace = compute_rvol_pace(float(volume), average, fraction)
        feed = feed_at(now)
        feed._cache[("PARITY", now.strftime("%Y-%m-%d"))] = _Baseline(
            atr=None, avg_volume=average, last_completed_date="20260921", stale=False
        )
        tick_rvol = feed.get_rvol("PARITY", today_volume=float(volume))
        assert pace == tick_rvol, (stamp, pace, tick_rvol)
        rows.append(
            {
                "kst": stamp,
                "volume": volume,
                "avg_volume_20": {"raw": avg_raw, "scale": avg_scale},
                "legacy": pace,
                "expected": {"raw": quantize4(pace), "scale": 4},
                "note": note,
            }
        )
    return rows


def band_rows() -> list[dict]:
    with tempfile.TemporaryDirectory() as tmp:
        classifier = RvolBandClassifier(Path(tmp) / "absent_pool.jsonl")
        rows = []
        for reading in BAND_READINGS:
            result = classifier.classify(reading, "SWING_BREAKOUT")
            assert result.high_threshold == 1.5 and result.low_threshold == 1.2, result
            rows.append(
                {
                    "raw_rvol": reading,
                    "rvol": None if reading is None else {"raw": quantize4(reading), "scale": 4},
                    "legacy": result.band.name,
                }
            )
    return rows


def main() -> None:
    payload = {
        "generated_by": "rust/stock-data/tests/fixtures/gen_intraday_parity.py",
        "python_source": [
            "stockbot/strategies/signals/specialists/intraday_signals.py::session_elapsed_frac",
            "stockbot/strategies/signals/specialists/intraday_signals.py::compute_rvol_pace",
            "stockbot/markets/kr/feed/kis_indicator_feed.py::KisIndicatorFeed.get_rvol",
            "stockbot/entry/activation/rvol_band.py::RvolBandClassifier.classify",
        ],
        "session_minutes": 390,
        "elapsed_fraction": fraction_rows(),
        "rvol_pace": rvol_rows(),
        "rvol_band": band_rows(),
    }
    OUT.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    print(
        f"wrote {OUT.name}: {len(payload['elapsed_fraction'])} fractions, "
        f"{len(payload['rvol_pace'])} paces, {len(payload['rvol_band'])} bands"
    )


if __name__ == "__main__":
    main()
