from __future__ import annotations

from datetime import UTC, datetime

from trade.shared.contracts.candidate_schema import DataQuality

from dashboard.us_observe_reader import UsObserveReader
from us_trade.observe.us_candidate_writer import write_us_candidate_file


def test_reader_rejects_wrong_schema_instead_of_projecting_it_live(tmp_path) -> None:
    path = tmp_path / "US_CLOSE_2026-08-05.json"
    path.write_text('{"schema_version":"wrong","candidates":[]}', encoding="utf-8")
    state = UsObserveReader(tmp_path).state(
        now=datetime(2026, 8, 5, 23, 0, tzinfo=UTC),
    )
    assert state["available"] is False
    assert state["error"] and "계약" in state["error"]


def test_reader_does_not_expose_expired_candidate_as_available(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
    )
    state = UsObserveReader(tmp_path).state(
        # CLOSE 후보는 다음 거래일(2026-08-06) 20:00 ET까지 유효하다. 그 경계를 지난 21:00 ET.
        now=datetime(2026, 8, 7, 1, 0, tzinfo=UTC),
    )
    assert state["available"] is False
    assert state["expired"] is True
    assert "만료" in state["blank_reason"]
