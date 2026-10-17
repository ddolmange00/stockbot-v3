#!/usr/bin/env python3
"""SB-43b(T4.9) 초안 — KR 분봉에서 종가 단일가가 빠진 종목·날을 lake 에서 읽어 재백필 계획을 만든다. 읽기 전용.

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/closing_auction_gaps.py \\
        --lake-root data/lake/canonical --from 2026-08-20 [--to YYYY-MM-DD] --out <state-dir>/logs/closing_auction_gaps/KR-<utc>.json

왜(576b43040 설명): KIS ``FHKST03010230`` 이 일부 종목의 KRX 종가 단일가를 15:32 로 준다. 20:00 뒤에 받은 날은
`bars_ext` 15:32 행으로 남고(→ `move_closing_auction.py` 가 옮김), 그날 저녁 20:00 전에 받은 날은 버려졌다
(KR M1 종목·날의 7.4 %). 버려진 것은 lake 에 없으니 다시 받아야 한다 — 그 대상이 이 목록이다.

종목·날 판정(날짜마다 `bars`·`bars_ext` CURRENT 파티션 하나씩, 열 2개만):
* 대상 = 그날 `bars`(정규장)에 행이 있는 종목 중 15:30 봉이 없고, `bars_ext` 에도 15:30~15:40 행이 없는 것.
  (`bars_ext` 에 15:32 행이 있으면 재백필이 아니라 `move_closing_auction.py` 몫 — 따로 센다.)
* 그날 D1 이 거래량 0 이거나 없으면 뺀다(거래정지 — 종가 단일가 자체가 없음). D1 은 lake `bars` market=KR tf=D1
  의 그 달 CURRENT 에서 그날 행만 읽는다. 원천 구분은 하지 않는다(어느 원천이든 거래가 있었는지만 본다).
* 15:30 봉이 있으면 대상 아님(이미 정상, 또는 이동 끝).

출력 = {"days": {"YYYY-MM-DD": {"refetch": [종목…], "move": [종목…]}}, "totals": {...}} 과, 날짜마다 재백필 명령 한 줄
(`backfill_minute_bars.py --market KR --to <날> --sessions 1 --symbols <목록> --revise`). 종목 수가 많은 날은
`--chunk-symbols` 가 나눠 커밋한다. 키·네트워크·lake 쓰기 없음.
"""

from __future__ import annotations

import argparse
import json
import sys
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

KST = timezone(timedelta(hours=9))
LATE = timedelta(minutes=10)


def current_files(part: Path) -> list[Path]:
    gen = (part / "CURRENT").read_text(encoding="utf-8").strip()
    return sorted((part / f"gen-{gen}").glob("*.parquet"))


def read(part: Path, cols: list[str]) -> pa.Table | None:
    if not part.is_dir():
        return None
    # 파일마다 따로 읽는다 — 디렉터리 이름(market=KR)을 hive 열로 붙이면 market 형이 충돌한다.
    return pa.concat_tables([pq.ParquetFile(f).read(columns=cols) for f in current_files(part)])


def at(day: str, hh: int, mm: int) -> int:
    return int((datetime.fromisoformat(day).replace(tzinfo=KST) + timedelta(hours=hh, minutes=mm)).timestamp() * 1e9)


def instruments_where(t: pa.Table, lo: int, hi: int) -> set[str]:
    ts = t.column("ts_ns")
    sub = t.filter(pc.and_(pc.greater_equal(ts, lo), pc.less(ts, hi)))
    return set(sub.column("instrument_id").to_pylist())


def traded_on(lake: Path, day: str) -> set[str] | None:
    """그날 D1 거래량 > 0 인 종목. 그 달 파티션이 없으면 None(판정 못 함 — 보고에 남긴다)."""
    part = lake / "bars" / "market=KR" / "tf=D1" / f"period={day[:7]}"
    t = read(part, ["ts_ns", "instrument_id", "volume"])
    if t is None:
        return None
    d0, d1 = at(day, 0, 0), at(day, 24, 0)
    ts = t.column("ts_ns")
    sub = t.filter(pc.and_(pc.and_(pc.greater_equal(ts, d0), pc.less(ts, d1)), pc.greater(t.column("volume"), 0)))
    return set(sub.column("instrument_id").to_pylist())


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--lake-root", required=True)
    p.add_argument("--from", dest="start", default="2026-08-20")
    p.add_argument("--to", dest="end", default=None)
    p.add_argument("--out", required=True)
    args = p.parse_args(argv)

    lake = Path(args.lake_root)
    regular = lake / "bars" / "market=KR" / "tf=M1"
    days = sorted(d.name.removeprefix("date=") for d in regular.glob("date=*"))
    days = [d for d in days if d >= args.start and (args.end is None or d <= args.end)]
    plan: dict[str, dict[str, list[str]]] = {}
    unknown_daily: list[str] = []
    for day in days:
        reg = read(regular / f"date={day}", ["ts_ns", "instrument_id"])
        if reg is None:
            continue
        ext = read(lake / "bars_ext" / "market=KR" / "tf=M1" / f"date={day}", ["ts_ns", "instrument_id"])
        close_lo, close_hi = at(day, 15, 30), at(day, 15, 31)
        have_regular_close = instruments_where(reg, close_lo, close_hi)
        late = instruments_where(ext, close_lo + 60_000_000_000, close_lo + int(LATE.total_seconds() * 1e9) + 1) if ext else set()
        present = set(reg.column("instrument_id").to_pylist())
        traded = traded_on(lake, day)
        if traded is None:
            unknown_daily.append(day)
            traded = present
        missing = present - have_regular_close
        plan[day] = {
            "move": sorted(missing & late),
            "refetch": sorted((missing - late) & traded),
        }
        print(f"{day} present={len(present)} move={len(plan[day]['move'])} refetch={len(plan[day]['refetch'])}", file=sys.stderr)

    totals = {
        "days": len(plan),
        "move_instrument_days": sum(len(v["move"]) for v in plan.values()),
        "refetch_instrument_days": sum(len(v["refetch"]) for v in plan.values()),
        "days_without_daily": unknown_daily,
    }
    commands = [
        "backfill_minute_bars.py --market KR --lake-root <lake> --state-dir <state> --env-file <시세 env> "
        f"--to {day} --sessions 1 --symbols {','.join(v['refetch'])} --revise"
        for day, v in plan.items()
        if v["refetch"]
    ]
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        json.dumps({"made_at": datetime.now(UTC).isoformat(), "from": args.start, "to": args.end,
                    "totals": totals, "days": plan, "commands": commands}, ensure_ascii=False, indent=1),
        encoding="utf-8",
    )
    print(json.dumps(totals, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
