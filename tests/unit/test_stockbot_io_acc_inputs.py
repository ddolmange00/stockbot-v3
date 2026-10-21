"""Offline: the HIDDEN_GEM input producer (`stockbot_io.jobs.ingest_acc_inputs`) — DART, KIS and SEC
fixture responses through httpx.MockTransport, written as one acc_inputs.v1 snapshot per market.

The documents written here are the wire contract the Rust host reads
(`rust/stock-host/src/composition/acc_inputs.rs`); `STOCKBOT_ACC_FIXTURE_DIR` copies them to the Rust
goldens' fixture folder so both sides are tested against the same bytes.
"""

from __future__ import annotations

import json
import os
import shutil
import sys
from datetime import UTC, date, datetime, timedelta, timezone
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import httpx
import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.acc_inputs import exact_eps
from stockbot_io.jobs import ingest_acc_inputs
from stockbot_io.providers.kr.dart_buyback import parse_any_date
from stockbot_io.providers.kr.dart_index import (
    is_direct_buyback,
    is_preliminary_earnings,
    periodic,
)

KST = timezone(timedelta(hours=9))
DART_KEY = "fixture-dart-key-abcdef"
BASE = "https://openapi.koreainvestment.com:9443"
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": BASE,
}
AGENT = "Fictional test contact nobody@example.invalid"
#: Friday 2026-09-25 20:00 KST — after the close and DART's filing window.
NOW_KR = int(datetime(2026, 9, 25, 20, 0, tzinfo=KST).timestamp() * 1e9)
#: Monday 2026-09-28 06:30 ET = 10:30 UTC.
NOW_US = int(datetime(2026, 9, 28, 10, 30, tzinfo=UTC).timestamp() * 1e9)


def sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    """Weekdays; KR closes 15:30 KST, US 16:00 ET (EDT = UTC-4 in September)."""
    out = []
    day = start
    while day <= end:
        if day.weekday() < 5:
            if market == "KR":
                close = datetime(day.year, day.month, day.day, 15, 30, tzinfo=KST)
            else:
                close = datetime(day.year, day.month, day.day, 20, 0, tzinfo=UTC)
            out.append((day, int(close.timestamp() * 1e9)))
        day += timedelta(days=1)
    return out


def listing(rcept: str, report: str, day: str) -> dict:
    return {
        "corp_code": "00126380",
        "corp_name": "삼성전자",
        "stock_code": "005930",
        "corp_cls": "Y",
        "report_nm": report,
        "rcept_no": rcept,
        "flr_nm": "삼성전자",
        "rcept_dt": day,
        "rm": "",
    }


LISTS = {
    "A": [
        listing("20250314000001", "사업보고서 (2024.12)", "20250314"),
        listing("20250814000008", "반기보고서 (2025.06)", "20250814"),
        listing("20260316000001", "사업보고서 (2025.12)", "20260316"),
        listing("20260814000002", "반기보고서 (2026.06)", "20260814"),
    ],
    "B": [
        listing("20260820000003", "주요사항보고서(자기주식취득결정)", "20260820"),
        listing("20260821000004", "주요사항보고서(자기주식취득신탁계약체결결정)", "20260821"),
    ],
    "D": [listing("20260901000005", "임원ㆍ주요주주특정증권등소유상황보고서", "20260901")],
    "I": [
        listing("20260728000006", "연결재무제표기준영업(잠정)실적(공정공시)", "20260728"),
        listing("20260910000007", "주권매매거래정지해제", "20260910"),
    ],
}


def fs_row(sj: str, account: str, **amounts: str) -> dict:
    return {"rcept_no": "", "sj_div": sj, "account_id": account, "currency": "KRW", **amounts}


ANNUAL_2025 = [
    fs_row("IS", "dart_OperatingIncomeLoss", thstrm_amount="1,000"),
    fs_row("IS", "ifrs-full_ProfitLoss", thstrm_amount="800"),
    fs_row("IS", "ifrs-full_ProfitLossAttributableToOwnersOfParent", thstrm_amount="760"),
    fs_row(
        "CF",
        "ifrs-full_CashFlowsFromUsedInOperatingActivities",
        thstrm_amount="900",
        frmtrm_amount="850",
    ),
    fs_row("BS", "ifrs-full_Equity", thstrm_amount="5,000", frmtrm_amount="4,600"),
]
HALF_2026 = [
    fs_row(
        "IS",
        "dart_OperatingIncomeLoss",
        thstrm_amount="400",
        thstrm_add_amount="700",
        frmtrm_q_amount="300",
        frmtrm_add_amount="500",
    ),
    fs_row(
        "IS",
        "ifrs-full_ProfitLoss",
        thstrm_amount="300",
        thstrm_add_amount="550",
        frmtrm_q_amount="200",
        frmtrm_add_amount="400",
    ),
    fs_row(
        "IS",
        "ifrs-full_ProfitLossAttributableToOwnersOfParent",
        thstrm_amount="280",
        thstrm_add_amount="520",
        frmtrm_q_amount="190",
        frmtrm_add_amount="380",
    ),
    fs_row(
        "IS", "ifrs-full_BasicEarningsLossPerShare", thstrm_amount="1,250", frmtrm_q_amount="1,000"
    ),
    fs_row(
        "CF",
        "ifrs-full_CashFlowsFromUsedInOperatingActivities",
        thstrm_amount="600",
        # DART's interim layout: the prior-year cumulative is in the quarter column only.
        frmtrm_q_amount="450",
    ),
    fs_row("BS", "ifrs-full_Equity", thstrm_amount="5,400", frmtrm_amount="5,000"),
    fs_row(
        "BS", "ifrs-full_EquityAttributableToOwnersOfParent", thstrm_amount="5,100", frmtrm_amount="4,700"
    ),
    fs_row("BS", "ifrs-full_Liabilities", thstrm_amount="3,000"),
    # 유동리스부채 + 리스부채(비유동 자리) = 200.
    fs_row("BS", "ifrs-full_CurrentLeaseLiabilities", thstrm_amount="50"),
    fs_row("BS", "ifrs-full_LeaseLiabilities", thstrm_amount="150"),
    fs_row("BS", "ifrs-full_CashAndCashEquivalents", thstrm_amount="1,000"),
    fs_row("BS", "ifrs-full_ShortTermBorrowings", thstrm_amount="700"),
    fs_row("BS", "dart_BondsIssued", thstrm_amount="300"),
]
#: The same half a year earlier — only its period-end equity is read (1년 전 자본).
HALF_2025 = [
    fs_row("BS", "ifrs-full_Equity", thstrm_amount="4,900", frmtrm_amount="4,600"),
    fs_row(
        "BS", "ifrs-full_EquityAttributableToOwnersOfParent", thstrm_amount="4,600", frmtrm_amount="4,300"
    ),
]


