"""One-shot KR listing-history collection → ``kr_listing_history.v1`` (input of
``stock-migrate symbols history --listing-history``; `plan/DAT.md` DAT-17 IN-0086).

    python -m stockbot_io.jobs.collect_kr_listing_history --env-file env/trade.env \\
        --out data/state/symbol_master/kr_listing_history.json [--from 2010-01-04] [--to YYYY-MM-DD] \\
        [--pause-seconds 0.5] [--max-calls 600]

Base dates = the first KRX session of every month in ``[--from, --to]`` (exchange calendar, closed
sessions only); each is two calls (`providers.kr.listing_history`). 2010-01 → 2026-10 = 202 months
≈ 404 calls.

Refresh (``--update``): ``--out`` is read back (``ListingHistory.from_document``) and only the base
dates it does not hold are called — a new month is two calls; a month an earlier run skipped is tried
again. ``--latest`` also samples the last closed session up to ``--to`` (two calls), so a listing of
this month (a new preferred share, read by the issuer links of ``ingest_acc_inputs`` and
``poll_adverse_disclosures``) is seen before the next month start; such dates stay in the document as
ordinary snapshots. Nothing new to call = exit 0, the document untouched. KRX publishes a session's
base info the next morning: the last closed session answering 0 rows is "not published yet" — left
out with a note (not a skip, not a failure; the next run asks again), never read as unlisted. A base date whose call fails (after ``RETRIES`` more tries) is left out of the document's
``snapshots`` and named in ``skipped`` — the Rust side reads only the base dates the document lists,
so a missing month is "not observed", never "not listed". ``CONSECUTIVE_FAIL_LIMIT`` failures in a
row stop the run (credentials, service not subscribed).

Nothing is written to the lake and no id is minted: the document is reviewed with
``stock-migrate symbols history`` (dry run by default) and applied with the owner approval file.
Exit 0 = document written with every base date · 4 = written, some base dates missing · 1 = usage ·
2 = provider failure, no document · 3 = write failure. The key is read by **name** from the env file
(value never logged).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from collections.abc import Callable, Sequence
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

import httpx

from ..normalize.sessions import exchange_sessions
from ..providers.base import ProviderError
from ..providers.kr import listing_history as lh
from ._state_job import read_env_file
from .collect_listing_dates import write_document

EXIT_OK, EXIT_USAGE, EXIT_PROVIDER, EXIT_WRITE, EXIT_PARTIAL = 0, 1, 2, 3, 4
KST = timezone(timedelta(hours=9))
FIRST_BASE = date(2010, 1, 4)
RETRIES = 2
RETRY_S = 2.0
CONSECUTIVE_FAIL_LIMIT = 3
DEFAULT_MAX_CALLS = 600


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--out", required=True, help="kr_listing_history.v1 문서 경로")
    parser.add_argument("--env-file", help="이 파일에서 --api-key-env 이름 하나만 읽는다")
    parser.add_argument("--api-key-env", default="KRX_OPENAPI_KEY")
    parser.add_argument("--from", dest="start", default=FIRST_BASE.isoformat())
    parser.add_argument("--to", dest="end", default=None, help="끝 날짜(기본 = 오늘 KST)")
    parser.add_argument("--pause-seconds", type=float, default=0.5)
    parser.add_argument("--max-calls", type=int, default=DEFAULT_MAX_CALLS)
    parser.add_argument(
        "--update", action="store_true", help="--out 을 읽어 없는 기준일만 부른다(모듈 문서)"
    )
    parser.add_argument(
        "--latest", action="store_true", help="--to 까지 마지막 마감 거래일도 표본으로(모듈 문서)"
    )
    return parser


def month_starts(
    start: date,
    end: date,
    now_ns: int,
    sessions: Callable[[str, date, date], list[tuple[date, int]]] = exchange_sessions,
) -> list[date]:
    """``[start, end]`` 의 달마다 첫 거래일(마감이 지난 것만)."""
    seen: dict[tuple[int, int], date] = {}
    for day, close_ns in sessions("KR", start, end):
        if close_ns <= now_ns:
            seen.setdefault((day.year, day.month), day)
    return [seen[key] for key in sorted(seen)]


def latest_session(
    end: date,
    now_ns: int,
    sessions: Callable[[str, date, date], list[tuple[date, int]]] = exchange_sessions,
) -> date | None:
    """``end`` 까지(2주 안) 마감이 지난 마지막 거래일."""
    window = sessions("KR", end - timedelta(days=14), end)
    closed = [day for day, close_ns in window if close_ns <= now_ns]
    return max(closed) if closed else None


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: dict[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
    sessions: Callable[[str, date, date], list[tuple[date, int]]] = exchange_sessions,
) -> int:
    args = build_parser().parse_args(argv)
    tag = "[collect_kr_listing_history]"
    if not args.api_key_env.startswith("KRX_"):
        print(f"{tag} --api-key-env 는 KRX_ 이름만", file=sys.stderr)
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            env.update(read_env_file(Path(args.env_file), [args.api_key_env]))
        except OSError as exc:
            print(f"{tag} 자격 파일을 읽지 못했다({type(exc).__name__})", file=sys.stderr)
            return EXIT_USAGE
    key = env.get(args.api_key_env, "")
    if not key:
        print(f"{tag} {args.api_key_env} 가 비었다", file=sys.stderr)
        return EXIT_USAGE
    try:
        start = date.fromisoformat(args.start)
        end = (
            date.fromisoformat(args.end)
            if args.end
            else datetime.fromtimestamp(now_ns() / 1e9, KST).date()
        )
    except ValueError as exc:
        print(f"{tag} 날짜가 YYYY-MM-DD 가 아니다: {exc}", file=sys.stderr)
        return EXIT_USAGE
    if start < FIRST_BASE or end < start:
        print(f"{tag} 범위는 {FIRST_BASE} 이후, --from ≤ --to", file=sys.stderr)
        return EXIT_USAGE
    history = lh.ListingHistory()
    if args.update:
        try:
            history = lh.ListingHistory.from_document(
                json.loads(Path(args.out).read_text(encoding="utf-8"))
            )
        except (OSError, ValueError) as exc:
            print(f"{tag} --update: {args.out} 를 읽지 못했다 — {exc}", file=sys.stderr)
            return EXIT_USAGE
    try:
        bases = month_starts(start, end, now_ns(), sessions)
        newest = latest_session(end, now_ns(), sessions)
        last = newest if args.latest else None
    except (ValueError, KeyError) as exc:
        print(f"{tag} 달력: {type(exc).__name__}: {exc}", file=sys.stderr)
        return EXIT_USAGE
    if last is not None and last not in bases:
        bases.append(last)
    held = set(history.snapshots)
    bases = [base for base in bases if base not in held]
    if args.update:
        if not bases:
            print(f"{tag} 새 기준일 없음 — 문서 그대로 out={args.out}")
            return EXIT_OK
        retried = {f"snapshot:{base}" for base in bases}
        history.skipped = [s for s in history.skipped if s["key"] not in retried]
    if 2 * len(bases) > args.max_calls:
        print(
            f"{tag} 기준일 {len(bases)} × 2 호출 > --max-calls {args.max_calls} — 범위를 줄이거나 상한을 올린다",
            file=sys.stderr,
        )
        return EXIT_USAGE

    failed: list[str] = []
    unpublished: list[str] = []
    consecutive = 0
    calls = 0
    owned = client is None
    http = client if client is not None else httpx.Client()
    try:
        for index, base in enumerate(bases):
            if index:
                sleep(args.pause_seconds)
            attempt = 0
            while True:
                calls += 2
                try:
                    lh.fetch_snapshot(history, http, key, base, now_ns=now_ns)
                    consecutive = 0
                    break
                except ProviderError as exc:
                    if isinstance(exc, lh.EmptyBoard) and base == newest:
                        unpublished.append(f"{base}: {exc}")
                        print(f"{tag} 최근 마감일 {base} 아직 미발행 — 이번엔 뺌({exc})")
                        break
                    attempt += 1
                    if attempt <= RETRIES:
                        sleep(RETRY_S * attempt)
                        continue
                    consecutive += 1
                    failed.append(f"{base}: {exc}")
                    history.skip(f"snapshot:{base}", f"기준일 표본 실패 — {exc}")
                    break
            if consecutive >= CONSECUTIVE_FAIL_LIMIT:
                print(
                    f"{tag} {consecutive}개 기준일 연속 실패 — 멈춤: {failed[-1]}", file=sys.stderr
                )
                break
        if len(history.snapshots) == len(held):
            if not failed:  # only the unpublished newest session was asked
                print(f"{tag} 새 표본 없음(최근 마감일 미발행) — 문서 그대로 out={args.out}")
                return EXIT_OK
            print(f"{tag} 표본 0 — 문서 없음 ({'; '.join(failed[:3])})", file=sys.stderr)
            return EXIT_PROVIDER
        try:
            history.check()
        except ProviderError as exc:
            print(f"{tag} {exc}", file=sys.stderr)
            return EXIT_PROVIDER
        document = history.document()
        try:
            write_document(Path(args.out), document)
        except OSError as exc:
            print(f"{tag} 쓰기 실패: {type(exc).__name__}", file=sys.stderr)
            return EXIT_WRITE
        print(
            f"{tag} snapshots={len(document['snapshots'])} "
            f"new={len(history.snapshots) - len(held)}/{len(bases)} "
            f"observations={len(document['observations'])} skipped={len(document['skipped'])} "
            f"calls~{calls} revision={document['source_revision']} out={args.out}"
        )
        return EXIT_PARTIAL if failed else EXIT_OK
    finally:
        if owned:
            http.close()


if __name__ == "__main__":
    raise SystemExit(main())
