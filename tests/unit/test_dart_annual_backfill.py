"""Annual EPS depth for the SUE screen input: KR 사업보고서 history backfill (`dart_annual_backfill`) and the
analysis-universe read of it, US SEC companyfacts annual depth (`analysis_universe.ANNUAL_YEARS`).

DART payloads copy the measured ``fnlttSinglAcntAll`` columns (`test_dart_company_fundamentals`); 013 = no data.
"""

from __future__ import annotations

import importlib.util
import json
import sqlite3
import sys
from datetime import UTC, datetime
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import httpx
import pytest

from stockbot.analysis import dart_annual_backfill as bf
from stockbot.analysis import universe_inputs as ui

_JOBS = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs"
NOW = datetime(2026, 10, 4, 3, 0, tzinfo=UTC)  # 12:00 KST
DAY_NS = 86_400 * 1_000_000_000


def _load(job: str):
    sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location(f"data_job_{job}", _JOBS / f"{job}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _annual_payload(corp: str, year: int, eps: float, *, seq: int = 1) -> dict:
    receipt = f"{year + 1}0331{seq:06d}"

    def row(account_id, name, current, prior, sj_div):
        return {
            "rcept_no": receipt, "reprt_code": "11011", "bsns_year": str(year), "corp_code": corp,
            "sj_div": sj_div, "sj_nm": sj_div, "account_id": account_id, "account_nm": name,
            "account_detail": "-", "thstrm_amount": str(current), "frmtrm_amount": str(prior),
            "ord": "1", "currency": "KRW",
        }  # fmt: skip

    return {"status": "000", "message": "정상", "list": [
        row("ifrs-full_Revenue", "매출액", 5000, 4000, "IS"),
        row("dart_OperatingIncomeLoss", "영업이익", 600, 450, "IS"),
        row("ifrs-full_ProfitLoss", "당기순이익", 500, 400, "IS"),
        row("ifrs-full_Assets", "자산총계", 10000, 9000, "BS"),
        row("ifrs-full_Liabilities", "부채총계", 4000, 3800, "BS"),
        row("ifrs-full_Equity", "자본총계", 6000, 5200, "BS"),
        row("ifrs-full_CurrentAssets", "유동자산", 3000, 2800, "BS"),
        row("ifrs-full_CurrentLiabilities", "유동부채", 1500, 1400, "BS"),
        row("ifrs-full_BasicEarningsLossPerShare", "기본주당이익", eps, eps - 100, "IS"),
    ]}  # fmt: skip


# ── ledger + run (pure) ─────────────────────────────────────────────────────


def _ns(*parts: int) -> int:
    return int(datetime(*parts, tzinfo=UTC).timestamp()) * 1_000_000_000


def test_ledger_reserves_before_the_call_and_resets_each_kst_day(tmp_path: Path) -> None:
    clock = [_ns(2026, 10, 3, 23, 59)]  # 2026-10-04 08:59 KST
    ledger = bf.BackfillLedger(tmp_path / "l.sqlite", daily_cap=2, now_ns=lambda: clock[0])
    assert ledger.reserve() and ledger.reserve() and not ledger.reserve()
    ledger.close()
    reopened = bf.BackfillLedger(tmp_path / "l.sqlite", daily_cap=2, now_ns=lambda: clock[0])
    assert reopened.used_today() == 2 and not reopened.reserve()  # survives a restart
    # UTC midnight (09:01 KST) is the same Korean day: the cap still holds.
    clock[0] = _ns(2026, 10, 4, 0, 1)
    assert reopened.used_today() == 2 and not reopened.reserve()
    clock[0] = _ns(2026, 10, 4, 15, 1)  # 2026-10-05 00:01 KST
    assert reopened.used_today() == 0 and reopened.reserve()
    reopened.close()


class _Fake:
    """``fetch`` over a ``{(corp, year, fs_div): receipt}`` table; every call reserves first."""

    def __init__(
        self, ledger: bf.BackfillLedger, table: dict, *, raise_on: dict | None = None
    ) -> None:
        self.ledger, self.table, self.raise_on = ledger, table, raise_on or {}
        self.calls: list[tuple[str, int, str]] = []

    def __call__(self, corp: str, year: int, fs_div: str) -> str | None:
        if not self.ledger.reserve():
            raise bf.DailyCapReached("cap")
        self.calls.append((corp, year, fs_div))
        error = self.raise_on.get((corp, year, fs_div))
        if error is not None:
            raise error
        return self.table.get((corp, year, fs_div))


def _run(
    ledger, fake, *, corps, years, cached=None, separate=(), now_ns=1_791_100_000_000_000_000, **kw
):
    return bf.run_backfill(
        corps=corps, years=years, ledger=ledger, cached=cached or {}, fetch=fake,
        calls_made=lambda: len(fake.calls), separate_first=set(separate), now_ns=lambda: now_ns,
        log=lambda _line: None, **kw,
    )  # fmt: skip


def test_newest_years_first_separate_fallback_gap_and_resume(tmp_path: Path) -> None:
    # The ledger stamps NO_DATA with its own clock and the retry age is measured against the run's: both fixed at
    # the run's instant (with the wall clock the "91 days later" retry failed from 2026-10-05 16:46 KST on).
    ledger = bf.BackfillLedger(tmp_path / "l.sqlite", daily_cap=100, now_ns=lambda: 1_791_100_000_000_000_000)
    table = {
        ("A", 2024, "CFS"): "R-A24", ("A", 2023, "CFS"): "R-A23", ("A", 2022, "CFS"): "R-A22",
        ("B", 2025, "OFS"): "R-B25", ("B", 2024, "OFS"): "R-B24",
    }  # fmt: skip
    fake = _Fake(ledger, table)
    summary = _run(ledger, fake, corps=["A", "B"], years=[2022, 2023, 2024, 2025],
                   cached={("A", 2025): "R-A25"}, separate={("B", 2024)})  # fmt: skip
    # Year by year, newest first; B 2024 is separate-only in DART's own main-accounts answer → OFS first;
    # B 2023 has neither → NO_DATA, and 2022 is beyond the gap (never called).
    assert fake.calls == [
        ("B", 2025, "CFS"), ("B", 2025, "OFS"),
        ("A", 2024, "CFS"), ("B", 2024, "OFS"),
        ("A", 2023, "CFS"), ("B", 2023, "CFS"), ("B", 2023, "OFS"),
        ("A", 2022, "CFS"),
    ]  # fmt: skip
    assert (
        summary.fetched,
        summary.no_data,
        summary.cached,
        summary.beyond_gap,
        summary.calls,
    ) == (5, 1, 1, 1, 8)
    assert ledger.counts() == {"CACHED": 1, "DONE": 5, "NO_DATA": 1}
    assert ledger.unit("B", 2023)[0] == bf.NO_DATA
    # Resume: everything decided → no call.
    again = _Fake(ledger, table)
    second = _run(ledger, again, corps=["A", "B"], years=[2022, 2023, 2024, 2025])
    assert again.calls == [] and second.calls == 0 and second.known_no_data == 1
    # A NO_DATA older than the retry age is asked again.
    later = _Fake(ledger, table)
    _run(ledger, later, corps=["B"], years=[2023], now_ns=1_791_100_000_000_000_000 + 91 * DAY_NS)
    assert later.calls == [("B", 2023, "CFS"), ("B", 2023, "OFS")]
    ledger.close()


def test_daily_cap_stops_inside_the_unit_and_the_next_day_resumes_it(tmp_path: Path) -> None:
    clock = [1_791_100_000_000_000_000]
    ledger = bf.BackfillLedger(tmp_path / "l.sqlite", daily_cap=3, now_ns=lambda: clock[0])
    table = {("A", 2025, "OFS"): "R1", ("B", 2025, "CFS"): "R2", ("C", 2025, "CFS"): "R3"}
    fake = _Fake(ledger, table)
    summary = _run(ledger, fake, corps=["A", "B", "C"], years=[2025], now_ns=clock[0])
    # A = CFS(013) + OFS, B = CFS, C would be the 4th call → stopped before calling, left pending.
    assert len(fake.calls) == 3 and summary.stop == "원장 일 상한 3"
    assert summary.pending_by_year == {2025: 1} and ledger.unit("C", 2025) is None
    clock[0] += DAY_NS
    fake2 = _Fake(ledger, table)
    resumed = _run(ledger, fake2, corps=["A", "B", "C"], years=[2025], now_ns=clock[0])
    assert fake2.calls == [("C", 2025, "CFS")] and resumed.stop is None
    ledger.close()


def test_dart_020_stops_the_run_and_a_failure_is_retried_then_given_up(tmp_path: Path) -> None:
    ledger = bf.BackfillLedger(tmp_path / "l.sqlite", daily_cap=100)
    fake = _Fake(ledger, {}, raise_on={("A", 2025, "CFS"): bf.DartLimitReached("020")})
    summary = _run(ledger, fake, corps=["A", "B"], years=[2025])
    assert (
        "020" in summary.stop
        and fake.calls == [("A", 2025, "CFS")]
        and ledger.unit("A", 2025) is None
    )
    boom = _Fake(ledger, {}, raise_on={("B", 2025, "CFS"): RuntimeError("OpenDART HTTP 500")})
    for _ in range(bf.MAX_ATTEMPTS):
        _run(ledger, boom, corps=["B"], years=[2025])
    assert ledger.unit("B", 2025)[:2] == (bf.FAILED, bf.MAX_ATTEMPTS)
    calls = len(boom.calls)
    assert _run(ledger, boom, corps=["B"], years=[2025]).gave_up == 1 and len(boom.calls) == calls
    ledger.close()


def test_dry_run_counts_without_calling_or_writing(tmp_path: Path) -> None:
    ledger = bf.BackfillLedger(tmp_path / "l.sqlite", daily_cap=100)
    fake = _Fake(ledger, {})
    summary = _run(
        ledger, fake, corps=["A", "B"], years=[2024, 2025], cached={("A", 2025): "R"}, dry_run=True
    )
    assert fake.calls == [] and ledger.counts() == {} and ledger.used_today() == 0
    assert summary.pending_by_year == {2025: 1, 2024: 2} and summary.cached == 1
    ledger.close()


def test_latest_due_year_waits_for_the_filing_deadline() -> None:
    from datetime import date

    assert bf.latest_due_year(date(2026, 3, 31)) == 2024
    assert bf.latest_due_year(date(2026, 4, 1)) == 2025


# ── job end to end: DART (mock transport) → provider cache → analysis_universe periods ──


def _staging(data_root: Path) -> Path:
    path = data_root / "state" / "analysis_universe" / "KR.sqlite"
    conn = ui.open_staging(path)
    rows = [
        ui.reference_row(symbol=symbol, market="KR", as_of_date="20261001", source_id=ui.SRC_DART_CORP,
                         values={"issuer_code": corp}, ingested_at_ns=1)
        for symbol, corp in (("000001", "00000001"), ("000002", "00000002"))
    ]  # fmt: skip
    ui.replace_reference_rows(conn, "KR", rows)
    # DART's own 2024 사업보고서 main-accounts answer listed 000002 with separate statements only.
    multi = [{"bsns_year": "2024", "reprt_code": "11011", "stock_code": "000002", "corp_code": "00000002",
              "fs_div": "OFS", "sj_div": "IS", "account_nm": "매출액", "rcept_no": "20250331000002",
              "currency": "KRW", "thstrm_amount": "10"}]  # fmt: skip
    ui.store_multi_slot(conn, 2024, "11011", multi, companies=1, calls=1, fetched_at_ns=1)
    conn.close()
    return path


def test_job_fills_the_shared_cache_and_analysis_universe_reads_seven_annual_years(
    tmp_path, monkeypatch
) -> None:
    from stockbot.shared.analysis_lake import store_cached_json

    data_root = tmp_path / "data"
    _staging(data_root)
    cache_dir = data_root / "observe" / "dart_analysis_cache"
    # 2025 for 000001 is already cached (the deep producer's entry): never fetched again.
    store_cached_json(cache_dir / "financial_00000001_2025_11011_CFS.json", {
        "request": {"corp_code": "00000001", "business_year": 2025, "report_code": "11011", "fs_div": "CFS"},
        "payload": _annual_payload("00000001", 2025, 900),
    })  # fmt: skip
    available = {("00000001", y, "CFS"): 900 - (2025 - y) * 50 for y in range(2019, 2025)}
    available.update({("00000002", y, "OFS"): 300 for y in (2024, 2025)})
    seen: list[tuple[str, int, str]] = []

    def handler(request: httpx.Request) -> httpx.Response:
        query = {k: v[0] for k, v in parse_qs(urlsplit(str(request.url)).query).items()}
        assert urlsplit(str(request.url)).path == "/api/fnlttSinglAcntAll.json"
        assert query["crtfc_key"] == "test-key" and query["reprt_code"] == "11011"
        key = (query["corp_code"], int(query["bsns_year"]), query["fs_div"])
        seen.append(key)
        if key not in available:
            return httpx.Response(
                200, json={"status": "013", "message": "조회된 데이타가 없습니다."}
            )
        return httpx.Response(
            200, json=_annual_payload(key[0], key[1], available[key], seq=len(seen))
        )

    env = tmp_path / "trade.env"
    env.write_text("DART_API_KEY=test-key\n", encoding="utf-8")
    job = _load("dart_annual_backfill")
    argv = ["--data-root", str(data_root), "--env-file", str(env), "--min-interval", "0"]
    # dry-run first: counts only.
    assert job.main([*argv, "--dry-run"], now=NOW) == 0 and seen == []
    with httpx.Client(transport=httpx.MockTransport(handler)) as client:
        assert job.main(argv, now=NOW, client=client) == 0
    # 000001: 2024..2019 CFS (6 calls); 000002: 2025 CFS 013 + OFS · 2024 OFS first (hint) · 2023 CFS+OFS 013 → gap.
    assert len(seen) == 6 + 2 + 1 + 2
    assert ("00000002", 2024, "CFS") not in seen and not any(
        k[:2] == ("00000002", 2022) for k in seen
    )
    ledger = bf.BackfillLedger(
        data_root / "state" / "analysis_universe" / "dart_annual_backfill.sqlite", daily_cap=1
    )
    assert ledger.counts() == {"CACHED": 1, "DONE": 8, "NO_DATA": 1} and ledger.used_today() == 11
    ledger.close()
    # Re-run: nothing left to ask.
    with httpx.Client(transport=httpx.MockTransport(handler)) as client:
        assert job.main(argv, now=NOW, client=client) == 0
    assert len(seen) == 11

    # analysis_universe (no network) reads the history years from the same cache.
    au = _load("analysis_universe")
    monkeypatch.setattr(au, "lake_recent_instruments", lambda *_a, **_k: {"000001", "000002"})
    store_cached_json(cache_dir / "corp_codes.json", {"date": "20261001",
                      "mapping": {"000001": "00000001", "000002": "00000002"}})  # fmt: skip
    conn = ui.open_staging(data_root / "state" / "analysis_universe" / "KR.sqlite")
    args = au.build_parser().parse_args(
        ["--market", "KR", "--no-network", "--data-root", str(data_root)]
    )
    counts = au.kr_collect(data_root, conn, {}, lambda _m: None, NOW, args)
    annual = conn.execute(
        "SELECT instrument_id, fiscal_year, eps, available_date FROM period_rows "
        "WHERE period_type = 'ANNUAL' ORDER BY instrument_id, fiscal_year DESC"
    ).fetchall()
    conn.close()
    assert counts["full_reports"] == 9
    assert [(s, y, e) for s, y, e, _d in annual] == [
        *(("000001", y, 900 - (2025 - y) * 50) for y in range(2025, 2018, -1)),
        ("000002", 2025, 300), ("000002", 2024, 300),
    ]  # fmt: skip
    assert annual[0][3] == "2026-03-31"  # available = the receipt number's date


def test_history_slots_extend_the_three_report_window_to_seven_years() -> None:
    from datetime import date

    au = _load("analysis_universe")
    annual = [s[0] for s in au.dart_slots(date(2026, 10, 4)) if s[1] == "11011"]
    history = [s[0] for s in au.history_slots(date(2026, 10, 4))]
    assert annual == [2025, 2024, 2023] and history == [2022, 2021, 2020, 2019]


# ── US: companyfacts already hold the history — the period selection kept three ──


def _sec_payload() -> dict:
    def annual(year: int, val: float) -> dict:
        return {"start": f"{year}-01-01", "end": f"{year}-12-31", "val": val, "filed": f"{year + 1}-02-15",
                "form": "10-K", "accn": f"0000000001-{(year + 1) % 100:02d}-000001"}  # fmt: skip

    years = range(2018, 2026)
    return {"cik": 1, "entityName": "Deep History Co", "facts": {"us-gaap": {
        "Revenues": {"units": {"USD": [annual(y, 1000.0 + y) for y in years]}},
        "NetIncomeLoss": {"units": {"USD": [annual(y, 100.0 + y) for y in years]}},
        "EarningsPerShareDiluted": {"units": {"USD/shares": [annual(y, (y - 2000) / 10) for y in years]}},
    }}, "dei": {}}  # fmt: skip


def test_us_shallow_symbols_are_refetched_at_seven_annual_years(tmp_path, monkeypatch) -> None:
    from stockbot.markets.us.sources import sec_edgar_client as sec

    data_root = tmp_path / "data"
    state = data_root / "state"
    state.mkdir(parents=True)
    (state / "us_universe_master.json").write_text(json.dumps({"source_date": "20261003", "symbols": [
        {"symbol": "DEEP", "name": "Deep"}, {"symbol": "DONE", "name": "Done"}]}), encoding="utf-8")  # fmt: skip
    (state / "us_cik_map.json").write_text(json.dumps({"source_date": "20261003", "map": {"DEEP": 1, "DONE": 2}}),
                                           encoding="utf-8")  # fmt: skip
    conn = ui.open_staging(state / "analysis_universe" / "US.sqlite")
    recent = int(NOW.timestamp() * 1e9) - DAY_NS
    with conn:
        # DEEP was fetched yesterday at the old depth (annual_depth NULL); DONE at the current depth.
        conn.execute("INSERT INTO sec_status (symbol, cik, fetched_at_ns, status, periods) VALUES ('DEEP', 1, ?, 'OK', 3)",
                     (recent,))  # fmt: skip
        conn.execute("INSERT INTO sec_status (symbol, cik, fetched_at_ns, status, periods, annual_depth) "
                     "VALUES ('DONE', 2, ?, 'OK', 3, 7)", (recent,))  # fmt: skip
        conn.execute("INSERT INTO run_counts VALUES ('edgar_index', 'US', 'through', ?)",
                     (NOW.date().toordinal() - 1,))  # fmt: skip
    asked: list[int] = []

    class FakeClient:
        def __init__(self, **_kw) -> None:
            pass

        def fetch_companyfacts(self, cik, *, filed_before=None):
            asked.append(cik)
            return sec.parse_company_facts(_sec_payload(), filed_before=filed_before)

    monkeypatch.setattr(sec, "SecEdgarClient", FakeClient)
    au = _load("analysis_universe")
    monkeypatch.setattr(au, "edgar_changed_ciks", lambda *_a, **_k: set())
    args = au.build_parser().parse_args(
        ["--market", "US", "--data-root", str(data_root), "--sec-limit", "5"]
    )
    counts = au.us_collect(data_root, conn, lambda _m: None, NOW, args)
    assert asked == [1] and counts["sec_shallow"] == 1
    years = [row[0] for row in conn.execute(
        "SELECT fiscal_year FROM period_rows WHERE instrument_id = 'DEEP' AND period_type = 'ANNUAL' "
        "ORDER BY fiscal_year DESC")]  # fmt: skip
    depth = conn.execute("SELECT annual_depth FROM sec_status WHERE symbol = 'DEEP'").fetchone()[0]
    conn.close()
    assert years == [2025, 2024, 2023, 2022, 2021, 2020, 2019] and depth == au.ANNUAL_YEARS


def test_old_staging_gains_the_depth_column_without_touching_rows(tmp_path) -> None:
    path = tmp_path / "US.sqlite"
    conn = sqlite3.connect(path)
    conn.execute(
        "CREATE TABLE sec_status (symbol TEXT PRIMARY KEY, cik INTEGER, fetched_at_ns INTEGER NOT NULL, "
        "status TEXT NOT NULL, reason TEXT, periods INTEGER NOT NULL, equity REAL, equity_as_of TEXT, "
        "shares REAL, shares_basis TEXT, shares_as_of TEXT)"
    )
    conn.execute(
        "INSERT INTO sec_status (symbol, cik, fetched_at_ns, status, periods) VALUES ('A', 1, 5, 'OK', 11)"
    )
    conn.commit()
    conn.close()
    conn = ui.open_staging(path)
    assert conn.execute("SELECT symbol, periods, annual_depth FROM sec_status").fetchall() == [
        ("A", 11, None)
    ]
    conn.close()


@pytest.fixture(autouse=True)
def _no_job_log_outside_tmp(monkeypatch, tmp_path):
    """The jobs' run lock and log live under ``--data-root``/state — always tmp here."""
    monkeypatch.chdir(tmp_path)