def flow_cell(foreign: int | None, institution: int | None = 5, revision: int = 0) -> dict:
    """Net shares and, at a price of 1,000, the net amounts (a blank share cell blanks its amount)."""

    def group(qty: int | None) -> dict:
        return {"net_qty": qty, "net_value": None if qty is None else qty * 1_000}

    return {"revision": revision, "groups": {"foreign": group(foreign), "institution": group(institution)}}


def turnover_panel(root, market, start, end, codes, known_at_ns):
    """canonical D1 turnover: every weekday 500,000 (the 20-session average of every session)."""
    days = []
    day = start
    while day <= end:
        if day.weekday() < 5:
            days.append(day.strftime("%Y%m%d"))
        day += timedelta(days=1)
    return {"bars": {code: {"days": days, "turnover": [500_000.0] * len(days)} for code in codes}}


#: The core screen the ② turnover reads (rows of one sector + another sector).
CORE_SCREEN = {
    "schema": "core_screen.v1",
    "market": "KR",
    "trading_date": "2026-09-24",
    "generated_at_utc": "2026-09-24T23:30:00+00:00",
    "rows": [
        {"symbol": "005930", "sector": "전기·전자", "median_turnover_krw": 1.0e9},
        {"symbol": "000660", "sector": "전기·전자", "median_turnover_krw": 3.0e9},
        {"symbol": "066570", "sector": "전기·전자", "median_turnover_krw": 5.0e9},
        {"symbol": "035420", "sector": "서비스업", "median_turnover_krw": 9.0e9},
    ],
}


def core_screen(root, market, as_of, now_ns):
    if market == "US":
        return {
            **CORE_SCREEN,
            "market": "US",
            "rows": [
                {"symbol": "ZZA", "sector": "Technology", "median_dollar_volume_usd": 7.0e6},
                {"symbol": "ZZB", "sector": "Technology", "median_dollar_volume_usd": 9.0e6},
            ],
        }
    return CORE_SCREEN


def flow_window(root, sessions_iso, cutoff_ns, tickers):
    """`investor_flows` LIVE 창(DAT-29) — 마지막 5세션 외국인 +10, 그 앞 -3, 기관 +5, 모든 세션 덮임."""
    cells = {
        t: [flow_cell(10 if i >= len(sessions_iso) - 5 else -3) for i in range(len(sessions_iso))]
        for t in tickers
    }
    return {
        "sessions": list(sessions_iso),
        "covered": [True] * len(sessions_iso),
        "cells": cells,
        "partitions": [("market=KR/period=2026-09", 3)],
    }


def flow_rows(end: date, n: int) -> list[dict]:
    rows = []
    day = end
    while len(rows) < n:
        if day.weekday() < 5:
            rows.append(
                {
                    "stck_bsop_date": day.strftime("%Y%m%d"),
                    "frgn_ntby_qty": "10" if len(rows) < 5 else "-3",
                    "orgn_ntby_qty": "5",
                }
            )
        day -= timedelta(days=1)
    return rows  # newest first


class KrServer:
    def __init__(self) -> None:
        self.calls: list[str] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        url = urlparse(str(request.url))
        query = {k: v[0] for k, v in parse_qs(url.query).items()}
        self.calls.append(
            url.path + ("?" + query.get("pblntf_ty", "") if "list" in url.path else "")
        )
        if url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        if url.netloc == "opendart.fss.or.kr":
            assert query.pop("crtfc_key") == DART_KEY
            if url.path.endswith("list.json"):
                lo, hi = query["bgn_de"], query["end_de"]
                rows = [r for r in LISTS[query["pblntf_ty"]] if lo <= r["rcept_dt"] <= hi]
                return httpx.Response(
                    200, json={"status": "000", "page_no": 1, "total_page": 1, "list": rows}
                )
            if url.path.endswith("fnlttSinglAcntAll.json"):
                assert query["fs_div"] == "CFS"
                table = {
                    ("2025", "11011"): ANNUAL_2025,
                    ("2026", "11012"): HALF_2026,
                    ("2025", "11012"): HALF_2025,
                }
                rows = table.get((query["bsns_year"], query["reprt_code"]))
                if rows is None:
                    return httpx.Response(200, json={"status": "013"})
                return httpx.Response(200, json={"status": "000", "list": rows})
            if url.path.endswith("tsstkAqDecsn.json"):
                return httpx.Response(
                    200,
                    json={
                        "status": "000",
                        "list": [
                            {
                                "rcept_no": "20260820000003",
                                "aq_pp": "주가안정 및 주주가치 제고",
                                "aqexpd_bgd": "2026년 08월 21일",
                                "aqexpd_edd": "2026년 11월 20일",
                            }
                        ],
                    },
                )
            raise AssertionError(f"unexpected DART {url.path}")
        tr = request.headers["tr_id"]
        if tr == "FHPTJ04160001":
            end = datetime.strptime(query["FID_INPUT_DATE_1"], "%Y%m%d").date()
            return httpx.Response(200, json={"rt_cd": "0", "output2": flow_rows(end, 30)})
        if tr == "FHKST663300C0":
            return httpx.Response(
                200,
                json={
                    "rt_cd": "0",
                    "output": [
                        {"stck_bsop_date": "20260801", "mbcr_name": "가증권", "invt_opnn": "BUY"}
                    ],
                },
            )
        raise AssertionError(f"unexpected KIS {tr}")


