#!/usr/bin/env python3
"""W6-f — US 전유니버스 일봉 **다년 백필** CLI (계획 → 수집 → 병합).

원장 ``data/us/state/us_market_ohlcv_history/`` 는 2026-09-06 현재 511 파일(2024-08-22~2026-09-04)
뿐이고 그중 501 파일이 단일 백필이다. US 종목 방향 등급(월 24관측)·breadth 250관측·KR/US 교차
국면 측정은 그 깊이로 판정할 수 없다. 이 스크립트가 **같은 원장 계약**에 과거 날짜를 채운다.

로직·계약은 전부 ``us_trade.observe.providers.us_ohlcv_backfill`` 이 소유한다. 여기서는 유니버스
로딩·잠금·인자 해석·표 출력만 한다.

## 3 단계 (한 단계씩 따로 돌린다)

``--mode plan``   콜 0·쓰기 0. 결측 날짜·월·예상 콜 수·예상 바이트·기존 파일 조정기준 대조.
``--mode fetch``  **유일한 네트워크 단계**. 심볼 배치를 돌며 봉을 받아 spool(월 샤드)에 쌓는다.
                  배치 단위로 진행 스탬프를 남기므로 중단되면 같은 명령으로 이어받는다.
``--mode merge``  콜 0. spool → 원장 write-through. 기본은 **미적용**(세기만) 이고 실제 쓰기는
                  ``--apply`` 를 명시해야 한다.

## 단일 writer

원장의 다른 writer 는 미장 일 수집 잡 하나뿐이다(``data_jobs/us_market_daily`` write-through —
STR-25 S4 전에는 US 스캔). 그래서 fetch·merge 는 그 잡과 같은
``<state_dir>/.us_market_ohlcv.lock``(``us_market_daily.OHLCV_WRITER_LOCK``)을 비차단으로 잡는다 —
잡이 돌고 있으면 그 자리에서 멈춘다(불변 원장에 두 writer 를 동시에 두지 않는다).

## 유니버스와 생존편향

유니버스는 NASDAQ 상장 목록(``nasdaqlisted.txt``/``otherlisted.txt``)이며 **오늘 상장된 종목**만
들어 있다. 따라서 이 원장은 구조적으로 생존편향을 갖는다(상장폐지·티커변경 종목은 과거 날짜에도
없다). 지어내지 않고 계획 출력과 진행 스탬프에 유니버스 출처·파일 생성시각 원문을 남긴다.
``--offline-universe`` 는 디스크에 이미 있는 목록 캐시만 쓴다(HTTP 0).

실행::

    .venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode plan --offline-universe
    .venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode fetch --spool-dir C:/tmp/w6f_spool
    .venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode merge --spool-dir C:/tmp/w6f_spool --apply
"""
from __future__ import annotations

import argparse
import json
import sys
from datetime import UTC, date, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar  # noqa: E402
from stockbot.markets.us.sources.nasdaq_universe import (  # noqa: E402
    NASDAQ_LISTED_URL,
    OTHER_LISTED_URL,
    UsUniverseParams,
    load_nasdaq_universe,
)
from stockbot.markets.us.sources.us_market_daily import OHLCV_WRITER_LOCK  # noqa: E402
from stockbot.markets.us.sources.us_ohlcv_backfill import (  # noqa: E402
    DEFAULT_BASIS_TOLERANCE_LOG,
    DEFAULT_BATCH_SIZE,
    DEFAULT_BATCH_SLEEP_SEC,
    DEFAULT_MIN_ROWS_PER_DATE,
    DEFAULT_MIN_SYMBOL_COVERAGE,
    DEFAULT_OVERLAP_EARLIEST,
    DEFAULT_OVERLAP_LATEST,
    DEFAULT_PERIOD,
    DEFAULT_YEARS,
    BackfillSymbol,
    FetchProgress,
    OverlapReference,
    UsOhlcvBackfillError,
    load_progress,
    plan_backfill,
    run_fetch_phase,
    run_merge_phase,
)
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore  # noqa: E402
from stockbot.markets.us.us_market_clock import latest_completed_session  # noqa: E402
from stockbot.shared.paths import us_market_ohlcv_cache_dir  # noqa: E402
from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR  # noqa: E402
from stockbot.shared.utils.file_lock import try_lock_exclusive  # noqa: E402

_LISTING_FILES = {NASDAQ_LISTED_URL: "nasdaqlisted.txt", OTHER_LISTED_URL: "otherlisted.txt"}


