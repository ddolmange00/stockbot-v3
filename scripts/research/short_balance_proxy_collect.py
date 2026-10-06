"""공매도 잔고 대용 지표 수집 — KIS 대차잔고·공매도 체결 이력 (연구용 1회성, read-only 시세 TR).

판정 기준과 표본 설계는 ``docs/research/2026-10-06-short-balance-proxy/README.md`` 가 소유한다.
이 스크립트는 그 §5 표본(시장 x 실제 비중 5분위, 칸당 N종목)을 정답 원장에서 뽑고, 종목마다
``fetch_loan_balances``(대차)·``fetch_short_sale_rows``(공매도 체결)를 기간 전체가 덮일 때까지
뒤에서부터 끊어 부른다(TR 이 1콜 행 수를 자르므로). 계좌 없는 시세 클라이언트만 쓴다.

출력: ``<out-dir>/kis_proxy_rows.csv.gz``(long 형식 1파일) + ``coverage.json``(종목·TR 별 받은 범위).
KIS 키가 필요하므로 ``C:\\stock\\bin\\py-module.cmd`` 로 실행한다(키 파일은 job 이 직접 읽는다).
"""
from __future__ import annotations

import argparse
import csv
import gzip
import json
import random
import re
import sys
import time
from collections.abc import Callable, Sequence
from dataclasses import asdict
from datetime import date, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.kr.sources.kis_research_axes import fetch_loan_balances, fetch_short_sale_rows

LEDGER_DIR = Path("data/state/krx_supply_short/short_balance")
_DIGITS6 = re.compile(r"^\d{6}$")
_FIELDS = (
    "source", "symbol", "date",
    # 대차(loan)
    "new_qty", "redeem_qty", "balance_qty", "balance_change_qty", "balance_value",
    # 공매도 체결(short_sale)
    "short_qty", "short_volume_ratio_pct", "accum_short_qty", "volume",
    "close",
)