def snapshot(root: Path, market: str) -> dict:
    files = sorted((root / "acc_inputs" / market).glob("*.acc_inputs.v1.json"))
    assert len(files) >= 1
    return json.loads(files[-1].read_text(encoding="utf-8"))


def export_fixture(root: Path, market: str) -> None:
    target = os.environ.get("STOCKBOT_ACC_FIXTURE_DIR")
    if target:
        files = sorted((root / "acc_inputs" / market).glob("*.acc_inputs.v1.json"))
        dest = Path(target) / market
        dest.mkdir(parents=True, exist_ok=True)
        shutil.copy(files[-1], dest / files[-1].name)


def test_kr_snapshot_carries_dated_facts_and_complete_spans(tmp_path, monkeypatch):
    monkeypatch.setattr(ingest_acc_inputs, "read_flow_window", flow_window)
    monkeypatch.setattr(ingest_acc_inputs, "read_turnover_panel", turnover_panel)
    monkeypatch.setattr(ingest_acc_inputs, "read_core_screen", core_screen)
    server = KrServer()
    code = ingest_acc_inputs.main(
        [
            "--market",
            "KR",
            "--state-dir",
            str(tmp_path),
            "--canonical-lake",
            str(tmp_path / "canonical"),
            "--analysis-lake",
            str(tmp_path / "analysis"),
        ],
        client=httpx.Client(transport=httpx.MockTransport(server)),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": DART_KEY, **KIS_ENV},
        sessions=sessions,
    )
    assert code == 0
    doc = snapshot(tmp_path, "KR")
    export_fixture(tmp_path, "KR")
    assert doc["schema"] == "acc_inputs.v1" and doc["as_of_date"] == "2026-09-25"
    assert doc["as_of_ns"] == int(datetime(2026, 9, 25, 15, 30, tzinfo=KST).timestamp() * 1e9)
    assert doc["produced_at_ns"] == NOW_KR
    assert doc["defaults"] == {}, "② holdings retired 2026-10-21 (lead decision [U])"
    entry = doc["instruments"]["005930"]
    # ② turnover: its median traded value and the sector's median (1e9, 3e9, 5e9 → 3e9).
    assert entry["turnover"] == {
        "status": "PRESENT",
        "quality": "HEALTHY",
        "value": 1_000_000_000,
        "currency": "KRW",
        "sector": "전기·전자",
        "sector_median": 3_000_000_000,
        "sector_size": 3,
        "trading_date": "2026-09-24",
        "source": "core_screen_rows.median_turnover_krw",
    }
    assert {s["source_id"]: s["status"] for s in doc["sources"]}["core_screen"] == "OK"
    fin = entry["financials"]
    assert fin["status"] == "PRESENT" and fin["basis"] == "CFS"
    # TTM = FY2025 + H1 2026 - H1 2025.
    assert fin["operating_income_ttm"] == 1000 + 700 - 500
    assert fin["net_income_ttm"] == 800 + 550 - 400
    # Cash flow TTM = FY2025 + H1 2026 - H1 2025 (the interim prior from frmtrm_q_amount).
    assert fin["operating_cash_flow_ttm"] == 900 + 600 - 450
    # 2026-10-21 definitions: the owners' TTM and equity, the year-ago equity from the half a year
    # earlier (not the prior year-end), and the lease liabilities.
    assert fin["net_income_owners_ttm"] == 760 + 520 - 380
    assert (fin["equity"], fin["equity_year_ago"]) == (5400, 4900)
    assert (fin["equity_owners"], fin["equity_owners_year_ago"]) == (5100, 4600)
    assert fin["interest_bearing_debt"] == 1000
    assert fin["lease_liabilities"] == 200
    assert fin["eps_quarter"] == {"raw": 1250, "scale": 0}
    assert fin["eps_quarter_year_ago"] == {"raw": 1000, "scale": 0}
    assert (fin["period_end"], fin["available_date"]) == ("2026-06-30", "2026-08-14")
    # Buybacks: the direct decision only (the trust contract is not one), purpose verbatim.
    buybacks = entry["buybacks"]
    assert buybacks["records"] == [
        {
            "disclosed": "2026-08-20",
            "acquisition_end": "2026-11-20",
            "purpose": "주가안정 및 주주가치 제고",
            "filing": "20260820000003",
        }
    ]
    assert (buybacks["complete_from"], buybacks["complete_through"]) == ("2026-06-17", "2026-09-25")
    assert entry["insider"]["records"] == ["2026-09-01"]
    assert [r["date"] for r in entry["earnings"]["records"]] == ["2026-07-28", "2026-08-14"]
    assert all(
        r["operating_income"] is None and r["operating_income_consensus"] is None
        for r in entry["earnings"]["records"]
    ), "no consensus stored before a release yet — null, never 0"
    # The thesis block list: B and I titles verbatim inside the span — the host judges them.
    disclosures = entry["disclosures"]
    assert (disclosures["complete_from"], disclosures["complete_through"]) == (
        "2026-06-17",
        "2026-09-25",
    )
    assert disclosures["records"] == [
        {
            "date": "2026-07-28",
            "title": "연결재무제표기준영업(잠정)실적(공정공시)",
            "filing": "20260728000006",
        },
        {
            "date": "2026-08-20",
            "title": "주요사항보고서(자기주식취득결정)",
            "filing": "20260820000003",
        },
        {
            "date": "2026-08-21",
            "title": "주요사항보고서(자기주식취득신탁계약체결결정)",
            "filing": "20260821000004",
        },
        {"date": "2026-09-10", "title": "주권매매거래정지해제", "filing": "20260910000007"},
    ]
    flows = entry["flows"]
    assert flows["complete_through"] == "2026-09-25"
    assert flows["complete_from"] <= "2026-07-27", "the window reaches past the 60-day window"
    # ③ amounts and the 20-session average traded value through the session ([U] 1 % floor).
    assert flows["records"][-1] == {
        "date": "2026-09-25",
        "foreign": 10,
        "institution": 5,
        "foreign_value": 10_000,
        "institution_value": 5_000,
        "avg_traded_value_20d": 500_000,
    }
    # Flows come from the canonical dataset (DAT-29), never a per-code KIS call.
    assert not any("FHPTJ04160001" in call for call in server.calls), server.calls
    src = {s["source_id"]: s for s in doc["sources"]}
    assert src["investor_flows"]["status"] == "OK" and src["investor_flows"]["revision"]
    # The opinion ledger is the coverage census over the span it answered (as_of − 200 days).
    assert entry["coverage"]["report_dates"] == ["2026-08-01"]
    assert entry["coverage"]["census"] == {
        "complete_from": "2026-03-09",
        "complete_through": "2026-09-25",
    }
    assert DART_KEY not in json.dumps(doc)

    # A second run the same evening: closed days come from the cache, statements too.
    server.calls.clear()
    assert (
        ingest_acc_inputs.main(
            [
                "--market",
                "KR",
                "--state-dir",
                str(tmp_path),
                "--canonical-lake",
                str(tmp_path / "canonical"),
            ],
            client=httpx.Client(transport=httpx.MockTransport(server)),
            now_ns=lambda: NOW_KR + 60_000_000_000,
            environ={"DART_API_KEY": DART_KEY, **KIS_ENV},
            sessions=sessions,
        )
        == 0
    )
    assert not any("fnlttSinglAcntAll" in call or "tsstkAqDecsn" in call for call in server.calls)
    assert not any("list.json" in call for call in server.calls), server.calls


