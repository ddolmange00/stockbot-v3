#!/usr/bin/env python3
"""KR 사업보고서 전체 재무제표 이력 백필(연간 EPS 깊이) — 재개 가능 · 일 호출 상한 원장.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\dart_annual_backfill.py
        [--data-root data] [--env-file env\\trade.env] [--from-year 2019] [--to-year 2025]
        [--daily-cap 15000] [--max-calls N] [--dry-run]

규칙·근거 = :mod:`stockbot.analysis.dart_annual_backfill`. 유니버스 = 직전 ``analysis_universe --market KR`` 의 스테이징
(``state/analysis_universe/KR.sqlite``)이 정한 DART 고유번호(없으면 사용법 오류 — 1단을 먼저 돌린다). 받은 보고서는 분석 lake
``provider_cache``(심층 분석과 같은 키)에 쌓이고, 다음 ``analysis_universe --market KR`` 이 ``fundamental_periods`` 로 옮긴다.

기본 연도 = 제출기한이 지난 최근 사업연도부터 7개년(2026-10 = 2019~2025). ``--dry-run`` = 캐시만 읽어 남은 단위 수를
연도별로 출력(호출 0 · 원장 쓰기 0). 자격 = ``--env-file`` 의 ``DART_API_KEY`` 이름만(값은 로그에 없음).

종료: 0 = 끝까지 또는 상한으로 멈춤(다음 실행이 이어서) · 1 = 사용법/입력 · 2 = OpenDART 020(키 일 한도) 또는 연속 실패로
멈춤 · 5 = fenced.
"""

from __future__ import annotations

import argparse
import json
import logging
import sys
import time
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd
from _common import EXIT_OK, EXIT_PROVIDER, EXIT_USAGE, JobLog, producer_settings, redact, run_job

logging.getLogger("httpx").setLevel(logging.WARNING)  # OpenDART 키가 쿼리스트링에 있다

JOB = "dart_annual_backfill"
_KST = ZoneInfo("Asia/Seoul")
#: OpenDART 호출 사이 최소 간격(초) — `stockbot_io.providers.kr.dart_client.DEFAULT_MIN_INTERVAL_S` 와 같다.
MIN_INTERVAL_S = 0.12


def build_parser() -> argparse.ArgumentParser:
    from stockbot.analysis import dart_annual_backfill as bf

    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--env-file", default=None, help="DART_API_KEY 이름만 읽는다(--dry-run 은 불요)"
    )
    parser.add_argument(
        "--from-year", type=int, default=None, help="가장 이른 사업연도(기본 = --to-year - 6)"
    )
    parser.add_argument(
        "--to-year",
        type=int,
        default=None,
        help="가장 늦은 사업연도(기본 = 제출기한 지난 최근 연도)",
    )
    parser.add_argument(
        "--daily-cap",
        type=int,
        default=bf.DEFAULT_DAILY_CAP,
        help="한국 날짜(KST) 하루 이 백필의 호출 상한(원장)",
    )
    parser.add_argument("--max-calls", type=int, default=None, help="이번 실행의 호출 상한")
    parser.add_argument(
        "--ledger",
        default=None,
        help="기본 <data>/state/analysis_universe/dart_annual_backfill.sqlite",
    )
    parser.add_argument("--retry-no-data-days", type=int, default=bf.DEFAULT_RETRY_NO_DATA_DAYS)
    parser.add_argument("--min-interval", type=float, default=MIN_INTERVAL_S)
    parser.add_argument("--dry-run", action="store_true")
    return parser


class _Dart:
    """OpenDART GET — 호출 전에 원장 예산을 예약하고 간격을 지킨다. 오류 문구에 URL·키를 싣지 않는다."""

    def __init__(self, client: Any, ledger: Any, *, min_interval_s: float) -> None:
        self.client = client
        self.ledger = ledger
        self.min_interval_s = min_interval_s
        self.calls = 0
        self._last: float | None = None

    def get_json(self, url: str, params: dict[str, str]) -> dict[str, Any]:
        from stockbot.analysis.dart_annual_backfill import DailyCapReached, DartLimitReached

        if not self.ledger.reserve():
            raise DailyCapReached("daily cap")
        if self._last is not None:
            wait = self.min_interval_s - (time.monotonic() - self._last)
            if wait > 0:
                time.sleep(wait)
        self._last = time.monotonic()
        self.calls += 1
        try:
            response = self.client.get(url, params=params, timeout=60.0)
        except Exception as exc:  # httpx 예외 문자열에는 키가 든 URL 이 있다 — 형식 이름만
            raise RuntimeError(f"OpenDART 전송 실패({type(exc).__name__})") from None
        if response.status_code != 200:
            raise RuntimeError(f"OpenDART HTTP {response.status_code}")
        try:
            body = response.json()
        except ValueError:
            raise RuntimeError("OpenDART 응답이 JSON 이 아님") from None
        if isinstance(body, dict) and str(body.get("status") or "") == "020":
            raise DartLimitReached("OpenDART status 020")
        return body


