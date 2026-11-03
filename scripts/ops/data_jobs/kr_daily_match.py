#!/usr/bin/env python3
"""국장 일봉 일치 검증(DESK-1101-RUN P1-6(a)) — 장 마감 뒤 저녁의 KIS KRX 단독 일봉을 받아 두고, 다음 날 아침 lake 에
들어온 KRX 공식 일봉과 맞춘다.

    data-job.cmd kr_daily_match --env-file env\\trade.env [--session YYYY-MM-DD] [--lookback-days 14]
        [--max-symbols N] [--not-before 18:10] [--analysis-bin C:\\stock\\bin\\stock-analysis.exe]

1. 종목 = 실행 세션 전, lake 에 커밋된 가장 새 KRX 공식 일봉 세션(`bars` KR D1, ``krx_openapi``)의 종목 전부
   (``stockcore.bars_day_refs`` — 달 파티션을 Python 으로 펼치지 않는다).
2. 종목마다 KIS ``FHKST03010100`` 한 번(``FID_COND_MRKT_DIV_CODE=J`` = KRX 단독, 원주가 ``FID_ORG_ADJ_PRC=1``,
   날짜 = 세션 − ``--lookback-days`` .. 세션): 답의 날마다 한 행(``fetched_at_ns`` · ``state`` = ``OK`` ·
   ``FAILED: …``). 세션 당일 행이 없는 종목은 ``NO_ROW`` 한 행. 어느 종목에도 세션 당일 행이 없으면(휴장)
   그날 행은 쓰지 않는다(``NO_SESSION`` 로그 — 휴장일이 일치 연속을 끊지 않게). →
   ``<data-root>/state/kr_daily_match/KIS-<세션>.parquet``(같은 폴더 임시 파일 → 이름 바꾸기).
3. ``stock-analysis kr-daily-match --data-root <data-root> --mode commit`` → ``report.json`` 과 세션마다 한 줄
   (판정 = 그 세션 저녁에 읽은 KIS 값 기준 — ``stock_analysis::kr_daily_match`` 모듈 문서). 5세션 연속 MATCH = 국장
   본 선정을 전날 저녁으로 옮길 근거. 이 작업은 일정을 옮기지 않는다(리드·정민님 결정).

``--not-before``(기본 18:10 KST): 세션 당일 실행이 그 시각 전이면 KIS 를 부르지 않는다 — 시간외 단일가(16:00–18:00)가
끝나기 전 값은 저녁 판정 값이 아니다. 계좌 없는 시세 키(``KIS_QUOTE_*``)만 읽는다. 매매 권한·lake 쓰기 없음.

종료: 0 끝(대조 판정과 무관) · 1 사용법(시세 키 없음) · 2 모든 종목 KIS 실패 또는 대조가 읽지 못함 · 3 일부 종목
실패(파일은 씀) · 4 파일을 쓰지 못함. 마지막 로그 줄 = ``exit=<코드>``.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd  # noqa: E402

JOB = "kr_daily_match"
KST = ZoneInfo("Asia/Seoul")
DAILY_CHART = ("/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice", "FHKST03010100")
#: KRX 단독(``J``) — 10-28 실측은 통합 시세(KRX+NXT)라 시간외까지 섞여 어긋났다.
MARKET_DIV = "J"
#: 원주가(이 TR 은 "0:수정주가 1:원주가") — lake KRX 공식 일봉도 원주가다.
RAW_PRICE = "1"
OFFICIAL_SOURCE = "krx_openapi"
DIR = "kr_daily_match"
DEFAULT_ANALYSIS_BIN = r"C:\stock\bin\stock-analysis.exe"
COLUMNS = ("symbol", "session", "fetched_at_ns", "state", "open", "high", "low", "close", "volume", "turnover")
#: 대조(Rust) 한 번의 시간 상한.
CHECK_TIMEOUT_S = 900.0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", default=str(rd.REPO / "env" / "trade.env"))
    parser.add_argument("--session", default=None, help="세션(KST 날짜, 생략 = 오늘)")
    parser.add_argument("--lookback-days", type=int, default=14, help="한 답에 함께 받을 지난 날(달력일)")
    parser.add_argument("--max-symbols", type=int, default=4000)
    parser.add_argument("--not-before", default="18:10", help="세션 당일 실행의 KIS 호출 시작 하한(KST HH:MM)")
    parser.add_argument("--analysis-bin", default=DEFAULT_ANALYSIS_BIN)
    parser.add_argument("--skip-check", action="store_true", help="받기만 하고 대조는 하지 않는다")
    return parser


def universe(canonical: Path, session: date, refs: Callable[..., Mapping[str, Any]] | None = None,
             back_days: int = 10) -> tuple[date | None, list[str]]:
    """세션 전 가장 새 KRX 공식 일봉 세션과 그 종목(코드 순). 없으면 ``(None, [])``."""
    if refs is None:
        import stockcore

        refs = stockcore.bars_day_refs
    for back in range(1, back_days + 1):
        day = session - timedelta(days=back)
        start = datetime(day.year, day.month, day.day, tzinfo=KST)
        end = start + timedelta(days=1)
        found = refs(str(canonical), "KR", "D1", day.isoformat(), [OFFICIAL_SOURCE],
                     int(start.timestamp()) * 1_000_000_000, int(end.timestamp()) * 1_000_000_000)  # fmt: skip
        if found:
            return day, sorted(code for code in found if len(code) == 6 and code.isalnum())
    return None, []


def _int(value: Any) -> int | None:
    text = str(value if value is not None else "").strip().replace(",", "")
    if not text:
        return None
    try:
        return int(text)
    except ValueError:
        try:
            whole = float(text)
        except ValueError:
            return None
        return int(whole) if whole.is_integer() else None


def rows_of(symbol: str, body: Mapping[str, Any], first: date, session: date, at_ns: int) -> list[dict[str, Any]]:
    """한 종목 답 → 날마다 한 행(``first`` .. ``session``). 세션 당일 행이 없으면 ``NO_ROW`` 한 행."""
    out: list[dict[str, Any]] = []
    seen_session = False
    for row in body.get("output2") or []:
        ymd = str(row.get("stck_bsop_date") or "").strip()
        if len(ymd) != 8 or not ymd.isdigit():
            continue
        day = date(int(ymd[:4]), int(ymd[4:6]), int(ymd[6:]))
        if not first <= day <= session:
            continue
        values = {
            "open": _int(row.get("stck_oprc")),
            "high": _int(row.get("stck_hgpr")),
            "low": _int(row.get("stck_lwpr")),
            "close": _int(row.get("stck_clpr")),
            "volume": _int(row.get("acml_vol")),
            "turnover": _int(row.get("acml_tr_pbmn")),
        }
        prices = [values[k] for k in ("open", "high", "low", "close")]
        if any(v is None for v in (*prices, values["volume"])):
            state = "FAILED: 값을 읽지 못함"
            values = dict.fromkeys(values)
        elif all(v == 0 for v in prices) and values["volume"] == 0:
            continue  # 거래 없는 날(정지) — 공식 일봉도 없다
        else:
            state = "OK"
        seen_session |= day == session
        out.append({"symbol": symbol, "session": day.isoformat(), "fetched_at_ns": at_ns, "state": state, **values})
    if not seen_session:
        out.append({"symbol": symbol, "session": session.isoformat(), "fetched_at_ns": at_ns, "state": "NO_ROW",
                    **dict.fromkeys(COLUMNS[4:])})  # fmt: skip
    return out


def fetch(get: Callable[[str, str, Mapping[str, str]], Mapping[str, Any]], symbols: Sequence[str], first: date,
          session: date, log: Callable[[str], None], now_ns: Callable[[], int] = time.time_ns) -> tuple[list[dict[str, Any]], int]:  # fmt: skip
    """종목마다 한 번 묻는다 → (행, 실패 종목 수)."""
    rows: list[dict[str, Any]] = []
    failed = 0
    for i, symbol in enumerate(symbols):
        params = {
            "FID_COND_MRKT_DIV_CODE": MARKET_DIV,
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_DATE_1": first.strftime("%Y%m%d"),
            "FID_INPUT_DATE_2": session.strftime("%Y%m%d"),
            "FID_PERIOD_DIV_CODE": "D",
            "FID_ORG_ADJ_PRC": RAW_PRICE,
        }
        at = now_ns()
        try:
            body = get(DAILY_CHART[0], DAILY_CHART[1], params)
        except Exception as exc:  # 한 종목의 실패는 그 종목 행으로 남긴다
            failed += 1
            rows.append({"symbol": symbol, "session": session.isoformat(), "fetched_at_ns": at,
                         "state": f"FAILED: {type(exc).__name__}: {str(exc)[:160]}", **dict.fromkeys(COLUMNS[4:])})  # fmt: skip
            continue
        rows.extend(rows_of(symbol, body, first, session, at))
        if (i + 1) % 500 == 0:
            log(f"진행 {i + 1}/{len(symbols)} 실패 {failed}")
    return rows, failed


def drop_closed_days(rows: list[dict[str, Any]], session: date, log: Callable[[str], None]) -> list[dict[str, Any]]:
    """세션 당일 OK 행이 하나도 없으면(휴장) 그날 행(NO_ROW · FAILED)을 뺀다."""
    day = session.isoformat()
    if any(r["session"] == day and r["state"] == "OK" for r in rows):
        return rows
    log(f"NO_SESSION {day}: 어느 종목에도 그날 일봉이 없다(휴장) — 그날 행은 쓰지 않는다")
    return [r for r in rows if r["session"] != day]


def write_snapshot(path: Path, rows: list[dict[str, Any]]) -> None:
    """Parquet 한 파일(같은 폴더 임시 파일 → 교체). 열 = :data:`COLUMNS`."""
    import pyarrow as pa
    import pyarrow.parquet as pq

    schema = pa.schema([
        ("symbol", pa.string()), ("session", pa.string()), ("fetched_at_ns", pa.int64()), ("state", pa.string()),
        *((name, pa.int64()) for name in COLUMNS[4:]),
    ])  # fmt: skip
    table = pa.Table.from_pylist(rows, schema=schema)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    pq.write_table(table, tmp)
    os.replace(tmp, path)


def run_check(analysis_bin: str, data_root: Path, log: Callable[[str], None],
              runner: Callable[..., Any] = subprocess.run) -> int:  # fmt: skip
    argv = [analysis_bin, "kr-daily-match", "--data-root", str(data_root), "--mode", "commit"]
    try:
        proc = runner(argv, capture_output=True, text=True, encoding="utf-8", errors="replace",
                      timeout=CHECK_TIMEOUT_S, check=False)  # fmt: skip
    except subprocess.TimeoutExpired as exc:
        for line in rd.timed_out_lines(exc):
            log(line)
        log(f"대조 시간 초과({CHECK_TIMEOUT_S:.0f}s)")
        return rd.EXIT_SOURCE
    except OSError as exc:
        log(f"대조를 시작하지 못함 — {exc}")
        return rd.EXIT_SOURCE
    for line in (proc.stdout + proc.stderr).splitlines():
        if line.strip():
            log(line)
    log(f"stock-analysis kr-daily-match exit={proc.returncode}")
    return rd.EXIT_OK if proc.returncode == 0 else rd.EXIT_SOURCE


def main(argv: list[str] | None = None, *, client: Any = None, refs: Callable[..., Mapping[str, Any]] | None = None,
         runner: Callable[..., Any] | None = None, now: datetime | None = None) -> int:  # fmt: skip
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, "KR", moment)
    code = _run(args, data_root, moment, log, client=client, refs=refs, runner=runner)
    log(f"exit={code}")
    return code


def _run(args: argparse.Namespace, data_root: Path, moment: datetime, log: Callable[[str], None], *,
         client: Any, refs: Callable[..., Mapping[str, Any]] | None, runner: Callable[..., Any] | None) -> int:  # fmt: skip
    local = moment.astimezone(KST)
    session = date.fromisoformat(args.session) if args.session else local.date()
    if session == local.date():
        hour, minute = (int(x) for x in args.not_before.split(":"))
        if (local.hour, local.minute) < (hour, minute):
            log(f"{session} {local:%H:%M} KST < {args.not_before} — 시간외 단일가 전 값은 저녁 판정 값이 아니다(부르지 않음)")
            return rd.EXIT_OK
    reference, symbols = universe(data_root / "lake" / "canonical", session, refs)
    if reference is None:
        log(f"{session} 전 10일 안에 KRX 공식 일봉 세션이 없다 — 종목을 정하지 못함")
        return rd.EXIT_SOURCE
    cut = max(0, len(symbols) - args.max_symbols)
    symbols = symbols[: args.max_symbols]
    log(f"세션 {session} · 종목 {len(symbols)}(기준 {reference} KRX 공식 일봉)" + (f" · 상한으로 {cut}개 제외" if cut else ""))
    if client is None:
        if not args.env_file or not Path(args.env_file).is_file():
            log(f"시세 키 파일이 없다({args.env_file or '지정 없음'}) — KIS_QUOTE_* 없이는 받지 못한다")
            return rd.EXIT_USAGE
        try:
            client = rd.build_quote_client(rd.quote_environ(args.env_file, log), data_root)
        except Exception as exc:
            log(f"시세 클라이언트를 만들지 못했다({type(exc).__name__}: {exc})")
            return rd.EXIT_USAGE
    first = session - timedelta(days=args.lookback_days)
    rows, failed = fetch(client.get, symbols, first, session, log)
    if symbols and failed == len(symbols):
        log(f"모든 종목 KIS 실패({failed}) — 쓰지 않음")
        return rd.EXIT_SOURCE
    rows = drop_closed_days(rows, session, log)
    states: dict[str, int] = {}
    for r in rows:
        if r["session"] == session.isoformat():
            key = r["state"].split(":")[0]
            states[key] = states.get(key, 0) + 1
    path = data_root / "state" / DIR / f"KIS-{session.isoformat()}.parquet"
    try:
        write_snapshot(path, rows)
    except Exception as exc:
        log(f"{path} 을 쓰지 못함({type(exc).__name__}: {exc})")
        return rd.EXIT_WRITE
    log(f"{path.name}: 행 {len(rows)} · 세션 당일 {states} · 실패 종목 {failed}")
    code = rd.EXIT_PARTIAL if failed else rd.EXIT_OK
    if args.skip_check:
        return code
    checked = run_check(args.analysis_bin, data_root, log, runner or subprocess.run)
    return max(code, checked) if checked != rd.EXIT_OK else code


if __name__ == "__main__":
    raise SystemExit(main())