def test_kr_without_kis_keys_marks_the_kis_inputs_missing(tmp_path, monkeypatch):
    monkeypatch.setattr(ingest_acc_inputs, "read_flow_window", flow_window)
    code = ingest_acc_inputs.main(
        [
            "--market",
            "KR",
            "--state-dir",
            str(tmp_path),
            "--canonical-lake",
            str(tmp_path / "canonical"),
        ],
        client=httpx.Client(transport=httpx.MockTransport(KrServer())),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": DART_KEY},
        sessions=sessions,
    )
    assert code == 0
    entry = snapshot(tmp_path, "KR")["instruments"]["005930"]
    # Flows no longer need the KIS key (the dataset holds them); coverage still does.
    assert entry["flows"]["status"] == "PRESENT"
    assert entry["coverage"]["status"] == "MISSING"
    assert entry["financials"]["status"] == "PRESENT"


# ── KR preferred shares → their issuer's filings (owner decision 2026-10-06) ─────────────────


def listing_row(symbol: str, isin: str, kind: str, group: str = "주권", last: str = "2026-09-01"):
    return {
        "boards": ["KOSPI"],
        "first_snapshot": "2010-01-04",
        "isin": isin,
        "last_snapshot": last,
        "list_date": "2010-01-04",
        "name": symbol,
        "security_group": group,
        "share_kind": kind,
        "snapshots_seen": 3,
        "symbol": symbol,
    }


def write_listing_history(state: Path, rows: list[dict]) -> Path:
    path = state / "symbol_master" / "kr_listing_history.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    doc = {
        "schema_version": "kr_listing_history.v1",
        "market": "KR",
        "source_id": "krx_openapi:isu_base_info",
        "source_revision": "2026-09-02:fixture",
        "snapshots": ["2026-08-03", "2026-09-01", "2026-10-01"],  # 10-01 is after the as-of
        "observations": rows,
        "skipped": [],
    }
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
    return path


LISTED = [
    listing_row("005930", "KR7005930003", "보통주"),  # the DART filer (KrServer)
    listing_row("005935", "KR7005931001", "구형우선주"),  # its preferred — same ISIN issuer 00593
    listing_row("0220W0", "KR70220W0000", "보통주"),  # a common with no DART periodic filing
    listing_row("0220WL", "KR70220WK021", "종류주권"),  # its class share
    listing_row("000660", "KR7000660001", "보통주"),  # a common, not a DART filer here
    listing_row("088980", "KR7088980008", "보통주", group="사회간접자본투융자회사"),
    # Same issuer digits, but delisted before the as-of sample: not a link.
    listing_row("005937", "KR7005932009", "신형우선주", last="2026-08-03"),
]


def _kr_preferred_run(state: Path, *extra: str) -> dict:
    code = ingest_acc_inputs.main(
        ["--market", "KR", "--state-dir", str(state), *extra],
        client=httpx.Client(transport=httpx.MockTransport(KrServer())),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": DART_KEY},
        sessions=sessions,
    )
    assert code == 0
    return snapshot(state, "KR")


