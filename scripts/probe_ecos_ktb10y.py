"""BOK ECOS probe: the item code of 국고채(10년) in the daily market-rate table 817Y002, and its last values.

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\probe_ecos_ktb10y.py --env-file env\\trade.env \\
        --out data\\state\\probes\\ecos_ktb10y.json

Why (plan/impl/COMPANY-REPORT.md §1 valuation, lead 46 2026-10-14): the report's KR risk-free rate is the
10-year KTB, but the ECOS producer (``stockbot_io.providers.kr.ecos_rates``) collects only the 3-year
(``010200000``). The 10-year's item code is taken from ECOS's own ``StatisticItemList`` answer, never from
memory, then ``StatisticSearch`` reads its last 20 calendar days to show the series answers.

Read-only, two calls (plus one per extra candidate item). The key is read by name (``BOK_API_KEY``) from the
explicit env file through the repository's loader and goes only into the URL path ECOS requires; no URL,
key or env value is printed or written. Output: the candidate items (code, name, unit, cycle, first/last
date) and the chosen code's rows, to stdout and ``--out``.

Exit: 0 = exactly one 국고채(10년) item found and its rows read · 3 = none or several · 2 = ECOS refused ·
1 = no key.
"""
from __future__ import annotations

import argparse
import json
import sys
from datetime import date, timedelta
from pathlib import Path
from typing import Any

REPO = Path(__file__).resolve().parents[1]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))

BASE = "https://ecos.bok.or.kr/api"
STAT_CODE = "817Y002"


def item_rows(body: Any) -> list[dict[str, Any]]:
    """The rows of a ``StatisticItemList`` answer; ECOS's error envelope raises with its code."""
    if not isinstance(body, dict):
        raise ValueError(f"응답이 객체가 아님 ({type(body).__name__})")
    if "RESULT" in body:
        result = body["RESULT"] if isinstance(body["RESULT"], dict) else {}
        raise ValueError(f"ECOS {result.get('CODE')} {result.get('MESSAGE')}")
    block = body.get("StatisticItemList")
    rows = block.get("row") if isinstance(block, dict) else None
    if not isinstance(rows, list):
        raise ValueError("StatisticItemList.row 가 목록이 아님")
    return [row for row in rows if isinstance(row, dict)]


def ktb10y_candidates(rows: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Items of the table named 국고채 10년 (``국고채(10년)``; spacing and brackets tolerated)."""
    out = []
    for row in rows:
        name = str(row.get("ITEM_NAME", "")).replace(" ", "")
        if str(row.get("STAT_CODE", STAT_CODE)) != STAT_CODE:
            continue
        if "국고채" in name and "10년" in name:
            out.append(
                {
                    "item_code": str(row.get("ITEM_CODE", "")),
                    "item_name": row.get("ITEM_NAME"),
                    "unit": row.get("UNIT_NAME"),
                    "cycle": row.get("CYCLE"),
                    "start": row.get("START_TIME"),
                    "end": row.get("END_TIME"),
                }
            )
    return out


def search_rows(body: Any, item_code: str) -> list[dict[str, Any]]:
    """``StatisticSearch`` rows of ``item_code`` (TIME, DATA_VALUE, UNIT_NAME); an error raises."""
    if not isinstance(body, dict):
        raise ValueError("응답이 객체가 아님")
    if "RESULT" in body:
        result = body["RESULT"] if isinstance(body["RESULT"], dict) else {}
        raise ValueError(f"ECOS {result.get('CODE')} {result.get('MESSAGE')}")
    rows = (body.get("StatisticSearch") or {}).get("row")
    if not isinstance(rows, list):
        raise ValueError("StatisticSearch.row 가 목록이 아님")
    out = []
    for row in rows:
        if str(row.get("STAT_CODE")) != STAT_CODE or str(row.get("ITEM_CODE1")) != item_code:
            raise ValueError(f"요청 {STAT_CODE}/{item_code} 가 아닌 행: {row.get('ITEM_CODE1')}")
        out.append({"time": row.get("TIME"), "value": row.get("DATA_VALUE"), "unit": row.get("UNIT_NAME")})
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--env-file", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args(argv)

    import httpx

    from stockbot.shared.utils.env_loader import load_env

    key = (load_env(args.env_file).get("BOK_API_KEY") or "").strip()
    if not key:
        print("BOK_API_KEY 없음 — 탐침 불가")
        return 1
    report: dict[str, Any] = {"stat_code": STAT_CODE, "probed_on": date.today().isoformat()}
    with httpx.Client(timeout=30.0) as client:
        try:
            listed = client.get(f"{BASE}/StatisticItemList/{key}/json/kr/1/200/{STAT_CODE}")
            rows = item_rows(listed.json())
        except (httpx.HTTPError, ValueError) as exc:  # never the URL: it carries the key
            print(f"StatisticItemList 실패 — {type(exc).__name__}: {exc if isinstance(exc, ValueError) else ''}")
            return 2
        report["items"] = len(rows)
        candidates = ktb10y_candidates(rows)
        report["candidates"] = candidates
        if len(candidates) == 1:
            code = candidates[0]["item_code"]
            end = date.today() - timedelta(days=1)
            start = end - timedelta(days=20)
            try:
                found = client.get(
                    f"{BASE}/StatisticSearch/{key}/json/kr/1/50/{STAT_CODE}/D/"
                    f"{start:%Y%m%d}/{end:%Y%m%d}/{code}"
                )
                report["rows"] = search_rows(found.json(), code)
            except (httpx.HTTPError, ValueError) as exc:
                print(f"StatisticSearch 실패 — {type(exc).__name__}: {exc if isinstance(exc, ValueError) else ''}")
                return 2
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if len(report["candidates"]) == 1 and report.get("rows") else 3


if __name__ == "__main__":
    raise SystemExit(main())
