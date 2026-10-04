"""미장 유니버스 v2 생성(`scripts/ops/build_us_universe.py`) — lake 없이 판정 함수만.

고정하는 계약(실제로 틀릴 수 있는 입력만):

* as-of 뒤 봉은 봉 수에도 거래대금에도 들어가지 않는다(19봉 + 미래 1봉 = 봉 부족)
* NaN 가격은 0·통과가 아니라 ``invalid_values``, 창 안 빈 세션은 ``missing_bars``
* 비일반주식(설명부 Warrant · ``$`` 우선주)과 KIS 거래소 코드 없는 상장소(ARCA)는 명부 단계에서 제외
* 사유별 건수의 합 = 명부 종목 수, 하한은 경계값 포함
"""

from __future__ import annotations

import importlib.util
import json
import math
import sys
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
_SPEC = importlib.util.spec_from_file_location(
    "build_us_universe_under_test", _REPO / "scripts" / "ops" / "build_us_universe.py"
)
assert _SPEC is not None and _SPEC.loader is not None
build = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = build
_SPEC.loader.exec_module(build)

WINDOW = [f"202609{d:02d}" for d in range(1, 21)]  # 20 개 '세션'(판정 함수는 달력을 읽지 않는다)
AS_OF = WINDOW[-1]
FUTURE = "20261001"


def _lane(days, close=10.0, volume=1_000):
    n = len(days)
    closes = close if isinstance(close, list) else [close] * n
    return {
        "days": list(days),
        "open": list(closes), "high": list(closes), "low": list(closes), "close": list(closes),
        "volume": [volume] * n,
        "source": ["kis_overseas_dailyprice"] * n,
    }


def _row(symbol, name="Test Corp - Common Stock", exchange="NASDAQ", excd="NAS"):
    return build.RosterRow(symbol, name, exchange, excd, None if excd else f"상장소 {exchange}")


def test_future_bar_never_counts_and_bad_values_are_their_own_reason():
    rows = [_row("FUT"), _row("NAN"), _row("GAP"), _row("PENNY"), _row("OK"), _row("NONE")]
    nan_closes = [10.0] * 20
    nan_closes[7] = math.nan
    bars = {
        # 19 봉 + as-of 뒤 1 봉(거래대금 거대) — 미래 봉을 세면 20 봉이 되어 통과한다
        "FUT": _lane([*WINDOW[1:], FUTURE], volume=10**9),
        "NAN": _lane(WINDOW, close=nan_closes),
        "GAP": _lane(WINDOW[:5] + WINDOW[6:]),
        "PENNY": _lane(WINDOW, close=0.5, volume=10**8),
        "OK": _lane([*WINDOW, FUTURE], close=[5.0] * 20 + [500.0], volume=200),
    }
    verdicts = {
        v.row.symbol: v
        for v in build.classify(rows, bars, WINDOW, earlier_bars={"GAP": 300})
    }
    assert verdicts["FUT"].reason == "insufficient_bars"
    assert verdicts["NAN"].reason == "invalid_values"
    assert "OHLC_NON_FINITE" in verdicts["NAN"].detail
    assert verdicts["GAP"].reason == "missing_bars"
    assert verdicts["PENNY"].reason == "price_below_1"
    assert verdicts["NONE"].reason == "no_d1"
    ok = verdicts["OK"]
    assert ok.reason is None and ok.close == 5.0 and ok.adv_usd == 1_000.0  # 미래 봉 500 달러 배제


def test_roster_stage_cuts_non_common_and_unmapped_venue_and_counts_sum(tmp_path):
    master = tmp_path / "us_universe_master.json"
    master.write_text(
        json.dumps({
            "schema_version": "us_universe_master.v1",
            "source_date": "20261003",
            "filter_revision": "common_stock_name_markers.v3",
            "symbols": [
                {"symbol": "AAA", "name": "Aaa Inc. - Common Stock", "exchange": "NASDAQ"},
                {"symbol": "AAAW", "name": "Aaa Inc. - Warrants", "exchange": "NASDAQ"},
                {"symbol": "BBB$A", "name": "Bbb Corp Pref A", "exchange": "NYSE"},
                {"symbol": "CCC", "name": "Ccc Trust", "exchange": "ARCA"},
                {"symbol": "SPY", "name": "SPDR S&P 500", "exchange": "AMEX"},
            ],
        }),
        encoding="utf-8",
    )
    rows, source = build.read_roster(master)
    assert source["symbols"] == 5 and len(source["sha256"]) == 64
    bars = {s: _lane(WINDOW, volume=100_000) for s in ("AAA", "AAAW", "BBB$A", "CCC", "SPY")}
    verdicts = build.classify(rows, bars, WINDOW, earlier_bars={}, excluded_ids={"SPY"})
    reasons = {v.row.symbol: v.reason for v in verdicts}
    assert reasons == {
        "AAA": None, "AAAW": "non_common", "BBB$A": "non_common",
        "CCC": "venue_unmapped", "SPY": "benchmark",
    }
    # AAA 의 거래대금 = 10 × 100,000 = 1,000,000 — 하한은 경계값을 포함한다
    members, counts = build.apply_floor(verdicts, 1_000_000)
    assert [m.row.symbol for m in members] == ["AAA"]
    members, counts = build.apply_floor(verdicts, 1_000_000.01)
    assert members == [] and counts["adv_below_floor"] == 1
    assert sum(counts.values()) + len(members) == len(rows)