def test_a_preferred_takes_its_issuers_disclosures_with_the_link_stated(tmp_path):
    write_listing_history(tmp_path, LISTED)
    doc = _kr_preferred_run(tmp_path)
    common, preferred = doc["instruments"]["005930"], doc["instruments"]["005935"]
    # The issuer's company-level facts, verbatim: the A11 gate reads the same filings for both.
    for block in ("disclosures", "financials", "earnings"):
        assert preferred[block] == common[block], block
    assert preferred["disclosures"]["status"] == "PRESENT"
    assert len(preferred["disclosures"]["records"]) == 4
    # Per-security inputs are not the issuer's: stated missing, naming the issuer.
    for block in ("flows", "coverage", "insider", "buybacks"):
        assert preferred[block]["status"] == "MISSING", block
        assert "005930" in preferred[block]["reason"]
    assert "holdings" not in preferred  # the snapshot default (UNSUPPORTED) applies, as for 005930
    # Provenance: one sources entry with the whole table and the listing document's revision.
    [link] = [s for s in doc["sources"] if s["source_id"] == "krx_isin_issuer_link"]
    assert link["status"] == "PARTIAL"  # 0220WL's issuer is not in this snapshot
    assert link["revision"] == "2026-09-02:fixture"
    # The screen line is the counts; the lists are in the job log, not the payload.
    assert link["detail"] == "우선주 연결 1 · 발행사 미확인 1 · 발행사 보통주 불명 0 (KRX 표본 2026-09-01)"
    assert "_log" not in link
    log = "".join(p.read_text(encoding="utf-8") for p in (tmp_path / "logs").rglob("*.log"))
    assert "005935<005930" in log and "['0220WL']" in log
    # Delisted before the sample: no link, no entry.
    assert "005937" not in doc["instruments"]


def test_a_preferred_never_takes_its_issuers_flows_from_the_dataset(tmp_path, monkeypatch):
    """investor_flows 가 발행사 수급을 PRESENT 로 줘도 우선주(별도 증권)는 발행사 값을 받지 않는다."""
    monkeypatch.setattr(ingest_acc_inputs, "read_flow_window", flow_window)
    write_listing_history(tmp_path, LISTED)
    doc = _kr_preferred_run(tmp_path, "--canonical-lake", str(tmp_path / "canonical"))
    common, preferred = doc["instruments"]["005930"], doc["instruments"]["005935"]
    assert common["flows"]["status"] == "PRESENT"
    assert preferred["flows"]["status"] == "MISSING"
    assert "005930" in preferred["flows"]["reason"]


def test_a_preferred_whose_issuer_is_not_in_the_snapshot_stays_absent(tmp_path):
    write_listing_history(tmp_path, LISTED)
    doc = _kr_preferred_run(tmp_path)
    assert "0220WL" not in doc["instruments"] and "0220W0" not in doc["instruments"]


def test_an_unlisted_code_that_is_not_a_preferred_is_untouched(tmp_path):
    write_listing_history(tmp_path, LISTED)
    doc = _kr_preferred_run(tmp_path)
    assert set(doc["instruments"]) == {"005930", "005935"}
    assert "000660" not in doc["instruments"] and "088980" not in doc["instruments"]


def test_symbols_limits_the_links_and_no_history_links_nothing(tmp_path):
    write_listing_history(tmp_path / "a", LISTED)
    assert set(_kr_preferred_run(tmp_path / "a", "--symbols", "005930")["instruments"]) == {
        "005930"
    }
    doc = _kr_preferred_run(tmp_path / "b")  # no kr_listing_history.json under this state dir
    assert set(doc["instruments"]) == {"005930"}
    [link] = [s for s in doc["sources"] if s["source_id"] == "krx_isin_issuer_link"]
    assert link["status"] == "MISSING" and "연결 0" in link["detail"]


def test_issuer_links_need_exactly_one_common_of_the_issuer():
    rows = [
        listing_row("111110", "KR7111111000", "보통주"),
        listing_row("111115", "KR7111111100", "구형우선주"),
        listing_row("222225", "KR7222221100", "구형우선주"),  # no common of issuer 22222 listed
        listing_row("950250", "KR8826050005", "보통주", group="주식예탁증권"),
    ]
    doc = {
        "schema_version": "kr_listing_history.v1",
        "snapshots": ["2026-09-01"],
        "observations": rows,
        "source_revision": "r",
    }
    links, unlinked, base, revision = ingest_acc_inputs.issuer_links(doc, date(2026, 9, 25))
    assert links == {"111115": "111110"}
    assert set(unlinked) == {"222225"}
    assert (base, revision) == ("2026-09-01", "r")
    with pytest.raises(ValueError):
        ingest_acc_inputs.issuer_links(doc, date(2026, 8, 1))  # no sample on or before the as-of
    with pytest.raises(ValueError):
        ingest_acc_inputs.issuer_links({"schema_version": "other"}, date(2026, 9, 25))


def fact(start: str | None, end: str, val, form: str, filed: str, accn: str) -> dict:
    row = {
        "end": end,
        "val": val,
        "accn": accn,
        "fy": 2026,
        "fp": "Q2",
        "form": form,
        "filed": filed,
    }
    if start:
        row["start"] = start
    return row