def _offline_http_get(cache_dir: Path):
    """디스크의 상장목록 캐시만 읽는 ``http_get`` — HTTP 0. 캐시가 없으면 그 사실로 멈춘다."""

    def _get(url: str) -> str:
        name = _LISTING_FILES.get(url)
        if name is None:
            raise UsOhlcvBackfillError(f"offline universe: unexpected listing url {url}")
        path = cache_dir / name
        if not path.exists():
            raise UsOhlcvBackfillError(
                f"offline universe: listing cache missing ({path}) — run the US scan first "
                "or drop --offline-universe"
            )
        return path.read_text(encoding="utf-8")

    return _get


def _footer_lines(cache_dir: Path) -> dict[str, str]:
    """상장목록 캐시의 ``File Creation Time`` 원문 — 유니버스 as-of 계보(해석하지 않고 그대로)."""
    out: dict[str, str] = {}
    for name in _LISTING_FILES.values():
        path = cache_dir / name
        if not path.exists():
            continue
        for line in reversed(path.read_text(encoding="utf-8").splitlines()):
            if line.startswith("File Creation Time"):
                out[name] = line.strip()
                break
    return out


def _load_symbols(args, universe_cache: Path) -> tuple[list[BackfillSymbol], dict]:
    params = UsUniverseParams()
    kwargs: dict = {}
    if args.offline_universe:
        kwargs = {"cache_dir": None, "http_get": _offline_http_get(universe_cache)}
    else:
        kwargs = {"cache_dir": universe_cache}
    universe = load_nasdaq_universe(params, **kwargs)
    symbols = [BackfillSymbol(symbol=s.symbol, yf_symbol=s.yf_symbol) for s in universe.symbols]
    symbols.sort(key=lambda s: s.symbol)
    if args.limit_symbols is not None:
        symbols = symbols[: args.limit_symbols]
    provenance = {
        "counts": dict(universe.counts),
        "listing_cache": str(universe_cache),
        "listing_file_creation": _footer_lines(universe_cache),
        "offline": bool(args.offline_universe),
        "selected": len(symbols),
        "survivorship": "TODAY_LISTED_ONLY — 상장폐지·티커변경 종목은 과거 날짜에도 없다",
    }
    return symbols, provenance


def _lock(state_dir: Path):
    """일 수집 잡(``data_jobs/us_market_daily``)과 같은 단일 writer 잠금. 잡지 못하면 None."""
    path = state_dir / OHLCV_WRITER_LOCK
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = path.open("a+")
    if not try_lock_exclusive(handle, nonblocking=True):
        handle.close()
        return None
    return handle


def _build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--mode", choices=("plan", "fetch", "merge"), required=True)
    p.add_argument("--state-dir", default=US_DATA_STATE_DIR, help="US state 루트(원장의 부모)")
    p.add_argument("--store-dir", default=None, help="원장 디렉터리 직접 지정(리허설 복제본용)")
    p.add_argument("--universe-cache", default=str(Path(US_DATA_OBSERVE_DIR) / "universe"))
    p.add_argument("--offline-universe", action="store_true", help="상장목록 캐시만 사용(HTTP 0)")
    p.add_argument("--spool-dir", default=None, help="월 샤드·진행 스탬프 자리(data/ 밖 권장)")
    p.add_argument("--years", type=int, default=DEFAULT_YEARS, help="백필 깊이(연) — start 계산용")
    p.add_argument("--start", default=None, help="YYYYMMDD 명시 시작일(--years 대신)")
    p.add_argument("--period", default=DEFAULT_PERIOD, help="yfinance period (10y/max/5y ...)")
    p.add_argument("--batch-size", type=int, default=DEFAULT_BATCH_SIZE)
    p.add_argument("--batch-sleep", type=float, default=DEFAULT_BATCH_SLEEP_SEC)
    p.add_argument("--timeout", type=float, default=60.0, help="yfinance per-request timeout(초)")
    p.add_argument("--limit-symbols", type=int, default=None, help="리허설용 상위 N 심볼만")
    p.add_argument("--universe-size", type=int, default=None,
                   help="커버리지 분모(기본 = 로드된 유니버스 수). 리허설에서 실제 유니버스를 쓰려면 명시")
    p.add_argument("--basis-tolerance", type=float, default=DEFAULT_BASIS_TOLERANCE_LOG)
    p.add_argument("--overlap-earliest", type=int, default=DEFAULT_OVERLAP_EARLIEST)
    p.add_argument("--overlap-latest", type=int, default=DEFAULT_OVERLAP_LATEST)
    p.add_argument("--no-basis-check", action="store_true",
                   help="조정기준 대조를 끈다(빈 원장 리허설 전용 — 실원장에서는 쓰지 않는다)")
    p.add_argument("--min-symbol-coverage", type=float, default=DEFAULT_MIN_SYMBOL_COVERAGE)
    p.add_argument("--min-rows-per-date", type=int, default=DEFAULT_MIN_ROWS_PER_DATE)
    p.add_argument("--basis-probe-limit", type=int, default=None,
                   help="plan 에서 기존 파일 조정기준을 몇 개 열어볼지(기본 전부)")
    p.add_argument("--apply", action="store_true", help="merge 에서 실제로 원장 파일을 만든다")
    p.add_argument("--json", action="store_true", help="사람용 표 대신 JSON 만 출력")
    return p


