"""DAT-30 원천 실측(1회성, 읽기 전용) — Massive 참조 API 가 미장 종목 정체성의 시점 이력을 줄 수 있는가.

    py-module.cmd scripts.research.us_identity_probe --out data/research/us-identity-probe   (+ --env-file env\\trade.env)

키는 ``--env-file`` 에서 ``--api-key-env``(기본 ``POLYGON_API_KEY``) 이름 하나만 읽는다(`_state_job.read_env_file`).
키·응답 헤더는 쓰지 않는다. 호출 ≤ 10, 분당 5(무료 등급) — 13 초 간격.

묻는 것(문서 https://massive.com/docs/rest/stocks/tickers/all-tickers — Basic = "2 years"):
1. 시점 목록: ``/v3/reference/tickers?date=…&exchange=XNAS&active=true`` — 2년 안(2024-10-15)·밖(2023-10-15)의 행 수·
   필드(cik·composite_figi·share_class_figi·delisted_utc·list_date)·다음 쪽 유무.
2. 상폐 목록: ``active=false`` — ``delisted_utc`` 가 채워지는가.
3. 개명 추적: Block ``SQ`` → ``XYZ``(2025-01) — 두 시점의 같은 ``composite_figi``·``cik`` 인가, ticker events(``/vX``) 가 열리는가.
출력: ``<out>/probe-<UTC>.json`` (상태 코드·행 수·필드 이름·작은 표본).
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
from stockbot_io.jobs._state_job import read_env_file

BASE = "https://api.massive.com"
SPACING_S = 13.0
SAMPLE_FIELDS = (
    "ticker", "name", "primary_exchange", "type", "active", "cik", "composite_figi",
    "share_class_figi", "list_date", "delisted_utc", "last_updated_utc",
)


def _sample(row: dict[str, Any]) -> dict[str, Any]:
    return {k: row.get(k) for k in SAMPLE_FIELDS if k in row}


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--env-file", required=True)
    ap.add_argument("--api-key-env", default="POLYGON_API_KEY")
    args = ap.parse_args(argv)
    env_file = Path(args.env_file)
    if not env_file.is_file():
        print(f"env 파일 없음: {env_file}", file=sys.stderr)
        return 1
    key = read_env_file(env_file, [args.api_key_env]).get(args.api_key_env)
    if not key:
        print(f"{env_file} 에 {args.api_key_env} 가 없다(명시 env 파일만 읽는다 — AGENTS §4)", file=sys.stderr)
        return 1
    client = httpx.Client(base_url=BASE, headers={"Authorization": f"Bearer {key}"}, timeout=30.0)
    results: list[dict[str, Any]] = []

    def call(name: str, path: str, params: dict[str, Any]) -> dict[str, Any] | None:
        if results:
            time.sleep(SPACING_S)
        try:
            resp = client.get(path, params=params)
        except httpx.HTTPError as exc:
            results.append({"name": name, "path": path, "params": params, "error": type(exc).__name__})
            return None
        entry: dict[str, Any] = {"name": name, "path": path, "params": params, "status": resp.status_code}
        try:
            body = resp.json()
        except ValueError:
            entry["body_text"] = resp.text[:300]
            results.append(entry)
            return None
        rows = body.get("results")
        if isinstance(rows, list):
            entry["rows"] = len(rows)
            entry["fields"] = sorted({k for r in rows if isinstance(r, dict) for k in r})
            entry["sample"] = [_sample(r) for r in rows[:3] if isinstance(r, dict)]
            entry["delisted_filled"] = sum(1 for r in rows if isinstance(r, dict) and r.get("delisted_utc"))
            entry["cik_filled"] = sum(1 for r in rows if isinstance(r, dict) and r.get("cik"))
            entry["figi_filled"] = sum(1 for r in rows if isinstance(r, dict) and r.get("composite_figi"))
        elif isinstance(rows, dict):
            entry["result"] = {k: v for k, v in rows.items() if k in (*SAMPLE_FIELDS, "events", "name")}
        entry["has_next"] = bool(body.get("next_url"))
        if body.get("next_url"):
            entry["next_host"] = urlsplit(body["next_url"]).netloc  # 쿼리(커서) 는 남기지 않는다
        for k in ("status", "error", "message", "count"):
            if k in body and k != "results":
                entry[f"body_{k}"] = body[k]
        results.append(entry)
        return body

    common = {"market": "stocks", "exchange": "XNAS", "limit": 1000}
    call("pit_in_2y", "/v3/reference/tickers", {**common, "active": "true", "date": "2024-10-15"})
    call("pit_beyond_2y", "/v3/reference/tickers", {**common, "active": "true", "date": "2023-10-15"})
    call("delisted_now", "/v3/reference/tickers", {**common, "active": "false"})
    old = call("rename_before", "/v3/reference/tickers", {"market": "stocks", "ticker": "SQ", "date": "2024-12-02"})
    call("rename_after", "/v3/reference/tickers", {"market": "stocks", "ticker": "XYZ", "date": "2025-02-03"})
    call("rename_old_today", "/v3/reference/tickers", {"market": "stocks", "ticker": "SQ", "active": "false"})
    figi = None
    if old and isinstance(old.get("results"), list) and old["results"]:
        figi = old["results"][0].get("composite_figi")
    call("ticker_events", f"/vX/reference/tickers/{figi or 'XYZ'}/events", {"types": "ticker_change"})
    call("overview_xyz", "/v3/reference/tickers/XYZ", {})

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"probe-{datetime.now(UTC).strftime('%Y%m%dT%H%M%SZ')}.json"
    path.write_text(
        json.dumps({"schema": "us_identity_probe.v1", "run_at": datetime.now(UTC).isoformat(), "calls": results},
                   ensure_ascii=False, indent=1),
        encoding="utf-8",
    )
    print(f"{path} · 호출 {len(results)} · 상태 {[r.get('status') for r in results]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