def facts_body() -> dict:
    duration = lambda fy, now, then: [  # noqa: E731
        fact("2025-01-01", "2025-12-31", fy, "10-K", "2026-02-20", "0001-26-000001"),
        fact("2026-01-01", "2026-06-30", now, "10-Q", "2026-08-01", "0001-26-000002"),
        fact("2025-01-01", "2025-06-30", then, "10-Q", "2026-08-01", "0001-26-000002"),
        # Filed after the as-of date: never read.
        fact("2026-01-01", "2026-09-30", 999999, "10-Q", "2026-11-01", "0001-26-000003"),
    ]
    return {
        "cik": 1,
        "entityName": "Zeta A",
        "facts": {
            "us-gaap": {
                "OperatingIncomeLoss": {"units": {"USD": duration(1000, 700, 500)}},
                "NetIncomeLoss": {"units": {"USD": duration(800, 550, 400)}},
                "NetCashProvidedByUsedInOperatingActivities": {
                    "units": {"USD": duration(900, 600, 450)}
                },
                "StockholdersEquity": {
                    "units": {
                        "USD": [
                            fact(None, "2026-06-30", 5400, "10-Q", "2026-08-01", "0001-26-000002"),
                            fact(None, "2025-06-30", 5000, "10-Q", "2025-08-01", "0001-25-000002"),
                        ]
                    }
                },
                "Liabilities": {
                    "units": {
                        "USD": [
                            fact(None, "2026-06-30", 3000, "10-Q", "2026-08-01", "0001-26-000002")
                        ]
                    }
                },
                "CashAndCashEquivalentsAtCarryingValue": {
                    "units": {
                        "USD": [
                            fact(None, "2026-06-30", 1000, "10-Q", "2026-08-01", "0001-26-000002")
                        ]
                    }
                },
                "LongTermDebtNoncurrent": {
                    "units": {
                        "USD": [
                            fact(None, "2026-06-30", 700, "10-Q", "2026-08-01", "0001-26-000002")
                        ]
                    }
                },
                # Operating leases as one total tag (no current / noncurrent split).
                "OperatingLeaseLiability": {
                    "units": {
                        "USD": [
                            fact(None, "2026-06-30", 120, "10-Q", "2026-08-01", "0001-26-000002")
                        ]
                    }
                },
                "EarningsPerShareBasic": {
                    "units": {
                        "USD/shares": [
                            fact(
                                "2026-04-01",
                                "2026-06-30",
                                1.25,
                                "10-Q",
                                "2026-08-01",
                                "0001-26-000002",
                            ),
                            fact(
                                "2025-04-01",
                                "2025-06-30",
                                1.0,
                                "10-Q",
                                "2026-08-01",
                                "0001-26-000002",
                            ),
                        ]
                    }
                },
            }
        },
    }


def us_server(calls: list[str]):
    def handler(request: httpx.Request) -> httpx.Response:
        url = str(request.url)
        calls.append(url)
        assert request.headers["User-Agent"] == AGENT
        if url.endswith("company_tickers.json"):
            return httpx.Response(
                200, json={"0": {"cik_str": 1, "ticker": "ZZA", "title": "Zeta A"}}
            )
        if "companyfacts/CIK0000000001.json" in url:
            return httpx.Response(200, json=facts_body())
        if url.endswith("CIK0000000001.json"):
            rows = [
                ("0001-26-000010", "2026-09-10", "4", ""),
                ("0001-26-000011", "2026-07-30", "8-K", "2.02,9.01"),
                ("0001-26-000012", "2026-08-01", "10-Q", ""),
                ("0001-26-000013", "2026-08-05", "8-K", "5.02"),
                ("0001-26-000014", "2026-03-01", "4", ""),
            ]
            return httpx.Response(
                200,
                json={
                    "filings": {
                        "recent": {
                            "accessionNumber": [r[0] for r in rows],
                            "filingDate": [r[1] for r in rows],
                            "acceptanceDateTime": [r[1] + "T12:00:00.000Z" for r in rows],
                            "form": [r[2] for r in rows],
                            "primaryDocument": ["d.xml" for _ in rows],
                            "items": [r[3] for r in rows],
                        }
                    }
                },
            )
        raise AssertionError(url)

    return httpx.MockTransport(handler)


def test_us_snapshot_from_companyfacts_and_submissions(tmp_path, monkeypatch):
    universe = tmp_path / "universe.json"
    universe.write_text(
        json.dumps(
            {
                "schema": "stockbot_universe.v1",
                "universe_id": "FIXTURE",
                "version": "1.0.0",
                "market": "US",
                "id_scheme": "raw",
                "members": [
                    {"instrument_id": "ZZA", "symbol": "ZZA", "kis_excd": "NAS"},
                    {"instrument_id": "NOCIK", "symbol": "NOCIK", "kis_excd": "NYS"},
                ],
            }
        ),
        encoding="utf-8",
    )
    calls: list[str] = []
    monkeypatch.setattr(ingest_acc_inputs, "read_core_screen", core_screen)
    code = ingest_acc_inputs.main(
        [
            "--market",
            "US",
            "--state-dir",
            str(tmp_path),
            "--universe",
            str(universe),
            "--analysis-lake",
            str(tmp_path / "analysis"),
        ],
        client=httpx.Client(transport=us_server(calls)),
        now_ns=lambda: NOW_US,
        environ={"SEC_USER_AGENT": AGENT},
        sessions=sessions,
    )
    assert code == 0
    doc = snapshot(tmp_path, "US")
    export_fixture(tmp_path, "US")
    assert doc["as_of_date"] == "2026-09-25", (
        "Monday 06:30 ET: Friday is the last completed session"
    )
    assert {key: value["status"] for key, value in doc["defaults"].items()} == {
        "coverage": "UNSUPPORTED",
        "buybacks": "UNSUPPORTED",
        "flows": "UNSUPPORTED",
        "disclosures": "UNSUPPORTED",
    }
    fin = doc["instruments"]["ZZA"]["financials"]
    assert fin["basis"] == "US_GAAP" and fin["period_end"] == "2026-06-30"
    assert fin["operating_income_ttm"] == 1200 and fin["operating_cash_flow_ttm"] == 1050
    assert (fin["equity"], fin["equity_year_ago"]) == (5400, 5000)
    # US-GAAP NetIncomeLoss / StockholdersEquity are the parent's already.
    assert (fin["equity_owners"], fin["equity_owners_year_ago"]) == (5400, 5000)
    assert fin["net_income_owners_ttm"] == fin["net_income_ttm"]
    assert fin["interest_bearing_debt"] == 700
    assert fin["lease_liabilities"] == 120
    assert fin["eps_quarter"] == {"raw": 125, "scale": 2} and fin["eps_quarter_year_ago"] == {
        "raw": 1,
        "scale": 0,
    }
    entry = doc["instruments"]["ZZA"]
    assert entry["insider"]["records"] == ["2026-09-10"], "the March Form 4 is before the window"
    assert [r["date"] for r in entry["earnings"]["records"]] == ["2026-07-30", "2026-08-01"]
    assert doc["instruments"]["NOCIK"]["financials"]["status"] == "MISSING"
    # ② turnover: the same structure as KR, in dollars (US parity).
    assert entry["turnover"]["value"] == 7_000_000 and entry["turnover"]["currency"] == "USD"
    assert entry["turnover"]["sector_median"] == 8_000_000
    assert entry["turnover"]["source"] == "core_screen_rows.median_dollar_volume_usd"
    assert doc["instruments"]["NOCIK"]["turnover"]["status"] == "MISSING"


