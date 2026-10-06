"""`stockcore.bars_view_panel(..., daily_values=True)` — the research join of `daily_values.v1` (`plan/DAT.md` DAT-28).

고정하는 계약:

* 체결은 있는데 거래대금이 없는 봉만 옆 데이터셋의 공식 값으로 채운다(봉 자기 값이 이긴다 —
  `stock_data::official_value::with_official_value`) · 봉마다 ``turnover_source`` = ``BAR`` · ``DAILY_VALUES`` · ``None``
* 값은 ``known_at_ns`` 에 알 수 있던 것만(적재 + 15분 — 러너와 같은 `stock_lake::daily_values::DailyValueBook`)
* 끄면(기본) 패널은 예전 그대로(``turnover_source``·``daily_values`` 키 없음) · ``bars_daily_panel`` 은 언제나 원 봉

설치된 ``stockcore`` 휠이 ``daily_values=`` 와 KR ``KRX_ONLY`` 값을 알아야 돈다 — 아니면 사유를 달고 건너뛴다.
"""

from __future__ import annotations

from datetime import UTC, date, datetime
from decimal import Decimal
from pathlib import Path
from types import SimpleNamespace

import pytest
import stockcore
from stockbot_io.jobs._open_commit import commit_partition
from stockbot_io.normalize.bars import bars_row, session_open_ns

DAY = date(2026, 8, 31)
#: 2026-08-31 15:30 KST.
CLOSED = int(datetime(2026, 8, 31, 6, 30, tzinfo=UTC).timestamp()) * 10**9
RECEIVED = CLOSED + 3_600 * 10**9
DELAY = 15 * 60 * 10**9
VALUE = 1_234_567_890_000


def _wheel_joins() -> bool:
    try:
        stockcore.bars_view_panel(
            "nowhere", "KR", "2026-08-31", "2026-08-31", known_at_ns=0, daily_values=True
        )
    except TypeError:
        return False
    except Exception:  # an empty root may fail otherwise; the keyword exists
        return True
    return True


def lake(tmp: Path) -> Path:
    root = tmp / "canonical"
    rows = [
        bars_row(
            instrument_id=ticker,
            market="KR",
            ts_ns=session_open_ns("KR", DAY.isoformat()),
            prices={k: Decimal("70000") for k in ("open", "high", "low", "close")},
            volume=volume,
            turnover=turnover,
            pit_available_at_ns=CLOSED + 600 * 10**9,
            quality="HEALTHY" if turnover is not None else "DEGRADED",
            source_id="kis_daily",
        )
        for ticker, volume, turnover in (
            ("000660", 3_000_000, 210_000_000_000),  # its own value
            ("005930", 15_000_000, None),  # a trade without one
        )
    ]
    stockcore.lake_commit_bars(
        str(root), "KR", "D1", "2026-08-01", rows, writer_id="test.history",
        source_revisions=["id-scheme:raw", "history:fixture"], expected_prev=0,
    )  # fmt: skip
    value = {
        "value_id": "", "market": "KR", "instrument_id": "005930", "id_scheme": "TICKER",
        "permanent_id": None, "session_date": DAY.isoformat(), "metric_id": "TRADED_VALUE",
        "source_metric_id": "ACC_TRDVAL", "value_raw": VALUE, "value_scale": 0, "currency": "KRW",
        "basis": "KRX_ONLY", "volume": 15_000_000, "source_id": "krx_openapi",
        "source_revision": "krx_openapi:20260831:sto/stk_bydd_trd:ab12", "occurred_at_ns": CLOSED,
        "available_at_ns": RECEIVED, "ingested_at_ns": RECEIVED, "quality": "HEALTHY",
        "revision": 0, "supersedes": None, "_rev": "krx_openapi:20260831:sto/stk_bydd_trd:ab12",
    }  # fmt: skip
    try:
        commit_partition(
            root, "daily_values", "market=KR/period=2026", [value], writer_id="test.values",
            dry_run=False, gc_args=SimpleNamespace(no_gc=True), now_ns=lambda: RECEIVED,
            label="test",
        )  # fmt: skip
    except (RuntimeError, ValueError) as exc:
        pytest.skip(f"설치된 stockcore 가 KR KRX_ONLY 값을 받지 않는다 — f6cee7fe 뒤 휠: {exc}")
    return root


needs_wheel = pytest.mark.skipif(
    not _wheel_joins(),
    reason="설치된 stockcore 의 bars_view_panel 에 daily_values= 가 없다 — 다음 휠에서 돈다",
)


@needs_wheel
def test_a_trade_without_a_value_is_filled_and_says_so(tmp_path: Path) -> None:
    root = lake(tmp_path)
    at = RECEIVED + DELAY
    panel = stockcore.bars_view_panel(
        str(root), "KR", "2026-08-31", "2026-08-31", known_at_ns=at, daily_values=True
    )
    filled, own = panel["bars"]["005930"], panel["bars"]["000660"]
    assert filled["turnover"] == [float(VALUE)] and filled["turnover_source"] == ["DAILY_VALUES"]
    assert own["turnover"] == [210_000_000_000.0] and own["turnover_source"] == ["BAR"]
    assert filled["close"] == [70000.0] and filled["volume"] == [15_000_000]
    assert panel["daily_values"]["filled"] == 1
    assert [name for name, _ in panel["daily_values"]["partitions"]] == ["market=KR/period=2026"]


@needs_wheel
def test_a_value_not_yet_knowable_fills_nothing(tmp_path: Path) -> None:
    root = lake(tmp_path)
    panel = stockcore.bars_view_panel(
        str(root), "KR", "2026-08-31", "2026-08-31", known_at_ns=RECEIVED + DELAY - 1,
        daily_values=True,
    )  # fmt: skip
    assert panel["bars"]["005930"]["turnover"] == [None]
    assert panel["bars"]["005930"]["turnover_source"] == [None]
    assert panel["daily_values"]["filled"] == 0


@needs_wheel
def test_off_by_default_and_the_raw_panel_stays_raw(tmp_path: Path) -> None:
    root = lake(tmp_path)
    at = RECEIVED + DELAY
    panel = stockcore.bars_view_panel(str(root), "KR", "2026-08-31", "2026-08-31", known_at_ns=at)
    assert panel["bars"]["005930"]["turnover"] == [None]
    assert "turnover_source" not in panel["bars"]["005930"] and "daily_values" not in panel
    raw = stockcore.bars_daily_panel(str(root), "KR", "2026-08-31", "2026-08-31", known_at_ns=at)
    assert raw["bars"]["005930"]["turnover"] == [None]
