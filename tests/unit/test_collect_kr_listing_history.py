"""KRX 종목기본정보 월초 표본 → ``kr_listing_history.v1``(``stock-migrate symbols history`` 의 신원 증거).

원천은 가짜(MockTransport). 문서의 칸 목록은 Rust 쪽 `deny_unknown_fields` 계약
(`rust/stock-migrate/src/history.rs` ``ListingHistoryDoc``·``Observation``)과 같아야 한다.
"""

from __future__ import annotations

import json
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

import httpx
from stockbot_io.jobs import collect_kr_listing_history as job
from stockbot_io.providers.kr import listing_history as lh

KST = timezone(timedelta(hours=9))
NOW = int(datetime(2026, 10, 4, 12, 0, tzinfo=KST).timestamp()) * 1_000_000_000
BASES = [date(2012, 1, 2), date(2012, 2, 1), date(2012, 3, 2)]


def sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    out = []
    for base in BASES:
        for offset in range(3):  # 달마다 세 거래일 — 첫 날만 표본이다
            day = base + timedelta(days=offset)
            close = (
                int(datetime(day.year, day.month, day.day, 15, 0, tzinfo=KST).timestamp()) * 10**9
            )
            if start <= day <= end:
                out.append((day, close))
    return out


def base_row(isin: str, code: str, name: str, listed: str, group: str = "주권") -> dict[str, str]:
    return {
        "ISU_CD": isin, "ISU_SRT_CD": code, "ISU_NM": name + "보통주", "ISU_ABBRV": name,
        "LIST_DD": listed, "MKT_TP_NM": "KOSPI", "SECUGRP_NM": group, "KIND_STKCERT_TP_NM": "보통주",
    }  # fmt: skip


def client(
    seen: list[str], *, frozen: bool = False, fail: frozenset[str] = frozenset()
) -> httpx.Client:
    """1월: 015760(ISIN A) · 900140(외국주권). 2월: 015760 은 사라지고(상장폐지) 3월: 같은 코드에 다른 ISIN(재사용).
    코스닥: 1월 KOSDAQ 의 035720 이 3월엔 KOSPI 로(이전 상장 — 같은 ISIN, 상장일은 코스닥 것이 남는다)."""

    def handler(request: httpx.Request) -> httpx.Response:
        bas_dd = request.url.params["basDd"]
        seen.append(bas_dd)
        if bas_dd in fail:
            return httpx.Response(503)
        month = 1 if frozen else int(bas_dd[4:6])
        kospi = request.url.path.endswith("stk_isu_base_info")
        rows: list[dict[str, str]] = []
        if kospi:
            if month == 1:
                rows.append(base_row("KR7015760002", "015760", "옛회사", "19890825"))
                rows.append(base_row("HK0000057197", "900140", "외국사", "20090101", "외국주권"))
            if month == 3:
                rows.append(base_row("KR7015760101", "015760", "새회사", "20120301"))
                rows.append(base_row("KR7035720002", "035720", "카카오", "20170710"))
            rows.append(base_row("KR7005930003", "005930", "삼성전자", "19750611"))
        elif month in (1, 2):
            rows.append(base_row("KR7035720002", "035720", "다음", "19991109"))
        else:
            rows.append(base_row("KR7247540008", "247540", "에코프로비엠", "20190305"))
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def run(tmp_path: Path, seen: list[str], *extra: str, **kw) -> tuple[int, dict | None]:
    out = tmp_path / "kr_listing_history.json"
    with client(seen, **kw) as http:
        code = job.main(
            [
                "--out",
                str(out),
                "--api-key-env",
                "KRX_TEST_KEY",
                "--from",
                "2012-01-01",
                "--to",
                "2012-03-31",
                *extra,
            ],
            client=http,
            environ={"KRX_TEST_KEY": "fictional"},
            now_ns=lambda: NOW,
            sleep=lambda _s: None,
            sessions=sessions,
        )
    return code, (json.loads(out.read_text(encoding="utf-8")) if out.exists() else None)


