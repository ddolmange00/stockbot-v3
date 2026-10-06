#!/usr/bin/env python3
"""국장 투자자별 수급 → canonical ``investor_flows`` (`plan/DAT.md` DAT-29, 리드 승인 2026-10-06).

    <python> scripts/ops/ingest_investor_flows.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--sessions 30] [--settle-minutes 150] [--min-interval 0.35] \\
        [--symbols A,B] [--max-symbols N] [--dry-run] [gc 인자 = ingest_daily 와 같다]
    <python> scripts/ops/ingest_investor_flows.py --lake-root data/lake/canonical --state-dir data/state \\
        --import-backfill data/research/kr-flow-history [--years 2010-2026] [--dry-run]

정기 수집(기본): 기준일 = 마감 + ``--settle-minutes``(기본 150분 = 18:00 KST, KRX 투자자별 확정치 게시 뒤)가 지난 마지막
거래일. 대상 종목 = 일봉 보드가 들어온(체결 ≥ 100종목) 가장 최근 세션의 체결 티커(6자 영숫자) — KRX 보드는 다음 날
아침(07:30~08:15)에 게시되므로 18:40 실행에서는 전날이다(리드 2026-10-06). 그 종목마다 KIS ``FHPTJ04160001``(시세 키
``KIS_QUOTE_*`` 만)을 기준일로 1콜 — 응답 30행에 기준일(오늘)이 들어 있으므로 오늘 수급이 쓰인다(수급 행은 일봉을 검사하지
않는다). 오늘 처음 거래된 종목은 다음 실행이 30세션 창으로 받는다. 1콜 = 기준일까지 30행이므로 최근 ``--sessions`` 거래일(기본 30) 안의 행을 쓰고 — 정산 전 세션 행은 쓰지 않는다 —
같은 값이면 재관측, 다른 값이면 다음 revision(`_open_commit.merge_investor_flow_rows`). 호출 간격 ``--min-interval``
(기본 0.35초 — 앱키 합산 한도 초당 20건을 수집기·다른 작업과 나눈다).

1회 반입(``--import-backfill``): 연구 백필(`scripts/research/kr_flow_backfill.py` 의 part Parquet, 원 응답 필드 101개)을
연도마다 읽어(메모리 = 한 해치) ``acquisition = BACKFILL`` 행으로 쓴다. available = 그 part 를 쓴 시각(파일 mtime — 실제
수신보다 늦거나 같다), source_revision = part 이름 + sha256. 호출 없음.

행(`stock_domain::canonical::INVESTOR_FLOWS_DATASET`): 투자자 15군 × {매수·매도 수량(주, 원 단위 — 기업행위 미조정)·
매수·매도·순매수 금액(**원** — 원천 백만원 × 10⁶ 정확히, ``source_value_unit = KRW_MILLION``)}. 순매수 수량은 저장하지
않는다(매수 - 매도와 15군 모두 정확히 같음, 10-06 실측). 칸이 빈 원천 값은 NULL(0 아님). 그날 거래가 없는 행(거래량 0 이고
모든 군의 매수·매도 0 — 거래정지·상장 전·상폐 뒤)은 세션이 아니라 쓰지 않는다. occurred = 그 세션 마감(XKRX),
available = 응답 수신, ingested = 커밋 잠금을 쥔 시각(읽는 쪽 = ingested + 15분, `daily_values` 와 같다).

커밋 = 세션 **월** 파티션(``market=KR/period=<YYYY-MM>`` — 커밋이 파티션 전체 스냅샷이라 연 단위는 매일 너무 크다)마다
`_open_commit.commit_partition`. 잠금 = ``<state-dir>/ingest_investor_flows.lock``. 로그 =
``<state-dir>/logs/ingest_investor_flows/KR-<실행일>.log``(마지막 줄 ``exit=<코드>``).

종료코드: 0 = 끝 · 1 = 사용법·달력·자격·잠금 · 2 = provider(연속 실패) · 3 = lake · 4 = 남은 종목(호출 실패·상한).
판단 권한 0: 관측 사실만 적재한다. 예약 작업을 등록하지 않는다(리드가 KIS 예산과 함께 등록).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import backfill_krx_board  # noqa: E402  (달력 창)
import backfill_us_daily  # noqa: E402  (커밋 잠금)
import ingest_daily  # noqa: E402  (로그·env·거래일)
import stockcore  # noqa: E402
from stockbot_io.jobs._open_commit import REV_KEY, PartitionOutcome, commit_partition  # noqa: E402
from stockbot_io.manifest import add_gc_arguments  # noqa: E402
from stockbot_io.normalize.bars import QUALITY_HEALTHY, call_kernel  # noqa: E402

MARKET = "KR"
DATASET = "investor_flows"
WRITER_ID = "stockbot_io.investor_flows"
SOURCE_ID = "kis"
SOURCE_REQUEST = "FHPTJ04160001"
FLOW_PATH = "/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily"
ID_SCHEME = "TICKER"
UNIT = "KRW_MILLION"
KRW_PER_UNIT = 1_000_000
TZ = ZoneInfo("Asia/Seoul")
TICKER = re.compile(r"^[0-9A-Z]{6}$")
QUOTE_NAMES = ("KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL")
EXIT_USAGE = 1
EXIT_OK = 0
EXIT_PROVIDER = 2
EXIT_LAKE = 3
EXIT_PARTIAL = 4
CONSECUTIVE_FAIL_LIMIT = 20


def _std(prefix: str) -> tuple[str, str, str, str, str]:
    return (f"{prefix}_shnu_vol", f"{prefix}_seln_vol", f"{prefix}_shnu_tr_pbmn",
            f"{prefix}_seln_tr_pbmn", f"{prefix}_ntby_tr_pbmn")


def _reg(prefix: str) -> tuple[str, str, str, str, str]:
    # 외국인 등록·비등록은 bidp = 매수, askp = 매도(순매수 = bidp - askp, 10-06 실측 100 %).
    return (f"{prefix}_bidp_qty", f"{prefix}_askp_qty", f"{prefix}_bidp_pbmn",
            f"{prefix}_askp_pbmn", f"{prefix}_ntby_pbmn")


#: 군 → KIS 필드(매수 수량, 매도 수량, 매수 금액, 매도 금액, 순매수 금액). 순서 = `INVESTOR_FLOW_GROUPS`.
GROUPS: dict[str, tuple[str, str, str, str, str]] = {
    "foreign": _std("frgn"),
    "foreign_registered": _reg("frgn_reg"),
    "foreign_unregistered": _reg("frgn_nreg"),
    "individual": _std("prsn"),
    "institution": _std("orgn"),
    "securities": _std("scrt"),
    "investment_trust": _std("ivtr"),
    "private_fund": _std("pe_fund"),
    "bank": _std("bank"),
    "insurance": _std("insu"),
    "merchant_bank": _std("mrbn"),
    "pension": _std("fund"),
    "other_financial": _std("etc_orgt"),
    "other_corporation": _std("etc_corp"),
    "other": _std("etc"),
}
FIELDS = ("buy_qty", "sell_qty", "buy_value", "sell_value", "net_value")


# ── 정규화 ────────────────────────────────────────────────────────────────


def _int(value: Any) -> int | None:
    """원천 칸 → 정수. 빈 칸·None·NaN = None(0 아님). 소수가 남는 값은 계약 위반이라 ValueError."""
    if value is None:
        return None
    if isinstance(value, float):
        if value != value:  # NaN
            return None
        if not value.is_integer():
            raise ValueError(f"정수가 아닌 값 {value!r}")
        return int(value)
    text = str(value).strip().replace(",", "")
    if not text:
        return None
    return int(text)


def traded(raw: Mapping[str, Any]) -> bool:
    """그날 체결이 있었는가 — 거래량 > 0 또는 어느 군의 매수·매도 수량 > 0(상폐 뒤·정지일 0 행은 세션이 아니다)."""
    if (_int(raw.get("acml_vol")) or 0) > 0:
        return True
    return any((_int(raw.get(keys[0])) or 0) > 0 or (_int(raw.get(keys[1])) or 0) > 0
               for keys in GROUPS.values())


def flow_row(
    ticker: str,
    raw: Mapping[str, Any],
    *,
    session_iso: str,
    close_ns: int,
    available_ns: int,
    acquisition: str,
    source_revision: str,
) -> dict[str, Any]:
    """원 응답 행 하나 → ``investor_flows`` 행 dict(``flow_id``·``revision``·``supersedes`` 는 병합이 정한다)."""
    row: dict[str, Any] = {
        "flow_id": "",
        "market": MARKET,
        "instrument_id": ticker,
        "id_scheme": ID_SCHEME,
        "permanent_id": None,
        "session_date": session_iso,
        "source_id": SOURCE_ID,
        "source_request": SOURCE_REQUEST,
        "source_value_unit": UNIT,
        "acquisition": acquisition,
        "source_revision": source_revision,
    }
    for group, keys in GROUPS.items():
        buy_q, sell_q, buy_v, sell_v, net_v = (_int(raw.get(k)) for k in keys)
        row[f"{group}_buy_qty"] = buy_q
        row[f"{group}_sell_qty"] = sell_q
        for name, v in (("buy_value", buy_v), ("sell_value", sell_v), ("net_value", net_v)):
            row[f"{group}_{name}"] = None if v is None else v * KRW_PER_UNIT
    row.update({
        "occurred_at_ns": int(close_ns),
        "available_at_ns": int(available_ns),
        "ingested_at_ns": int(available_ns),
        "quality": QUALITY_HEALTHY,
        "revision": 0,
        "supersedes": None,
        REV_KEY: source_revision,
    })
    return row


def partition_of(session_iso: str) -> str:
    """세션 날짜의 파티션(``market=KR/period=<YYYY-MM>``) — 경로 규칙은 Rust 가 가진다."""
    return stockcore.canonical_partition(DATASET, session_iso, market=MARKET)


def iso_of(yyyymmdd: Any) -> str:
    text = str(int(yyyymmdd)) if not isinstance(yyyymmdd, str) else yyyymmdd.strip()
    return f"{text[:4]}-{text[4:6]}-{text[6:8]}"


@dataclass
class Collected:
    """파티션마다 행과 쓰지 않은 사유 집계."""

    rows: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    no_trade: int = 0
    unsettled: int = 0
    outside: int = 0
    no_calendar: int = 0
    malformed: list[str] = field(default_factory=list)

    def add(self, row: dict[str, Any]) -> None:
        self.rows.setdefault(partition_of(row["session_date"]), []).append(row)


def collect(
    ticker: str,
    raw_rows: Iterable[Mapping[str, Any]],
    *,
    closes: Mapping[str, int],
    available_ns: int,
    acquisition: str,
    source_revision: str,
    out: Collected,
) -> None:
    """한 종목 응답의 행 → 창(``closes`` = 쓸 세션 ISO → 마감 ns) 안의 거래가 있는 세션 행."""
    for raw in raw_rows:
        day = str(raw.get("stck_bsop_date") or "").strip()
        if not day:
            continue
        iso = iso_of(day)
        close_ns = closes.get(iso)
        if close_ns is None:
            out.outside += 1
            continue
        try:
            if not traded(raw):
                out.no_trade += 1
                continue
            out.add(flow_row(ticker, raw, session_iso=iso, close_ns=close_ns, available_ns=available_ns,
                             acquisition=acquisition, source_revision=source_revision))
        except ValueError as exc:
            out.malformed.append(f"{ticker} {iso}: {exc}")


# ── 대상 종목 ──────────────────────────────────────────────────────────────


#: 한 세션을 "보드가 들어온 날"로 치는 체결 종목 수 하한 — 지수 한 줄만 먼저 들어온 날(KOSPI 저녁 적재)은 아니다
#: (`scan_setups::MIN_SESSION_LANES` 와 같은 규칙).
MIN_BOARD_TICKERS = 100
#: 대상 종목을 찾을 때 거슬러 보는 거래일 수.
BOARD_LOOKBACK = 5


def traded_tickers(lake_root: Path, window: Sequence[date], known_at_ns: int) -> tuple[date | None, list[str]]:
    """창의 최근 ``BOARD_LOOKBACK`` 거래일 중 일봉 보드가 들어온(체결 종목 ≥ ``MIN_BOARD_TICKERS``) 가장 최근 세션과
    그 세션에 체결(거래량 > 0)이 있는 6자 영숫자 티커. KRX 보드는 다음 날 아침(07:30~08:15)에 게시되므로 18:40 실행의
    이 세션은 보통 전날이다 — 수급 호출의 기준일(오늘)과 다르다. 그날 처음 거래된 종목은 다음 실행이 30세션 창으로 받는다."""
    days = list(window[-BOARD_LOOKBACK:])
    panel = call_kernel(stockcore.bars_daily_panel, str(lake_root), MARKET, days[0].isoformat(),
                        days[-1].isoformat(), known_at_ns=known_at_ns)
    by_day: dict[str, set[str]] = {}
    for symbol, bars in panel["bars"].items():
        ticker = str(symbol)
        if not TICKER.match(ticker):
            continue
        for day, volume in zip(bars["days"], bars["volume"], strict=True):
            if int(volume) > 0:
                by_day.setdefault(iso_of(day), set()).add(ticker)
    for day in reversed(days):
        tickers = by_day.get(day.isoformat(), set())
        if len(tickers) >= MIN_BOARD_TICKERS:
            return day, sorted(tickers)
    return None, []


def response_revision(ticker: str, session: str, body: Mapping[str, Any]) -> str:
    digest = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False).encode()).hexdigest()
    return f"{SOURCE_ID}:{SOURCE_REQUEST}:{ticker}:{session.replace('-', '')}:{digest[:16]}"


# ── 실행 ──────────────────────────────────────────────────────────────────


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="scripts/ops/ingest_investor_flows.py",
                                     description=__doc__.splitlines()[0])
    parser.add_argument("--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)")
    parser.add_argument("--state-dir", required=True, help="로그·잠금 자리(data/state)")
    parser.add_argument("--env-file", default=None, help="시세 키 파일(KIS_QUOTE_* 이름만 읽는다)")
    parser.add_argument("--sessions", type=int, default=30, help="쓸 최근 거래일 수(기본 30 = 1콜 행 수)")
    parser.add_argument("--settle-minutes", type=int, default=150,
                        help="마감 뒤 이만큼 지난 날만(기본 150 = 18:00 KST)")
    parser.add_argument("--min-interval", type=float, default=0.35, help="호출 간 최소 간격(초)")
    parser.add_argument("--symbols", default=None, help="이 종목만(쉼표, 기본 = 마지막 세션 체결 종목 전부)")
    parser.add_argument("--max-symbols", type=int, default=0, help="종목 수 상한(0 = 없음)")
    parser.add_argument("--import-backfill", default=None,
                        help="연구 백필 part 폴더를 BACKFILL 로 1회 반입(호출 없음)")
    parser.add_argument("--years", default=None, help="반입 연도 범위 YYYY-YYYY(기본 = 전부)")
    parser.add_argument("--lock-wait-seconds", type=float, default=900.0)
    parser.add_argument("--dry-run", action="store_true", help="받고 병합까지만, 커밋 없음")
    add_gc_arguments(parser)
    return parser


@dataclass
class Run:
    args: argparse.Namespace
    lake_root: Path
    state_dir: Path
    now_ns: Callable[[], int]
    sleep: Callable[[float], None]
    log: Callable[[str], None]
    results: list[int] = field(default_factory=list)
    committed: int = 0
    lake_failed: bool = False

    def flush(self, partition: str, rows: list[dict[str, Any]], label: str) -> None:
        """한 월 파티션을 잠금 아래 커밋한다(잠금을 쥔 지금이 적재 시각)."""
        if not rows:
            return
        try:
            with backfill_us_daily._wait_lock(self.state_dir / "ingest_investor_flows.lock",
                                              lambda: self.now_ns() / 1e9, self.args.lock_wait_seconds,
                                              self.sleep):
                staged = self.now_ns()
                for row in rows:
                    row["ingested_at_ns"] = max(staged, int(row["available_at_ns"]))
                try:
                    outcome: PartitionOutcome = commit_partition(
                        self.lake_root, DATASET, partition, rows, writer_id=WRITER_ID,
                        dry_run=bool(self.args.dry_run), gc_args=self.args, now_ns=self.now_ns, label=label)
                except (RuntimeError, ValueError, OSError) as exc:
                    self.log(f"[{label}] {partition} 커밋 거부: {exc}")
                    self.results.append(EXIT_LAKE)
                    self.lake_failed = True
                    return
                self.committed += len(outcome.added)
                notes = " · ".join(outcome.notes)
                self.log(f"[{label}] {partition} rows={len(rows)} added={len(outcome.added)}"
                         f" generation={outcome.generation} dry_run={self.args.dry_run}"
                         + (f" — {notes}" if notes else ""))
        except RuntimeError as exc:  # 잠금
            self.log(f"[{label}] {exc}")
            self.results.append(EXIT_USAGE)
            self.lake_failed = True


def run_daily(run: Run, *, client: Any, sessions: ingest_daily.Sessions, environ: Mapping[str, str]) -> None:
    args, label = run.args, "ingest_investor_flows"
    started = run.now_ns()
    settle_ns = args.settle_minutes * 60 * 1_000_000_000
    try:
        window = backfill_krx_board.pick_sessions(started, sessions=args.sessions, to=None,
                                                  settle_ns=settle_ns, calendar=sessions)
        closes = {d.isoformat(): int(c) for d, c in sessions(MARKET, window[0], window[-1])
                  if window[0] <= d <= window[-1]}
    except (ValueError, KeyError, ImportError) as exc:
        run.log(f"[{label}] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        run.results.append(EXIT_USAGE)
        return
    last = window[-1]
    run.log(f"[{label}] 창 {window[0]}~{last} ({len(window)}거래일) · 기준일 {last}")
    if args.symbols:
        tickers = sorted({s.strip() for s in args.symbols.split(",") if TICKER.match(s.strip())})
    else:
        try:
            board_day, tickers = traded_tickers(run.lake_root, window, started)
        except (RuntimeError, ValueError) as exc:
            run.log(f"[{label}] 일봉을 읽지 못했다: {type(exc).__name__}: {exc}")
            run.results.append(EXIT_LAKE)
            return
        if board_day is None:
            run.log(f"[{label}] 최근 {BOARD_LOOKBACK}거래일에 일봉 보드(체결 ≥ {MIN_BOARD_TICKERS}종목)가 없다"
                    " — 일봉 적재를 먼저 확인(아무것도 쓰지 않음)")
            run.results.append(EXIT_LAKE)
            return
        run.log(f"[{label}] 대상 종목 = {board_day} 일봉 체결 종목(보드가 들어온 가장 최근 세션)")
    if args.max_symbols:
        tickers = tickers[: args.max_symbols]
    if not tickers:
        run.log(f"[{label}] 대상 종목이 없다(아무것도 쓰지 않음)")
        return
    run.log(f"[{label}] 대상 {len(tickers)}종목 · 예상 호출 {len(tickers)} · 간격 {args.min_interval}s")
    out = Collected()
    failed: dict[str, str] = {}
    consecutive = 0
    stop = None
    for i, ticker in enumerate(tickers, 1):
        if stop:
            failed[ticker] = stop
            continue
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": ticker,
                  "FID_INPUT_DATE_1": last.strftime("%Y%m%d"), "FID_ORG_ADJ_PRC": "", "FID_ETC_CLS_CODE": ""}
        try:
            body = client.get(FLOW_PATH, SOURCE_REQUEST, params)
        except Exception as exc:  # ProviderError·전송
            consecutive += 1
            failed[ticker] = f"{type(exc).__name__}: {str(exc)[:160]}"
            if consecutive >= CONSECUTIVE_FAIL_LIMIT:
                stop = f"{consecutive}종목 연속 실패 — 자격·네트워크·한도"
            continue
        consecutive = 0
        received = run.now_ns()
        rows = [r for r in (body.get("output2") or []) if isinstance(r, Mapping)]
        collect(ticker, rows, closes=closes, available_ns=received, acquisition="DAILY",
                source_revision=response_revision(ticker, last.isoformat(), body), out=out)
        if i % 200 == 0:
            run.log(f"[{label}]   {i}/{len(tickers)} · 실패 {len(failed)}")
    for partition in sorted(out.rows):
        if not run.lake_failed:
            run.flush(partition, out.rows[partition], label)
    run.log(f"[{label}] 거래 없는 행 {out.no_trade} · 창 밖 행 {out.outside} · 형식 오류 {len(out.malformed)}"
            f" · 실패 종목 {len(failed)}" + (f" ({sorted(failed.items())[:3]})" if failed else ""))
    for note in out.malformed[:20]:
        run.log(f"[{label}] 형식 오류라 쓰지 않음: {note}")
    if stop:
        run.log(f"[{label}] 멈춤 — {stop}")
        run.results.append(EXIT_PROVIDER)
    elif failed:
        run.results.append(EXIT_PARTIAL)


def run_import(run: Run, *, sessions: ingest_daily.Sessions) -> None:
    import pyarrow.compute as pc
    import pyarrow.dataset as ds

    args, label = run.args, "import_investor_flows"
    src = Path(args.import_backfill)
    parts = sorted(src.glob("shard*-part*.parquet"))
    if not parts:
        run.log(f"[{label}] {src} 에 part 가 없다")
        run.results.append(EXIT_USAGE)
        return
    lo, hi = (int(y) for y in args.years.split("-")) if args.years else (2006, 2100)
    revision_of: dict[str, tuple[str, int]] = {}
    for part in parts:
        digest = hashlib.sha256(part.read_bytes()).hexdigest()
        revision_of[str(part.resolve())] = (f"{SOURCE_ID}:{SOURCE_REQUEST}:backfill:{part.name}:{digest[:16]}",
                                            part.stat().st_mtime_ns)
    wanted = ["instrument", "stck_bsop_date", "acml_vol", *(k for keys in GROUPS.values() for k in keys)]
    dataset = ds.dataset([str(p.resolve()) for p in parts], format="parquet")
    years = sorted({int(d) // 10000 for d in pc.unique(dataset.to_table(columns=["stck_bsop_date"])
                                                         .column("stck_bsop_date")).to_pylist()})
    years = [y for y in years if lo <= y <= hi]
    run.log(f"[{label}] part {len(parts)} · 연도 {years[0]}~{years[-1]}" if years else f"[{label}] 연도 없음")
    # 한 해는 열 형식(Arrow)으로만 읽고, Python 행은 한 달치씩만 만든다(메모리 = 한 해 Arrow + 한 달 행).
    for year in years:
        if run.lake_failed:
            break
        closes = {d.isoformat(): int(c) for d, c in sessions(MARKET, date(year, 1, 1), date(year, 12, 31))}
        flt = (ds.field("stck_bsop_date") >= year * 10000) & (ds.field("stck_bsop_date") < (year + 1) * 10000)
        table = dataset.to_table(columns=[*wanted, "__filename"], filter=flt)
        day = table.column("stck_bsop_date")
        totals = Collected()
        for month in range(1, 13):
            lo_d, hi_d = year * 10000 + month * 100, year * 10000 + (month + 1) * 100
            sub = table.filter(pc.and_(pc.greater_equal(day, lo_d), pc.less(day, hi_d)))
            if sub.num_rows == 0:
                continue
            out = Collected()
            seen: set[tuple[str, str]] = set()
            for raw in sub.to_pylist():
                key = (str(raw["instrument"]), str(raw["stck_bsop_date"]))
                if key in seen:  # 두 작업자가 같은 종목을 받은 겹침 — 같은 원천·같은 값
                    continue
                seen.add(key)
                rev, mtime = revision_of[str(Path(raw.pop("__filename")).resolve())]
                collect(str(raw["instrument"]), [raw], closes=closes, available_ns=mtime,
                        acquisition="BACKFILL", source_revision=rev, out=out)
            totals.no_trade += out.no_trade
            totals.outside += out.outside
            totals.malformed.extend(out.malformed)
            for partition in sorted(out.rows):
                if not run.lake_failed:
                    run.flush(partition, out.rows[partition], label)
            del out, sub
        run.log(f"[{label}] {year}: 거래 없는 행 {totals.no_trade:,} · 달력 밖 {totals.outside}"
                f" · 형식 오류 {len(totals.malformed)}")
        for note in totals.malformed[:10]:
            run.log(f"[{label}] 형식 오류라 쓰지 않음: {note}")
        del table


def main(
    argv: Sequence[str] | None = None,
    *,
    client: Any = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: ingest_daily.Sessions = ingest_daily.exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir, lake_root = Path(args.state_dir), Path(args.lake_root)
    run_day = datetime.fromtimestamp(now_ns() / 1e9, TZ).date()
    log = ingest_daily._Log(state_dir / "logs" / "ingest_investor_flows" / f"{MARKET}-{run_day.isoformat()}.log",
                            now_ns)
    run = Run(args, lake_root, state_dir, now_ns, sleep, log)
    if args.import_backfill:
        log(f"[import_investor_flows] start src={args.import_backfill} years={args.years} dry_run={args.dry_run}")
        run_import(run, sessions=sessions)
    else:
        log(f"[ingest_investor_flows] start sessions={args.sessions} settle={args.settle_minutes}m"
            f" interval={args.min_interval}s dry_run={args.dry_run}")
        owns = client is None
        if owns:
            env: dict[str, str] = dict(os.environ if environ is None else environ)
            if args.env_file:
                from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS
                try:
                    loaded = ingest_daily.read_env_file(Path(args.env_file), [*QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS])
                except OSError as exc:
                    log(f"[ingest_investor_flows] 자격 파일을 읽지 못했다({type(exc).__name__})")
                    return EXIT_USAGE
                env.update(loaded)
                log(f"[ingest_investor_flows] env-file 에서 가져온 이름: {sorted(loaded)}")
            import httpx
            from stockbot_io.providers.base import ProviderError
            from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials
            try:
                client = KisQuoteClient(QuoteCredentials.from_env(env), httpx.Client(),
                                        token_cache_dir=state_dir, min_interval_s=args.min_interval)
            except ProviderError as exc:
                log(f"[ingest_investor_flows] 시세 키 없음 — {exc}")
                return EXIT_USAGE
        run_daily(run, client=client, sessions=sessions, environ=environ or {})
    worst = max([EXIT_OK, *run.results], key=lambda c: {EXIT_LAKE: 4, EXIT_USAGE: 3, EXIT_PROVIDER: 2,
                                                         EXIT_PARTIAL: 1}.get(c, 0))
    log(f"[investor_flows] committed_rows={run.committed} exit={worst}")
    return worst


if __name__ == "__main__":
    raise SystemExit(main())
