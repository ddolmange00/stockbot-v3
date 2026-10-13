#!/usr/bin/env python3
"""SB-43c 원인 확인 — KIS 국내 분봉 이력의 원시 응답에서 시가·종가 단일가 체결이 어디로 오는지 본다(읽기만, 리드 실행).

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/probe_kis_minute_auction.py --env-file env/trade.env \\
        --state-dir data/state --out data/state/logs/probe_kis_minute_auction.json \\
        [--pairs 004840:2026-08-20,003680:2026-08-20,000430:2026-08-21,000520:2026-08-20,009270:2026-08-20]

왜(af 2026-10-13): lake M1 을 5분으로 묶어 크레온 5분과 견주면 14,287쌍 중 548쌍이 종가 단일가 봉의 거래량이 짧고(예
004840 08-20 lake 15:30 봉 445 vs 크레온 9,645 — KRX D1 20,172 = 크레온 합), 약 50쌍은 09:00 칸이 짧다. 15:30 행이
있고 15:32 행(SB-43b)은 없다. KIS 가 그 몫을 다른 라벨로 주는지, ``FID_FAKE_TICK_INCU_YN``(허봉 포함) 에 따라
달라지는지, 아니면 아예 주지 않는지를 원시 행으로 가른다.

각 (종목, 날)마다 백필과 같은 페이저로 그날 전체를 두 번 받는다(허봉 N — 백필과 같다 / 허봉 Y). 남기는 것:
08:30~09:10, 15:15~16:10 라벨의 원시 행(``stck_cntg_hour``·시고저종·``cntg_vol``·``acml_tr_pbmn``), 그날 정규장
(09:00~15:30 라벨) 거래량 합, 같은 날 lake D1(``krx_openapi`` 우선)과 크레온 5분 합. lake 에 쓰지 않는다. 호출은
종목·날마다 약 12번이다. 종료코드: 0 = 끝 · 1 = 사용법·자격 · 2 = 원천 오류.
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import httpx  # noqa: E402
import ingest_daily  # noqa: E402  (env 파일 읽기)
import pyarrow as pa  # noqa: E402
import pyarrow.compute as pc  # noqa: E402
import pyarrow.parquet as pq  # noqa: E402
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    QuoteCredentials,
)
from stockbot_io.providers.kis_minute import (  # noqa: E402
    KR_ANCHOR,
    KR_MARKET_DIV,
    KR_MAX_PAGES_PER_DAY,
    KR_PATH,
    KR_TR,
    PAGE_ROWS,
    KisMinuteHistory,
)

KST = ZoneInfo("Asia/Seoul")
DEFAULT_PAIRS = (
    "004840:2026-08-20,003680:2026-08-20,000430:2026-08-21,000520:2026-08-20,009270:2026-08-20"
)
WINDOWS = (("083000", "091000"), ("151500", "161000"))
EXIT_OK, EXIT_USAGE, EXIT_PROVIDER = 0, 1, 2


def day_rows(history: KisMinuteHistory, symbol: str, day: date, fake: str) -> list[dict[str, Any]]:
    """그날의 원시 행 전부(라벨 오름차순) — 백필 페이저와 같고 허봉 여부만 `fake`."""
    ymd = day.strftime("%Y%m%d")
    collected: dict[str, dict[str, Any]] = {}
    anchor = KR_ANCHOR
    for _ in range(KR_MAX_PAGES_PER_DAY):
        params = {
            "FID_COND_MRKT_DIV_CODE": KR_MARKET_DIV,
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_HOUR_1": anchor,
            "FID_INPUT_DATE_1": ymd,
            "FID_PW_DATA_INCU_YN": "Y",
            "FID_FAKE_TICK_INCU_YN": fake,
        }
        payload = history._get(KR_PATH, KR_TR, params, f"probe:{symbol}:{ymd}:{anchor}:{fake}")
        rows = payload.body.get("output2")
        if not isinstance(rows, list) or not rows:
            break
        same = [r for r in rows if isinstance(r, dict) and str(r.get("stck_bsop_date", "")) == ymd]
        for row in same:
            label = str(row.get("stck_cntg_hour", ""))
            if len(label) == 6 and label.isdigit():
                collected.setdefault(label, row)
        labels = sorted(str(r.get("stck_cntg_hour", "")) for r in same)
        labels = [label for label in labels if len(label) == 6 and label.isdigit()]
        if (
            not same
            or len(same) < len(rows)
            or len(rows) < PAGE_ROWS
            or not labels
            or labels[0] == "000000"
        ):
            break
        anchor = (datetime.strptime(labels[0], "%H%M%S") - timedelta(minutes=1)).strftime("%H%M%S")
    return [collected[label] for label in sorted(collected)]


def summary(rows: list[dict[str, Any]]) -> dict[str, Any]:
    keep = (
        "stck_cntg_hour",
        "stck_oprc",
        "stck_hgpr",
        "stck_lwpr",
        "stck_prpr",
        "cntg_vol",
        "acml_tr_pbmn",
    )
    windows = [
        {k: row.get(k) for k in keep}
        for row in rows
        if any(lo <= str(row.get("stck_cntg_hour")) <= hi for lo, hi in WINDOWS)
    ]
    regular = sum(
        int(row.get("cntg_vol") or 0)
        for row in rows
        if "090000" <= str(row["stck_cntg_hour"]) <= "153000"
    )
    labels = [str(row["stck_cntg_hour"]) for row in rows]
    return {
        "rows": len(rows),
        "first_label": labels[0] if labels else None,
        "last_label": labels[-1] if labels else None,
        "regular_volume_0900_1530": regular,
        "window_rows": windows,
    }


def lake_d1(lake_root: Path, symbol: str, day: date) -> list[dict[str, Any]]:
    part = lake_root / "bars" / "market=KR" / "tf=D1" / f"period={day:%Y-%m}"
    gen = (part / "CURRENT").read_text().strip()
    table = pq.read_table(
        part / f"gen-{gen}",
        columns=["instrument_id", "ts_ns", "volume", "close", "source_id", "revision"],
    )
    table = table.filter(pc.equal(table["instrument_id"], pa.scalar(symbol)))
    out = []
    for row in table.to_pylist():
        if datetime.fromtimestamp(row["ts_ns"] / 1e9, KST).date() == day:
            out.append({k: row[k] for k in ("source_id", "revision", "close", "volume")})
    return out


def creon_total(db: Path, symbol: str, day: date) -> int | None:
    con = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True)
    lo = int(datetime(day.year, day.month, day.day, 9, 0, tzinfo=KST).timestamp())
    hi = int(datetime(day.year, day.month, day.day, 15, 35, tzinfo=KST).timestamp())
    got = con.execute(
        "select sum(volume) from bars where symbol=? and timeframe='5m' and ts>? and ts<=?",
        ("A" + symbol, lo, hi),
    ).fetchone()
    return None if got is None or got[0] is None else int(got[0])


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("--env-file", required=True)
    p.add_argument("--state-dir", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--pairs", default=DEFAULT_PAIRS)
    p.add_argument("--lake-root", default="data/lake/canonical")
    p.add_argument("--creon-db", default="C:/Users/ddolm/orca/data/bars/kr.sqlite3")
    args = p.parse_args(argv)
    pairs = []
    for item in args.pairs.split(","):
        symbol, _, iso = item.strip().partition(":")
        try:
            pairs.append((symbol, date.fromisoformat(iso)))
        except ValueError:
            print(f"[probe] 잘못된 쌍 {item!r}", flush=True)
            return EXIT_USAGE
    names = ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"]
    try:
        env = ingest_daily.read_env_file(Path(args.env_file), [*names, *FORBIDDEN_QUOTE_VARS])
    except OSError as exc:
        print(f"[probe] 자격 파일을 읽지 못했다({type(exc).__name__})", flush=True)
        return EXIT_USAGE
    report: dict[str, Any] = {"pairs": []}
    with httpx.Client() as http:
        try:
            kis = KisQuoteClient(
                QuoteCredentials.from_env(env), http, token_cache_dir=Path(args.state_dir)
            )
        except ProviderError as exc:
            print(f"[probe] 자격: {exc}", flush=True)
            return EXIT_USAGE
        history = KisMinuteHistory(kis)
        for symbol, day in pairs:
            entry: dict[str, Any] = {"symbol": symbol, "day": day.isoformat()}
            try:
                for fake in ("N", "Y"):
                    entry[f"fake_{fake}"] = summary(day_rows(history, symbol, day, fake))
            except ProviderError as exc:
                entry["error"] = str(exc)
                report["pairs"].append(entry)
                Path(args.out).write_text(
                    json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8"
                )
                return EXIT_PROVIDER
            entry["lake_d1"] = lake_d1(Path(args.lake_root), symbol, day)
            entry["creon_5m_total"] = creon_total(Path(args.creon_db), symbol, day)
            report["pairs"].append(entry)
            n, y = entry["fake_N"], entry["fake_Y"]
            print(
                f"[probe] {symbol} {day} regular N={n['regular_volume_0900_1530']} Y={y['regular_volume_0900_1530']}"
                f" creon={entry['creon_5m_total']} d1={[r['volume'] for r in entry['lake_d1']]}",
                flush=True,
            )
    Path(args.out).write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"[probe] report {args.out}", flush=True)
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