def test_turnover_blocks_name_what_is_missing():
    blocks = ingest_acc_inputs.turnover_blocks(
        {
            "trading_date": "2026-09-24",
            "rows": [
                {"symbol": "A", "sector": "", "median_turnover_krw": 1.0},
                {"symbol": "B", "sector": "S", "median_turnover_krw": None},
                {"symbol": "C", "sector": "S", "median_turnover_krw": 4.0},
            ],
        },
        ["A", "B", "C", "D"],
        "KR",
        "no screen",
    )
    assert "업종 없음" in blocks["A"]["reason"]
    assert "median_turnover_krw 없음" in blocks["B"]["reason"]
    assert (blocks["C"]["value"], blocks["C"]["sector_median"], blocks["C"]["sector_size"]) == (4, 4, 1)
    assert "순위 행에 없음" in blocks["D"]["reason"]
    assert ingest_acc_inputs.turnover_blocks(None, ["A"], "KR", "no screen")["A"] == {
        "status": "MISSING",
        "reason": "no screen",
    }


def test_the_twenty_session_average_needs_twenty_known_turnovers():
    days = [f"202609{d:02d}" for d in range(1, 23)]
    turnover = [100.0] * 22
    turnover[1] = None
    averages = ingest_acc_inputs.traded_value_averages(
        {"bars": {"X": {"days": days, "turnover": turnover}}},
        ["2026-09-20", "2026-09-21", "2026-09-22"],
    )
    # Through 09-20: 20 bars but one blank → None. Through 09-22: bars 3..22 all known → 100.
    assert averages["X"] == {"2026-09-20": None, "2026-09-21": None, "2026-09-22": 100}


def test_classifiers_and_parsers():
    assert periodic("사업보고서 (2025.12)") == ("11011", 2025, 12)
    assert periodic("[기재정정]반기보고서 (2026.06)") == ("11012", 2026, 6)
    assert periodic("분기보고서 (2026.03)") == ("11013", 2026, 3)
    assert periodic("분기보고서 (2026.09)") == ("11014", 2026, 9)
    assert periodic("사업보고서 (2026.03)") is None, "a March year-end is not read as a quarter"
    assert is_direct_buyback("주요사항보고서(자기주식취득결정)")
    assert not is_direct_buyback("주요사항보고서(자기주식취득신탁계약체결결정)")
    assert is_preliminary_earnings("영업(잠정)실적(공정공시)")
    assert parse_any_date("2026년 11월 20일") == "2026-11-20"
    assert parse_any_date("-") is None
    from decimal import Decimal

    assert exact_eps(Decimal("1234.50")) == {"raw": 12345, "scale": 1}
    assert exact_eps(Decimal("-12")) == {"raw": -12, "scale": 0}


@pytest.mark.parametrize("argv", [["--as-of", "2026-09-26"], ["--as-of", "nope"]])
def test_a_bad_as_of_is_a_usage_error(tmp_path, argv):
    assert (
        ingest_acc_inputs.main(
            ["--market", "KR", "--state-dir", str(tmp_path), *argv],
            now_ns=lambda: NOW_KR,
            environ={"DART_API_KEY": DART_KEY},
            sessions=sessions,
        )
        == 1
    )


# ── the lake copy (2026-10-04: one ~22 MB JSON per KR run → acc_inputs_rows.v1) ──────────────


def _kr_run(tmp_path, *extra, put=None, monkeypatch=None):
    import stockcore

    if monkeypatch is not None:
        if put is None:
            monkeypatch.delattr(stockcore, "acc_inputs_put", raising=False)
        else:
            monkeypatch.setattr(stockcore, "acc_inputs_put", put, raising=False)
    return ingest_acc_inputs.main(
        ["--market", "KR", "--state-dir", str(tmp_path / "state"), *extra],
        client=httpx.Client(transport=httpx.MockTransport(KrServer())),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": DART_KEY},
        sessions=sessions,
    )


def _recorder(calls):
    def put(lake_root, text):
        calls.append((lake_root, json.loads(text)))
        return {"partition": "market=KR/snapshot=x", "rows": 1, "generation": 1, "added": True}

    return put


def test_the_snapshot_goes_to_the_lake_beside_the_state_dir_and_to_the_file(tmp_path, monkeypatch):
    calls: list = []
    assert _kr_run(tmp_path, put=_recorder(calls), monkeypatch=monkeypatch) == 0
    [(lake_root, doc)] = calls
    assert Path(lake_root) == tmp_path / "lake" / "analysis"
    assert doc == snapshot(tmp_path / "state", "KR")  # the same document both ways


def test_no_json_writes_only_the_lake_and_needs_one(tmp_path, monkeypatch):
    calls: list = []
    assert _kr_run(tmp_path, "--no-json", put=_recorder(calls), monkeypatch=monkeypatch) == 0
    assert len(calls) == 1
    assert not list((tmp_path / "state" / "acc_inputs").glob("KR/*.acc_inputs.v1.json"))
    # Without a lake (--no-lake) --no-json would write nothing: a usage error, no call.
    assert (
        _kr_run(tmp_path, "--no-json", "--no-lake", put=_recorder(calls), monkeypatch=monkeypatch)
        == 1
    )
    assert len(calls) == 1


