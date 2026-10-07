"""US 종목 정체성 이력의 원천 수집(DAT-30 P2, `plan/DAT.md`) — Massive 참조 API → 원본 Parquet(재개 가능).

    python -m stockbot_io.jobs.fetch_us_identity --out data/state/us_identity --env-file env/trade.env \\
        [--from 2016-01] [--to YYYY-MM] [--max-calls 6000] [--no-events]
    python -m stockbot_io.jobs.fetch_us_identity --out data/state/us_identity --env-file env/trade.env --lists-only

키는 ``--env-file`` 의 ``--api-key-env``(기본 ``POLYGON_API_KEY``) 이름 하나만 읽는다(AGENTS §4 — 다른 경로 없음).
호출 간격 13 초 고정(무료 등급 분당 5 안쪽). ``next_url`` 은 같은 호스트만 따른다. 키·헤더·커서는 어디에도 쓰지 않는다.

단계(각각 끝난 단위로 체크포인트 — 재부팅·메모리 정리로 끊겨도 다시 돌리면 이어 간다):

1. 하한 — ``/v3/reference/tickers?date=<YYYY-MM>-01&limit=1`` 이 행을 주는 가장 이른 달을 ``--from``~2018-01 에서 이분
   탐색(2018-01 은 실측으로 열림). → ``<out>/lower_bound.json``.
2. 월 스냅샷 — 하한 달부터 ``--to`` 달까지 매달 1일 시점의 상장 목록 전부(``market=stocks&active=true&date=``, 쪽 1,000행).
   한 달 = 한 파일 ``<out>/snapshots/date=<YYYY-MM-01>.parquet``(모든 쪽을 받은 뒤 원자 쓰기 — 쪽 중간에 끊긴 달은 다음 실행이
   처음부터). 이미 있는 달은 건너뛴다.
3. 현재·상폐 목록 — ``active=true`` / ``active=false`` 전부 → ``<out>/lists/{active,inactive}.parquet``.
``--lists-only``(매일, DAT-30 ④): 3 만 — 그날(미 동부 날짜)의 사본 ``<out>/lists/date=<YYYY-MM-DD>/{active,inactive}.parquet``.
   덮어쓰지 않는다(그날 파일이 있으면 건너뜀). ``symbols us-daily`` 가 보관일 D 를 판정할 때 D 의 사본을 읽어(최신본이 아니라) 다시 돌려도
   같은 결과가 나온다. 하한·스냅샷·이벤트는 하지 않는다.
4. 티커 이벤트 — 스냅샷·목록에서 한 정체(share_class FIGI, 없으면 composite FIGI)에 티커가 둘 이상인 것(소문자가 섞인
   발행 전 거래 표기 ``AAPw`` 등은 티커로 세지 않는다)을 composite FIGI 로 물음 ``/vX/reference/tickers/{figi}/events``.
   50건마다 ``<out>/events/part-<NNNN>.parquet``(404 = 이벤트 없음 행). 이미 받은 FIGI 는 건너뛴다.

끝에 한 줄 요약(``[fetch_us_identity] {...}``): 호출·쪽·달(받음/건너뜀)·목록·이벤트·오류. 종료코드: 0 끝까지 ·
1 사용법·키 · 2 원천 오류(받은 단위는 남김) · 4 호출 예산 소진(다시 돌리면 이어 감) ·
5 다른 실행이 아직 돈다(``<out>/data_jobs/fetch_us_identity.lock`` — 래퍼만 죽고 python 이 살아 있는 경우).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from collections import defaultdict
from collections.abc import Callable, Iterable, Sequence
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx
import pyarrow as pa
import pyarrow.parquet as pq

from ..providers.base import CallBudget, ProviderError
from ..providers.us.massive_corporate_actions import MassiveClient, SlidingWindowLimiter
from ._state_job import read_env_file, single_run

JOB = "fetch_us_identity"
LIST_PATH = "/v3/reference/tickers"
PAGE = 1000
SPACING_S = 13.0
#: 실측(10-07)으로 시점 목록이 열린 달 — 이분 탐색의 위쪽 끝.
KNOWN_OPEN = "2018-01"
EVENTS_PER_PART = 50
MAX_PAGES = 60
KEEP = (
    "ticker", "name", "market", "locale", "primary_exchange", "type", "active", "currency_name",
    "cik", "composite_figi", "share_class_figi", "delisted_utc", "last_updated_utc",
)
EXIT_OK, EXIT_USAGE, EXIT_SOURCE, EXIT_BUDGET, EXIT_RUNNING = 0, 1, 2, 4, 5
ET = ZoneInfo("America/New_York")


class BudgetSpent(Exception):
    """호출 예산 소진 — 받은 단위는 남았고 다시 돌리면 이어 간다."""


def _months(first: str, last: str) -> list[str]:
    y, m = (int(x) for x in first.split("-"))
    out: list[str] = []
    while f"{y:04d}-{m:02d}" <= last:
        out.append(f"{y:04d}-{m:02d}")
        y, m = (y + 1, 1) if m == 12 else (y, m + 1)
    return out


def _schema() -> pa.Schema:
    return pa.schema(
        [(k, pa.bool_() if k == "active" else pa.string()) for k in KEEP]
        + [("as_of", pa.string()), ("received_at_ns", pa.int64()), ("page_sha256", pa.string())]
    )


def _write(path: Path, rows: list[dict[str, Any]], schema: pa.Schema) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    pq.write_table(pa.Table.from_pylist(rows, schema=schema), tmp, compression="zstd")
    os.replace(tmp, path)


class Fetcher:
    def __init__(self, client: MassiveClient, out: Path, log: Callable[[str], None]) -> None:
        self.client = client
        self.out = out
        self.log = log
        self.stats: dict[str, Any] = defaultdict(int)

    def _get(self, path: str, params: dict[str, str] | None) -> tuple[dict[str, Any], str, int]:
        if self.client.budget.used >= self.client.budget.limit:
            raise BudgetSpent
        body, sha, received = self.client.get(path, params)
        self.stats["calls"] += 1
        return body, sha, received

    def _all(self, params: dict[str, str], as_of: str) -> list[dict[str, Any]]:
        rows: list[dict[str, Any]] = []
        target: str = LIST_PATH
        query: dict[str, str] | None = params
        for _ in range(MAX_PAGES):
            body, sha, received = self._get(target, query)
            self.stats["pages"] += 1
            for r in body.get("results") or []:
                rows.append({**{k: r.get(k) for k in KEEP}, "as_of": as_of, "received_at_ns": received,
                             "page_sha256": sha})
            nxt = body.get("next_url")
            if not nxt:
                return rows
            target, query = str(nxt), None
        raise ProviderError(f"{LIST_PATH} {as_of}: {MAX_PAGES}쪽을 넘는다")

    # 1
    def lower_bound(self, first: str) -> str:
        path = self.out / "lower_bound.json"
        if path.is_file():
            return str(json.loads(path.read_text(encoding="utf-8"))["month"])

        def opens(month: str) -> bool:
            body, _sha, _ = self._get(LIST_PATH, {"market": "stocks", "active": "true",
                                                  "date": f"{month}-01", "limit": "1"})
            return bool(body.get("results"))

        months = _months(first, KNOWN_OPEN)
        if not months:  # --from after the measured open month: start there, nothing to search
            return first
        lo, hi = 0, len(months) - 1  # months[hi] opens (measured)
        if opens(months[lo]):
            hi = lo
        while hi - lo > 1:
            mid = (lo + hi) // 2
            if opens(months[mid]):
                hi = mid
            else:
                lo = mid
        found = months[hi]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"month": found, "searched_from": first,
                                    "found_at": datetime.now(UTC).isoformat()}), encoding="utf-8")
        self.stats["lower_bound"] = found
        return found

    # 2
    def snapshots(self, months: Iterable[str]) -> None:
        for month in months:
            day = f"{month}-01"
            path = self.out / "snapshots" / f"date={day}.parquet"
            if path.is_file():
                self.stats["months_skipped"] += 1
                continue
            rows = self._all({"market": "stocks", "active": "true", "date": day, "limit": str(PAGE),
                              "sort": "ticker"}, day)
            _write(path, rows, _schema())
            self.stats["months_fetched"] += 1
            self.log(f"[{JOB}] snapshot {day} rows={len(rows)}")

    # 3
    def lists(self, today: str, dated: bool = False) -> None:
        folder = self.out / "lists" / f"date={today}" if dated else self.out / "lists"
        for active in ("true", "false"):
            path = folder / f"{'active' if active == 'true' else 'inactive'}.parquet"
            if path.is_file():
                self.stats["lists_skipped"] += 1
                continue
            rows = self._all({"market": "stocks", "active": active, "limit": str(PAGE), "sort": "ticker"}, today)
            _write(path, rows, _schema())
            self.stats["lists_fetched"] += 1
            self.log(f"[{JOB}] list active={active} rows={len(rows)}")

    # 4
    def multi_ticker_figis(self) -> list[str]:
        """한 정체에 티커가 둘 이상인 것의 composite FIGI(정렬)."""
        files = sorted((self.out / "snapshots").glob("*.parquet")) + sorted((self.out / "lists").glob("*.parquet"))
        tickers: dict[str, set[str]] = defaultdict(set)
        composite: dict[str, str] = {}
        for f in files:
            t = pq.read_table(f, columns=["ticker", "composite_figi", "share_class_figi"]).to_pylist()
            for r in t:
                ident = r.get("share_class_figi") or r.get("composite_figi")
                ticker = r.get("ticker") or ""
                if not ident or not ticker or ticker != ticker.upper():
                    continue
                tickers[ident].add(ticker)
                if r.get("composite_figi"):
                    composite.setdefault(ident, r["composite_figi"])
        return sorted({composite[i] for i, ts in tickers.items() if len(ts) > 1 and i in composite})

    def events(self, figis: Sequence[str]) -> None:
        folder = self.out / "events"
        done: set[str] = set()
        parts = sorted(folder.glob("part-*.parquet")) if folder.is_dir() else []
        for f in parts:
            done.update(pq.read_table(f, columns=["query_id"])["query_id"].to_pylist())
        todo = [f for f in figis if f not in done]
        self.stats["events_skipped"] += len(figis) - len(todo)
        schema = pa.schema([("query_id", pa.string()), ("status", pa.string()), ("name", pa.string()),
                            ("cik", pa.string()), ("event_type", pa.string()), ("event_date", pa.string()),
                            ("ticker", pa.string()), ("received_at_ns", pa.int64()),
                            ("page_sha256", pa.string())])
        part = len(parts)
        batch: list[dict[str, Any]] = []

        def flush() -> None:
            nonlocal part, batch
            if batch:
                _write(folder / f"part-{part:04d}.parquet", batch, schema)
                part += 1
                batch = []

        try:
            for figi in todo:
                if self.client.budget.used >= self.client.budget.limit:
                    raise BudgetSpent
                results, sha, received = self.client.get_object(f"/vX/reference/tickers/{figi}/events",
                                                                {"types": "ticker_change"})
                self.stats["calls"] += 1
                if results is None:
                    batch.append({"query_id": figi, "status": "NOT_FOUND", "received_at_ns": received})
                else:
                    events = results.get("events") or []
                    base = {"query_id": figi, "status": "OK", "name": results.get("name"),
                            "cik": results.get("cik"), "received_at_ns": received, "page_sha256": sha}
                    if not events:
                        batch.append(base)
                    for e in events:
                        change = e.get("ticker_change") or {}
                        batch.append({**base, "event_type": e.get("type"), "event_date": e.get("date"),
                                      "ticker": change.get("ticker")})
                self.stats["events_fetched"] += 1
                if self.stats["events_fetched"] % EVENTS_PER_PART == 0:
                    flush()
        finally:
            flush()


def main(
    argv: list[str] | None = None,
    *,
    http: httpx.Client | None = None,
    today: Callable[[], date] = lambda: datetime.now(UTC).date(),
    sleep: Callable[[float], None] = time.sleep,
    monotonic: Callable[[], float] = time.monotonic,
    today_et: Callable[[], date] = lambda: datetime.now(ET).date(),
) -> int:
    ap = argparse.ArgumentParser(prog=JOB)
    ap.add_argument("--out", required=True)
    ap.add_argument("--env-file", required=True)
    ap.add_argument("--api-key-env", default="POLYGON_API_KEY")
    ap.add_argument("--from", dest="first", default="2016-01", help="하한 이분 탐색의 아래 끝(YYYY-MM)")
    ap.add_argument("--to", default=None, help="마지막 스냅샷 달(YYYY-MM, 기본 = 이번 달)")
    ap.add_argument("--max-calls", type=int, default=6000)
    ap.add_argument("--no-events", action="store_true")
    ap.add_argument(
        "--lists-only",
        action="store_true",
        help="그날(미 동부) 목록 사본만 lists/date=<날짜>/ 에(덮어쓰지 않음)",
    )
    args = ap.parse_args(argv)

    def log(msg: str) -> None:
        print(f"{datetime.now(UTC).isoformat(timespec='seconds')} {msg}", flush=True)

    env_file = Path(args.env_file)
    if not env_file.is_file():
        log(f"[{JOB}] env 파일 없음: {env_file}")
        return EXIT_USAGE
    key = read_env_file(env_file, [args.api_key_env]).get(args.api_key_env)
    if not key:
        log(f"[{JOB}] {env_file} 에 {args.api_key_env} 가 없다(명시 env 파일만 읽는다 — AGENTS §4)")
        return EXIT_USAGE
    with single_run(Path(args.out), JOB) as mine:
        if not mine:
            log(f"[{JOB}] 다른 실행이 아직 돌고 있다({Path(args.out) / 'data_jobs'}) — 건너뜀 exit={EXIT_RUNNING}")
            return EXIT_RUNNING
        return _run(args, key, http, today_et if args.lists_only else today, sleep, monotonic, log)


def _run(args, key, http, today, sleep, monotonic, log) -> int:
    now = today()
    last = args.to or f"{now.year:04d}-{now.month:02d}"
    client = MassiveClient(key, http or httpx.Client(), budget=CallBudget(args.max_calls), sleep=sleep,
                           monotonic=monotonic)
    client.limiter = SlidingWindowLimiter(1, SPACING_S, monotonic=monotonic, sleep=sleep)
    fetcher = Fetcher(client, Path(args.out), log)
    code = EXIT_OK
    try:
        if args.lists_only:
            fetcher.lists(now.isoformat(), dated=True)
        else:
            bound = fetcher.lower_bound(args.first)
            fetcher.snapshots(_months(bound, last))
            fetcher.lists(now.isoformat())
            if not args.no_events:
                figis = fetcher.multi_ticker_figis()
                fetcher.stats["events_wanted"] = len(figis)
                fetcher.events(figis)
    except BudgetSpent:
        code = EXIT_BUDGET
    except ProviderError as exc:
        fetcher.stats["errors"] += 1
        fetcher.stats["last_error"] = str(exc)[:200]
        code = EXIT_SOURCE
    summary = {**fetcher.stats, "exit": code}
    log(f"[{JOB}] {json.dumps(summary, ensure_ascii=False, sort_keys=True)}")
    return code


if __name__ == "__main__":
    sys.exit(main())
