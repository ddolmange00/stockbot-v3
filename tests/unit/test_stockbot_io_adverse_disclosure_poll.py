"""STRATEGY §7-1 ⑤ 악재공시 폴 300초 — `poll_adverse_disclosures` (offline: `httpx.MockTransport`, the symbol
master is a swapped `stockcore.symbol_resolve`).

DART rows copy the shape of `list.json` (`corp_code · corp_name · stock_code · corp_cls · report_nm · rcept_no ·
flr_nm · rcept_dt · rm`, as `providers/kr/dart_index.py` reads it); the targets come from a `hot_demand.v1` document
in the runner's shape (`C:\\stock\\state\\hot_demand.v1.json`, read 2026-10-04), read by the shared reader
(`stockbot_io.hot_demand`, its set pinned in `test_stockbot_io_hot_demand.py`). What is pinned: ① only claims that
hold or can take risk are targets ② the first poll that sees a filing is its `available_at_ns` (EXACT) and a later
poll is a re-observation ③ a changed row is the next revision ④ the daily call cap stops before calling ⑤ the key
never appears in the output ⑥ KR keeps every listed filing and a whole read states its list receipt (lead 6e
2026-10-14); a short read states none.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path

import httpx
import pytest
import stockcore
from stockbot_io import hot_demand
from stockbot_io.jobs import poll_adverse_disclosures as job

KST = timezone(timedelta(hours=9))
RUN = int(datetime(2026, 10, 6, 10, 0, tzinfo=KST).timestamp()) * 1_000_000_000
KEY = "dartkey-0123456789abcdef0123456789abcdef"
KR_IDS = {"005930": "KR-000000335", "000660": "KR-000000044", "035720": "KR-000000700"}


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": KR_IDS[s]}
            if s in KR_IDS
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)


def hot_demand_file(path: Path, produced_ns: int) -> Path:
    doc = {
        "schema": "hot_demand.v1",
        "produced_at_ns": produced_ns,
        "producer": "stock-runtime:24432",
        "entries": [
            {"market": "KR", "instrument_id": "005930", "reason": "OPEN_POSITION",
             "strategy_id": "S04_SWING_BREAKOUT", "requested_at_ns": 1},
            {"market": "KR", "instrument_id": "000660", "reason": "ENTRY_NEAR_CANDIDATE",
             "strategy_id": "S04_SWING_BREAKOUT", "requested_at_ns": 1, "priority": 1, "distance_bp": 294},
            {"market": "KR", "instrument_id": "035720", "reason": "ENTRY_NEAR_CANDIDATE",
             "strategy_id": "S04_SWING_BREAKOUT", "requested_at_ns": 1, "priority": 2},
            {"market": "US", "instrument_id": "AAPL", "reason": "OPEN_POSITION",
             "strategy_id": "S04_SWING_BREAKOUT", "requested_at_ns": 1},
        ],
        "unplaced": [],
    }
    path.write_text(json.dumps(doc), encoding="utf-8")
    return path


def dart_row(code: str, name: str, report: str, rcept_no: str, rm: str = "유") -> dict:
    return {"corp_code": "00" + code, "corp_name": name, "stock_code": code, "corp_cls": "Y",
            "report_nm": report, "rcept_no": rcept_no, "flr_nm": name, "rcept_dt": "20261006", "rm": rm}


class Dart:
    def __init__(self) -> None:
        self.rows = {
            "I": [dart_row("005930", "삼성전자", "횡령ㆍ배임혐의발생", "20261006800101"),
                  dart_row("035720", "카카오", "조회공시요구(현저한시황변동)", "20261006800102"),
                  dart_row("123456", "타사", "거래정지", "20261006800103")],
            "B": [dart_row("000660", "SK하이닉스", "주요사항보고서(유상증자결정)", "20261006000201")],
        }
        self.calls: list[dict] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        params = dict(request.url.params)
        self.calls.append(params)
        assert params["crtfc_key"] == KEY
        rows = self.rows.get(params["pblntf_ty"], [])
        if not rows:
            return httpx.Response(200, json={"status": "013", "message": "조회된 데이타가 없습니다."})
        return httpx.Response(200, json={"status": "000", "message": "정상", "page_no": 1, "page_count": 100,
                                         "total_count": len(rows), "total_page": 1, "list": rows})


def events(lake: Path) -> list[dict]:
    out = []
    root = lake / "events"
    for p in sorted(root.glob("market=*/source=dart_list_poll/period=*")):
        out.extend(stockcore.lake_read_rows(str(lake), "events", p.relative_to(root).as_posix())["rows"])
    return out


def list_receipts(lake: Path, day: str) -> list[dict]:
    partition = f"market=KR/period={day}"
    if not (lake / "dart_list_receipts" / partition).exists():
        return []
    rows = stockcore.lake_read_rows(str(lake), "dart_list_receipts", partition)["rows"]
    return sorted(rows, key=lambda r: r["fetched_at_ns"])


def argv(tmp: Path, hd: Path, *extra: str) -> list[str]:
    return ["--market", "KR", "--hot-demand", str(hd), "--lake-root", str(tmp / "lake" / "canonical"),
            "--symbol-master", str(tmp / "master"), "--state-dir", str(tmp / "state"), "--no-gc", *extra]


def test_poll_writes_first_seen_instant_and_reobserves(tmp_path: Path, capsys) -> None:
    hd = hot_demand_file(tmp_path / "hd.json", RUN - 10 * 1_000_000_000)
    dart = Dart()
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd, "--commit"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: RUN) == 0
    out = capsys.readouterr().out
    assert KEY not in out
    rows = events(tmp_path / "lake" / "canonical")
    # Every listed company's filing (lead 6e 2026-10-14), not the hot set's alone; 123456 is not in the master.
    assert sorted(r["source_event_id"] for r in rows) == [
        "20261006000201", "20261006800101", "20261006800102"]
    first = {r["source_event_id"]: r for r in rows}
    # The whole read's list receipt, after the events: both types, every page, DART's count.
    receipts = list_receipts(tmp_path / "lake" / "canonical", "2026-10-06")
    assert [(r["list_date"], r["list_types"], r["pages"], r["rows_read"], r["total_count"],
             r["fetched_at_ns"], r["completed_at_ns"], r["source"], r["source_id"]) for r in receipts] == [
        ("2026-10-06", "I,B", 2, 4, 4, RUN, RUN, "poll", "dart_list_poll")]
    assert all(r["available_at_ns"] == RUN and r["availability_policy"] == "EXACT" for r in rows)
    assert first["20261006800101"]["instrument_id"] == "KR-000000335"
    assert first["20261006800101"]["source_event_kind"] == "I"
    payload = json.loads(first["20261006800101"]["payload_json"])
    assert payload["report_nm"] == "횡령ㆍ배임혐의발생" and payload["rcept_dt"] == "20261006"
    # O-30e: the day's tender offers (D · D004) after the two lists.
    assert [c["pblntf_ty"] for c in dart.calls] == ["I", "B", "D"]
    assert dart.calls[2]["pblntf_detail_ty"] == "D004"

    # Five minutes later: the same rows are re-observations; a changed `rm` is the next revision.
    later = RUN + 300 * 1_000_000_000
    dart.rows["B"] = [dart_row("000660", "SK하이닉스", "주요사항보고서(유상증자결정)", "20261006000201", rm="유정")]
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd, "--commit"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: later) == 0
    rows = events(tmp_path / "lake" / "canonical")
    by = {}
    for r in rows:
        by.setdefault(r["source_event_id"], []).append(r)
    assert len(by["20261006800101"]) == 1 and by["20261006800101"][0]["available_at_ns"] == RUN
    revisions = sorted(by["20261006000201"], key=lambda r: r["revision"])
    assert [r["revision"] for r in revisions] == [0, 1]
    assert revisions[1]["available_at_ns"] == later
    # Each whole read is a receipt of its own; the first stands.
    receipts = list_receipts(tmp_path / "lake" / "canonical", "2026-10-06")
    assert [r["fetched_at_ns"] for r in receipts] == [RUN, later]


def test_daily_cap_stops_before_calling(tmp_path: Path, capsys) -> None:
    hd = hot_demand_file(tmp_path / "hd.json", RUN)
    dart = Dart()
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        code = job.main(argv(tmp_path, hd, "--commit", "--daily-cap", "1"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: RUN)
    assert code == 2
    assert len(dart.calls) == 1
    assert "daily call cap" in capsys.readouterr().out
    assert events(tmp_path / "lake" / "canonical") == []


def test_us_poll_uses_sec_acceptance(tmp_path: Path, monkeypatch) -> None:
    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": "US-000000015"} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    hd = hot_demand_file(tmp_path / "hd.json", RUN)
    run_us = int(datetime(2026, 10, 6, 21, 0, tzinfo=UTC).timestamp()) * 1_000_000_000
    calls: list[str] = []

    def sec(request: httpx.Request) -> httpx.Response:
        calls.append(request.url.path)
        assert request.headers["User-Agent"] == "Test Bot test@example.com"
        if request.url.path.endswith("company_tickers.json"):
            return httpx.Response(200, json={"0": {"cik_str": 320193, "ticker": "AAPL", "title": "Apple Inc."}})
        return httpx.Response(200, json={
            "cik": "320193", "tickers": ["AAPL"],
            "filings": {"recent": {
                "accessionNumber": ["0000320193-26-000101", "0000320193-25-000001"],
                "filingDate": ["2026-10-06", "2025-01-02"],
                "acceptanceDateTime": ["2026-10-06T16:05:09.000Z", "2025-01-02T16:00:00.000Z"],
                "form": ["8-K", "8-K"], "items": ["1.03", "2.02"],
                "reportDate": ["2026-10-06", "2025-01-02"],
            }},
        })

    with httpx.Client(transport=httpx.MockTransport(sec)) as client:
        code = job.main(
            ["--market", "US", "--hot-demand", str(hd), "--lake-root", str(tmp_path / "lake" / "canonical"),
             "--symbol-master", str(tmp_path / "master"), "--state-dir", str(tmp_path / "state"),
             "--no-gc", "--commit"],
            client=client, environ={"SEC_USER_AGENT": "Test Bot test@example.com"}, now_ns=lambda: run_us,
        )
    assert code == 0
    root = tmp_path / "lake" / "canonical" / "events"
    rows = []
    for p in sorted(root.glob("market=US/source=sec_edgar/period=*")):
        rows.extend(stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events",
                                             p.relative_to(root).as_posix())["rows"])
    assert [r["source_event_id"] for r in rows] == ["0000320193-26-000101"]  # older than --us-since-days
    assert rows[0]["available_at_ns"] == int(datetime(2026, 10, 6, 16, 5, 9, tzinfo=UTC)
                                             .timestamp()) * 1_000_000_000
    assert rows[0]["source_event_kind"] == "8-K:1.03"


def test_us_universe_reads_each_filer_once_from_a_fixed_start(tmp_path: Path, monkeypatch, capsys) -> None:
    """``--universe`` makes every member a target without a hot-demand file; share classes of one filer
    are one read; ``BRK.B`` finds SEC's ``BRK-B``; ``--us-since`` is the window; a filer whose
    ``filings.recent`` was cut after the start is counted, not silently short."""
    # The normaliser resolves the filer's own SEC tickers (``BRK-B``) — the symbol master's SEC alias.
    ids = {"AAPL": "US-000000015", "BRK-B": "US-000000777", "GOOGL": "US-000000501"}

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": ids[s]} if s in ids
                else {"symbol": s, "status": "UNKNOWN", "instrument_id": None} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    universe = tmp_path / "US_LIQUIDITY_FLOOR@2026-10-06.json"
    universe.write_text(json.dumps({"members": [
        {"symbol": s} for s in ("AAPL", "BRK.B", "GOOG", "GOOGL", "NOSEC")
    ]}), encoding="utf-8")
    run_us = int(datetime(2026, 10, 6, 21, 0, tzinfo=UTC).timestamp()) * 1_000_000_000
    calls: list[str] = []

    def filings(cik: str, tickers: list[str], rows: list[tuple[str, str, str, str]], files: bool) -> dict:
        return {"cik": cik, "tickers": tickers, "filings": {
            "recent": {
                "accessionNumber": [r[0] for r in rows], "filingDate": [r[1] for r in rows],
                "acceptanceDateTime": [r[1] + "T21:30:00.000Z" for r in rows],
                "form": [r[2] for r in rows], "items": [r[3] for r in rows], "reportDate": [r[1] for r in rows],
            },
            "files": [{"name": f"CIK{int(cik):010d}-submissions-001.json"}] if files else [],
        }}

    def sec(request: httpx.Request) -> httpx.Response:
        calls.append(request.url.path)
        path = request.url.path
        if path.endswith("company_tickers.json"):
            return httpx.Response(200, json={
                "0": {"cik_str": 320193, "ticker": "AAPL", "title": "Apple Inc."},
                "1": {"cik_str": 1067983, "ticker": "BRK-B", "title": "Berkshire Hathaway"},
                "2": {"cik_str": 1652044, "ticker": "GOOGL", "title": "Alphabet Inc."},
                "3": {"cik_str": 1652044, "ticker": "GOOG", "title": "Alphabet Inc."},
            })
        if path.endswith("CIK0000320193.json"):
            return httpx.Response(200, json=filings("320193", ["AAPL"], [
                ("0000320193-26-000101", "2026-08-01", "8-K", "2.02,9.01"),
                ("0000320193-25-000001", "2025-12-30", "8-K", "8.01"),
            ], files=False))
        if path.endswith("CIK0001067983.json"):
            # Cut: the oldest recent filing is after the start, older ones are in files pages.
            return httpx.Response(200, json=filings("1067983", ["BRK-B"], [
                ("0001067983-26-000900", "2026-09-30", "4", ""),
                ("0001067983-26-000500", "2026-06-01", "8-K", "5.07"),
            ], files=True))
        assert path.endswith("CIK0001652044.json"), path
        return httpx.Response(200, json=filings("1652044", ["GOOGL"], [
            ("0001652044-26-000050", "2026-04-24", "10-Q", ""),
        ], files=False))

    with httpx.Client(transport=httpx.MockTransport(sec)) as client:
        code = job.main(
            ["--market", "US", "--universe", str(universe), "--us-since", "2026-01-01",
             "--lake-root", str(tmp_path / "lake" / "canonical"), "--symbol-master", str(tmp_path / "master"),
             "--state-dir", str(tmp_path / "state"), "--no-gc", "--commit"],
            client=client, environ={"SEC_USER_AGENT": "Test Bot test@example.com"}, now_ns=lambda: run_us,
        )
    assert code == 0
    submissions = [c for c in calls if "/submissions/" in c]
    assert len(submissions) == 3, "GOOG and GOOGL share one filer read"
    summary = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert summary["since"] == "2026-01-01"
    assert summary["no_cik"] == 1 and summary["no_cik_sample"] == ["NOSEC"]
    assert summary["event_kinds"] == {"FILING_8K": 2, "INSIDER_FORM4": 1, "FILING_10Q": 1}
    assert summary["recent_window_short"] == 1 and summary["recent_window_short_sample"] == ["BRK.B"]
    root = tmp_path / "lake" / "canonical" / "events"
    rows = []
    for p in sorted(root.glob("market=US/source=sec_edgar/period=*")):
        rows.extend(stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events",
                                             p.relative_to(root).as_posix())["rows"])
    by_id = {r["source_event_id"]: r for r in rows}
    assert "0000320193-25-000001" not in by_id, "before --us-since"
    assert by_id["0000320193-26-000101"]["source_event_kind"] == "8-K:2.02,9.01"
    assert by_id["0000320193-26-000101"]["available_at_ns"] == int(
        datetime(2026, 8, 1, 21, 30, tzinfo=UTC).timestamp()) * 1_000_000_000
    assert by_id["0001067983-26-000500"]["instrument_id"] == "US-000000777"


def test_us_universe_reads_the_version_valid_today_from_a_versions_folder(tmp_path: Path, capsys) -> None:
    """``--universe <versions folder>`` reads the version valid today (``resolve_universe_path``), so the daily
    universe-wide task needs no new command line when the monthly version changes; a folder with no valid version
    stops before any call."""
    folder = tmp_path / "us_universe"
    folder.mkdir()
    for valid_from, members in (("2026-09-01", ["OLD"]), ("2026-10-06", ["AAPL", "MSFT"])):
        (folder / f"US_LIQUIDITY_FLOOR@{valid_from}.json").write_text(json.dumps({
            "schema": "stockbot_universe.v1", "universe_id": "US_LIQUIDITY_FLOOR", "valid_from": valid_from,
            "members": [{"symbol": s} for s in members],
        }), encoding="utf-8")
    common = ["--market", "US", "--us-since", "2026-10-01", "--lake-root", str(tmp_path / "lake" / "canonical"),
              "--symbol-master", str(tmp_path / "master"), "--state-dir", str(tmp_path / "state"), "--no-gc"]
    calls: list[str] = []

    def sec(request: httpx.Request) -> httpx.Response:
        calls.append(str(request.url))
        return httpx.Response(500)

    with httpx.Client(transport=httpx.MockTransport(sec)) as client:
        code = job.main([*common, "--universe", str(folder), "--dry-run"], client=client, environ={},
                        now_ns=lambda: RUN)
    summary = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert summary["universe"] == [
        {"path": str(folder), "version": "US_LIQUIDITY_FLOOR@2026-10-06.json", "members": 2}
    ]
    assert code != 0 and calls == [], "no lake, no User-Agent: nothing asked"
    empty = tmp_path / "empty"
    empty.mkdir()
    code = job.main([*common, "--universe", str(empty), "--dry-run"], environ={}, now_ns=lambda: RUN)
    summary = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert code == job.EXIT_SOURCE and summary["error"].startswith("universe unreadable")


def test_no_targets_calls_nothing(tmp_path: Path) -> None:
    hd = tmp_path / "hd.json"
    hd.write_text(json.dumps({"schema": "hot_demand.v1", "produced_at_ns": RUN, "producer": "x",
                              "entries": [], "unplaced": []}), encoding="utf-8")
    dart = Dart()
    # --targets-only (the hot set alone): no target, no call.
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd, "--targets-only"), client=client, environ={"DART_API_KEY": KEY},
                        now_ns=lambda: RUN) == 0
    assert dart.calls == []
    # KR keeps every listed filing by default: the day's list is read whatever the hot set holds.
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd), client=client, environ={"DART_API_KEY": KEY},
                        now_ns=lambda: RUN) == 0
    assert [c["pblntf_ty"] for c in dart.calls] == ["I", "B", "D"]


def listing_history(state: Path) -> None:
    """KRX listing history (`kr_listing_history.v1`, the rows of `data/state/symbol_master/...` read 2026-10-06)."""
    row = {"boards": ["KOSPI"], "first_snapshot": "2010-01-04", "last_snapshot": "2026-10-01",
           "security_group": "주권"}
    doc = {"schema_version": "kr_listing_history.v1", "source_revision": "2026-10-03:ba33aa429731c571",
           "snapshots": ["2010-01-04", "2026-10-01"],
           "observations": [{**row, "isin": "KR7005930003", "symbol": "005930", "share_kind": "보통주"},
                            {**row, "isin": "KR7005931001", "symbol": "005935", "share_kind": "구형우선주"}]}
    (state / "symbol_master").mkdir(parents=True)
    (state / "symbol_master" / "kr_listing_history.json").write_text(json.dumps(doc), encoding="utf-8")


def test_preferred_target_gets_its_issuers_filing(tmp_path: Path, monkeypatch, capsys) -> None:
    """Owner 2026-10-06: DART files under the common share only — a held preferred sees its issuer's filing."""
    monkeypatch.setitem(KR_IDS, "005935", "KR-000000336")
    listing_history(tmp_path / "state")
    hd = tmp_path / "hd.json"
    hd.write_text(json.dumps({"schema": "hot_demand.v1", "produced_at_ns": RUN, "producer": "x", "unplaced": [],
                              "entries": [{"market": "KR", "instrument_id": "005935", "reason": "OPEN_POSITION",
                                           "strategy_id": "S04_SWING_BREAKOUT", "requested_at_ns": 1}]}),
                  encoding="utf-8")
    with httpx.Client(transport=httpx.MockTransport(Dart())) as client:
        assert job.main(argv(tmp_path, hd, "--commit", "--targets-only"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: RUN) == 0
    summary = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert summary["issuer_links"]["revision"] == "2026-10-03:ba33aa429731c571"
    # The hot set alone is not the day's list: no receipt.
    assert "list_receipt" not in summary
    rows = events(tmp_path / "lake" / "canonical")
    # The issuer is not a target: only the copy on the preferred, under its own event id.
    assert [(r["source_event_id"], r["instrument_id"]) for r in rows] == [
        ("20261006800101:005935", "KR-000000336")]
    payload = json.loads(rows[0]["payload_json"])
    assert payload["stock_code"] == "005930" and payload["report_nm"] == "횡령ㆍ배임혐의발생"
    assert payload["issuer_link"] == {"issuer": "005930", "source": "krx_isin_issuer_link",
                                      "listing_revision": "2026-10-03:ba33aa429731c571"}
    assert rows[0]["available_at_ns"] == RUN


def test_us_poll_reads_core_targets_every_run_and_rotates_ready_candidates(tmp_path: Path, monkeypatch, capsys) -> None:
    """Review F-8: hundreds of scenario-ready candidates spent the SEC day in ~2.5 h. A US poll reads every
    core claim each run and a rotating slice of the ready candidates (module doc, "US budget")."""

    near = [f"T{i:03d}" for i in range(100)]
    # Canonical ids (US-<9 digits>): the receipts the run commits are checked against the contract.
    canonical = {t: f"US-{i + 1:09d}" for i, t in enumerate(["AAPL", *near])}

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": canonical[s]} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    doc = {
        "schema": "hot_demand.v1", "produced_at_ns": 0, "producer": "test",
        "entries": [{"market": "US", "instrument_id": "AAPL", "reason": "OPEN_POSITION", "requested_at_ns": 1}]
        + [{"market": "US", "instrument_id": t, "reason": "ENTRY_NEAR_CANDIDATE", "priority": 1,
            "requested_at_ns": 1} for t in near],
        "unplaced": [],
    }
    hd = tmp_path / "hd.json"
    hd.write_text(json.dumps(doc), encoding="utf-8")
    assert hot_demand.core_targets_of([doc], "US") == ["AAPL"]
    polled, rotation = job.near_slice(near, 40, 0)
    assert polled == near[:40] and rotation == {"near": 100, "polled": 40, "slot": 0, "slots": 3}
    assert job.near_slice(near, 40, 2 * job.POLL_PERIOD_NS)[0] == near[80:]
    assert job.near_slice(near, 0, 0)[0] == near

    tickers = {str(i): {"cik_str": 1000 + i, "ticker": t, "title": t} for i, t in enumerate(["AAPL", *near])}
    calls: list[str] = []

    def sec(request: httpx.Request) -> httpx.Response:
        calls.append(request.url.path)
        if request.url.path.endswith("company_tickers.json"):
            return httpx.Response(200, json=tickers)
        cik = request.url.path.rsplit("CIK", 1)[-1].split(".")[0]
        return httpx.Response(200, json={"cik": cik, "tickers": [], "filings": {"recent": {
            "accessionNumber": [], "filingDate": [], "acceptanceDateTime": [], "form": [], "items": [],
            "reportDate": [],
        }}})

    run_us = 5 * job.POLL_PERIOD_NS  # slot 5 % 3 = 2: T080..T099
    with httpx.Client(transport=httpx.MockTransport(sec)) as client:
        code = job.main(
            ["--market", "US", "--hot-demand", str(hd), "--lake-root", str(tmp_path / "lake" / "canonical"),
             "--symbol-master", str(tmp_path / "master"), "--state-dir", str(tmp_path / "state"),
             "--no-gc", "--dry-run"],
            client=client, environ={"SEC_USER_AGENT": "Test Bot test@example.com"}, now_ns=lambda: run_us,
        )
    assert code == 0
    summary = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert summary["near_rotation"] == {"near": 100, "polled": 20, "slot": 2, "slots": 3}
    assert summary["targets"] == 21
    # The document (produced_at_ns 0) is stale: followed, said, and its as-of recorded.
    assert summary["hot_demand_as_of"] == "1970-01-01T00:00:00+00:00"
    assert any("stale hot demand" in note for note in summary["notes"])
    submissions = [c for c in calls if not c.endswith("company_tickers.json")]
    assert len(submissions) == 21  # AAPL every run + this run's 20 candidates


