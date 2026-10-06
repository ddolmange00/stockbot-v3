"""DAT-30 두 번째 실측(1회성, 읽기 전용) — 깊이·규모·개명 날짜 정확도, 그리고 전체 목록 원본 보관.

    py-module.cmd scripts.research.us_identity_sizing --out data/research/us-identity-probe   (+ --env-file env\\trade.env)

첫 탐침(`us_identity_probe.py`, probe-20261006T232930Z.json): 8 호출 모두 200 — 2023-10 시점 목록도 열렸고(문서의 Basic
"2 years" 밖), 상폐 목록에 ``delisted_utc``, SQ→XYZ 가 같은 cik·composite_figi, ticker events 가 날짜 붙은 개명 이력을 줬다.

이번에 재는 것:
1. 깊이 — 시점 목록(XNAS 첫 쪽) 2022-08-15 · 2018-01-16 · 2010-01-15: 열리는가, 그 시점에만 있던 종목이 나오는가.
2. 규모·원본 — ``market=stocks`` 현재 목록(active=true)과 상폐 목록(active=false) 전부(쪽 수 상한 ``--max-pages``):
   행 수·쪽 수, 원본 행은 ``<out>/lists-<UTC>.parquet``(열 지향, 대조용 — 공개 참조 데이터).
3. 정확도 — 알려진 개명 이벤트: META(FB→META 2022-06-09), FI(FISV→FI 2023-06-06).
키는 ``--env-file`` 의 ``--api-key-env``(기본 ``POLYGON_API_KEY``) 이름 하나만(AGENTS §4 — 다른 경로 없음). 분당 5 → 13 초 간격.
``next_url`` 은 같은 호스트일 때만 따르고, 커서·키는 기록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

import httpx
import pyarrow as pa
import pyarrow.parquet as pq
from stockbot_io.jobs._state_job import read_env_file

BASE = "https://api.massive.com"
HOST = urlsplit(BASE).netloc
SPACING_S = 13.0
KEEP = (
    "ticker", "name", "market", "locale", "primary_exchange", "type", "active", "currency_name",
    "cik", "composite_figi", "share_class_figi", "delisted_utc", "last_updated_utc",
)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--env-file", required=True)
    ap.add_argument("--api-key-env", default="POLYGON_API_KEY")
    ap.add_argument("--max-pages", type=int, default=120, help="목록 하나당 쪽 수 상한(1,000행/쪽)")
    args = ap.parse_args(argv)
    env_file = Path(args.env_file)
    if not env_file.is_file():
        print(f"env 파일 없음: {env_file}", file=sys.stderr)
        return 1
    key = read_env_file(env_file, [args.api_key_env]).get(args.api_key_env)
    if not key:
        print(f"{env_file} 에 {args.api_key_env} 가 없다(명시 env 파일만 읽는다 — AGENTS §4)", file=sys.stderr)
        return 1
    client = httpx.Client(base_url=BASE, headers={"Authorization": f"Bearer {key}"}, timeout=60.0)
    calls: list[dict[str, Any]] = []
    last = [0.0]

    def get(url: str, params: dict[str, Any] | None, name: str) -> dict[str, Any] | None:
        wait = SPACING_S - (time.monotonic() - last[0])
        if calls and wait > 0:
            time.sleep(wait)
        last[0] = time.monotonic()
        entry: dict[str, Any] = {"name": name, "path": urlsplit(url).path, "params": params}
        try:
            resp = client.get(url, params=params)
        except httpx.HTTPError as exc:
            entry["error"] = type(exc).__name__
            calls.append(entry)
            return None
        entry["status"] = resp.status_code
        try:
            body = resp.json()
        except ValueError:
            entry["body_text"] = resp.text[:300]
            calls.append(entry)
            return None
        rows = body.get("results")
        entry["rows"] = len(rows) if isinstance(rows, list) else None
        for k in ("status", "error", "message"):
            if k in body:
                entry[f"body_{k}"] = body[k]
        calls.append(entry)
        return body

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%SZ")
    report: dict[str, Any] = {"schema": "us_identity_sizing.v1", "run_at": datetime.now(UTC).isoformat()}

    # 1. depth
    depth = {}
    for day in ("2022-08-15", "2018-01-16", "2010-01-15"):
        body = get("/v3/reference/tickers", {"market": "stocks", "exchange": "XNAS", "active": "true",
                                             "date": day, "limit": 1000}, f"depth_{day}")
        rows = (body or {}).get("results") or []
        depth[day] = {
            "rows": len(rows),
            "has_next": bool((body or {}).get("next_url")),
            "first": [r.get("ticker") for r in rows[:5]],
            "cik_filled": sum(1 for r in rows if r.get("cik")),
            "figi_filled": sum(1 for r in rows if r.get("composite_figi")),
        }
    report["depth"] = depth

    # 2. full lists
    collected: list[dict[str, Any]] = []
    sizes = {}
    for active in ("true", "false"):
        pages = 0
        url: str | None = "/v3/reference/tickers"
        params: dict[str, Any] | None = {"market": "stocks", "active": active, "limit": 1000, "sort": "ticker"}
        while url and pages < args.max_pages:
            body = get(url, params, f"list_active_{active}")
            if body is None:
                break
            pages += 1
            for r in body.get("results") or []:
                collected.append({k: r.get(k) for k in KEEP})
            nxt = body.get("next_url")
            url = nxt if nxt and urlsplit(nxt).netloc == HOST else None
            params = None
        sizes[active] = {"pages": pages, "complete": url is None, "rows": sum(
            1 for r in collected if str(r.get("active")).lower() == active)}
    report["lists"] = sizes
    if collected:
        table = pa.Table.from_pylist(collected, schema=pa.schema([(k, pa.bool_() if k == "active" else pa.string())
                                                                 for k in KEEP]))
        path = out / f"lists-{stamp}.parquet"
        pq.write_table(table, path, compression="zstd")
        report["lists_file"] = path.name

    # 3. rename accuracy
    events = {}
    for ticker in ("META", "FI"):
        body = get(f"/vX/reference/tickers/{ticker}/events", {"types": "ticker_change"}, f"events_{ticker}")
        res = (body or {}).get("results") or {}
        events[ticker] = res.get("events") if isinstance(res, dict) else None
    report["events"] = events
    report["calls"] = calls
    path = out / f"sizing-{stamp}.json"
    path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"{path} · 호출 {len(calls)} · 비정상 {[c.get('status') for c in calls if c.get('status') != 200]}"
          f" · 목록 {sizes}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
