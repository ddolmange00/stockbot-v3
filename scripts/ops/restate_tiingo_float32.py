#!/usr/bin/env python3
"""한 번 돌리는 정정 — lake US D1 의 Tiingo 행 가운데 float32 로 찍힌 가격(소수 4자리보다 잘다)을 같은 원천의 다음
revision 으로 4자리 가격에 다시 적는다(리드 결정 2026-10-06, `providers/us/tiingo_daily.py` 모듈 문서 "US 가격 자릿수").

    <python> scripts/ops/restate_tiingo_float32.py --lake-root data/lake/canonical [--commit]

기본은 dry-run(병합까지 하고 커밋하지 않는다): 종목·연도별 건수, 되돌릴 수 없는 행, 그리고 파티션마다 **다른 행이 한 줄도
바뀌지 않았는지**(커밋된 행 = 스냅샷 행 - 이번 정정 행) 대조 결과를 낸다. ``--commit`` 이면 같은 대조가 통과한 파티션만
커밋한다(CAS — 사이에 세대가 바뀌면 거부).

* 대상 = ``source_id = tiingo_eod`` 의 최신 revision 행 중 ``price_scale > 4``.
* 되돌리기 = :func:`stockbot_io.providers.us.tiingo_daily.us_price`(4자리 가격이 $1 이상이고 원문이 그 float32 의 6자리
  인쇄일 때만) — 네 가격이 모두 되돌려지는 행만 정정한다. 그 밖(2026-10-06 실측 39행)은 손대지 않고 목록으로 낸다.
* 정정 행 = 같은 종목·라벨·거래량·거래대금(없음)·품질·원천, 가격만 4자리, ``pit_available_at_ns`` = 이 실행의 시각. 병합
  (`ingest_bars.snapshot_for_commit` → Rust `merge_with_committed`)이 같은 원천의 다른 값 = 다음 revision 으로 붙인다 —
  원래 행은 그대로 남는다.
* 계보 = ``restate:tiingo_eod:float32_print_6dp:<정정 행 sha256 앞 16자>`` + 원 표기 표지.
* ``--round-row "<종목> <YYYY-MM-DD>"`` (여러 번) — 되돌릴 수 없는 행 가운데 **사람이 다른 원천과 대조해 지정한** 행만 네 가격을
  4자리로 반올림(half-even)해 같은 원천의 다음 revision 으로 적는다. 원천이 실제로 4자리보다 잘게 준 값(서브페니 체결
  등)이라 float32 표기가 아니다 — 값이 원천과 반올림 폭(≤ $0.00005)만큼 다르므로 품질 = ``DEGRADED``, 계보 =
  ``restate:tiingo_eod:round_4dp:<종목> <날짜>:<원 가격 4개>``. 2026-10-07 리드 지시: QQQ 2024-09-09 저가 449.823428
  (Yahoo 일봉 449.82 · 거래량 32,981,200 ↔ Tiingo 32,981,169) — 배포가 그 창의 QQQ 국면 기준을 NOT_READY 로 경고.

판단 권한 0, 예약 작업 없음. 종료코드: 0 = 통과(dry-run) 또는 커밋 · 1 = 사용법 · 3 = lake(대조 실패·CAS·읽기).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import time
from collections import Counter
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from decimal import ROUND_HALF_EVEN, Decimal
from pathlib import Path
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.normalize.bars import bars_row  # noqa: E402
from stockbot_io.providers.us import tiingo_daily as tiingo  # noqa: E402

MARKET = "US"
TIMEFRAME = "D1"
WRITER_ID = "stockbot_io.tiingo_float32_restate"
NY = ZoneInfo("America/New_York")
PRICES = ("open", "high", "low", "close")


def months(first: str = "2010-01", now: datetime | None = None) -> list[str]:
    today = (now or datetime.now(UTC)).date()
    y, m = int(first[:4]), int(first[5:7])
    out = []
    while (y, m) <= (today.year, today.month):
        out.append(f"{y:04d}-{m:02d}-01")
        y, m = (y + 1, 1) if m == 12 else (y, m + 1)
    return out


def latest(rows: Sequence[dict]) -> dict[tuple[str, int], dict]:
    """(종목, 라벨) → tiingo_eod 의 최신 revision 행."""
    out: dict[tuple[str, int], dict] = {}
    for row in rows:
        if row["source_id"] != tiingo.PROVIDER_ID:
            continue
        key = (str(row["instrument_id"]), int(row["ts_ns"]))
        if key not in out or int(row["revision"]) > int(out[key]["revision"]):
            out[key] = row
    return out


def restated(row: dict, at_ns: int) -> dict | None:
    """정정 행, 되돌릴 수 없으면 ``None``."""
    scale = int(row["price_scale"])
    prices = {k: tiingo.us_price(Decimal(int(row[k])).scaleb(-scale)) for k in PRICES}
    if any(v is None for v in prices.values()):
        return None
    return bars_row(
        instrument_id=str(row["instrument_id"]),
        market=MARKET,
        ts_ns=int(row["ts_ns"]),
        prices=prices,
        volume=int(row["volume"]),
        turnover=None if row["turnover"] is None else int(row["turnover"]),
        pit_available_at_ns=max(at_ns, int(row["pit_available_at_ns"]) + 1),
        quality=str(row["quality"]),
        source_id=tiingo.PROVIDER_ID,
    )


def rounded(row: dict, at_ns: int) -> dict:
    """``--round-row`` 정정 행 — 네 가격을 4자리 half-even 반올림, 품질 DEGRADED(값이 원천과 반올림 폭만큼 다르다)."""
    scale = int(row["price_scale"])
    q4 = Decimal(1).scaleb(-tiingo.US_PRICE_DECIMALS)
    prices = {
        k: Decimal(int(row[k])).scaleb(-scale).quantize(q4, rounding=ROUND_HALF_EVEN) for k in PRICES
    }
    return bars_row(
        instrument_id=str(row["instrument_id"]),
        market=MARKET,
        ts_ns=int(row["ts_ns"]),
        prices=prices,
        volume=int(row["volume"]),
        turnover=None if row["turnover"] is None else int(row["turnover"]),
        pit_available_at_ns=max(at_ns, int(row["pit_available_at_ns"]) + 1),
        quality="DEGRADED",
        source_id=tiingo.PROVIDER_ID,
    )


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--commit", action="store_true", help="대조가 통과한 파티션을 커밋한다(기본 dry-run)")
    parser.add_argument("--from-month", default="2010-01")
    parser.add_argument(
        "--round-row",
        action="append",
        default=[],
        help='되돌릴 수 없는 행 중 4자리 반올림으로 적을 행 "<종목> <YYYY-MM-DD>"(대조한 것만, DEGRADED)',
    )
    args = parser.parse_args(argv)
    round_rows = {tuple(item.split()) for item in args.round_row}
    if any(len(key) != 2 for key in round_rows):
        parser.error('--round-row 는 "<종목> <YYYY-MM-DD>"')
    rounded_rows: list[str] = []
    root = Path(args.lake_root)
    at = now_ns()
    per_ticker_year: Counter[tuple[str, int]] = Counter()
    refused: list[str] = []
    partitions: list[dict] = []
    exit_code = 0
    for month in months(args.from_month):
        read = stockcore.lake_read_bars(str(root), MARKET, TIMEFRAME, month)
        if read["quarantined"]:
            print(f"{month}: 격리된 파일 — 건너뜀이 아니라 실패", file=sys.stderr)
            return 3
        fixes = []
        for row in latest(read["rows"]).values():
            if int(row["price_scale"]) <= tiingo.US_PRICE_DECIMALS:
                continue
            fix = restated(row, at)
            day = datetime.fromtimestamp(int(row["ts_ns"]) / 1e9, NY).date()
            if fix is None and (str(row["instrument_id"]), day.isoformat()) in round_rows:
                fix = rounded(row, at)
                original = " ".join(
                    str(Decimal(int(row[k])).scaleb(-int(row["price_scale"]))) for k in PRICES
                )
                rounded_rows.append(f"{row['instrument_id']} {day}:{original}")
            if fix is None:
                refused.append(f"{row['instrument_id']} {day}")
                continue
            fixes.append(fix)
            per_ticker_year[(str(row["instrument_id"]), day.year)] += 1
        if not fixes:
            continue
        fixes.sort(key=lambda r: (r["instrument_id"], r["ts_ns"]))
        digest = hashlib.sha256(json.dumps(fixes, sort_keys=True, default=str).encode()).hexdigest()[:16]
        lineage = [
            f"restate:{tiingo.PROVIDER_ID}:{tiingo.FLOAT32_ENCODING}:{digest}",
            f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}",
        ]
        month_days = {
            f"{r['instrument_id']} {datetime.fromtimestamp(r['ts_ns'] / 1e9, NY).date()}" for r in fixes
        }
        lineage += [
            f"restate:{tiingo.PROVIDER_ID}:round_4dp:{entry}"
            for entry in rounded_rows
            if entry.split(":", 1)[0] in month_days
        ]
        current = read["generation"]
        day_iso = datetime.fromtimestamp(fixes[0]["ts_ns"] / 1e9, NY).date().isoformat()
        # Planned in Rust without the partition crossing back (ingest_bars.commit_snapshot, write=False).
        snap = ingest_bars.commit_snapshot(
            root, MARKET, TIMEFRAME, day_iso, fixes, lineage, current, id_scheme=ingest_bars.ID_SCHEME_RAW,
            writer_id=WRITER_ID, write=False,
        )  # fmt: skip
        # 대조: 스냅샷 = 커밋된 행 그대로 + 이번 정정 행 — 파티션 행 수가 정확히 정정 수만큼 늘고(빠진 행 0), 새 행이 모두
        # 정정(revision ≥ 1, 계획의 revised)이며 정정 행은 모두 tiingo 원천이어야 한다. 하나라도 어긋나면 실패.
        ok = (
            snap.partition_rows == len(read["rows"]) + len(fixes)
            and snap.added_rows == len(fixes)
            and len(snap.revised) == len(fixes)
            and all(r["source_id"] == tiingo.PROVIDER_ID for r in fixes)
        )
        partitions.append(
            {"month": month[:7], "generation": current, "restated": len(fixes),
             "new_rows": snap.added_rows, "removed_rows": len(read["rows"]) + snap.added_rows - snap.partition_rows,
             "untouched_others": ok}
        )  # fmt: skip
        if not ok:
            exit_code = 3
            continue
        if args.commit:
            done = ingest_bars.commit_snapshot(
                root, MARKET, TIMEFRAME, day_iso, fixes, lineage, current, id_scheme=ingest_bars.ID_SCHEME_RAW,
                writer_id=WRITER_ID,
            )  # fmt: skip
            if done.commit is None:
                exit_code = 3
                continue
            partitions[-1]["committed_generation"] = done.commit["generation"]
    by_ticker = Counter()
    by_year = Counter()
    for (ticker, year), n in per_ticker_year.items():
        by_ticker[ticker] += n
        by_year[year] += n
    print(json.dumps({
        "mode": "commit" if args.commit else "dry-run",
        "restated": sum(per_ticker_year.values()),
        "by_ticker": dict(sorted(by_ticker.items())),
        "by_year": dict(sorted(by_year.items())),
        "refused_not_decodable": len(refused),
        "rounded_4dp": rounded_rows,
        "partitions": partitions,
        "all_partitions_touch_only_their_restated_rows": all(p["untouched_others"] for p in partitions),
    }, ensure_ascii=False, indent=1))  # fmt: skip
    return exit_code


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