def test_a_filer_read_gives_a_receipt_only_for_the_instrument_its_filings_landed_on(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """SB-54: a read says how far back filings.recent reached (acceptance instants, exact) and whether
    pages were left unread; an 8-K-free filer gets a receipt all the same. The receipt names the one
    instrument the events normaliser resolves the filer to, and none when a filing went nowhere or
    elsewhere — else "read, no 8-K" would stand for an 8-K the lake filed under no one (c2)."""
    from stockbot_io.providers.us.sec_events import NormalizedEvents

    class Stub:
        provider_id = "sec_edgar"
        cik = 1067983
        answer: str | None = "US-000000778"

        def _resolve(self, tickers: list[str], at_ns: int, report: NormalizedEvents) -> str | None:
            assert tickers == ["BRK-A", "BRK-B"] and at_ns == fetched
            return self.answer

    def resolve(master, market, symbols, *, provider, at_ns):
        ids = {"BRK-A": "US-000000777", "BRK-B": "US-000000778"}
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": ids[s]} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    fetched = int(datetime(2026, 10, 6, 21, 0, tzinfo=UTC).timestamp()) * 1_000_000_000
    body = {"tickers": ["BRK-A", "BRK-B"], "filings": {
        "recent": {
            "accessionNumber": ["a", "b"],
            "acceptanceDateTime": ["2026-10-06T16:05:09.000Z", "2026-09-01T12:00:00.250Z"],
        },
        "files": [{"name": "CIK0001067983-submissions-001.json"}],
    }}
    landed = NormalizedEvents(rows=[{"instrument_id": "US-000000778"}])

    def receipts(stub, body, report, source="poll"):
        return job.receipt_rows(stub, body, report, ["BRK-B", "BRK-A"], symbol_master="m",
                                fetched_at_ns=fetched, since="2026-10-03", source=source)

    rows, why = receipts(Stub(), body, landed)
    assert why is None and len(rows) == 1
    first = rows[0]
    assert first["receipt_id"] == f"US:US-000000778:{fetched}" and first["instrument_id"] == "US-000000778"
    assert first["ticker"] == "BRK-B" and first["cik"] == 1067983
    assert first["recent_count"] == 2 and first["recent_truncated"] is True
    assert first["recent_from_ns"] == int(datetime(2026, 9, 1, 12, 0, tzinfo=UTC).timestamp()) * 10**9 + 250_000_000
    assert first["available_at_ns"] == first["fetched_at_ns"] == fetched
    assert first["since_date"] == "2026-10-03" and first["source"] == "poll"
    # A filing resolved to no instrument: no receipt.
    rows, why = receipts(Stub(), body, NormalizedEvents(rows=landed.rows, unresolved_rows=1))
    assert rows == [] and "no instrument" in why
    # A filing resolved to the other class: no receipt for this one either.
    rows, why = receipts(Stub(), body, NormalizedEvents(rows=[{"instrument_id": "US-000000777"}]))
    assert rows == [] and "US-000000777" in why
    # The tickers do not split the filer's classes at the fetch: no receipt.
    split = Stub()
    split.answer = None
    rows, why = receipts(split, body, NormalizedEvents())
    assert rows == [] and "no single instrument" in why
    # An empty recent list: a receipt with no oldest filing.
    rows, why = receipts(Stub(), {"tickers": ["BRK-A", "BRK-B"], "filings": {"recent": {}}},
                         NormalizedEvents(), source="backfill")
    assert why is None and rows[0]["recent_from_ns"] is None and rows[0]["recent_count"] == 0
    assert rows[0]["recent_truncated"] is False and rows[0]["source"] == "backfill"


def test_a_whole_day_read_states_its_list_receipt_and_a_short_one_none(tmp_path: Path) -> None:
    """Lead 6e 2026-10-14: a receipt says the day's list was read whole — every page of both types, the rows
    equal to DART's own total_count — through the first page's response; a read short of DART's count is no
    receipt (pure: no commit)."""
    from datetime import date

    from stockbot_io.providers.kr.dart_client import DartClient

    day = date(2026, 10, 6)
    clock = iter(range(RUN, RUN + 10 * 1_000_000, 1_000_000))
    with httpx.Client(transport=httpx.MockTransport(Dart())) as client:
        dart = DartClient(KEY, client, now_ns=lambda: next(clock), sleep=lambda s: None)
        ledger = job.CallLedger(tmp_path / "ledger.json", 100)
        kept, notes, read = job.kr_rows(dart, day, set(), all_listed=True, ledger=ledger)
    assert len(kept) == 4
    assert read == {"pages": 2, "rows_read": 4, "total_count": 4,
                    "fetched_at_ns": RUN, "completed_at_ns": RUN + 1_000_000}
    row = job.list_receipt_row(read, day)
    assert row == {
        "receipt_id": f"KR:2026-10-06:{RUN}", "market": "KR", "list_date": "2026-10-06",
        "list_types": "I,B", "pages": 2, "rows_read": 4, "total_count": 4, "fetched_at_ns": RUN,
        "completed_at_ns": RUN + 1_000_000, "source": "poll", "source_id": "dart_list_poll",
        "available_at_ns": RUN + 1_000_000,
    }

    # A day without B filings yet (DART status 013): a whole read of an empty list.
    empty = Dart()
    empty.rows["B"] = []
    with httpx.Client(transport=httpx.MockTransport(empty)) as client:
        dart = DartClient(KEY, client, now_ns=lambda: RUN, sleep=lambda s: None)
        _, _, read = job.kr_rows(dart, day, set(), all_listed=True,
                                 ledger=job.CallLedger(tmp_path / "ledger2.json", 100))
    assert read is not None and read["rows_read"] == read["total_count"] == 3

    # DART counts five I filings but its page holds three: short — no receipt, and the run says why.
    class Short(Dart):
        def __call__(self, request: httpx.Request) -> httpx.Response:
            response = super().__call__(request)
            if dict(request.url.params)["pblntf_ty"] == "I":
                body = response.json()
                body["total_count"] = 5
                return httpx.Response(200, json=body)
            return response

    with httpx.Client(transport=httpx.MockTransport(Short())) as client:
        dart = DartClient(KEY, client, now_ns=lambda: RUN, sleep=lambda s: None)
        kept, notes, read = job.kr_rows(dart, day, set(), all_listed=True,
                                        ledger=job.CallLedger(tmp_path / "ledger3.json", 100))
    assert read is None and len(kept) == 4
    assert any("total_count 5" in note for note in notes), notes


TENDER_DOC = (
    "<SECTION-1><TITLE>공개매수신고서</TITLE><P>1. 공개매수대상회사 : 주식회사 대상전자 (Daesang Electronics Co., Ltd.)</P>"
    "<TABLE><TR><TD>공개매수가격</TD><TD>1주당 금 15,000원</TD></TR></TABLE></SECTION-1>"
)


def test_tender_offers_read_the_cash_price_of_the_listed_target(tmp_path: Path) -> None:
    """O-30e: the day's tender offers (D · D004) — a 공개매수신고서 is read once for its price when the document names
    the listed company as the target; a result report or a withdrawal is kept as it is (it ends the mark); a
    document whose target is another company, or that states no single price, is unjudged with why."""
    import io
    import zipfile
    from datetime import date

    from stockbot_io.providers.kr.dart_client import DartClient

    def zipped(text: str) -> bytes:
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w") as archive:
            archive.writestr("20261006000301.xml", text)
        return buffer.getvalue()

    documents = {
        "20261006000301": TENDER_DOC,
        "20261006000302": TENDER_DOC.replace("대상전자", "다른회사"),
        "20261006000303": TENDER_DOC.replace("1주당 금 15,000원", "미정"),
    }

    class Tender(Dart):
        def __init__(self) -> None:
            super().__init__()
            self.rows["D"] = [
                dart_row("777770", "대상전자", "공개매수신고서", "20261006000301"),
                dart_row("777771", "다른대상", "공개매수신고서", "20261006000302"),
                dart_row("777772", "가격미정", "[기재정정]공개매수신고서", "20261006000303"),
                dart_row("777770", "대상전자", "공개매수결과보고서", "20261006000304"),
                dart_row("777773", "대량보유", "주식등의대량보유상황보고서(일반)", "20261006000305"),
            ]
            self.documents: list[str] = []

        def __call__(self, request: httpx.Request) -> httpx.Response:
            if request.url.path.endswith("document.xml"):
                rcept_no = dict(request.url.params)["rcept_no"]
                self.documents.append(rcept_no)
                return httpx.Response(200, content=zipped(documents[rcept_no]))
            return super().__call__(request)

    day = date(2026, 10, 6)
    readings: dict = {}
    dart = Tender()
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        client_ = DartClient(KEY, client, now_ns=lambda: RUN, sleep=lambda s: None)
        rows, notes = job.kr_tender_rows(client_, day, set(), all_listed=True,
                                         ledger=job.CallLedger(tmp_path / "ledger.json", 100), readings=readings)
    by = {row["rcept_no"]: row for row in rows}
    assert sorted(by) == ["20261006000301", "20261006000302", "20261006000303", "20261006000304"], "공개매수 alone"
    first = by["20261006000301"]["tender_offer"]
    assert (first["class"], first["price_krw"]) == ("TENDER_CASH", "15000")
    assert by["20261006000302"]["tender_offer"]["class"] == "UNJUDGEABLE"
    assert "다름" in by["20261006000302"]["tender_offer"]["why"]
    assert by["20261006000303"]["tender_offer"]["class"] == "UNJUDGEABLE"
    assert "tender_offer" not in by["20261006000304"], "a result report is kept as it is"
    assert by["20261006000301"]["pblntf_ty"] == "D"
    assert sorted(dart.documents) == ["20261006000301", "20261006000302", "20261006000303"]
    # Kept: the next poll reads no document again.
    dart.documents.clear()
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        client_ = DartClient(KEY, client, now_ns=lambda: RUN, sleep=lambda s: None)
        job.kr_tender_rows(client_, day, set(), all_listed=True,
                           ledger=job.CallLedger(tmp_path / "ledger2.json", 100), readings=readings)
    assert dart.documents == []
    assert all(r["reader"] == job.dart_tender_offer.READER_VERSION for r in readings.values())
    assert "reader" not in first, "the row carries no bookkeeping"
    # A newer reader (INSTALL-20261104b root cause A): the kept readings are read again within the budget.
    import pytest as _pytest

    with _pytest.MonkeyPatch.context() as patch:
        patch.setattr(job.dart_tender_offer, "READER_VERSION", job.dart_tender_offer.READER_VERSION + 1)
        with httpx.Client(transport=httpx.MockTransport(dart)) as client:
            client_ = DartClient(KEY, client, now_ns=lambda: RUN, sleep=lambda s: None)
            job.kr_tender_rows(client_, day, set(), all_listed=True, reread=job.RereadBudget(2),
                               ledger=job.CallLedger(tmp_path / "ledger3.json", 100), readings=readings)
        assert len(dart.documents) == 2, "two a run"
        assert sum(r["reader"] == job.dart_tender_offer.READER_VERSION for r in readings.values()) == 2


def test_a_tender_list_failure_keeps_the_evening_i_b_rows(tmp_path: Path, capsys) -> None:
    """O-30e (safety audit 11-04): the tender-offer list failing — today's or the evening before's — never drops
    the I · B filings read beside it: the evening's adverse filing is kept and the note says the tender list was
    not read."""

    class TenderDown(Dart):
        def __call__(self, request: httpx.Request) -> httpx.Response:
            params = dict(request.url.params)
            if params["pblntf_ty"] == "D":
                self.calls.append(params)
                return httpx.Response(200, json={"status": "020", "message": "요청 제한 초과"})
            if params["bgn_de"] == "20261005":
                self.calls.append(params)
                rows = [] if params["pblntf_ty"] == "B" else [
                    dart_row("035720", "카카오", "횡령ㆍ배임혐의발생", "20261005800902")]
                if not rows:
                    return httpx.Response(200, json={"status": "013", "message": "조회된 데이타가 없습니다."})
                return httpx.Response(200, json={"status": "000", "message": "정상", "page_no": 1,
                                                 "page_count": 100, "total_count": len(rows), "total_page": 1,
                                                 "list": rows})
            return super().__call__(request)

    morning = int(datetime(2026, 10, 6, 7, 0, tzinfo=KST).timestamp()) * 1_000_000_000
    hd = hot_demand_file(tmp_path / "hd.json", morning)
    dart = TenderDown()
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd, "--commit"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: morning) == 0
    out = capsys.readouterr().out
    assert [(c["bgn_de"], c["pblntf_ty"]) for c in dart.calls] == [
        ("20261006", "I"), ("20261006", "B"), ("20261006", "D"),
        ("20261005", "I"), ("20261005", "B"), ("20261005", "D")]
    rows = {r["source_event_id"]: r for r in events(tmp_path / "lake" / "canonical")}
    # The evening before's I filing and today's I · B filings stand.
    assert rows["20261005800902"]["available_at_ns"] == morning
    assert {"20261006000201", "20261006800101", "20261006800102"} <= set(rows)
    assert "tender not read" in out and "not read: DART list.json" in out
    assert (tmp_path / "state" / "disclosure_poll" / "KR_2026-10-06.prior.json").exists()


