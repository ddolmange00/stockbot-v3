#!/usr/bin/env python3
"""국장 일별 시가총액 소급 채움(한 번 돌리는 작업) — KRX Open API 일별 보드의 과거 날을 분석 lake
``instrument_reference`` (원천 ``krx_openapi_daily``)에 넣는다.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\krx_cap_backfill.py --data-root data \\
        --env-file env\\trade.env --from 2025-06-02 --to 2026-10-08 [--pause-seconds 1.0] [--max-fetch-days N] \\
        [--ingest-bin C:\\stock\\bin\\stock-analysis.exe] [--no-ingest] [--dry-run]

왜(4f 2026-10-08, plan/UI.md §21.3 C): 흐름 지도의 섹터·분야 지수는 지금 시총을 지난 날에도 가중치로 써서(FIXED_ASOF_CAP)
표시 전용이다. 매일 작업(`analysis_universe.py`)은 그날 보드만 쌓으므로 lake 의 KRX 시총은 2026-09-22 부터다. 이 작업이
그 앞(약 16개월)을 채우면 국장 회전이 그날그날의 시총(PIT_CAP)으로 가중된다.

하는 일 — 매일 작업과 같은 쓰기 경로:

1. KRX 달력(`exchange_calendars` XKRX)에서 ``[--from, --to]`` 의 마감 + ``--settle-minutes`` 가 지난 거래일을 고른다.
2. 스테이징(``state/analysis_universe/KR.sqlite``)의 ``krx_daily`` 에 이미 있는 날은 건너뛴다(이어 하기 — 다시 돌리면
   남은 날만 부른다). 남은 날마다 유가·코스닥 보드 둘(``sto/stk_bydd_trd`` · ``sto/ksq_bydd_trd``, ``basDd`` = 그날 —
   호출 둘)을 받아 매일 작업과 같은 함수(``analysis_universe.store_krx_board``)로 넣는다. 받은 시각 = 그날 보드의
   ``fetched_at_ns``(두 호출 중 늦은 것) — lake 의 ``available_at`` 은 이 소급 수집 시각이다(값은 그 보드 날의 것).
   달력이 거래일이라 했는데 두 보드가 다 0행이면 넣지 않고 로그에 남긴다(종료코드 4).
3. 범위 안 모든 날의 ``krx_daily`` 를 매일 작업과 같은 함수(``analysis_universe.krx_reference_rows``)로 참조 행으로 만들어
   스테이징 참조 행을 그것으로 교체하고, ``stock-analysis ingest --market KR`` 로 lake 에 적재한다(계산은 하지 않는다 —
   다음 매일 작업이 스테이징을 다시 만들고 계산한다). 적재는 키(종목·as-of·원천)·값 비교라 다시 돌려도 새 세대가 없다.

잠금 = 매일 작업과 같은 ``analysis_universe-KR`` — 둘이 같은 스테이징을 겹쳐 쓰지 않는다(겹치면 이 실행이 건너뛴다).
자격 = ``--env-file`` 에서 ``KRX_OPENAPI_KEY`` 이름 하나만(매매 이름은 읽지 않는다). 값은 로그 어디에도 없다.
판단 권한 0 · 주문·계좌 0. 예약 작업을 등록하지 않는다(한 번 돌리는 작업).

종료코드: 0 = 범위의 모든 거래일이 스테이징에 있고 적재했다 · 2 = 원천 실패(받은 날까지 적재하고 멈춤 — 다시 돌리면 이어
한다) · 3 = 적재 실패 · 4 = 일부 날이 남았다(``--max-fetch-days`` 상한, 또는 거래일인데 0행) · 1 = 사용법·달력·자격.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import time
from collections.abc import Callable, Sequence
from datetime import date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))
import analysis_universe as au  # noqa: E402  (같은 폴더 — 매일 작업의 쓰기 함수를 그대로 쓴다)
from _common import EXIT_OK, EXIT_PROVIDER, EXIT_USAGE, JobLog, producer_settings, redact, run_job  # noqa: E402

JOB = "krx_cap_backfill"
LOCK = "analysis_universe-KR"
MARKET = "KR"
EXIT_LAKE = 3
EXIT_PARTIAL = 4
KEY_NAME = "KRX_OPENAPI_KEY"
#: KRX Open API 일별매매의 첫 날(공식 서비스 목록 "'10년01월04일 데이터부터 제공").
KRX_HISTORY_START = date(2010, 1, 4)
#: 한 날 호출 실패 때 다시 부르는 횟수(쉼을 늘리며).
RETRIES = 2
_KST = ZoneInfo("Asia/Seoul")

Sessions = Callable[[str, date, date], list[tuple[date, int]]]


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description="KRX 일별 시총 소급 채움 → 분석 lake instrument_reference")
    p.add_argument("--data-root", default="data")
    p.add_argument("--env-file", required=True, help=f"{KEY_NAME} 이름 하나만 읽는다")
    p.add_argument("--from", dest="start", required=True, help="YYYY-MM-DD")
    p.add_argument("--to", dest="end", default=None, help="YYYY-MM-DD(기본 = 오늘)")
    p.add_argument("--settle-minutes", type=int, default=30, help="마감 뒤 이만큼 지난 날만(기본 30)")
    p.add_argument("--pause-seconds", type=float, default=1.0, help="날 사이 쉼(요청 속도 제한)")
    p.add_argument("--max-fetch-days", type=int, default=0, help="이번 실행이 부르는 날 수 상한(0 = 없음)")
    p.add_argument("--ingest-bin", default=au.DEFAULT_COMPUTE_BIN, help="stock-analysis 실행 파일")
    p.add_argument("--no-ingest", action="store_true", help="스테이징까지만(적재하지 않는다)")
    p.add_argument("--dry-run", action="store_true", help="부를 날만 세고 부르지 않는다")
    return p


def pick_days(now_ns: int, start: date, end: date, settle_ns: int, sessions: Sessions) -> list[date]:
    """``[start, end]`` 의 마감 + 여유가 지난 거래일(오름차순)."""
    if start < KRX_HISTORY_START:
        raise ValueError(f"--from {start} 은 KRX 일별매매의 첫 날 {KRX_HISTORY_START} 보다 앞이다")
    if end < start:
        raise ValueError(f"--to {end} 가 --from {start} 보다 앞이다")
    days = [day for day, close_ns in sessions(MARKET, start, end) if close_ns + settle_ns <= now_ns]
    if not days:
        raise ValueError(f"{start}~{end} 에 마감된 거래일이 없다")
    return days


def fetch_day(client: Any, api_key: str, day: date, now_ns: Callable[[], int]) -> tuple[list[dict[str, Any]], int]:
    """그날 유가·코스닥 보드(호출 둘) — (행, 늦은 쪽 받은 시각). 실패는 ``ProviderError``."""
    from stockbot_io.providers.kr.krx_daily import ENDPOINTS, fetch_block

    rows: list[dict[str, Any]] = []
    fetched = 0
    for endpoint in ENDPOINTS:
        payload = fetch_block(client, api_key, endpoint, {"basDd": day.strftime("%Y%m%d")}, timeout_s=30.0, now_ns=now_ns)
        rows.extend(dict(r) for r in payload.body.get("OutBlock_1") or [])
        fetched = max(fetched, payload.fetched_at_ns)
    return rows, fetched


def run_ingest(binary: str, data_root: Path, log: Callable[[str], None]) -> int:
    """``stock-analysis ingest --market KR`` — 스테이징 참조 행을 lake 에 적재(계산 없음)."""
    if not Path(binary).is_file():
        log(f"적재기 없음: {binary} — 스테이징까지만(다음 매일 작업이 적재한다)")
        return EXIT_LAKE
    proc = subprocess.run(
        [binary, "ingest", "--market", MARKET, "--data-root", str(data_root)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
    )
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    log(f"stock-analysis ingest exit={proc.returncode}")
    return EXIT_OK if proc.returncode == 0 else EXIT_LAKE


def main(
    argv: Sequence[str] | None = None,
    *,
    client: Any = None,
    now_ns: Callable[[], int] = time.time_ns,
    sessions: Sessions | None = None,
    sleep: Callable[[float], None] = time.sleep,
    ingest: Callable[[str, Path, Callable[[str], None]], int] = run_ingest,
) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    try:
        start = date.fromisoformat(args.start)
        end = date.fromisoformat(args.end) if args.end else datetime.fromtimestamp(now_ns() / 1e9, _KST).date()
    except ValueError as exc:
        print(f"[{JOB}] 날짜 형식: {exc}", file=sys.stderr)
        return EXIT_USAGE
    settings, missing = producer_settings(args.env_file)
    api_key = (settings.get(KEY_NAME) or "").strip() if not missing else ""
    if not api_key:
        print(f"[{JOB}] {KEY_NAME} 없음 — {missing or args.env_file}", file=sys.stderr)
        return EXIT_USAGE
    if sessions is None:
        from stockbot_io.normalize.sessions import exchange_sessions

        sessions = exchange_sessions

    def body(log: JobLog) -> int:
        from stockbot.analysis import universe_inputs as ui

        try:
            days = pick_days(now_ns(), start, end, args.settle_minutes * 60 * 1_000_000_000, sessions)
        except ValueError as exc:
            log(f"달력: {exc}")
            return EXIT_USAGE
        conn = ui.open_staging(data_root / "state" / "analysis_universe" / f"{MARKET}.sqlite")
        try:
            have = {r[0] for r in conn.execute("SELECT DISTINCT bas_dd FROM krx_daily")}
            todo = [d for d in days if d.strftime("%Y%m%d") not in have]
            if args.max_fetch_days > 0:
                todo = todo[: args.max_fetch_days]
            log(f"범위 {days[0]}~{days[-1]} 거래일 {len(days)} · 이미 있음 {len(days) - len([d for d in days if d.strftime('%Y%m%d') not in have])}"
                f" · 이번에 부를 날 {len(todo)}(호출 {len(todo) * 2})")
            if args.dry_run:
                return EXIT_OK
            http = client
            owned = None
            if http is None:
                import httpx

                owned = http = httpx.Client(timeout=60.0)
            from stockbot_io.providers.base import ProviderError

            failed: date | None = None
            empty: list[date] = []
            try:
                for i, day in enumerate(todo):
                    for attempt in range(RETRIES + 1):
                        try:
                            rows, fetched = fetch_day(http, api_key, day, now_ns)
                            break
                        except ProviderError as exc:
                            log(f"{day} 실패({attempt + 1}/{RETRIES + 1}) — {redact(str(exc))}")
                            if attempt == RETRIES:
                                failed = day
                            else:
                                sleep(max(1.0, args.pause_seconds) * (attempt + 1))
                    if failed is not None:
                        break
                    if not rows:
                        empty.append(day)
                        log(f"{day}: 달력은 거래일인데 두 보드가 0행 — 넣지 않음")
                    else:
                        stored = au.store_krx_board(conn, day.strftime("%Y%m%d"), rows, fetched)
                        log(f"{day}: {stored}행")
                    if i + 1 < len(todo):
                        sleep(args.pause_seconds)
            finally:
                if owned is not None:
                    owned.close()
            in_range = [d.strftime("%Y%m%d") for d in days]
            have = {r[0] for r in conn.execute("SELECT DISTINCT bas_dd FROM krx_daily")}
            staged_days = [d for d in in_range if d in have]
            references = au.krx_reference_rows(conn, staged_days, time.time_ns())
            ui.replace_reference_rows(conn, MARKET, references)
            missing_days = [d for d in in_range if d not in have]
            log(f"스테이징 참조 행 {len(references)}(날 {len(staged_days)}) · 범위 안 남은 날 {len(missing_days)}"
                + (f"({missing_days[0]}..)" if missing_days else ""))
        finally:
            conn.close()
        if not args.no_ingest:
            code = ingest(args.ingest_bin, data_root, log)
            if code != EXIT_OK:
                return code
        if failed is not None:
            return EXIT_PROVIDER
        return EXIT_PARTIAL if missing_days or empty else EXIT_OK

    return run_job(JOB, data_root / "state", body, lock_name=LOCK)


if __name__ == "__main__":
    raise SystemExit(main())
