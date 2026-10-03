"""STR-9/STR-10 — 보유 종목 이벤트 캘린더 + 실적 당일 재평가 의제.

네트워크 0: KIS 상태 조회는 주입 seam(``status_lookup``)으로 대체하고, 실적 캘린더는 캐시 파일을
직접 깐다. 소스가 없는 축(배당락)이 **0건이 아니라 ABSENT** 로 나오는지가 핵심 검증이다.
"""
from __future__ import annotations

import json

from stockbot.analysis.holding_events import (
    AXIS_ACCUMULATE_REVIEW,
    AXIS_EARNINGS,
    AXIS_EX_DIVIDEND,
    AXIS_MANAGEMENT,
    AXIS_TRADING_HALT,
    build_holding_events,
    earnings_today,
)
from stockbot.markets.kr.gates.stock_status import StockStatus
from stockbot.markets.kr.sources.kr_earnings_calendar import KR_EARNINGS_CALENDAR_FILENAME
from stockbot.shared.utils.atomic_json import write_json


class _Target:
    def __init__(self, symbol: str, added: str) -> None:
        self.symbol = symbol
        self.added_date = added
        self.exit_thesis = None


def _write_earnings(state_dir, rows) -> None:
    write_json(state_dir / KR_EARNINGS_CALENDAR_FILENAME, {
        "kst_date": "2026-09-15", "generated_at_utc": "2026-09-15T00:00:00+00:00",
        "source": "test", "rows": rows,
    })


def _halted(symbol: str) -> StockStatus:
    return StockStatus(
        status_code="58", status_key="trading_halt", status_label="거래정지",
        mrkt_warn_code="00", mrkt_warn_key="none", mrkt_warn_label="",
        sltr_yn="N", temp_stop_yn="Y", mang_issu_yn="N",
        tradeable=False, block_reasons=("거래정지(temp_stop_yn)",),
    )


def _managed(symbol: str) -> StockStatus:
    return StockStatus(
        status_code="51", status_key="management", status_label="관리종목",
        mrkt_warn_code="00", mrkt_warn_key="none", mrkt_warn_label="",
        sltr_yn="N", temp_stop_yn="N", mang_issu_yn="Y",
        tradeable=False, block_reasons=("관리종목(mang_issu_cls_code=Y)",),
    )