def pick_sample(ledger_file: Path, per_cell: int, seed: int) -> list[dict[str, Any]]:
    """원장 1일치에서 시장 x 실제 비중(>0) 5분위 칸마다 ``per_cell`` 종목(6자리 숫자 코드만)."""
    bars = json.loads(ledger_file.read_text(encoding="utf-8"))["bars"]
    by_market: dict[str, list[tuple[str, float]]] = {}
    for symbol, rows in bars.items():
        if not _DIGITS6.match(symbol) or not rows:
            continue
        row = rows[-1]
        if not float(row["short_ratio_pct"]) > 0:
            continue  # 0 = 보고 대상 보유자 없음(실제 0 아님) → 상대변화가 정의되지 않아 표본에서 뺀다
        by_market.setdefault(row["market"], []).append((symbol, float(row["short_ratio_pct"])))
    rng = random.Random(seed)
    picked: list[dict[str, Any]] = []
    for market in sorted(by_market):
        ranked = sorted(by_market[market], key=lambda item: (item[1], item[0]))
        n = len(ranked)
        for q in range(5):
            cell = ranked[q * n // 5 : (q + 1) * n // 5]
            for symbol, ratio in rng.sample(cell, min(per_cell, len(cell))):
                picked.append({"symbol": symbol, "market": market, "quintile": q + 1, "ratio_pct": ratio})
    return picked


def all_nonzero(ledger_dir: Path, exclude: set[str]) -> list[dict[str, Any]]:
    """원장 전 기간에서 하루라도 실제 비중이 0보다 컸던 6자리 종목(``exclude`` 제외) — README §9."""
    seen: dict[str, str] = {}
    for path in sorted(ledger_dir.glob("KR_short_balance_*.json")):
        for symbol, rows in json.loads(path.read_text(encoding="utf-8"))["bars"].items():
            if _DIGITS6.match(symbol) and rows and float(rows[-1]["short_ratio_pct"]) > 0:
                seen[symbol] = rows[-1]["market"]
    return [{"symbol": s, "market": m, "quintile": None, "ratio_pct": None}
            for s, m in sorted(seen.items()) if s not in exclude]


def _ymd(d: date) -> str:
    return d.strftime("%Y%m%d")


def collect_back(
    fetch: Callable[[str, str], Sequence[Any]], start: str, end: str, max_calls: int = 12
) -> tuple[list[Any], int]:
    """``[start, end]`` 을 뒤에서부터 덮는다. 응답 최古일 앞을 다음 창 끝으로 삼고, 더 못 나가면 멈춘다."""
    rows: dict[str, Any] = {}
    cur_end = end
    calls = 0
    while calls < max_calls:
        got = fetch(start, cur_end)
        calls += 1
        fresh = [r for r in got if r.date not in rows]
        for r in got:
            rows.setdefault(r.date, r)
        if not fresh:
            break
        earliest = min(r.date for r in got).replace("-", "")
        if earliest <= start:
            break
        prev = date(int(earliest[:4]), int(earliest[4:6]), int(earliest[6:8])) - timedelta(days=1)
        if _ymd(prev) < start:
            break
        cur_end = _ymd(prev)
    return [rows[k] for k in sorted(rows)], calls


def _row_dict(source: str, symbol: str, row: Any) -> dict[str, Any]:
    out = {k: None for k in _FIELDS}
    out.update({k: v for k, v in asdict(row).items() if k in out})
    out["source"] = source
    out["symbol"] = symbol
    out["date"] = row.date.replace("-", "")
    return out


def run(client: Any, sample: list[dict[str, Any]], start: str, end: str, out_dir: Path,
        min_interval_sec: float) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)
    rows_path = out_dir / "kis_proxy_rows.csv.gz"
    tmp = rows_path.with_suffix(".tmp")
    coverage: list[dict[str, Any]] = []
    last_call = [0.0]

    def paced(fn: Callable[..., Sequence[Any]], symbol: str) -> Callable[[str, str], Sequence[Any]]:
        def call(s: str, e: str) -> Sequence[Any]:
            wait = min_interval_sec - (time.monotonic() - last_call[0])
            if wait > 0:
                time.sleep(wait)
            last_call[0] = time.monotonic()
            return fn(client, symbol, s, e)
        return call

    total_calls = 0
    with gzip.open(tmp, "wt", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=_FIELDS)
        writer.writeheader()
        for i, item in enumerate(sample, 1):
            symbol = item["symbol"]
            entry = dict(item)
            for source, fn in (("loan", fetch_loan_balances), ("short_sale", fetch_short_sale_rows)):
                try:
                    got, calls = collect_back(paced(fn, symbol), start, end)
                    error = None
                except Exception as exc:  # 종목 단위 실패는 기록하고 다음으로(사유 보존)
                    got, calls, error = [], 0, f"{type(exc).__name__}: {exc}"
                total_calls += calls
                for row in got:
                    writer.writerow(_row_dict(source, symbol, row))
                entry[source] = {
                    "rows": len(got), "calls": calls, "error": error,
                    "first": got[0].date if got else None, "last": got[-1].date if got else None,
                }
            coverage.append(entry)
            if i % 25 == 0:
                print(f"[{i}/{len(sample)}] calls={total_calls}", flush=True)
    tmp.replace(rows_path)
    summary = {"start": start, "end": end, "symbols": len(sample), "calls": total_calls, "coverage": coverage}
    (out_dir / "coverage.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1), encoding="utf-8")
    return summary


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--env-file", required=True)
    parser.add_argument("--ledger-day", default="20260902", help="표본을 뽑을 원장 날짜")
    parser.add_argument("--per-cell", type=int, default=30)
    parser.add_argument("--seed", type=int, default=20261006)
    parser.add_argument("--start", default="20250825")
    parser.add_argument("--end", default="20260904")
    parser.add_argument("--out-dir", default="data/research/short-balance-proxy-2026-10-06")
    parser.add_argument("--min-interval-sec", type=float, default=0.2, help="콜 간 최소 간격(러너와 앱키 공유)")
    parser.add_argument("--dry-run", action="store_true", help="표본만 출력하고 KIS 를 부르지 않는다")
    parser.add_argument("--all-nonzero", action="store_true", help="README §9 전 종목(비중>0 이력) 모드")
    parser.add_argument("--exclude-coverage", help="이미 받은 coverage.json — 그 종목은 뺀다")
    args = parser.parse_args(argv)

    if args.all_nonzero:
        exclude: set[str] = set()
        if args.exclude_coverage:
            cov = json.loads(Path(args.exclude_coverage).read_text(encoding="utf-8"))
            exclude = {c["symbol"] for c in cov["coverage"]}
        sample = all_nonzero(LEDGER_DIR, exclude)
    else:
        sample = pick_sample(LEDGER_DIR / f"KR_short_balance_{args.ledger_day}.json", args.per_cell, args.seed)
    print(f"sample={len(sample)} symbols", flush=True)
    if args.dry_run:
        print(json.dumps(sample[:5], ensure_ascii=False))
        return 0

    # 현행 계좌 없는 시세 클라이언트(데이터 job 과 같은 경로 · 레거시 TraderEnvGuard 는 은퇴).
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ops" / "data_jobs"))
    import _refdata as rd

    client = rd.QueryAdapter(rd.build_quote_client(rd.quote_environ(args.env_file, print), Path("data")))
    summary = run(client, sample, args.start, args.end, Path(args.out_dir), args.min_interval_sec)
    bad = [c["symbol"] for c in summary["coverage"] if c["loan"]["error"] or c["short_sale"]["error"]]
    print(f"done calls={summary['calls']} errors={len(bad)} {bad[:10]}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