def main(argv: list[str] | None = None, *, now: datetime | None = None, client: Any = None) -> int:
    from stockbot.analysis import dart_annual_backfill as bf

    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    to_year = args.to_year or bf.latest_due_year(moment.astimezone(_KST).date())
    from_year = args.from_year or to_year - (bf.DEFAULT_ANNUAL_YEARS - 1)
    if from_year > to_year:
        print(f"[{JOB}] --from-year {from_year} > --to-year {to_year}", file=sys.stderr)
        return EXIT_USAGE
    api_key = ""
    if not args.dry_run:
        settings, missing = producer_settings(args.env_file)
        api_key = (settings.get("DART_API_KEY") or "").strip()
        if not api_key:
            print(
                f"[{JOB}] DART_API_KEY 없음 — {missing or 'env file 에 이름 없음'}", file=sys.stderr
            )
            return EXIT_USAGE

    def body(log: JobLog) -> int:
        from stockbot.analysis import universe_inputs as ui
        from stockbot.markets.kr.sources.dart_company_fundamentals import (
            load_full_financial_report_cached,
        )

        staging = data_root / "state" / "analysis_universe" / "KR.sqlite"
        if not staging.is_file():
            log(f"[{JOB}] KR 스테이징 없음: {staging} — analysis_universe --market KR 을 먼저")
            return EXIT_USAGE
        universe = bf.staging_universe(staging)
        corps = sorted(universe)
        years = list(range(to_year, from_year - 1, -1))
        cache_dir = data_root / "observe" / "dart_analysis_cache"
        started = time.monotonic()
        found = ui.cached_full_reports(
            cache_dir, [(corp, year, bf.ANNUAL_CODE) for corp in corps for year in years]
        )
        cached = {(corp, year): report.receipt_no for (corp, year, _code), report in found.items()}
        separate_first = bf.separate_only(staging, years)
        log(f"[{JOB}] 유니버스 {len(corps)}사 · 사업연도 {from_year}~{to_year} · 캐시에 있음 {len(cached)} · "
            f"별도 먼저 {len(separate_first)} · 캐시 확인 {time.monotonic() - started:.1f}s")  # fmt: skip
        ledger_path = (
            Path(args.ledger) if args.ledger else staging.parent / "dart_annual_backfill.sqlite"
        )
        if args.dry_run and not ledger_path.exists():
            ledger = None
        else:
            ledger = bf.BackfillLedger(ledger_path, daily_cap=args.daily_cap)
        owned = None
        http = client
        if http is None and not args.dry_run:
            import httpx

            owned = http = httpx.Client(timeout=60.0)
        try:
            if ledger is None:  # dry-run without a ledger yet: an in-memory one counts the same way
                ledger = bf.BackfillLedger(Path(":memory:"), daily_cap=args.daily_cap)
            dart = _Dart(http, ledger, min_interval_s=args.min_interval)

            def fetch(corp: str, year: int, fs_div: str) -> str | None:
                report = load_full_financial_report_cached(
                    dart.get_json, api_key, corp, year, bf.ANNUAL_CODE, fs_div,
                    cache_dir / f"financial_{corp}_{year}_{bf.ANNUAL_CODE}_{fs_div}.json",
                )  # fmt: skip
                return report.receipt_no if report is not None else None

            log(f"[{JOB}] 오늘 이 백필 호출 {ledger.used_today()}/{ledger.daily_cap}")
            summary = bf.run_backfill(
                corps=corps, years=years, ledger=ledger, cached=cached, fetch=fetch,
                calls_made=lambda: dart.calls, separate_first=separate_first, max_calls=args.max_calls,
                dry_run=args.dry_run, retry_no_data_days=args.retry_no_data_days,
                log=lambda line: log(f"[{JOB}] {redact(line)}"),
            )  # fmt: skip
            result = summary.as_dict()
            result.update(dry_run=args.dry_run, used_today=ledger.used_today(), daily_cap=ledger.daily_cap,
                          ledger=None if args.dry_run and str(ledger.path) == ":memory:" else str(ledger.path),
                          ledger_units=ledger.counts())  # fmt: skip
            log(f"[{JOB}] " + json.dumps(result, ensure_ascii=False))
        finally:
            if owned is not None:
                owned.close()
            if ledger is not None:
                ledger.close()
        stop = summary.stop or ""
        return EXIT_PROVIDER if ("020" in stop or "연속 실패" in stop) else EXIT_OK

    return run_job(JOB, data_root / "state", body, lock_name=JOB)


if __name__ == "__main__":
    raise SystemExit(main())