def test_ex_dividend_axis_is_absent_not_empty(tmp_path) -> None:
    """소스가 없는 축을 '이벤트 0건'으로 적지 않는다(소비자가 '배당락 없음'으로 읽는다)."""
    events = build_holding_events(
        symbols=["005930"], status_lookup=None, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    axis = events["axes"][AXIS_EX_DIVIDEND]
    assert axis["status"] == "ABSENT"
    assert axis["rows"] == []
    assert "provider" in axis["blank_reason"]


def test_status_axes_are_unavailable_without_a_lookup(tmp_path) -> None:
    events = build_holding_events(
        symbols=["005930"], status_lookup=None, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    for axis in (AXIS_MANAGEMENT, AXIS_TRADING_HALT):
        assert events["axes"][axis]["status"] == "UNAVAILABLE"


def test_status_rows_split_management_and_halt(tmp_path) -> None:
    lookup = {"005930": _managed("005930"), "000660": _halted("000660")}.get
    events = build_holding_events(
        symbols=["005930", "000660"], status_lookup=lookup, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    assert [row["symbol"] for row in events["axes"][AXIS_MANAGEMENT]["rows"]] == ["005930"]
    assert [row["symbol"] for row in events["axes"][AXIS_TRADING_HALT]["rows"]] == ["000660"]
    assert events["axes"][AXIS_MANAGEMENT]["status"] == "LIVE"


def test_total_status_failure_is_not_reported_as_zero_events(tmp_path) -> None:
    """전수 실패를 '이벤트 없음'으로 적으면 죽은 필터가 정상으로 위장된다."""
    events = build_holding_events(
        symbols=["005930", "000660"], status_lookup=lambda _s: None, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    assert events["axes"][AXIS_TRADING_HALT]["status"] == "UNAVAILABLE"
    assert "전수 실패" in events["axes"][AXIS_TRADING_HALT]["blank_reason"]


def test_earnings_axis_projects_only_held_symbols(tmp_path) -> None:
    _write_earnings(tmp_path, [
        {"symbol": "005930", "date": "2026-10-08", "basis": "pattern", "estimated": True,
         "n_samples": 8, "deadline": "2026-11-14"},
        {"symbol": "999999", "date": "2026-10-09", "basis": "pattern", "estimated": True,
         "n_samples": 8, "deadline": "2026-11-14"},
    ])
    events = build_holding_events(
        symbols=["005930"], status_lookup=None, state_dir=tmp_path, trading_date="2026-09-15",
    )
    rows = events["axes"][AXIS_EARNINGS]["rows"]
    assert [row["symbol"] for row in rows] == ["005930"]
    assert rows[0]["estimated"] is True             # 추정 라벨은 지우지 않는다


def test_accumulate_review_rows_carry_both_deadlines(tmp_path) -> None:
    events = build_holding_events(
        symbols=["005930"], status_lookup=None, state_dir=tmp_path, trading_date="2026-09-15",
        targets=[_Target("005930", "2026-01-01")],
    )
    row = events["axes"][AXIS_ACCUMULATE_REVIEW]["rows"][0]
    assert (row["next_review_at"], row["hard_review_at"]) == ("2026-04-01", "2027-01-01")
    assert row["due"] is True and row["hard_due"] is False


def test_only_pattern_based_earnings_fire_a_same_day_review(tmp_path) -> None:
    """법정기한(statutory)은 45/90일 폭의 마감일이라 '오늘 발표'가 아니다."""
    _write_earnings(tmp_path, [
        {"symbol": "005930", "date": "2026-09-15", "basis": "pattern", "estimated": True,
         "n_samples": 8, "deadline": "2026-11-14"},
        {"symbol": "000660", "date": "2026-09-15", "basis": "statutory", "estimated": True,
         "n_samples": 0, "deadline": "2026-09-15"},
    ])
    events = build_holding_events(
        symbols=["005930", "000660"], status_lookup=None, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    assert earnings_today(events, trading_date="2026-09-15") == ["005930"]
    assert earnings_today(events, trading_date="2026-09-16") == []


def test_earnings_day_writes_one_review_agenda_row_per_symbol(tmp_path) -> None:
    from stockbot.analysis.holding_events import _record_earnings_agenda
    from stockbot.shared.paths import review_agenda_log_path
    from stockbot.shared.utils.log_partition import dated_log_partition_paths

    _write_earnings(tmp_path, [
        {"symbol": "005930", "date": "2026-09-15", "basis": "pattern", "estimated": True,
         "n_samples": 8, "deadline": "2026-11-14"},
    ])
    events = build_holding_events(
        symbols=["005930"], status_lookup=None, state_dir=tmp_path, trading_date="2026-09-15",
    )
    partition = tmp_path / "ledger" / "counterfactual"
    assert _record_earnings_agenda(
        events, trading_date="2026-09-15", ledger_partition_dir=partition,
    ) == 1
    # 폴러·export 데몬이 같은 날 다시 불러도 원장이 자라지 않는다(파일 멱등).
    assert _record_earnings_agenda(
        events, trading_date="2026-09-15", ledger_partition_dir=partition,
    ) == 0
    base = review_agenda_log_path(partition)
    rows = [
        json.loads(line)
        for path in dated_log_partition_paths(base.parent, base.stem)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(rows) == 1
    assert rows[0]["kind"] == "earnings_review"
    assert rows[0]["source"] == "calendar"
    assert "005930" in rows[0]["detail"]


def test_us_tickers_are_not_mixed_into_the_kr_calendar(tmp_path) -> None:
    events = build_holding_events(
        symbols=["005930", "AAPL", "005930"], status_lookup=None, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    assert events["symbols"] == ["005930"]


def test_partial_status_failure_is_degraded_not_live(tmp_path) -> None:
    """절반 이상 실패한 판독을 LIVE 로 적으면 '관리종목 0건'이 조회 실패를 가린다."""
    lookup = {"005930": _managed("005930")}.get      # 나머지 2종목은 None(실패)
    events = build_holding_events(
        symbols=["005930", "000660", "035420"], status_lookup=lookup, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    axis = events["axes"][AXIS_MANAGEMENT]
    assert axis["status"] == "DEGRADED"
    assert (axis["attempted"], axis["failed"]) == (3, 2)
    assert "부분 판독" in axis["blank_reason"]
    assert [row["symbol"] for row in axis["rows"]] == ["005930"]   # 읽힌 건은 그대로 싣는다


def test_minor_status_failure_stays_live_with_counts(tmp_path) -> None:
    lookup = {"005930": _managed("005930"), "000660": _halted("000660")}.get
    events = build_holding_events(
        symbols=["005930", "000660", "035420"], status_lookup=lookup, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    axis = events["axes"][AXIS_TRADING_HALT]
    assert axis["status"] == "LIVE"
    assert (axis["attempted"], axis["failed"]) == (3, 1)


def test_no_kr_symbols_is_empty_not_live(tmp_path) -> None:
    events = build_holding_events(
        symbols=["AAPL"], status_lookup=lambda _s: None, state_dir=tmp_path,
        trading_date="2026-09-15",
    )
    assert events["axes"][AXIS_MANAGEMENT]["status"] == "EMPTY"


def test_agenda_dedup_keys_on_fields_not_substrings(tmp_path) -> None:
    """다른 종목의 오늘 의제 + 지난 분기의 같은 종목 행이 있어도 오늘 의제가 기록된다."""
    from stockbot.analysis.holding_events import _record_earnings_agenda
    from stockbot.risk.review_agenda import (
        KIND_EARNINGS_REVIEW,
        SOURCE_CALENDAR,
        ReviewAgendaLedger,
        ReviewAgendaRecord,
    )
    from stockbot.shared.paths import review_agenda_log_path
    from stockbot.shared.utils.log_partition import dated_log_partition_paths

    partition = tmp_path / "ledger" / "counterfactual"
    ledger = ReviewAgendaLedger(partition)
    # ① 지난 분기 같은 종목 행(문자열 부분일치 함정) ② 오늘 다른 종목 행
    ledger.record_once(ReviewAgendaRecord(
        kind=KIND_EARNINGS_REVIEW, source=SOURCE_CALENDAR, value_pct=0.0, limit_pct=0.0,
        trading_date="2026-06-15",
        detail="005930 실적 발표(추정) 당일 — 보유 논지 재평가 의제", symbol="005930",
    ))
    ledger.clear(KIND_EARNINGS_REVIEW)
    ledger.record_once(ReviewAgendaRecord(
        kind=KIND_EARNINGS_REVIEW, source=SOURCE_CALENDAR, value_pct=0.0, limit_pct=0.0,
        trading_date="2026-09-15",
        detail="000660 실적 발표(추정) 당일 — 보유 논지 재평가 의제", symbol="000660",
    ))

    _write_earnings(tmp_path, [
        {"symbol": "005930", "date": "2026-09-15", "basis": "pattern", "estimated": True,
         "n_samples": 8, "deadline": "2026-11-14"},
    ])
    events = build_holding_events(
        symbols=["005930"], status_lookup=None, state_dir=tmp_path, trading_date="2026-09-15",
    )
    assert _record_earnings_agenda(
        events, trading_date="2026-09-15", ledger_partition_dir=partition,
    ) == 1
    base = review_agenda_log_path(partition)
    rows = [
        json.loads(line)
        for path in dated_log_partition_paths(base.parent, base.stem)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    today_rows = [
        row for row in rows
        if row["trading_date"] == "2026-09-15" and row["symbol"] == "005930"
    ]
    assert len(today_rows) == 1


def test_a_refresh_under_rust_authority_imports_no_retired_module(tmp_path) -> None:
    """2026-10-03: the axis failed with ``LegacyAuthorityRetired`` on every run after the cutover
    (``portfolio.core_rebalance`` is fenced). The ledger readers now live outside the retired
    portfolio/scan graph, and the payload says the holdings are the legacy ledger's and how old."""
    import os
    import subprocess
    import sys
    from pathlib import Path

    repo = Path(__file__).resolve().parents[2]
    script = "\n".join([
        "import json, sys",
        "from pathlib import Path",
        "from stockbot.analysis.holding_events import refresh_holding_events",
        "from stockbot.shared.utils.env_loader import Settings",
        f"root = Path({str(tmp_path)!r})",
        "settings = Settings({'DATA_LEDGER_DIR': str(root / 'ledger')}, 'test')",
        "result = refresh_holding_events(settings, root / 'state', status_lookup=lambda _s: None)",
        "doc = json.loads((root / 'state' / 'holding_events.v1.json').read_text(encoding='utf-8'))",
        "assert result['status'] == 'OK', result",
        "assert doc['holdings_source'] == {'kind': 'LEGACY_COUNTERFACTUAL_LEDGER',"
        " 'ledger_files_as_of': None}, doc['holdings_source']",
        "bad = sorted(m for m in sys.modules if m.startswith(('stockbot.portfolio',"
        " 'stockbot.position', 'stockbot.app.scan')))",
        "assert not bad, bad",
    ])
    env = {**os.environ, "STOCKBOT_TRADING_AUTHORITY": "rust", "PYTHONPATH": str(repo)}
    result = subprocess.run(
        [sys.executable, "-c", script], cwd=repo, env=env,
        capture_output=True, text=True, timeout=120,
    )
    assert result.returncode == 0, result.stdout[-2000:] + result.stderr[-2000:]
