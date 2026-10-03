"""One-shot market-context ingest: KIS quote TRs, KRX, ECOS or CNN → lake `features` (`plan/DAT.md` DAT-22).

    python -m stockbot_io.jobs.ingest_market_context --provider kis --set intraday \\
        --derive kr_fear_greed --lake-root data/lake/features --token-cache-dir data/state \\
        [--dry-run | --commit]
    python -m stockbot_io.jobs.ingest_market_context --provider kis --set daily \\
        --history-sessions 700 --derive kr_fear_greed --lake-root data/lake/features \\
        --token-cache-dir data/state --commit
    python -m stockbot_io.jobs.ingest_market_context --provider cnn --lake-root data/lake/features --commit
    python -m stockbot_io.jobs.ingest_market_context --provider krx [--history-sessions 725] \\
        [--bars-root data/lake/canonical] [--derive kr_fear_greed] --lake-root data/lake/features --commit
    python -m stockbot_io.jobs.ingest_market_context --provider ecos [--history-sessions 725] \\
        [--derive kr_fear_greed] --lake-root data/lake/features --commit
    python -m stockbot_io.jobs.ingest_market_context --provider kis_obs --set program_daily \\
        --set market_funds [--set fx_daily] [--set futures_daily --futures-code <code>] \\
        [--history-sessions 5] [--max-calls 300] --lake-root data/lake/features \\
        --token-cache-dir data/state --commit
    python -m stockbot_io.jobs.ingest_market_context --provider kis_obs --set overseas_index \\
        [--codes .DJI,COMP,SPX] --lake-root data/lake/features --token-cache-dir data/state --commit

Default is dry-run (manifest to stdout, nothing written). Exit 0 = success/dry-run (also when a set
produced no rows for a stated reason, e.g. a holiday or a closed window); 2 = provider or
normalisation failure (including a trading-day lookup that could not answer); 3 = lake failure.

KIS keys come from the environment variable names ``KIS_QUOTE_APP_KEY`` · ``KIS_QUOTE_APP_SECRET`` ·
``KIS_QUOTE_ENV`` · ``KIS_QUOTE_BASE_URL`` only (no env file is read); the token cache is the one
the legacy runner uses (``--token-cache-dir``, required for kis), so the per-key issuance limit is
shared, not doubled. Whether this run issued a token and any cache write failure land in the
manifest ``token`` field.

``--provider krx`` reads the KRX Open API options and KOSPI stock daily trading
(`stockbot_io.providers.kr.krx_market_context` — KOSPI200 put/call volumes, KOSPI advancers and
decliners at the close) one session per request, newest first, for the ``--history-sessions``
sessions before the run date (default 5 — a daily run asks the last five sessions again, so a day
not yet published in the morning is taken by a later run; days already in the lake merge as
re-observations; a backfill asks for more). A failed request is tried ``KRX_RETRIES`` more times.
The key comes from the environment variable ``--api-key-env`` names (``KRX_OPENAPI_KEY``; only
``KRX_*`` names); a day without rows (holiday, not yet published) is skipped with its reason, and a
run that finds no session at all is a provider failure (exit 2). The same KOSPI response also gives the
advancing and declining volume at the close. With ``--bars-root`` (the canonical lake) each fetched
session's KOSPI board is compared with the 52 weeks of daily bars before it for the counts of new
52-week highs and lows (`stockbot_io.derive.kr_highs_lows`); a session whose window the bars do not
cover for the whole board writes no row and says why (a later run looks again). Reading the bars is
read-only; a bars read failure keeps the collected rows and exits 3, like a failed derive.

``--provider ecos`` reads the Bank of Korea ECOS daily market rates (`stockbot_io.providers.kr.ecos_rates` —
KTB 3y, corporate AA- and BBB- 3y) for the date span covering ``--history-sessions`` sessions before the
run date (default 5, like krx: a late publication is taken by a later run). The key comes from
``--api-key-env`` (``BOK_API_KEY``; only ``BOK_*``/``ECOS_*`` names) and only lives in the URL path; no
row in the span is a provider failure (exit 2).

``--provider kis_obs`` collects observe-only market-scope series from TRs the bot did not use
(`stockbot_io.providers.kis_observe`, `plan/DAT.md` DAT-24): program trading (daily), market funds,
index futures, FX (KR sets) or overseas indices (US set) — every numeric response cell under its KIS
field name, no weight in any decision. One run = one market (the sets' market); the run date is
that market's local date, and a date is written only once its regular session closed plus a settle
margin before the response arrived (`kis_observe.SETTLE_MARGIN`). It refuses to run inside either
market's regular-session window (the runner shares the quote key's per-second budget) unless
``--allow-market-hours``, paces calls at ``KIS_OBSERVE_MIN_INTERVAL_S`` and stops at ``--max-calls``
(the remaining series are listed in ``skipped``). A series that fails (unknown code, refused TR)
is listed and the others go on; all series failing is a provider failure (exit 2).

``--derive kr_fear_greed`` computes the KOSPI fear-greed rows (`stockbot_io.derive.kr_fear_greed`)
from the committed ``MKT:KR`` history (the last ``HISTORY_MONTHS`` monthly partitions) plus this
run's rows, and commits them together.

A generation is a snapshot of its partition (one UTC month of one market), so every commit reads
the current generation and merges onto it: the first receipt of a key stands, a re-observation of
the same value is dropped, and a different value for a committed key is not written — it is listed
in the manifest ``skipped`` field (``features.v1`` cannot restate an instant). Several ``--set``
values run in one process and one commit per partition, so the sets never race each other. gc runs
after a durable commit under the same pin rules as the other jobs (``--pin-*``, ``--no-gc``).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import stockcore

from ..derive import kr_fear_greed, kr_highs_lows
from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..normalize.bars import NormalizeError
from ..normalize.features import NormalizedFeatures
from ..providers import kis_observe
from ..providers.base import ProviderError, RawBatch, RawRequest, source_revisions
from ..providers.kis import KisQuoteClient, QuoteCredentials
from ..providers.kr.ecos_rates import EcosRatesProvider
from ..providers.kr.kis_market_context import (
    DEFAULT_HISTORY_SESSIONS,
    SETS,
    KisMarketContextProvider,
)
from ..providers.kr.krx_market_context import (
    BoardQuote,
    KrxMarketContextProvider,
    board_quotes,
)
from ..providers.us.cnn_fear_greed import CnnFearGreedProvider

DATASET = "features"
EXIT_OK, EXIT_PROVIDER, EXIT_LAKE = 0, 2, 3
WRITER_ID = "stockbot_io.market_context"
KST = timezone(timedelta(hours=9))
#: 값 비교에 쓰는 열 — 같으면 재관측(수신 시각만 다름), 다르면 첫 수신과 충돌.
VALUE_COLUMNS = ("value_kind", "value", "value_raw", "value_scale", "quality")
#: manifest 에 옮겨 적는 충돌 줄 상한(나머지는 건수로).
MAX_CONFLICT_LINES = 50
#: `--derive` 가 읽는 이력 — 요청 달과 그 앞 달들(일봉 700거래일 ≈ 34개월을 덮는다).
HISTORY_MONTHS = 36
DERIVES = ("kr_fear_greed",)
#: KRX 일별 — 요청이 비는 날(휴장·미발행)을 건너뛰며 거슬러 가는 최대 평일 수의 배수.
KRX_ATTEMPTS_PER_SESSION = 2
#: KRX 호출 사이 쉼(초) — 한 번에 7MB 안팎이 오는 조회라 몰아서 부르지 않는다.
KRX_PAUSE_S = 0.2
#: krx·ecos 기본 거래일 수 — 매일 실행이 지난 5거래일을 다시 받아, 아침에 아직 발행되지 않은 날을 다음 실행이
#: 채운다. 산출의 일별 행이 이 원자료를 기다리는 창의 바탕이다(`kr_fear_greed.RECHECK_SESSIONS`).
RECHECK_DEFAULT_SESSIONS = kr_fear_greed.RECHECK_SESSIONS
#: 한 날짜 조회가 실패하면 더 시도하는 횟수와 쉼(초, 시도마다 늘린다).
KRX_RETRIES = 2
KRX_RETRY_S = 2.0
#: 키 환경변수(기본 이름, 허용 머리) — 다른 비밀(KIS 앱 시크릿 등)을 다른 원천으로 보내지 않게.
KEY_ENVS = {"krx": ("KRX_OPENAPI_KEY", ("KRX_",)), "ecos": ("BOK_API_KEY", ("BOK_", "ECOS_"))}
#: kis_obs 호출 간격(초) — 러너와 같은 앱키를 나눠 쓰므로 초당 8건 기록보다 낮게(≈6.7건) 머문다.
KIS_OBSERVE_MIN_INTERVAL_S = 0.15
PROVIDER_NAMES = {
    "kis": "kis_quote",
    "kis_obs": kis_observe.PROVIDER_ID,
    "cnn": "cnn_fear_greed",
    "krx": "krx_openapi",
    "ecos": "bok_ecos",
}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--provider", required=True, choices=["kis", "kis_obs", "cnn", "krx", "ecos"]
    )
    parser.add_argument(
        "--set",
        dest="sets",
        action="append",
        choices=[*SETS, *kis_observe.SETS],
        help=f"kis 묶음 {'·'.join(SETS)} · kis_obs 묶음 {'·'.join(kis_observe.SETS)}(여러 번 가능)",
    )
    parser.add_argument(
        "--codes",
        default=None,
        help="kis_obs fx_daily·overseas_index 의 KIS 코드(쉼표, 기본 = 모듈 기본 목록 — 실호출 전 값)",
    )
    parser.add_argument(
        "--futures-code", default=None, help="kis_obs futures_daily 의 선물 종목코드(기본 없음)"
    )
    parser.add_argument(
        "--max-calls",
        type=int,
        default=kis_observe.DEFAULT_MAX_CALLS,
        help="kis_obs 한 실행의 호출 상한(넘으면 남은 계열을 부르지 않는다)",
    )
    parser.add_argument(
        "--allow-market-hours",
        action="store_true",
        help="kis_obs 를 KR·US 정규장 창 안에서도 돌린다(휴장일 수동 실행용 — 러너와 키 예산 공유)",
    )
    parser.add_argument("--lake-root", required=True, help="lake features 루트(data/lake/features)")
    parser.add_argument(
        "--token-cache-dir", help="KIS 토큰 캐시 디렉터리(레거시 러너와 같은 data/state, kis 필수)"
    )
    parser.add_argument(
        "--history-sessions",
        type=int,
        default=None,
        help=(
            f"거슬러 받는 거래일 수 — kis daily 묶음(기본 {DEFAULT_HISTORY_SESSIONS}, 첫 채움 700) ·"
            f" krx·ecos(기본 {RECHECK_DEFAULT_SESSIONS}, 첫 채움 725)"
        ),
    )
    parser.add_argument(
        "--api-key-env",
        default=None,
        help=(
            "키를 담은 환경변수 이름 — krx 기본 KRX_OPENAPI_KEY(KRX_ 만) · ecos 기본 BOK_API_KEY(BOK_·ECOS_ 만)."
            " 값은 그 원천 요청에만 쓰고 출력·기록하지 않는다"
        ),
    )
    parser.add_argument(
        "--bars-root",
        default=None,
        help=(
            "krx: canonical lake 루트(data/lake/canonical) — 받은 거래일마다 KOSPI 52주 신고가·신저가 종목 수를"
            " 그 앞 52주 일봉으로 센다(읽기만). 생략 = 세지 않는다"
        ),
    )
    parser.add_argument(
        "--derive", dest="derives", action="append", choices=DERIVES, help="산출(여러 번 가능)"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


def key_of(row: dict[str, Any]) -> tuple[str, int, str, str]:
    return row["instrument_id"], int(row["ts_ns"]), row["feature_id"], row["feature_version"]


def merge_rows(
    existing: list[dict[str, Any]], incoming: list[dict[str, Any]]
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], int, list[str]]:
    """커밋된 행 + 새 행. 반환 = (스냅샷, 새로 들어간 행, 재관측 수, 충돌 줄).

    첫 수신이 남는다: 같은 키·같은 값은 재관측(수신 시각만 다름)이라 버리고, 같은 키·다른 값은 쓰지
    않고 충돌로 적는다 — 커밋된 행을 바꾸는 커밋은 바인딩이 거부한다(추가만 허용).
    """
    merged = list(existing)
    known = {key_of(row): row for row in existing}
    added: list[dict[str, Any]] = []
    reobserved = 0
    conflicts: list[str] = []
    for row in incoming:
        key = key_of(row)
        first = known.get(key)
        if first is None:
            merged.append(row)
            known[key] = row
            added.append(row)
        elif all(first[column] == row[column] for column in VALUE_COLUMNS):
            reobserved += 1
        else:
            conflicts.append(
                f"{row['feature_id']} @ {row['ts_ns']}: 첫 수신 "
                f"{_value_text(first)} 유지 — 새 값 {_value_text(row)} 은 쓰지 않음"
            )
    merged.sort(key=lambda row: (row["feature_id"], int(row["ts_ns"])))
    return merged, added, reobserved, conflicts


def krx_fetch(
    provider: KrxMarketContextProvider, request: RawRequest, sleep: Callable[[float], None]
) -> RawBatch:
    """한 날짜 — 실패하면 `KRX_RETRIES` 번 더(쉼을 늘리며), 그래도 실패하면 그 오류로 끝낸다."""
    attempt = 0
    while True:
        try:
            return provider.fetch(request)
        except ProviderError:
            attempt += 1
            if attempt > KRX_RETRIES:
                raise
            sleep(KRX_RETRY_S * attempt)


def history_partitions(market: str, started_ns: int) -> list[str]:
    """요청 달부터 `HISTORY_MONTHS` 개월 전까지의 시장 범위 파티션(오래된 것부터)."""
    moment = datetime.fromtimestamp(started_ns / 1_000_000_000, UTC)
    year, month = moment.year, moment.month
    out = []
    for _ in range(HISTORY_MONTHS):
        first = datetime(year, month, 1, tzinfo=UTC)
        out.append(stockcore.market_features_partition(market, int(first.timestamp()) * 10**9))
        year, month = (year, month - 1) if month > 1 else (year - 1, 12)
    return out[::-1]


def read_committed(lake_root: Path, partitions: Sequence[str]) -> list[dict[str, Any]]:
    """커밋된 행(없는 파티션은 건너뛴다). 격리된 파일이 있으면 이력을 믿을 수 없어 실패다."""
    rows: list[dict[str, Any]] = []
    for partition in partitions:
        current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
        if current is None:
            continue
        outcome = stockcore.lake_read_features(str(lake_root), partition)
        if outcome["quarantined"] or outcome["generation"] != current:
            raise RuntimeError(
                f"{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다"
            )
        rows.extend(outcome["rows"])
    return rows


def _value_text(row: dict[str, Any]) -> str:
    if row["value"] is not None:
        return repr(row["value"])
    if row["value_raw"] is not None:
        return f"{row['value_raw']}e-{row['value_scale']}"
    return row["quality"]


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: dict[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            # Windows 콘솔(cp949)이 manifest 의 문자 하나 때문에 job 을 죽이지 않게.
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    if args.provider in ("kis", "kis_obs") and not args.sets:
        print(
            f"[ingest_market_context] --provider {args.provider} 는 --set 이 필요하다",
            file=sys.stderr,
        )
        return EXIT_PROVIDER
    allowed_sets = {"kis": SETS, "kis_obs": kis_observe.SETS}.get(args.provider, ())
    foreign = sorted(set(args.sets or ()) - set(allowed_sets))
    if args.provider in ("kis", "kis_obs") and foreign:
        print(
            f"[ingest_market_context] --provider {args.provider} 의 묶음이 아니다: {', '.join(foreign)}",
            file=sys.stderr,
        )
        return EXIT_PROVIDER
    if args.provider != "kis_obs" and (args.codes or args.futures_code or args.allow_market_hours):
        print(
            "[ingest_market_context] --codes·--futures-code·--allow-market-hours 는 kis_obs 전용이다",
            file=sys.stderr,
        )
        return EXIT_PROVIDER
    if args.provider == "kis_obs":
        markets = {kis_observe.SET_MARKET[name] for name in args.sets}
        if len(markets) != 1:
            print(
                "[ingest_market_context] kis_obs 한 실행 = 한 시장 — KR 묶음과 US 묶음을 나눠 돌린다",
                file=sys.stderr,
            )
            return EXIT_PROVIDER
        if args.derives:
            print("[ingest_market_context] --derive 는 kis·krx·ecos 전용이다", file=sys.stderr)
            return EXIT_PROVIDER
        if args.max_calls < 1:
            print("[ingest_market_context] --max-calls 는 1 이상이어야 한다", file=sys.stderr)
            return EXIT_PROVIDER
    if args.provider in ("kis", "kis_obs") and not args.token_cache_dir:
        # 캐시 없이 돌면 실행마다 발급한다 — 발급 한도(분당 1회)를 레거시 러너와 나눠 쓰지 못한다.
        print(
            f"[ingest_market_context] --provider {args.provider} 는 --token-cache-dir 이 필요하다",
            file=sys.stderr,
        )
        return EXIT_PROVIDER
    if args.provider == "cnn" and (args.sets or args.derives):
        print("[ingest_market_context] --set·--derive 는 kis·krx·ecos 전용이다", file=sys.stderr)
        return EXIT_PROVIDER
    if args.provider in ("krx", "ecos") and args.sets:
        print("[ingest_market_context] --set 은 kis 전용이다", file=sys.stderr)
        return EXIT_PROVIDER
    if args.bars_root is not None and args.provider != "krx":
        print("[ingest_market_context] --bars-root 는 krx 전용이다", file=sys.stderr)
        return EXIT_PROVIDER
    key_env = ""
    if args.provider in KEY_ENVS:
        default_env, prefixes = KEY_ENVS[args.provider]
        key_env = args.api_key_env or default_env
        if not key_env.startswith(prefixes):
            print(
                f"[ingest_market_context] --api-key-env 는 {'·'.join(prefixes)} 로 시작해야 한다",
                file=sys.stderr,
            )
            return EXIT_PROVIDER
    if args.history_sessions is not None and args.history_sessions < 1:
        print("[ingest_market_context] --history-sessions 는 1 이상이어야 한다", file=sys.stderr)
        return EXIT_PROVIDER
    lake_root = Path(args.lake_root)
    if lake_root.name != DATASET or lake_root.parent.name != "lake":
        # canonical 루트를 주면 lake/canonical/features 가 생긴다 — features 는 lake/features 에만.
        print(
            f"[ingest_market_context] --lake-root 는 …/lake/{DATASET} 여야 한다: {lake_root}",
            file=sys.stderr,
        )
        return EXIT_LAKE
    started = now_ns()
    if args.provider == "kis_obs":
        market = kis_observe.SET_MARKET[args.sets[0]]
        date_iso = kis_observe.local_date_iso(market, started)
    else:
        market = "US" if args.provider == "cnn" else "KR"
        zone = KST if market == "KR" else UTC
        date_iso = datetime.fromtimestamp(started / 1_000_000_000, zone).date().isoformat()
    sets = {"krx": ["options+stocks"], "ecos": ["rates"]}.get(args.provider, args.sets or [])
    timeframe = "+".join([*sets, *(args.derives or [])]) or "cnn"
    provider_name = PROVIDER_NAMES[args.provider]
    version = {
        "kis": KisMarketContextProvider.version,
        "kis_obs": kis_observe.KisObserveProvider.version,
        "cnn": CnnFearGreedProvider.version,
        "krx": KrxMarketContextProvider.version,
        "ecos": EcosRatesProvider.version,
    }[args.provider]
    report = NormalizedFeatures()
    #: krx + --bars-root: 받은 거래일 → 그날 KOSPI 보드(52주 신고가·신저가 산출 입력).
    quotes_by_day: dict[str, list[BoardQuote]] = {}
    # 계보: 실행 전체(job manifest) · 파티션마다 그 파티션 행을 만든 원문만(커밋 generation).
    revisions: list[str] = []
    lineage: dict[str, set[str]] = {}
    token: dict[str, Any] | None = None

    def collected(raw: RawBatch, rows: list[dict[str, Any]]) -> None:
        batch = source_revisions(raw)
        revisions.extend(batch)
        for row in rows:
            partition = stockcore.market_features_partition(market, row["ts_ns"])
            lineage.setdefault(partition, set()).update(batch)

    def emit(code, rows, partition="", *, generation=None, gc=None, error=None, skipped=None):
        # rows = dry-run 이면 만든 행, 커밋이면 새로 들어간 행(재관측·충돌 제외).
        manifest = JobManifest(
            job_id=f"market-context-{args.provider}-{started}-{uuid.uuid4().hex}",
            provider=provider_name,
            version=version,
            market=market,
            timeframe=timeframe,
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=len(rows),
            generation=generation,
            committed=generation is not None,
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=code,
            source_revisions=sorted(set(revisions)),
            degraded_rows=sum(row["quality"] == "DEGRADED" for row in rows),
            id_scheme="market_scope",
            skipped=list(report.skipped if skipped is None else skipped),
            gc=gc,
            token=token,
            error=error,
        )
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
        else:
            try:
                manifest_file = write_manifest(lake_root, manifest)
            except OSError:
                print("[ingest_market_context] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            # manifest= 끝 칸: 예약작업 래퍼가 그 파일을 읽어 행 수·skipped 를 작업 로그에 남긴다.
            print(
                f"[ingest_market_context] {partition or '-'} rows={len(rows)} "
                f"generation={generation} exit={code} manifest={manifest_file}"
            )
        if error:
            print(f"[ingest_market_context] {error}", file=sys.stderr)
        return code

    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            if args.provider == "kis":
                kis = KisQuoteClient(
                    QuoteCredentials.from_env(environ),
                    http_client,
                    token_cache_dir=Path(args.token_cache_dir),
                    sleep=sleep,
                )
                try:
                    for feature_set in args.sets:
                        provider = KisMarketContextProvider(
                            kis,
                            feature_set=feature_set,
                            now_ns=now_ns,
                            history_sessions=args.history_sessions or DEFAULT_HISTORY_SESSIONS,
                        )
                        raw = provider.fetch(RawRequest(market, date_iso))
                        part = provider.normalize_report(raw)
                        report.rows.extend(part.rows)
                        report.skipped.extend(part.skipped)
                        collected(raw, part.rows)
                finally:
                    token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
                    if kis.cache_error:
                        print(
                            f"[ingest_market_context] KIS 토큰 캐시 저장 실패({kis.cache_error})"
                            " — 다음 실행이 다시 발급한다",
                            file=sys.stderr,
                        )
            elif args.provider == "kis_obs":
                window = None if args.allow_market_hours else kis_observe.runner_window(started)
                if window is not None:
                    raise ProviderError(window)
                kis = KisQuoteClient(
                    QuoteCredentials.from_env(environ),
                    http_client,
                    token_cache_dir=Path(args.token_cache_dir),
                    sleep=sleep,
                    min_interval_s=KIS_OBSERVE_MIN_INTERVAL_S,
                )
                budget = kis_observe.CallBudget(args.max_calls)
                codes = (
                    tuple(code.strip() for code in args.codes.split(",") if code.strip())
                    if args.codes
                    else None
                )
                try:
                    for feature_set in args.sets:
                        provider = kis_observe.KisObserveProvider(
                            kis,
                            feature_set=feature_set,
                            budget=budget,
                            now_ns=now_ns,
                            history_sessions=args.history_sessions
                            or kis_observe.DEFAULT_HISTORY_SESSIONS,
                            codes=codes,
                            futures_code=args.futures_code,
                        )
                        raw = provider.fetch(RawRequest(market, date_iso))
                        part = provider.normalize_report(raw)
                        report.rows.extend(part.rows)
                        report.skipped.extend(part.skipped)
                        collected(raw, part.rows)
                finally:
                    token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
                    report.skipped.append(f"kis_obs 호출 {budget.used}/{budget.limit}회")
            elif args.provider == "krx":
                env = os.environ if environ is None else environ
                krx = KrxMarketContextProvider(env.get(key_env, ""), http_client, now_ns=now_ns)
                want = args.history_sessions or RECHECK_DEFAULT_SESSIONS
                day = datetime.fromisoformat(date_iso).date() - timedelta(days=1)
                got = tries = 0
                # 한 날짜씩 받아 곧바로 행으로 줄인다(원문을 모아 두지 않는다 — 하루 7MB 안팎).
                while got < want and tries < want * KRX_ATTEMPTS_PER_SESSION + 10:
                    if day.weekday() < 5:
                        if tries:
                            sleep(KRX_PAUSE_S)
                        raw = krx_fetch(krx, RawRequest(market, day.isoformat()), sleep)
                        part = krx.normalize_report(raw)
                        report.rows.extend(part.rows)
                        report.skipped.extend(part.skipped)
                        collected(raw, part.rows)
                        if args.bars_root is not None:
                            # 원문은 버리고 52주 비교에 쓰는 종목별 네 값만 남긴다.
                            quotes_by_day[day.isoformat()] = board_quotes(raw)
                        got += bool(part.rows)
                        tries += 1
                    day -= timedelta(days=1)
                if not got:
                    raise ProviderError(
                        f"KRX 일별 0거래일 — 평일 {tries}번이 모두 빈 응답(휴장·미발행이 이만큼"
                        " 이어질 수 없다: 원천·키 확인)"
                    )
                if got < want:
                    report.skipped.append(
                        f"KRX 일별 {got}/{want}거래일만 받음 — 평일 {tries}번 시도"
                    )
            elif args.provider == "ecos":
                env = os.environ if environ is None else environ
                ecos = EcosRatesProvider(
                    env.get(key_env, ""),
                    http_client,
                    history_sessions=args.history_sessions or RECHECK_DEFAULT_SESSIONS,
                    now_ns=now_ns,
                )
                raw = ecos.fetch(RawRequest(market, date_iso))
                part = ecos.normalize_report(raw)
                report.rows.extend(part.rows)
                report.skipped.extend(part.skipped)
                collected(raw, part.rows)
                if not part.rows:
                    start, end = ecos.span(RawRequest(market, date_iso))
                    raise ProviderError(f"ECOS 금리 0행({start}~{end}) — 원천·키 확인")
            else:
                provider = CnnFearGreedProvider(http_client, now_ns=now_ns)
                raw = provider.fetch(RawRequest(market, date_iso))
                report = provider.normalize_report(raw)
                collected(raw, report.rows)
            groups: dict[str, list[dict[str, Any]]] = {}
            for row in report.rows:
                partition = stockcore.market_features_partition(market, row["ts_ns"])
                groups.setdefault(partition, []).append(row)
        except (ProviderError, NormalizeError, ValueError, OverflowError) as exc:
            # ProviderError·NormalizeError 문구에는 키·토큰이 없다(생성 지점이 TR·HTTP·msg_cd 만 싣는다).
            return emit(EXIT_PROVIDER, [], error=f"{type(exc).__name__}: {exc}")

        # 산출이 실패해도 이번 실행이 받은 행은 커밋한다(5분 스냅샷은 다시 받을 수 없다) — 실패는
        # skipped · stderr 에 남기고 종료코드 3 으로 알린다.
        derive_error: str | None = None
        if args.provider == "krx" and args.bars_root is None:
            report.skipped.append(
                f"{kr_highs_lows.HIGH_ID}·{kr_highs_lows.LOW_ID}: --bars-root 없음 — 52주 신고가·신저가를 세지 않음"
            )
        elif quotes_by_day:
            try:
                counted = kr_highs_lows.derive_rows(Path(args.bars_root), quotes_by_day, now_ns())
            except (ValueError, RuntimeError, OSError) as exc:
                derive_error = f"52주 신고가·신저가 {type(exc).__name__}: {exc}"
                print(f"[ingest_market_context] {derive_error}", file=sys.stderr)
                report.skipped.append(
                    f"{derive_error} — 이번 실행의 신고가·신저가 행 없음(수집 행은 커밋)"
                )
            else:
                report.rows.extend(counted.rows)
                report.skipped.extend(counted.skipped)
                for row in counted.rows:
                    partition = stockcore.market_features_partition(market, row["ts_ns"])
                    groups.setdefault(partition, []).append(row)
        if args.derives:
            try:
                committed = read_committed(lake_root, history_partitions(market, started))
                derived = kr_fear_greed.derive(committed, report.rows, now_ns())
            except (ValueError, RuntimeError, OSError) as exc:
                derive_error = f"derive {type(exc).__name__}: {exc}" + (
                    f" · {derive_error}" if derive_error else ""
                )
                print(f"[ingest_market_context] {derive_error}", file=sys.stderr)
                report.skipped.append(
                    f"{derive_error} — 이번 실행의 공포·탐욕 행 없음(수집 행은 커밋)"
                )
            else:
                report.rows.extend(derived.rows)
                report.skipped.extend(derived.skipped)
                for row in derived.rows:
                    partition = stockcore.market_features_partition(market, row["ts_ns"])
                    groups.setdefault(partition, []).append(row)
        final = EXIT_LAKE if derive_error else EXIT_OK

        if not groups:
            return emit(final, [], error=derive_error)
        if args.dry_run:
            codes = [emit(EXIT_OK, rows, partition) for partition, rows in sorted(groups.items())]
            return max([final, *codes])

        for partition, rows in sorted(groups.items()):
            try:
                current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
                existing: list[dict[str, Any]] = []
                committed_revisions: list[str] = []
                if current is not None:
                    outcome = stockcore.lake_read_features(str(lake_root), partition)
                    if outcome["quarantined"] or outcome["generation"] != current:
                        raise RuntimeError("격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
                    existing = outcome["rows"]
                    committed_revisions = outcome["source_revisions"]
                snapshot, added, reobserved, conflicts = merge_rows(existing, rows)
                skipped = list(report.skipped)
                if reobserved:
                    skipped.append(f"재관측 {reobserved}행 — 같은 값, 첫 수신 유지")
                skipped.extend(conflicts[:MAX_CONFLICT_LINES])
                if len(conflicts) > MAX_CONFLICT_LINES:
                    skipped.append(
                        f"충돌 {len(conflicts) - MAX_CONFLICT_LINES}행 더 — 첫 수신 유지"
                    )
                generation = None
                if added:
                    result = stockcore.lake_commit_features(
                        str(lake_root),
                        partition,
                        snapshot,
                        writer_id=WRITER_ID,
                        source_revisions=sorted(
                            lineage.get(partition, set()) | set(committed_revisions)
                        ),
                        expected_prev=current or 0,
                    )
                    generation = int(result["generation"])
            except (ValueError, RuntimeError, OSError) as exc:
                # rows = 들어간 행 수(0) — 넣으려던 수는 사유에.
                return emit(
                    EXIT_LAKE,
                    [],
                    partition,
                    error=f"{type(exc).__name__}: {exc} (넣으려던 행 {len(rows)})",
                )
            gc_report = (
                run_partition_gc(
                    lake_root,
                    DATASET,
                    partition,
                    label="ingest_market_context",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                )
                if added and not args.no_gc
                else None
            )
            # rows = 이번에 새로 들어간 행 수. 추가가 없으면 커밋도 새 generation 도 없다(재관측·충돌뿐).
            code = emit(
                EXIT_OK, added, partition, generation=generation, gc=gc_report, skipped=skipped
            )
            if code:
                return code
        return final
    finally:
        if owned:
            http_client.close()


if __name__ == "__main__":
    raise SystemExit(main())