def test_prior_days_reach_back_to_the_last_weekday() -> None:
    """정민님 2026-11-03 (module doc, "KR evening filings"): the previous day; on a Monday Friday and the weekend."""
    from datetime import date

    assert job.prior_days(date(2026, 10, 6)) == [date(2026, 10, 5)]
    assert job.prior_days(date(2026, 10, 5)) == [date(2026, 10, 2), date(2026, 10, 3), date(2026, 10, 4)]


def test_a_morning_run_reads_the_evening_before_once(tmp_path: Path, capsys) -> None:
    """정민님 2026-11-03: a filing published after the previous day's last poll is read by the first run before
    09:00 — first seen now; a filing already read keeps its instant; the next morning run reads no earlier date."""

    class Dated(Dart):
        def __call__(self, request: httpx.Request) -> httpx.Response:
            params = dict(request.url.params)
            if params["bgn_de"] == "20261005":
                self.calls.append(params)
                rows = [dart_row("035720", "카카오", "단일판매ㆍ공급계약체결", "20261005800901")]
                if params["pblntf_ty"] == "B":
                    rows = []
                if not rows:
                    return httpx.Response(200, json={"status": "013", "message": "조회된 데이타가 없습니다."})
                return httpx.Response(200, json={"status": "000", "message": "정상", "page_no": 1,
                                                 "page_count": 100, "total_count": len(rows), "total_page": 1,
                                                 "list": rows})
            return super().__call__(request)

    morning = int(datetime(2026, 10, 6, 7, 0, tzinfo=KST).timestamp()) * 1_000_000_000
    hd = hot_demand_file(tmp_path / "hd.json", morning)
    dart = Dated()
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd, "--commit"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: morning) == 0
    assert [(c["bgn_de"], c["pblntf_ty"]) for c in dart.calls] == [
        ("20261006", "I"), ("20261006", "B"), ("20261006", "D"),
        ("20261005", "I"), ("20261005", "B"), ("20261005", "D")]
    rows = {r["source_event_id"]: r for r in events(tmp_path / "lake" / "canonical")}
    assert rows["20261005800901"]["available_at_ns"] == morning
    assert (tmp_path / "state" / "disclosure_poll" / "KR_2026-10-06.prior.json").exists()
    # Only today's list has a receipt.
    assert list_receipts(tmp_path / "lake" / "canonical", "2026-10-05") == []

    dart.calls.clear()
    later = morning + 300 * 1_000_000_000
    with httpx.Client(transport=httpx.MockTransport(dart)) as client:
        assert job.main(argv(tmp_path, hd, "--commit"), client=client,
                        environ={"DART_API_KEY": KEY}, now_ns=lambda: later) == 0
    assert [c["bgn_de"] for c in dart.calls] == ["20261006", "20261006", "20261006"]


