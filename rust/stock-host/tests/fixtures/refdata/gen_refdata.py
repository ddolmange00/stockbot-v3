"""Regenerate the reference-data fixtures the stock-surface tests read — each file is
written by the **producer itself** (`scripts/ops/data_jobs/*`, and for the score documents the
Rust `stock-analysis scores`) from fixture inputs, never by hand. No network: every provider call
is a fixture payload in this file.

Run from the repository root with the development interpreter (its ``stockcore`` must carry the
analysis lake bindings — ``analysis_deep_put``, ``analysis_scores_all``) and a ``stock-analysis``
binary built from this tree:

    C:\\stock\\venv-dev\\Scripts\\python.exe rust/stock-host/tests/fixtures/refdata/gen_refdata.py \\
        --stock-analysis <target>\\release\\stock-analysis.exe

Writes:

* ``refdata/sources/symbol_dictionary.json``        — `symbol_dictionary.py` (KIS master zips built here)
* ``refdata/sources/KR_market.json``                — `investor_flow.py --market KR --phase close`
* ``refdata/sources/investor_flow_KR_005930.json``  — same run + `--phase intraday`
* ``refdata/sources/US_2026-09-02.json``            — `investor_flow.py --market US` (FINRA fixture text)
* ``analysis/sources/company_analysis_scores/*.json`` — `stock-analysis scores --mode commit` (the score
  job; the Python ``analysis_scores.py`` it replaced is retired) over the analysis fixtures stored in
  the run's analysis lake, its clock pinned with ``--as-of-ns``, read back from ``analysis_scores``
  (``analysis_lake.score_documents``). No stage-1 snapshot is in that lake, so each document is laid
  alone (``read::deep_alone``) — the surface tests store these documents beside the same analyses.
* ``atlas/sources/kr_sector_etf_holdings.json``      — `sector_etf_holdings.py --market KR`
"""
from __future__ import annotations

import argparse
import io
import json
import subprocess
import sys
import tempfile
import zipfile
from datetime import UTC, datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent
REPO = HERE.parents[4]
for path in (REPO / "python", REPO, REPO / "scripts" / "ops" / "data_jobs"):
    sys.path.insert(0, str(path))

import investor_flow  # noqa: E402
import sector_etf_holdings  # noqa: E402
import symbol_dictionary  # noqa: E402

from stockbot.markets.kr.sources.kis_sector_master import MASTER_URLS  # noqa: E402
from stockbot.markets.us.sources.finra_short import parse_regsho_daily_all  # noqa: E402
from stockbot.markets.us.sources.kis_us_symbol_master import KisUsSymbolName  # noqa: E402
from stockbot.shared import analysis_lake  # noqa: E402
from stockbot.shared.paths import analysis_lake_dir  # noqa: E402

OUT = HERE / "sources"
_TAIL = {"KOSPI": 227, "KOSDAQ": 221}


def _mst_line(code: str, name: str, group: str, market: str) -> bytes:
    head = code.ljust(9).encode("ascii") + b" " * 12 + name.encode("cp949")
    tail = group.encode("ascii") + b"0" * (_TAIL[market] - len(group))
    return head + tail