def _resolve_store(args) -> UsMarketOhlcvStore:
    calendar = UsTradingCalendar()
    cache_dir = (
        Path(args.store_dir) if args.store_dir else us_market_ohlcv_cache_dir(Path(args.state_dir))
    )
    return UsMarketOhlcvStore(cache_dir, calendar=calendar)


def _start_date(args, latest_completed: date) -> date:
    if args.start:
        if not (len(args.start) == 8 and args.start.isdigit()):
            raise SystemExit("--start must be YYYYMMDD")
        return date(int(args.start[:4]), int(args.start[4:6]), int(args.start[6:8]))
    year = latest_completed.year - args.years
    try:
        return latest_completed.replace(year=year)
    except ValueError:  # 2/29
        return latest_completed.replace(year=year, day=28)


def main(argv: list[str] | None = None) -> int:
    args = _build_parser().parse_args(argv)
    calendar = UsTradingCalendar()
    now = datetime.now(tz=UTC)
    latest_completed = latest_completed_session(now, calendar)
    if latest_completed is None:
        print("no completed US session found", file=sys.stderr)
        return 2
    store = _resolve_store(args)
    universe_cache = Path(args.universe_cache)
    symbols, provenance = _load_symbols(args, universe_cache)
    if not symbols:
        print("empty universe — listing files unavailable?", file=sys.stderr)
        return 2
    start = _start_date(args, latest_completed)
    # 거래일로 스냅 — plan 의 첫 세션과 fetch 창의 시작을 같은 값으로 둔다(스탬프 대조 혼선 제거).
    snapped = calendar.trading_days_between(start, latest_completed)
    if not snapped:
        print("requested window holds no trading day", file=sys.stderr)
        return 2
    start = snapped[0]

    if args.mode == "plan":
        plan = plan_backfill(
            store,
            symbols,
            calendar=calendar,
            start=start,
            latest_completed=latest_completed,
            batch_size=args.batch_size,
            basis_probe_limit=args.basis_probe_limit,
        )
        payload = {"plan": plan.as_dict(), "universe": provenance,
                   "latest_completed": latest_completed.isoformat(),
                   "store_dir": str(store.cache_dir)}
        if args.json:
            print(json.dumps(payload, ensure_ascii=False, indent=2))
            return 0
        d = plan.as_dict()
        print(f"[plan] {d['start']}~{d['end']} · 원장 {store.cache_dir}")
        print(f"  거래일 {d['sessions']} = 보유 {d['existing']} + 결측 {d['missing']}"
              f" (월 {d['months']}개 · 첫 결측 {d['first_missing']} · 끝 {d['last_missing']})")
        print(f"  심볼 {d['symbol_count']} · 배치 {d['batch_count']}(크기 {d['batch_size']})"
              f" · 예상 HTTP 요청 {d['http_requests_per_pass']}회(티커당 1회)")
        mean_b, est_b = d["mean_existing_bytes"], d["est_new_bytes"]
        if mean_b:
            print(f"  기존 파일 평균 {mean_b/1024:.0f}KB → 신규 예상 상한 {est_b/1e9:.2f}GB")
        print(f"  조정기준 대조: {d['basis_probed']}개 파일 확인 · 불일치 {len(d['basis_conflicts'])}건"
              f" (기준 {d['price_basis']})")
        if d["basis_conflicts"]:
            print(f"  ⚠️ 불일치 날짜(앞 10): {d['basis_conflicts'][:10]} — 혼합 금지, 진행하지 말 것")
        print(f"  유니버스 계보: {provenance['listing_file_creation']} · {provenance['survivorship']}")
        return 0

    if not args.spool_dir:
        print("--spool-dir is required for fetch/merge", file=sys.stderr)
        return 2
    spool_dir = Path(args.spool_dir)
    state_dir = Path(args.store_dir).parent if args.store_dir else Path(args.state_dir)
    handle = _lock(state_dir)
    if handle is None:
        print("another US scan/backfill holds the writer lock — refusing", file=sys.stderr)
        return 3
    try:
        universe_size = args.universe_size or len(symbols)
        if args.mode == "fetch":
            return _run_fetch(args, store, symbols, spool_dir, start, latest_completed, now)
        return _run_merge(args, store, calendar, spool_dir, latest_completed, universe_size)
    finally:
        handle.close()