def test_month_start_snapshots_name_isin_reuse_transfer_and_class(tmp_path: Path) -> None:
    seen: list[str] = []
    code, doc = run(tmp_path, seen)
    assert code == job.EXIT_OK and doc is not None
    assert sorted(set(seen)) == ["20120102", "20120201", "20120302"]
    assert doc["schema_version"] == lh.SCHEMA and doc["snapshots"] == [
        "2012-01-02",
        "2012-02-01",
        "2012-03-02",
    ]
    by = {(o["symbol"], o["isin"]): o for o in doc["observations"]}
    old = by[("015760", "KR7015760002")]
    new = by[("015760", "KR7015760101")]
    assert (old["first_snapshot"], old["last_snapshot"]) == ("2012-01-02", "2012-01-02")
    assert (new["first_snapshot"], new["list_date"]) == ("2012-03-02", "2012-03-01")
    moved = by[("035720", "KR7035720002")]
    assert moved["boards"] == ["KOSDAQ", "KOSPI"] and moved["list_date"] == "1999-11-09"
    assert moved["name"] == "카카오" and moved["snapshots_seen"] == 3
    assert ("900140", "HK0000057197") not in by  # 한국 ISIN 이 아니다 → skipped
    assert any("900140" not in s["key"] and "HK0000057197" in s["key"] for s in doc["skipped"])
    # Rust `deny_unknown_fields` 계약 = 정확히 이 칸들.
    assert set(doc) == {
        "schema_version", "market", "source_id", "source_revision", "fetched_at_utc", "snapshots",
        "observations", "skipped", "source_revisions",
    }  # fmt: skip
    assert set(old) == {
        "isin", "symbol", "name", "boards", "list_date", "security_group", "share_kind",
        "first_snapshot", "last_snapshot", "snapshots_seen",
    }  # fmt: skip
    assert old["security_group"] == "주권"


def test_a_base_date_the_source_ignores_is_refused(tmp_path: Path) -> None:
    code, doc = run(tmp_path, [], frozen=True)
    assert code == job.EXIT_PROVIDER and doc is None


def test_a_failed_base_date_is_left_out_not_read_as_empty(tmp_path: Path) -> None:
    code, doc = run(tmp_path, [], fail=frozenset({"20120201"}))
    assert code == job.EXIT_PARTIAL and doc is not None
    assert doc["snapshots"] == ["2012-01-02", "2012-03-02"]
    assert any(s["key"] == "snapshot:2012-02-01" for s in doc["skipped"])


def test_the_call_budget_is_checked_before_any_call(tmp_path: Path) -> None:
    seen: list[str] = []
    code, doc = run(tmp_path, seen, "--max-calls", "4")
    assert code == job.EXIT_USAGE and doc is None and seen == []


def test_update_calls_only_new_base_dates_and_equals_a_full_run(tmp_path: Path) -> None:
    full_seen: list[str] = []
    full_dir = tmp_path / "full"
    full_dir.mkdir()
    _, full = run(full_dir, full_seen)
    seen: list[str] = []
    out = tmp_path / "kr_listing_history.json"
    with client(seen) as http:
        assert job.main(["--out", str(out), "--api-key-env", "KRX_TEST_KEY", "--from", "2012-01-01",
                         "--to", "2012-02-29"], client=http, environ={"KRX_TEST_KEY": "fictional"},
                        now_ns=lambda: NOW, sleep=lambda _s: None, sessions=sessions) == job.EXIT_OK
    seen.clear()
    code, doc = run(tmp_path, seen, "--update")
    assert code == job.EXIT_OK and doc is not None and full is not None
    assert sorted(set(seen)) == ["20120302"]  # January and February are not called again
    assert doc["snapshots"] == full["snapshots"] and doc["observations"] == full["observations"]
    # Nothing new: no call, the document untouched.
    before = out.read_bytes()
    seen.clear()
    code, _ = run(tmp_path, seen, "--update")
    assert code == job.EXIT_OK and seen == [] and out.read_bytes() == before


