"""`KisMinuteHistory.kr_day` says why a day is not whole (`MinuteDay.incomplete_reason`) — offline, a fake quote client.

Fixed contracts: no rows at all = ``SOURCE_EMPTY``, rows of another day only = ``SOURCE_NO_ROWS_FOR_DAY``, full pages
that never reach the open within the page cap = ``PAGE_LIMIT``; a whole day carries no reason.
"""

from __future__ import annotations

import sys
from datetime import date, datetime, timedelta
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

from stockbot_io.providers import kis_minute  # noqa: E402

DAY = date(2026, 10, 13)


class _Fake:
    def __init__(self, pages):
        self.pages = list(pages)

    def get(self, path, tr, params):
        return {"rt_cd": "0", "output2": self.pages.pop(0) if self.pages else []}


def _rows(ymd: str, start: str, n: int) -> list[dict]:
    t = datetime.strptime(start, "%H%M%S")
    return [
        {"stck_bsop_date": ymd, "stck_cntg_hour": (t - timedelta(minutes=i)).strftime("%H%M%S"), "stck_oprc": "100",
         "stck_hgpr": "100", "stck_lwpr": "100", "stck_prpr": "100", "cntg_vol": "1", "acml_tr_pbmn": str(100 * (i + 1))}
        for i in range(n)
    ]  # fmt: skip


def test_no_rows_is_source_empty() -> None:
    got = kis_minute.KisMinuteHistory(_Fake([[]])).kr_day("469900", DAY)
    assert not got.complete and got.incomplete_reason == "SOURCE_EMPTY"


def test_rows_of_another_day_only() -> None:
    got = kis_minute.KisMinuteHistory(_Fake([_rows("20261010", "153000", 5)])).kr_day("290560", DAY)
    assert not got.complete and got.incomplete_reason == "SOURCE_NO_ROWS_FOR_DAY"


def test_full_pages_that_never_reach_the_open_hit_the_page_limit() -> None:
    pages, start = [], datetime.strptime("200000", "%H%M%S")
    for _ in range(kis_minute.KR_MAX_PAGES_PER_DAY):
        pages.append(_rows("20261013", start.strftime("%H%M%S"), kis_minute.PAGE_ROWS))
        start -= timedelta(minutes=kis_minute.PAGE_ROWS)
    # Eight full pages of 120 minutes back from 20:00 end at 04:01 - the page cap runs out before a short page.
    got = kis_minute.KisMinuteHistory(_Fake(pages)).kr_day("487720", DAY)
    assert not got.complete and got.incomplete_reason == "PAGE_LIMIT"
