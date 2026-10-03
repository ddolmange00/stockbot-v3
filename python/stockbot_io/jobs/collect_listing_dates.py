"""One-shot KR listing-date collection → ``symbol_listing_dates.v1`` (input of
``stock-migrate symbols listing-dates``; `plan/DAT.md` DAT-24).

    KRX_OPENAPI_KEY=… python -m stockbot_io.jobs.collect_listing_dates --provider krx \\
        --out data/state/symbol_master/listing_dates.KR.krx.json [--bas-dd YYYYMMDD]
    KIS_QUOTE_…=… python -m stockbot_io.jobs.collect_listing_dates --provider kis \\
        --universe data/state/kis_sector_master.json --token-cache-dir data/state \\
        --out data/state/symbol_master/listing_dates.KR.kis.json [--symbols 005930,000660] [--max-calls N]

The document is written atomically (one file per run, replaced whole). Nothing is written to the
lake and no symbol-master id is touched: the operator reviews the document with
``stock-migrate symbols listing-dates`` (dry run by default) and applies it with the owner approval
file. Exit 0 = document written, 1 = usage, 2 = provider failure (no document), 3 = write failure.

``krx`` = two calls (both boards for one base date — default the last weekday before today KST,
walking back up to five weekdays when the base date has no publication). ``kis`` = one
``CTPF1002R`` per symbol of the bootstrap universe (``ST`` rows of ``kis_sector_master.json``, about
2,700 calls at 0.15 s ≈ 7 min), refused inside the KR/US runner windows of the shared quote key
unless ``--allow-market-hours``.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from collections.abc import Callable, Sequence
from datetime import datetime, timedelta, timezone
from pathlib import Path

import httpx

from ..providers.base import CallBudget, ProviderError
from ..providers.kis import KisQuoteClient, QuoteCredentials
from ..providers.kis_observe import runner_window
from ..providers.kr import listing_dates as ld
from ._state_job import read_env_file

EXIT_OK, EXIT_USAGE, EXIT_PROVIDER, EXIT_WRITE = 0, 1, 2, 3
KST = timezone(timedelta(hours=9))
KIS_MIN_INTERVAL_S = 0.15
KRX_LOOKBACK_WEEKDAYS = 5


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--provider", required=True, choices=("krx", "kis"))
    parser.add_argument("--market", default="KR", choices=("KR",))
    parser.add_argument("--out", required=True, help="symbol_listing_dates.v1 문서 경로")
    parser.add_argument("--env-file", help="이 파일에서 provider 에 필요한 이름만 읽는다(py-module.cmd 가 넘김)")
    parser.add_argument("--bas-dd", default=None, help="krx 기준일 YYYYMMDD(기본 = 직전 평일)")
    parser.add_argument("--api-key-env", default="KRX_OPENAPI_KEY")
    parser.add_argument("--universe", default=None, help="kis: kis_sector_master.json")
    parser.add_argument("--symbols", default=None, help="kis: 쉼표 목록(유니버스 대신)")
    parser.add_argument("--token-cache-dir", default=None)
    parser.add_argument("--max-calls", type=int, default=ld.DEFAULT_MAX_CALLS)
    parser.add_argument("--allow-market-hours", action="store_true")
    return parser


def weekdays_before(now_ns: int, count: int) -> list[str]:
    """``now_ns`` 의 KST 날짜 이전 평일 ``count`` 개(YYYYMMDD, 최근 것부터)."""
    day = datetime.fromtimestamp(now_ns / 1_000_000_000, KST).date()
    out: list[str] = []
    while len(out) < count:
        day -= timedelta(days=1)
        if day.weekday() < 5:
            out.append(day.strftime("%Y%m%d"))
    return out


def write_document(path: Path, document: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    with open(tmp, "w", encoding="utf-8") as handle:
        json.dump(document, handle, ensure_ascii=False, indent=1, sort_keys=True)
        handle.write("\n")
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(tmp, path)


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: dict[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        names = (
            [args.api_key_env]
            if args.provider == "krx"
            else ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"]
        )
        try:
            env.update(read_env_file(Path(args.env_file), names))
        except OSError as exc:
            print(f"[collect_listing_dates] 자격 파일을 읽지 못했다({type(exc).__name__})", file=sys.stderr)
            return EXIT_USAGE
    if args.max_calls < 1:
        print("[collect_listing_dates] --max-calls 는 1 이상", file=sys.stderr)
        return EXIT_USAGE
    owned = client is None
    http = client if client is not None else httpx.Client()
    try:
        try:
            if args.provider == "krx":
                if not args.api_key_env.startswith("KRX_"):
                    print("[collect_listing_dates] --api-key-env 는 KRX_ 이름만", file=sys.stderr)
                    return EXIT_USAGE
                key = env.get(args.api_key_env, "")
                if not key:
                    raise ProviderError(f"{args.api_key_env} 가 비었다")
                dates = (
                    [args.bas_dd]
                    if args.bas_dd
                    else weekdays_before(now_ns(), KRX_LOOKBACK_WEEKDAYS)
                )
                failures: list[str] = []
                result = None
                for bas_dd in dates:
                    try:
                        result = ld.fetch_krx(http, key, bas_dd, now_ns=now_ns)
                        break
                    except ProviderError as exc:
                        failures.append(f"{bas_dd}: {exc}")
                if result is None:
                    raise ProviderError(" · ".join(failures))
                for line in failures:
                    result.skip("-", f"기준일 건너뜀 {line}")
            else:
                if not args.token_cache_dir:
                    print("[collect_listing_dates] kis 는 --token-cache-dir 필요", file=sys.stderr)
                    return EXIT_USAGE
                if args.symbols:
                    symbols = sorted({s.strip() for s in args.symbols.split(",") if s.strip()})
                elif args.universe:
                    universe = json.loads(Path(args.universe).read_text(encoding="utf-8"))
                    symbols = ld.universe_symbols(universe)
                else:
                    print(
                        "[collect_listing_dates] kis 는 --universe 또는 --symbols", file=sys.stderr
                    )
                    return EXIT_USAGE
                window = None if args.allow_market_hours else runner_window(now_ns())
                if window is not None:
                    raise ProviderError(window)
                kis = KisQuoteClient(
                    QuoteCredentials.from_env(env),
                    http,
                    token_cache_dir=Path(args.token_cache_dir),
                    sleep=sleep,
                    min_interval_s=KIS_MIN_INTERVAL_S,
                )
                result = ld.fetch_kis(
                    kis, symbols, budget=CallBudget(args.max_calls), now_ns=now_ns
                )
        except (ProviderError, ValueError, OSError) as exc:
            # 문구 = TR·HTTP·msg_cd·respMsg 뿐(키 없음).
            print(f"[collect_listing_dates] {type(exc).__name__}: {exc}", file=sys.stderr)
            return EXIT_PROVIDER
        document = result.document(args.market)
        try:
            write_document(Path(args.out), document)
        except OSError as exc:
            print(f"[collect_listing_dates] 쓰기 실패: {type(exc).__name__}", file=sys.stderr)
            return EXIT_WRITE
        print(
            f"[collect_listing_dates] {args.provider} rows={len(document['rows'])} "
            f"skipped={len(document['skipped'])} revision={document['source_revision']} "
            f"out={args.out}"
        )
        return EXIT_OK
    finally:
        if owned:
            http.close()


if __name__ == "__main__":
    raise SystemExit(main())