def test_latest_samples_the_last_closed_session(tmp_path: Path) -> None:
    seen: list[str] = []
    _, base = run(tmp_path, seen)
    seen.clear()
    with client(seen) as http:
        code = job.main(["--out", str(tmp_path / "kr_listing_history.json"), "--api-key-env", "KRX_TEST_KEY",
                         "--to", "2012-03-05", "--update", "--latest"],
                        client=http, environ={"KRX_TEST_KEY": "fictional"}, now_ns=lambda: NOW,
                        sleep=lambda _s: None, sessions=sessions)
    doc = json.loads((tmp_path / "kr_listing_history.json").read_text(encoding="utf-8"))
    assert code == job.EXIT_OK and sorted(set(seen)) == ["20120304"]
    assert doc["snapshots"] == [*base["snapshots"], "2012-03-04"]
    kakao = next(o for o in doc["observations"] if o["symbol"] == "035720")
    assert kakao["last_snapshot"] == "2012-03-04" and kakao["snapshots_seen"] == 4


def test_update_without_a_document_is_a_usage_error(tmp_path: Path) -> None:
    seen: list[str] = []
    code, doc = run(tmp_path, seen, "--update")
    assert code == job.EXIT_USAGE and doc is None and seen == []


def test_a_frozen_source_is_refused_on_update_too(tmp_path: Path) -> None:
    run(tmp_path, [])
    before = (tmp_path / "kr_listing_history.json").read_bytes()
    seen: list[str] = []
    with client(seen, frozen=True) as http:
        code = job.main(["--out", str(tmp_path / "kr_listing_history.json"), "--api-key-env", "KRX_TEST_KEY",
                         "--to", "2012-03-05", "--update", "--latest"],
                        client=http, environ={"KRX_TEST_KEY": "fictional"}, now_ns=lambda: NOW,
                        sleep=lambda _s: None, sessions=sessions)
    assert code == job.EXIT_PROVIDER and (tmp_path / "kr_listing_history.json").read_bytes() == before


def test_the_newest_session_not_yet_published_is_left_out_not_a_failure(tmp_path: Path) -> None:
    """KRX publishes a session's base info the next morning (2026-10-06 18:30: that day 0 rows)."""
    run(tmp_path, [])
    seen: list[str] = []
    empty = httpx.MockTransport(
        lambda request: seen.append(request.url.params["basDd"])
        or httpx.Response(200, json={"OutBlock_1": []})
    )
    before = (tmp_path / "kr_listing_history.json").read_bytes()
    with httpx.Client(transport=empty) as http:
        code = job.main(
            ["--out", str(tmp_path / "kr_listing_history.json"), "--api-key-env", "KRX_TEST_KEY",
             "--to", "2012-03-05", "--update", "--latest"],
            client=http, environ={"KRX_TEST_KEY": "fictional"}, now_ns=lambda: NOW,
            sleep=lambda _s: None, sessions=sessions,
        )  # fmt: skip
    assert code == job.EXIT_OK and set(seen) == {"20120304"} and len(seen) == 1  # no retry
    assert (tmp_path / "kr_listing_history.json").read_bytes() == before


def test_an_older_base_date_with_no_rows_is_still_a_failure(tmp_path: Path) -> None:
    empty = httpx.MockTransport(lambda request: httpx.Response(200, json={"OutBlock_1": []}))
    with httpx.Client(transport=empty) as http:
        code = job.main(
            ["--out", str(tmp_path / "kr_listing_history.json"), "--api-key-env", "KRX_TEST_KEY",
             "--from", "2012-01-01", "--to", "2012-03-31"],
            client=http, environ={"KRX_TEST_KEY": "fictional"}, now_ns=lambda: NOW,
            sleep=lambda _s: None, sessions=sessions,
        )  # fmt: skip
    assert code == job.EXIT_PROVIDER and not (tmp_path / "kr_listing_history.json").exists()