def test_a_reading_of_an_older_reader_is_read_again_kept_and_never_written_back(tmp_path: Path, monkeypatch) -> None:
    """INSTALL-20261104b (LXP 11-04): a kept cash-out reading of an older reader (no figure) is read again by the
    ordinary poll within its budget; the replaced reading leaves the count unchanged and must still be written,
    or the next poll would write the old reading back into the lake. The payload never carries the reader."""
    from stockbot_io.providers.us import sec_listing_notice as notice

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": "US-000000015"} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    hd = hot_demand_file(tmp_path / "hd.json", RUN)
    run_us = int(datetime(2026, 10, 6, 21, 0, tzinfo=UTC).timestamp()) * 1_000_000_000
    fixture = (Path(__file__).parent / "fixtures" / "sec_301" / "merger_faro.htm").read_bytes()
    accession = "0000320193-26-000101"
    state = tmp_path / "state"
    readings_path = state / "disclosure_poll" / job.LISTING_READINGS_FILE
    readings_path.parent.mkdir(parents=True)
    old = {k: v for k, v in notice.reading(fixture, "close.htm").items() if k not in ("cash_per_share", "reader")}
    readings_path.write_text(json.dumps({accession: old}), encoding="utf-8")
    documents: list[str] = []

    def sec(request: httpx.Request) -> httpx.Response:
        if request.url.path.endswith("company_tickers.json"):
            return httpx.Response(200, json={"0": {"cik_str": 320193, "ticker": "AAPL", "title": "Apple Inc."}})
        if request.url.path.endswith("close.htm"):
            documents.append(request.url.path)
            return httpx.Response(200, content=fixture)
        return httpx.Response(200, json={
            "cik": "320193", "tickers": ["AAPL"],
            "filings": {"recent": {
                "accessionNumber": [accession], "filingDate": ["2026-10-06"],
                "acceptanceDateTime": ["2026-10-06T16:05:09.000Z"], "form": ["8-K"], "items": ["3.01,9.01"],
                "reportDate": ["2026-10-06"], "primaryDocument": ["close.htm"],
            }},
        })

    def run(*extra: str) -> None:
        with httpx.Client(transport=httpx.MockTransport(sec)) as client:
            assert job.main(
                ["--market", "US", "--hot-demand", str(hd), "--lake-root", str(tmp_path / "lake" / "canonical"),
                 "--symbol-master", str(tmp_path / "master"), "--state-dir", str(state), "--no-gc", *extra,
                 "--commit"],
                client=client, environ={"SEC_USER_AGENT": "Test Bot test@example.com"}, now_ns=lambda: run_us,
            ) == 0

    def latest_item() -> dict:
        root = tmp_path / "lake" / "canonical" / "events"
        rows = []
        for p in sorted(root.glob("market=US/source=sec_edgar/period=*")):
            rows.extend(stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events",
                                                 p.relative_to(root).as_posix())["rows"])
        row = max((r for r in rows if r["source_event_id"] == accession), key=lambda r: r["revision"])
        return json.loads(row["payload_json"])["item_301"]

    run()  # the ordinary poll reads the older reader's reading again (its default budget)
    assert len(documents) == 1
    kept = json.loads(readings_path.read_text(encoding="utf-8"))[accession]
    assert kept["cash_per_share"] == "44.00" and kept["reader"] == notice.READER_VERSION
    assert latest_item()["cash_per_share"] == "44.00" and "reader" not in latest_item()
    run()  # the next ordinary poll: current reading, nothing fetched, the figure stays
    assert len(documents) == 1 and latest_item()["cash_per_share"] == "44.00"