def test_an_old_stockcore_keeps_the_file_and_says_so(tmp_path, monkeypatch):
    assert _kr_run(tmp_path, monkeypatch=monkeypatch) == 0
    assert snapshot(tmp_path / "state", "KR")["market"] == "KR"
    [log] = (tmp_path / "state" / "logs" / "ingest_acc_inputs").glob("*.log")
    assert "acc_inputs_put 이 없다" in log.read_text(encoding="utf-8")
    # With --no-json nothing would be kept: a write failure.
    assert _kr_run(tmp_path, "--no-json", monkeypatch=monkeypatch) == 3


def test_a_refused_lake_put_is_a_write_failure_but_the_file_is_written(tmp_path, monkeypatch):
    def refuse(lake_root, text):
        raise ValueError("market=KR/snapshot=x already holds another snapshot")

    assert _kr_run(tmp_path, put=refuse, monkeypatch=monkeypatch) == 3
    assert snapshot(tmp_path / "state", "KR")["market"] == "KR"


def test_import_json_moves_past_files_without_a_provider_call(tmp_path, monkeypatch):
    calls: list = []
    assert _kr_run(tmp_path, put=_recorder(calls), monkeypatch=monkeypatch) == 0
    [past] = sorted((tmp_path / "state" / "acc_inputs" / "KR").glob("*.acc_inputs.v1.json"))
    us = tmp_path / "us.json"
    us.write_text(json.dumps({"schema": "acc_inputs.v1", "market": "US"}), encoding="utf-8")
    calls.clear()

    def no_network(request):
        raise AssertionError(f"provider called: {request.url}")

    code = ingest_acc_inputs.main(
        ["--market", "KR", "--state-dir", str(tmp_path / "state"),
         "--import-json", str(past), str(us)],
        client=httpx.Client(transport=httpx.MockTransport(no_network)),
        now_ns=lambda: NOW_KR,
        environ={},
        sessions=sessions,
    )  # fmt: skip
    assert code == 3  # the US file is not a KR snapshot — skipped, reported
    assert [doc for _, doc in calls] == [json.loads(past.read_text(encoding="utf-8"))]
    assert past.exists()  # nothing is deleted


def test_the_lake_round_trip_through_the_installed_stockcore(tmp_path):
    """The real binding (skipped on a wheel built before it): the document read back is the file's."""
    import stockcore

    if not hasattr(stockcore, "acc_inputs_put"):
        pytest.skip("installed stockcore predates acc_inputs_put (reinstall the wheel)")
    assert _kr_run(tmp_path) == 0
    lake = tmp_path / "lake" / "analysis"
    [name] = stockcore.acc_inputs_names(str(lake), "KR")
    file = tmp_path / "state" / "acc_inputs" / "KR" / name
    assert json.loads(stockcore.acc_inputs_document(str(lake), "KR", name)) == json.loads(
        file.read_text(encoding="utf-8")
    )


# ── flows from the canonical investor_flows dataset (DAT-29 ②) ──────────────


def test_flow_blocks_read_a_window_honestly():
    days = ["2026-09-21", "2026-09-22", "2026-09-23", "2026-09-24", "2026-09-25"]
    window = {
        "sessions": days,
        "cells": {
            # Did not trade on 09-23 (covered, no row) → 0, never a gap.
            "000001": [flow_cell(1), flow_cell(2), "NO_TRADE", flow_cell(4), flow_cell(5)],
            # 09-25 not ingested yet → the span ends 09-24, DEGRADED.
            "000002": [flow_cell(1), flow_cell(2), flow_cell(3), flow_cell(4), None],
            # An earlier uncovered session cuts the span: only what follows is contiguous.
            "000003": [flow_cell(1), None, flow_cell(3), flow_cell(4), flow_cell(5)],
            # A blank source field cuts the span too.
            "000004": [flow_cell(1), flow_cell(None), flow_cell(3), flow_cell(4), flow_cell(5)],
            # A restated session is DEGRADED.
            "000005": [
                flow_cell(1),
                flow_cell(2),
                flow_cell(3),
                flow_cell(4),
                flow_cell(5, revision=1),
            ],
            "000006": [None] * 5,
        },
    }
    blocks = ingest_acc_inputs.flow_blocks(
        window, ["000001", "000002", "000003", "000004", "000005", "000006"]
    )
    one = blocks["000001"]
    assert (one["complete_from"], one["complete_through"], one["quality"]) == (
        "2026-09-21",
        "2026-09-25",
        "HEALTHY",
    )
    assert one["records"][2] == {
        "date": "2026-09-23",
        "foreign": 0,
        "institution": 0,
        "foreign_value": 0,
        "institution_value": 0,
        "avg_traded_value_20d": None,
    }
    assert one["records"][0]["foreign_value"] == 1_000
    two = blocks["000002"]
    assert (two["complete_through"], two["quality"]) == ("2026-09-24", "DEGRADED")
    assert blocks["000003"]["complete_from"] == "2026-09-23"
    assert blocks["000004"]["complete_from"] == "2026-09-23"
    assert blocks["000005"]["quality"] == "DEGRADED"
    assert blocks["000006"]["status"] == "MISSING"


def test_no_canonical_lake_is_missing_flows_not_zero(tmp_path):
    code = ingest_acc_inputs.main(
        ["--market", "KR", "--state-dir", str(tmp_path)],
        client=httpx.Client(transport=httpx.MockTransport(KrServer())),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": DART_KEY, **KIS_ENV},
        sessions=sessions,
    )
    assert code == 0
    doc = snapshot(tmp_path, "KR")
    flows = doc["instruments"]["005930"]["flows"]
    assert flows["status"] == "MISSING" and "canonical lake" in flows["reason"]
    assert {s["source_id"]: s for s in doc["sources"]}["investor_flows"]["status"] == "MISSING"