def _run_fetch(args, store, symbols, spool_dir, start, latest_completed, now) -> int:
    from stockbot.markets.us.sources.yf_bar_provider import fetch_yf_daily_bars_bulk

    start_str = start.strftime("%Y%m%d")
    end_str = latest_completed.strftime("%Y%m%d")
    overlap = None
    if not args.no_basis_check:
        overlap = OverlapReference.from_store(
            store,
            [s.symbol for s in symbols],
            earliest=args.overlap_earliest,
            latest=args.overlap_latest,
            tolerance_log=args.basis_tolerance,
        )
        print(f"[fetch] 조정기준 기준선 날짜 {len(overlap.dates)}개: {overlap.dates}")

    def fetch(batch: list[str]):
        return fetch_yf_daily_bars_bulk(
            batch, period=args.period, batch_size=len(batch), timeout=args.timeout
        )

    def on_batch(index: int, progress: FetchProgress) -> None:
        print(
            f"[fetch] batch {index + 1}/{progress.batch_count} "
            f"요청 {progress.requested} 수집 {progress.returned} 행 {progress.rows_spooled} "
            f"결측심볼 {len(progress.empty_symbols)} seam {len(progress.basis_seam)} "
            f"미확인 {len(progress.basis_unverified)}",
            flush=True,
        )

    progress = run_fetch_phase(
        symbols,
        spool_dir=spool_dir,
        start=start_str,
        end=end_str,
        fetch=fetch,
        overlap=overlap,
        period=args.period,
        batch_size=args.batch_size,
        batch_sleep=args.batch_sleep,
        now=now,
        on_batch=on_batch,
    )
    print(json.dumps(
        {k: v for k, v in progress.as_dict().items() if k not in ("batches_done", "empty_symbols")},
        ensure_ascii=False, indent=2,
    ))
    print(f"[fetch] 완료 여부 {progress.complete} · spool {spool_dir}")
    return 0 if progress.complete else 1


def _run_merge(args, store, calendar, spool_dir, latest_completed, universe_size) -> int:
    progress = load_progress(spool_dir)
    if progress is None:
        print(f"no progress stamp under {spool_dir}", file=sys.stderr)
        return 2
    try:
        report = run_merge_phase(
            store,
            spool_dir=spool_dir,
            calendar=calendar,
            latest_completed=latest_completed,
            universe_size=universe_size,
            apply=args.apply,
            min_symbol_coverage=args.min_symbol_coverage,
            min_rows_per_date=args.min_rows_per_date,
        )
    except UsOhlcvBackfillError as exc:
        print(f"merge refused: {exc}", file=sys.stderr)
        return 4
    payload = report.as_dict()
    if args.json:
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0
    print(f"[merge] apply={payload['applied']} · 심볼 커버리지 {payload['symbol_coverage']:.4f}"
          f" · 조정기준 시각 {payload['fetched_at']}")
    print(f"  신규 날짜 {payload['dates_new_total']} · 기보유 {payload['dates_existing_total']}"
          f" · 얇음(미생성) {payload['dates_thin_total']}"
          f" · 캘린더 밖 {payload['dates_off_calendar_total']}")
    if payload["write_counts"]:
        print(f"  write_through 합계: {payload['write_counts']}")
    for month in payload["months"][:6]:
        print(f"    {month['month']}: 신규 {month['dates_new']} 기보유 {month['dates_existing']}"
              f" 심볼 {month['symbols']} 행 {month['rows_min']}~{month['rows_max']}")
    if len(payload["months"]) > 6:
        print(f"    ... 총 {len(payload['months'])}개월")
    off = [d for m in report.months for d in m.dates_off_calendar]
    if off:
        print(f"  ⚠️ 캘린더가 거래일로 보지 않는 날짜에 데이터 존재: {off[:10]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