def _zip(member: str, lines: list[bytes]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr(member, b"\n".join(lines) + b"\n")
    return buffer.getvalue()


KR_MASTER = {
    "KOSPI": [
        ("005930", "삼성전자", "ST"), ("000660", "SK하이닉스", "ST"), ("005380", "현대차", "ST"),
        ("000270", "기아", "ST"), ("069500", "KODEX 200", "EF"), ("139260", "TIGER 200 IT", "EF"),
        ("139290", "TIGER 200 경기소비재", "EF"), ("139270", "TIGER 200 금융", "EF"),
        ("530036", "삼성 인버스 2X WTI원유 선물 ETN", "EN"),
    ],
    "KOSDAQ": [("247540", "에코프로비엠", "ST")],
}
US_NAMES = {
    "NVDA": KisUsSymbolName("NVDA", "엔비디아", "NVIDIA CORP", "NASDAQ", "2"),
    "AAPL": KisUsSymbolName("AAPL", "애플", "APPLE INC", "NASDAQ", "2"),
    "TSLL": KisUsSymbolName("TSLL", "디렉시온 테슬라 2배 ETF", "DIREXION DAILY TSLA BULL 2X", "NASDAQ", "3"),
    "AMDL": KisUsSymbolName("AMDL", "그래니트셰어즈 AMD 2배 ETF", "GRANITESHARES 2X LONG AMD DAILY", "NASDAQ", "3"),
}


def _deps(now: datetime) -> symbol_dictionary.Deps:
    zips = {
        MASTER_URLS[board]: _zip(f"{board.lower()}_code.mst", [_mst_line(c, n, g, board) for c, n, g in rows])
        for board, rows in KR_MASTER.items()
    }
    return symbol_dictionary.Deps(
        get_bytes=lambda url: zips[url],
        us_names=lambda types: {s: i for s, i in US_NAMES.items() if i.security_type in types},
        now=lambda: now,
        runner_universe=lambda: ("fixture_universe@1#0000", ["NVDA", "AAPL", "ZZZZ"]),
    )


def _investor_day(date: str, foreign: float, inst: float) -> dict:
    compact = date.replace("-", "")
    return {
        "stck_bsop_date": compact, "stck_clpr": "70000", "acml_vol": "10000000", "acml_tr_pbmn": "700000000000",
        "frgn_ntby_qty": str(int(foreign)), "frgn_ntby_tr_pbmn": str(int(foreign * 0.07)),
        "orgn_ntby_qty": str(int(inst)), "orgn_ntby_tr_pbmn": str(int(inst * 0.07)),
        "prsn_ntby_qty": str(int(-foreign - inst)), "prsn_ntby_tr_pbmn": str(int((-foreign - inst) * 0.07)),
        "fund_ntby_qty": "12000", "fund_ntby_tr_pbmn": "840",
    }


class FakeKis:
    """KIS-shaped fixture payloads (field names from the KIS open-trading-api examples)."""

    #: 21 settled sessions (the board sums need 20 — `flows.boards[].foreign_cum20_krw`) + one unsettled.
    DAYS = (("2026-07-31", 30000, 20000), ("2026-08-03", -60000, 15000), ("2026-08-04", 45000, -25000),
            ("2026-08-05", -15000, 5000), ("2026-08-06", 70000, -30000), ("2026-08-07", -40000, 35000),
            ("2026-08-10", 25000, -10000), ("2026-08-11", -90000, 40000), ("2026-08-12", 60000, -20000),
            ("2026-08-13", 10000, 10000), ("2026-08-14", -35000, -5000), ("2026-08-18", 80000, -45000),
            ("2026-08-19", -20000, 25000), ("2026-08-20", 40000, -15000), ("2026-08-21", -55000, 30000),
            ("2026-08-24", 15000, -10000), ("2026-08-25", -25000, 20000),
            ("2026-08-28", 120000, -50000), ("2026-08-31", -80000, 30000), ("2026-09-01", 50000, 10000),
            ("2026-09-02", 210000, -40000), ("2026-09-03", 999999, 999999))

    def get(self, path: str, tr_id: str, params: dict) -> dict:
        if tr_id == "FHPTJ04040000":
            rows = [dict(_investor_day(d, f * 10, i * 10), bstp_nmix_prpr="2500.00") for d, f, i in self.DAYS]
            for row in rows:
                for key in ("stck_clpr", "acml_vol", "acml_tr_pbmn"):
                    row.pop(key)
            return {"rt_cd": "0", "output": list(reversed(rows))}
        if tr_id == "FHPTJ04160001":
            return {"rt_cd": "0", "output1": {}, "output2": [_investor_day(d, f, i) for d, f, i in reversed(self.DAYS)]}
        if tr_id == "HHPTJ04160200":
            return {"rt_cd": "0", "output2": [
                {"bsop_hour_gb": "1", "frgn_fake_ntby_qty": "35000", "orgn_fake_ntby_qty": "", "sum_fake_ntby_qty": "35000"},
                {"bsop_hour_gb": "2", "frgn_fake_ntby_qty": "52000", "orgn_fake_ntby_qty": "-12000", "sum_fake_ntby_qty": "40000"},
            ]}
        if tr_id == "FHKST121600C0":
            members = {"139260": ["005930", "000660"], "139290": ["005380", "000270", "000660"], "139270": []}
            code = params["FID_INPUT_ISCD"]
            rows = [{"stck_shrn_iscd": c, "hts_kor_isnm": c, "etf_cnfg_issu_rlim": "25.5"} for c in members[code]]
            rows.append({"stck_shrn_iscd": "", "hts_kor_isnm": "원화예금", "etf_cnfg_issu_rlim": "0.3"})
            return {"rt_cd": "0", "output1": {"etf_cnfg_issu_cnt": str(len(members[code]) + 1)}, "output2": rows}
        raise AssertionError(f"unexpected TR {tr_id}")

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        return self.get(path, tr_id, params)


FINRA = """Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market
20260902|AAPL|4100000|1200|10250000|B,Q,N
20260902|NVDA|9000000|5000|20000000|B,Q,N
20260902|TSLL|800000|0|1600000|Q
20260902|ZZZZ|10|0|100|Q
"""


def _write_text(text: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    doc = json.loads(text)
    dest.write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


def _write(src: Path, dest: Path) -> None:
    _write_text(src.read_text(encoding="utf-8"), dest)


#: The analysis fixtures the score documents are made of: (market, file stem).
ANALYSES = (("KR", "KR_005930"), ("US", "US_NVDA"))


def _scores(binary: Path, root: Path, now: datetime) -> None:
    """The score documents of the analysis fixtures, as the score job writes them."""
    lake = analysis_lake_dir(root / "observe")
    for market, name in ANALYSES:
        text = (FIXTURES / "analysis" / "sources" / "company_analysis" / f"{name}.json").read_text(encoding="utf-8")
        report = analysis_lake.deep_put(lake, market, [text], writer="refdata_fixture")
        assert not report.get("refused"), report
    command = [
        str(binary), "scores", "--markets", "KR,US", "--data-root", str(root), "--lake-root", str(lake),
        "--mode", "commit", "--as-of-ns", str(int(now.timestamp()) * 1_000_000_000),
    ]
    proc = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    for market, name in ANALYSES:
        symbol = name.split("_", 1)[1]
        stored = analysis_lake.score_documents(lake, market)  # the run stored one per market
        assert symbol in stored, (market, symbol, sorted(stored))
        _write_text(stored[symbol], FIXTURES / "analysis" / "sources" / "company_analysis_scores" / f"{name}.json")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--stock-analysis", type=Path, required=True,
                        help="a stock-analysis binary built from this tree (the score documents' producer)")
    binary = parser.parse_args().stock_analysis
    if not binary.is_file():
        raise SystemExit(f"no stock-analysis binary at {binary}")
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="refdata-gen-") as tmp:
        root = Path(tmp) / "data"
        (root / "state" / "toss_orders").mkdir(parents=True)
        (root / "state" / "toss_orders" / "o1.json").write_text(json.dumps({"symbol": "TSLL", "currency": "USD"}))
        (root / "state" / "toss_orders" / "o2.json").write_text(json.dumps({"symbol": "LINT", "currency": "USD"}))
        (root / "state" / "us_universe_master.json").write_text(json.dumps({
            "schema_version": "us_universe_master.v1", "symbols": [{"symbol": "NVDA"}, {"symbol": "AAPL"}],
        }))

        now = datetime(2026, 9, 2, 10, 0, tzinfo=UTC)  # 19:00 KST — the 2026-09-02 session is settled
        assert symbol_dictionary.main(
            ["--markets", "KR,US", "--data-root", str(root), "--no-legacy-caches"], deps=_deps(now)
        ) in (0, 3)
        _write(root / "state" / "symbol_dictionary.json", OUT / "symbol_dictionary.json")

        kis = FakeKis()
        assert investor_flow.main(
            ["--market", "KR", "--phase", "close", "--data-root", str(root), "--symbols", "005930"],
            client=kis, now=now,
        ) == 0
        intraday = datetime(2026, 9, 3, 2, 0, tzinfo=UTC)  # 11:00 KST, in session
        assert investor_flow.main(
            ["--market", "KR", "--phase", "intraday", "--data-root", str(root), "--symbols", "005930"],
            client=kis, now=intraday,
        ) == 0
        _write(root / "observe" / "investor_flow" / "KR_market.json", OUT / "KR_market.json")
        _write(root / "observe" / "investor_flow" / "KR" / "005930.json", OUT / "investor_flow_KR_005930.json")

        us_now = datetime(2026, 9, 3, 0, 0, tzinfo=UTC)  # 20:00 ET on 2026-09-02
        assert investor_flow.main(
            ["--market", "US", "--data-root", str(root)],
            finra_fetch=lambda date: parse_regsho_daily_all(FINRA), now=us_now,
            runner_universe=lambda: (None, ["NVDA"]),
        ) == 0
        _write(root / "us" / "observe" / "finra_short_volume" / "US_2026-09-02.json", OUT / "US_2026-09-02.json")

        _scores(binary, root, now)

        config = Path(tmp) / "kr_sector_etfs.json"
        config.write_text(json.dumps({"family": "fixture", "funds": [
            {"code": "139260", "name_contains": "200 IT"},
            {"code": "139290", "name_contains": "200 경기소비재"},
            {"code": "139270", "name_contains": "200 금융"},
            {"code": "069500", "name_contains": "200 IT"},
            {"code": "999999", "name_contains": "없는 펀드"},
        ]}, ensure_ascii=False), encoding="utf-8")
        rc = sector_etf_holdings.main(
            ["--market", "KR", "--data-root", str(root), "--config", str(config)],
            client_get=kis.get, now=now,
        )
        assert rc == 3, rc  # 두 펀드 OK · 빈 펀드 · 이름 불일치 · 사전에 없는 코드
        _write(root / "state" / "kr_sector_etf_holdings.json", FIXTURES / "atlas" / "sources" / "kr_sector_etf_holdings.json")


if __name__ == "__main__":
    main()
