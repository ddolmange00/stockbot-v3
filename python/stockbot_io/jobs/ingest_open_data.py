"""One-shot observe-only open/free source ingest (`plan/DAT.md` DAT-24 second half, trading weight 0) → lake
``events`` · ``features`` · ``fundamentals`` · ``relations``.

    python -m stockbot_io.jobs.ingest_open_data --source <name> \\
        --canonical-root data/lake/canonical --features-root data/lake/features \\
        --symbol-master data/lake/canonical --state-dir data/state [--dry-run | --commit] [source options]

| ``--source`` | what | lake |
|---|---|---|
| ``luxalgo_mt`` | LuxAlgo market-trackers-data daily deltas (Form 3/4/5, 13F, congress, Fed, FDA, trials, contracts, grants, lobbying, Reg SHO short volume, wiki pageviews, COT) | events · features |
| ``cftc_cot`` | CFTC legacy futures-only COT (public Socrata) | features ``MKT:US`` |
| ``sec_fsds`` | SEC Financial Statement (and Notes) data sets, as filed (no ``--period``: quarters from the SEC list + ledger) | fundamentals |
| ``sec_nport`` | SEC N-PORT data sets (fund/ETF holdings; no ``--period``: same quarter rule) | relations · features |
| ``finra_shint`` | FINRA equity short interest (twice a month, public settlement-date files) | features |
| ``cboe`` | Cboe index history CSVs (VIX family) + put/call archive | features ``MKT:US`` |
| ``av_estimates`` | Alpha Vantage EARNINGS_ESTIMATES (needs the budget-ledger adapter → run through data_jobs) | events |
| ``hp_tnic3`` · ``hp_vtnic10`` | Hoberg-Phillips TNIC-3 / Fresard-Hoberg-Phillips VTNIC 10% | relations |
| ``sampoq_sc`` | Sampoq 10-K supply-chain graph (CC BY 4.0) | relations |
| ``kofia`` | KOFIA statistics via data.go.kr 15094809 (credit balance, market funds) | features ``MKT:KR`` |
| ``ksd_slb`` | KSD securities lending via data.go.kr 15157426 (rank + per-ISIN history) | features |

Meaning, availability rule and history shape of each source: its provider module. Instrument rows are keyed by the
symbol-master id, resolved once at the run's start; a row that needs an id the master cannot resolve is not
written and is listed in the manifest (``unresolved_symbols``). ``--commit`` therefore needs ``--symbol-master``.
Merge per dataset: events = same source identity same payload → re-observation, different → next revision;
relations = same logical edge same content → re-observation, different → next revision; fundamentals = same
logical fact same value → re-observation, different value from a later filing → next revision (as filed);
features = first receipt stands. Committed rows are never rewritten. One manifest per committed partition.

Exit 0 = success/dry-run, 2 = provider failure / nothing usable, 3 = lake failure. Keys come only from the
environment variable *names* given (``--api-key-env``, ``--sec-user-agent-env``, …); values never reach a log,
a lineage string or a manifest.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Iterable, Mapping, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any

import httpx
import stockcore

from .. import events_layout
from ..manifest import JobManifest, add_gc_arguments, write_manifest
from ..providers.base import ProviderError
from ..providers.kis_observe import ZONES
from ..providers.open_data import Collected
from ..providers.public_http import PublicHttp
from ..providers.symbols import resolve_many
from ..universe import US_DEFAULT_UNIVERSE, load_universe
from ._open_commit import PartitionOutcome, commit_partition, lineage_of

EXIT_OK, EXIT_PROVIDER, EXIT_LAKE = 0, 2, 3
WRITER = "stockbot_io.ingest_open_data"
MAX_UNRESOLVED_LINES = 500
SOURCES = (
    "luxalgo_mt",
    "cftc_cot",
    "sec_fsds",
    "sec_nport",
    "finra_shint",
    "cboe",
    "av_estimates",
    "hp_tnic3",
    "hp_vtnic10",
    "sampoq_sc",
    "kofia",
    "ksd_slb",
)
SEC_SOURCES = ("sec_fsds", "sec_nport")
#: events 를 쓰는 원천 — 옛 배치 이관 확인 대상.
EVENT_SOURCES = ("luxalgo_mt", "av_estimates")
SEC_TICKERS_URL = "https://www.sec.gov/files/company_tickers.json"
SEC_TICKERS_EXCHANGE_URL = "https://www.sec.gov/files/company_tickers_exchange.json"


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("--source", required=True, choices=SOURCES)
    p.add_argument(
        "--canonical-root", required=True, help="…/lake/canonical (events·fundamentals·relations)"
    )
    p.add_argument("--features-root", required=True, help="…/lake/features")
    p.add_argument("--symbol-master", default=None, help="symbol master lake 루트(canonical)")
    p.add_argument("--symbol-provider", default="kis")
    p.add_argument(
        "--state-dir",
        required=True,
        help="캐시(내려받은 zip·SQLite 임시)는 <state>/open_data/<source>/",
    )
    p.add_argument(
        "--force-merge", action="store_true", help="relations: 같은 릴리스라도 다시 읽고 병합"
    )
    # 원천별
    p.add_argument("--datasets", default=None, help="luxalgo_mt 묶음(쉼표)")
    p.add_argument(
        "--days",
        type=int,
        default=None,
        help="luxalgo_mt 수집일 · finra 결제일 창 · kofia/ksd 기준일 창",
    )
    p.add_argument("--weeks", type=int, default=None, help="cftc_cot 보고 주 창")
    p.add_argument(
        "--period",
        default=None,
        help="sec_fsds 2026q2 · fsn 2026_08 · sec_nport 2026q2 (생략 = SEC 게시 목록 + 받은 분기 원장으로 판정)",
    )
    p.add_argument(
        "--backfill-quarters",
        type=int,
        default=None,
        help="sec_fsds/sec_nport --period 생략 때: 최근 게시 분기 앞으로 몇 분기까지(기본 fsds 8 · nport 4)",
    )
    p.add_argument(
        "--max-quarters",
        type=int,
        default=None,
        help="sec_fsds/sec_nport --period 생략 때: 한 실행에 받는 분기 수(기본 fsds 9 · nport 5 = 첫 실행에 기본 범위 전부)",
    )
    p.add_argument("--dataset", default="fsds", choices=("fsds", "fsn"))
    p.add_argument("--all-tags", action="store_true")
    p.add_argument("--with-comparatives", action="store_true")
    p.add_argument("--all-filers", action="store_true")
    p.add_argument(
        "--universe", default=None, help="US 범위 유니버스(stockbot_universe.v1, 기본 = 패키지 US)"
    )
    p.add_argument("--symbols", default=None, help="추가·우선 종목(쉼표, 순서 = 우선순위)")
    p.add_argument("--keep-cache", action="store_true")
    p.add_argument(
        "--since-days", type=int, default=None, help="cboe: 이 날수 안의 날짜만(기본 10)"
    )
    p.add_argument("--backfill", action="store_true", help="cboe·kofia: 전 구간")
    p.add_argument("--indices", default=None, help="cboe 지수(쉼표)")
    p.add_argument("--pc-files", default=None, help="cboe P/C 파일(쉼표)")
    p.add_argument("--min-year", type=int, default=None, help="hp_*: 이 해부터(기본 = 마지막 해만)")
    p.add_argument("--resolved-only", action="store_true")
    p.add_argument(
        "--top-k", type=int, default=None, help="hp_vtnic10: gvkey1 마다 상위 K(0 = 전부)"
    )
    p.add_argument(
        "--gvkey-map", default=None, help="hp_*: gvkey 크로스워크 CSV(gvkey + ticker|cik)"
    )
    p.add_argument(
        "--api-key-env",
        default=None,
        help="av_estimates ALPHA_VANTAGE_API_KEY · kofia/ksd DATA_GO_KR_API_KEY",
    )
    p.add_argument("--sec-user-agent-env", default="SEC_USER_AGENT")
    p.add_argument("--sets", default=None, help="kofia credit,funds · ksd_slb kr_slb_rank,kr_slb")
    p.add_argument("--isins", default=None, help="ksd_slb 종목별 이력 ISIN(쉼표)")
    p.add_argument(
        "--krx-isin", action="store_true", help="ksd_slb: KRX 종목기본정보로 ISIN↔단축코드 표"
    )
    p.add_argument("--all-isins", action="store_true")
    p.add_argument("--krx-key-env", default="KRX_OPENAPI_KEY")
    p.add_argument("--max-calls", type=int, default=None)
    p.add_argument(
        "--av-progress",
        default=None,
        help="av_estimates 진행 기록(기본 <state>/open_data/av_estimates/progress.json)",
    )
    p.add_argument(
        "--fresh-days",
        type=int,
        default=None,
        help="av_estimates: 이 날수 안에 받은 종목은 건너뜀(기본 7, 0 = 전부)",
    )
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    p.set_defaults(dry_run=True)
    add_gc_arguments(p)
    return p


def _csv(text: str | None) -> list[str]:
    return [t.strip() for t in (text or "").split(",") if t.strip()]


def _get_json(http: PublicHttp, url: str) -> Any:
    fetched = http.get(url)
    try:
        return json.loads((fetched.body or b"").decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise ProviderError(f"{fetched.url_label}: JSON 이 아니다") from None


def _secret(
    env: Mapping[str, str], name: str | None, *, prefixes: tuple[str, ...], what: str
) -> str:
    if not name:
        raise ProviderError(f"{what}: 키 환경변수 이름이 없다")
    if not name.startswith(prefixes):
        raise ProviderError(f"{what}: 키 환경변수 이름은 {'/'.join(prefixes)} 로 시작해야 한다")
    return (env.get(name) or "").strip()


def build_source(
    args: argparse.Namespace,
    http: PublicHttp,
    env: Mapping[str, str],
    now_ns: Callable[[], int],
    started: int,
    resolver: Callable[[Iterable[str]], dict[str, str]],
    ledger: Any,
    client: httpx.Client,
    sleep: Callable[[float], None] = time.sleep,
    resolver_at: Callable[[Iterable[str], int], dict[str, str]] | None = None,
) -> Any:
    cache = Path(args.state_dir) / "open_data" / args.source
    name = args.source
    if name == "luxalgo_mt":
        from ..providers.us.market_trackers import DEFAULT_DAYS, MarketTrackersSource

        return MarketTrackersSource(
            http,
            datasets=_csv(args.datasets) or None,
            days=args.days or DEFAULT_DAYS,
            now_ns=now_ns,
        )
    if name == "cftc_cot":
        from ..providers.us.cftc_cot import DEFAULT_WEEKS, CftcCotSource

        return CftcCotSource(http, weeks=args.weeks or DEFAULT_WEEKS, now_ns=now_ns)
    if name == "finra_shint":
        from ..providers.us.finra_short_interest import DEFAULT_DAYS, FinraShortInterestSource

        return FinraShortInterestSource(http, days=args.days or DEFAULT_DAYS, now_ns=now_ns)
    if name == "cboe":
        from ..providers.us.cboe_history import (
            DEFAULT_INDICES,
            DEFAULT_PC,
            DEFAULT_SINCE_DAYS,
            CboeHistorySource,
        )

        since = None if args.backfill else (args.since_days or DEFAULT_SINCE_DAYS)
        return CboeHistorySource(
            http,
            indices=_csv(args.indices) or DEFAULT_INDICES,
            pc_files=_csv(args.pc_files) or DEFAULT_PC,
            since_days=since,
            now_ns=now_ns,
        )
    if name == "av_estimates":
        from ..providers.us.av_estimates import DEFAULT_FRESH_DAYS, AvEstimatesSource

        key = _secret(
            env,
            args.api_key_env or "ALPHA_VANTAGE_API_KEY",
            prefixes=("ALPHA_VANTAGE_",),
            what=name,
        )
        symbols = _csv(args.symbols) or [
            m.symbol for m in load_universe(args.universe or US_DEFAULT_UNIVERSE).members
        ]
        return AvEstimatesSource(
            http,
            api_key=key,
            symbols=symbols,
            ledger=ledger,
            now_ns=now_ns,
            progress=Path(args.av_progress) if args.av_progress else cache / "progress.json",
            fresh_days=DEFAULT_FRESH_DAYS if args.fresh_days is None else args.fresh_days,
            sleep=sleep,
        )
    if name in ("hp_tnic3", "hp_vtnic10"):
        from ..providers.us.relations_sources import (
            DEFAULT_TOP_K,
            HobergPhillipsSource,
            read_gvkey_map,
        )

        ids: dict[str, str] = {}
        if args.gvkey_map:
            mapping = read_gvkey_map(Path(args.gvkey_map))
            if any(m["cik"] and not m["ticker"] for m in mapping):
                from ..providers.us.sec_fsds import cik_ticker_map

                ciks = cik_ticker_map(_get_json(http, SEC_TICKERS_URL))
                for m in mapping:
                    if not m["ticker"] and m["cik"].isdigit() and ciks.get(int(m["cik"])):
                        m["ticker"] = ciks[int(m["cik"])][0]
            resolved = resolver({m["ticker"] for m in mapping if m["ticker"]})
            ids = {m["gvkey"]: resolved[m["ticker"]] for m in mapping if m["ticker"] in resolved}
        top_k = DEFAULT_TOP_K if args.top_k is None else args.top_k
        return HobergPhillipsSource(
            http,
            name,
            cache_dir=cache,
            gvkey_ids=ids,
            min_year=args.min_year,
            resolved_only=args.resolved_only,
            top_k=top_k,
            keep_cache=args.keep_cache,
            now_ns=now_ns,
        )
    if name == "sampoq_sc":
        from ..providers.us.relations_sources import SampoqSource, cik_exchange_map

        cik_tickers: dict[int, list[str]] = {}
        exchanges: dict[str, str] = {}
        notes: list[str] = []
        agent = (env.get(args.sec_user_agent_env) or "").strip()
        if not agent:
            notes.append(
                f"sampoq_sc: SEC User-Agent({args.sec_user_agent_env}) 없음 — CIK→티커 보조 판정 없이 Sampoq 티커로만"
            )
        else:
            # SEC 연락처 User-Agent 는 SEC 에만 보낸다(Hugging Face 요청은 기본 User-Agent).
            sec = PublicHttp(
                client, user_agent=agent, min_interval_s=0.12, sleep=sleep, now_ns=now_ns
            )
            try:
                cik_tickers, exchanges = cik_exchange_map(_get_json(sec, SEC_TICKERS_EXCHANGE_URL))
            except ProviderError as exc:
                notes.append(f"sampoq_sc: SEC 티커 목록 실패({exc}) — CIK→티커 보조 판정 없이")
        return SampoqSource(
            http,
            now_ns=now_ns,
            resolve_at=resolver_at,
            cik_tickers=cik_tickers,
            exchanges=exchanges,
            notes=notes,
        )
    if name == "sec_fsds":
        from ..providers.us.sec_fsds import SecFsdsSource, cik_ticker_map

        if not args.period:
            raise ProviderError("sec_fsds --dataset fsn: --period 필요(예: 2026_08)")
        ciks = cik_ticker_map(_get_json(http, SEC_TICKERS_URL))
        wanted: dict[str, str | None] | None
        if args.all_filers:
            wanted = None
        else:
            universe = load_universe(args.universe or US_DEFAULT_UNIVERSE)
            wanted = {m.symbol: m.kis_excd for m in universe.members}
            wanted.update({s.upper(): None for s in _csv(args.symbols) if s.upper() not in wanted})
        return SecFsdsSource(
            http,
            period=args.period,
            dataset=args.dataset,
            cache_dir=cache,
            cik_tickers=ciks,
            wanted=wanted,
            all_tags=args.all_tags,
            with_comparatives=args.with_comparatives,
            keep_cache=args.keep_cache,
            now_ns=now_ns,
        )
    if name == "sec_nport":
        from ..providers.us.sec_nport import MF_TICKERS_URL, SecNportSource, series_ticker_map

        if not args.period:
            raise ProviderError("sec_nport: --period 필요(예: 2026q2)")
        series = series_ticker_map(_get_json(http, MF_TICKERS_URL))
        return SecNportSource(
            http,
            period=args.period,
            cache_dir=cache,
            series_tickers=series,
            fund_resolver=resolver,
            keep_cache=args.keep_cache,
            now_ns=now_ns,
        )
    if name == "kofia":
        from ..providers.kr.kofia_stats import DEFAULT_DAYS, OPERATIONS, KofiaStatsSource

        key = _secret(
            env,
            args.api_key_env or "DATA_GO_KR_API_KEY",
            prefixes=("DATA_GO_KR_", "CUSTOMS_"),
            what=name,
        )
        return KofiaStatsSource(
            http,
            service_key=key,
            sets=tuple(_csv(args.sets) or OPERATIONS),
            days=args.days or DEFAULT_DAYS,
            backfill=args.backfill,
            now_ns=now_ns,
        )
    if name == "ksd_slb":
        from ..providers.kr.ksd_lending import DEFAULT_DAYS, KsdLendingSource, isin_map_from_krx

        key = _secret(
            env,
            args.api_key_env or "DATA_GO_KR_API_KEY",
            prefixes=("DATA_GO_KR_", "CUSTOMS_"),
            what=name,
        )
        isin_map: dict[str, str] = {}
        if args.krx_isin or args.all_isins:
            from ..providers.kr.krx_daily import ROWS_KEY, fetch_block
            from ..providers.kr.listing_dates import KRX_ENDPOINTS

            krx_key = _secret(env, args.krx_key_env, prefixes=("KRX_",), what="ksd_slb --krx-isin")
            if not krx_key:
                raise ProviderError("ksd_slb --krx-isin: KRX 키 환경변수가 비었다")
            day = datetime.fromtimestamp(started / 1e9, ZONES["KR"]).date() - timedelta(days=1)
            while day.weekday() >= 5:
                day -= timedelta(days=1)
            blocks = {}
            for endpoint in KRX_ENDPOINTS:
                payload = fetch_block(
                    client,
                    krx_key,
                    endpoint,
                    {"basDd": day.strftime("%Y%m%d")},
                    timeout_s=30.0,
                    now_ns=now_ns,
                )
                blocks[endpoint] = payload.body[ROWS_KEY]
            isin_map = isin_map_from_krx(blocks)
        return KsdLendingSource(
            http,
            service_key=key,
            sets=_csv(args.sets) or ("kr_slb_rank", "kr_slb"),
            days=args.days or DEFAULT_DAYS,
            isin_map=isin_map,
            isins=_csv(args.isins),
            all_isins=args.all_isins,
            max_calls=args.max_calls or 3_000,
            now_ns=now_ns,
        )
    raise ProviderError(f"모르는 원천 {name}")


def _http_for(args, env: Mapping[str, str], client: httpx.Client, sleep, now_ns) -> PublicHttp:
    secrets = [v for k, v in env.items() if k.endswith(("_KEY", "_SECRET", "_TOKEN")) and v]
    if args.source in SEC_SOURCES or (args.source.startswith("hp_") and args.gvkey_map):
        agent = (env.get(args.sec_user_agent_env) or "").strip()
        if args.source in SEC_SOURCES and not agent:
            raise ProviderError(
                f"{args.source}: SEC 공정 이용 User-Agent 환경변수({args.sec_user_agent_env})가 비었다"
            )
        return PublicHttp(
            client,
            user_agent=agent or "stockbot-v3 open-data collector",
            min_interval_s=0.12,
            sleep=sleep,
            now_ns=now_ns,
            secrets=secrets,
        )
    if args.source == "av_estimates":
        from ..providers.us.av_estimates import MIN_INTERVAL_S

        interval = MIN_INTERVAL_S
    else:
        interval = 0.25
    return PublicHttp(client, min_interval_s=interval, sleep=sleep, now_ns=now_ns, secrets=secrets)


def resolve_pending(
    collected: Collected, symbol_master: str | None, provider: str, at_ns: int
) -> tuple[dict[str, list[dict[str, Any]]], list[str], int]:
    """판정 대기 → 데이터셋별 행. 반환 = (행, 미판정 줄, 버린 묶음 수)."""
    pairs = {key for p in collected.pending for key in p.keys if key is not None}
    resolved, unresolved = resolve_many(
        symbol_master, collected.market, pairs, provider=provider, at_ns=at_ns
    )
    rows: dict[str, list[dict[str, Any]]] = {}
    dropped = 0
    for pending in collected.pending:
        ids = tuple(resolved.get(key) if key is not None else None for key in pending.keys)
        if any(req and value is None for req, value in zip(pending.required, ids, strict=True)):
            dropped += 1
            continue
        rows.setdefault(pending.dataset, []).extend(pending.make(ids))
    return rows, unresolved, dropped


def partition_of(dataset: str, row: Mapping[str, Any], market: str, source_id: str) -> str:
    if dataset == "events":
        # 시장(종목 없으면 GLOBAL) · 원천 계열 · 가용 날짜의 해 — DAT-24c `events_layout`.
        return events_layout.partition_of(row)
    if dataset == "fundamentals":
        return stockcore.canonical_partition("fundamentals", row["fiscal_end"], market=market)
    if dataset == "relations":
        return stockcore.relations_partition(row["source_id"], row["period"])
    if dataset == "features":
        if row["instrument_id"].startswith("MKT:"):
            return stockcore.market_features_partition(market, int(row["ts_ns"]))
        return stockcore.instrument_features_partition(
            market, row["feature_id"].split("__")[0], int(row["ts_ns"])
        )
    raise ValueError(f"모르는 데이터셋 {dataset}")


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: Mapping[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
    ledger: Any = None,
) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    env = os.environ if environ is None else environ
    roots = {"canonical": Path(args.canonical_root), "features": Path(args.features_root)}
    for kind, root in roots.items():
        if root.name != kind or root.parent.name != "lake":
            print(
                f"[ingest_open_data] --{kind}-root 는 …/lake/{kind} 여야 한다: {root}",
                file=sys.stderr,
            )
            return EXIT_LAKE
    if not args.dry_run and not args.symbol_master:
        print("[ingest_open_data] --commit 은 --symbol-master 가 필요하다", file=sys.stderr)
        return EXIT_PROVIDER
    if args.source in EVENT_SOURCES:
        try:
            # 원천을 부르기 전에 — 옛 배치(market/period)가 이관되지 않았으면 새 배치 병합이 틀린다(DAT-24c).
            events_layout.require_migrated(Path(args.canonical_root))
        except (events_layout.LayoutPending, OSError, ValueError) as exc:
            print(f"[ingest_open_data] {exc}", file=sys.stderr)
            return EXIT_LAKE
    run = {"env": env, "roots": roots, "now_ns": now_ns, "sleep": sleep, "ledger": ledger}
    if args.source in SEC_SOURCES and _quarterly(args):
        if args.period is None:
            return _run_quarters(args, client=client, **run)
        code = _run(args, client=client, **run)
        if code == EXIT_OK and not args.dry_run and _is_quarter(args.period):
            # 운영자가 분기를 지정해 받은 것도 원장에 — 자동 판정이 같은 분기를 다시 받지 않게.
            _quarter_ledger(args, now_ns).mark_done(args.period.lower())
        return code
    return _run(args, client=client, **run)


def _quarterly(args: argparse.Namespace) -> bool:
    """SEC 분기 데이터셋(``sec_nport`` · ``sec_fsds --dataset fsds``) — 월별 FSN 은 분기 원장 밖."""
    return args.source == "sec_nport" or (args.source == "sec_fsds" and args.dataset == "fsds")


def _is_quarter(period: str | None) -> bool:
    from ..providers.us.sec_quarters import parse_quarter

    try:
        parse_quarter(period or "")
    except ProviderError:
        return False
    return True


def _quarter_ledger(args: argparse.Namespace, now_ns: Callable[[], int]) -> Any:
    from ..providers.us.sec_quarters import QuarterLedger

    return QuarterLedger.for_state(Path(args.state_dir), args.source, now_ns)


def _run_quarters(args: argparse.Namespace, *, client: httpx.Client | None, **run: Any) -> int:
    """``--period`` 없는 SEC 분기 원천 — 게시 목록(데이터셋 페이지)과 받은 분기 원장으로 대상 분기를 정해 하나씩 받는다.

    미게시 분기는 사유 줄이지 실패가 아니다. 받을 분기가 없으면 사유만 담은 manifest(종료코드 0). 분기 하나가 원천 실패(2)면
    원장에 남기지 않고 다음 분기로, lake 실패(3)면 멈춘다. dry-run 은 원장을 바꾸지 않는다.
    """
    from ..providers.us import sec_quarters as sq

    now_ns = run["now_ns"]
    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            http = _http_for(args, run["env"], http_client, run["sleep"], now_ns)
            page = http.get(sq.LISTING_URLS[args.source], headers={"Accept": "text/html"})
            published = sq.published_quarters(
                (page.body or b"").decode("utf-8", errors="replace"), args.source
            )
            book = _quarter_ledger(args, now_ns)
            plan = sq.plan_quarters(
                args.source,
                published,
                book.done,
                today=_today(int(now_ns()), "US"),
                backfill=(
                    sq.DEFAULT_BACKFILL[args.source]
                    if args.backfill_quarters is None
                    else args.backfill_quarters
                ),
                max_per_run=(
                    sq.DEFAULT_MAX_PER_RUN[args.source]
                    if args.max_quarters is None
                    else args.max_quarters
                ),
            )
        except (ProviderError, OSError) as exc:
            return _run(args, client=http_client, failure=f"{type(exc).__name__}: {exc}", **run)
        if not plan.todo:
            return _run(args, client=http_client, notes=plan.notes, noop=True, **run)
        worst = EXIT_OK
        for quarter in plan.todo:
            one = argparse.Namespace(**{**vars(args), "period": quarter})
            code = _run(one, client=http_client, notes=plan.notes, **run)
            if code == EXIT_OK and not args.dry_run:
                book.mark_done(quarter)
            worst = max(worst, code)
            if code == EXIT_LAKE:
                break
        return worst
    finally:
        if owned:
            http_client.close()


def _run(
    args: argparse.Namespace,
    *,
    client: httpx.Client | None,
    env: Mapping[str, str],
    roots: Mapping[str, Path],
    now_ns: Callable[[], int],
    sleep: Callable[[float], None],
    ledger: Any,
    notes: Sequence[str] = (),
    noop: bool = False,
    failure: str | None = None,
) -> int:
    """원천 한 번(SEC 분기 원천이면 분기 하나) — 수집 · 판정 · 파티션마다 커밋 · manifest."""
    started = int(now_ns())
    market = "KR" if args.source in ("kofia", "ksd_slb") else "US"
    date_iso = datetime.fromtimestamp(started / 1e9, ZONES[market]).date().isoformat()
    state = {"skipped": list(notes), "unresolved": [], "revisions": [], "version": "1.0.0"}

    def emit(code, dataset="", outcome: PartitionOutcome | None = None, *, error=None):
        root = roots["features" if dataset == "features" else "canonical"]
        added = outcome.added if outcome else []
        unresolved = state["unresolved"]
        manifest = JobManifest(
            job_id=f"open-data-{args.source}-{started}-{uuid.uuid4().hex}",
            provider=args.source,
            version=state["version"],
            market=market,
            timeframe=dataset or "open_data",
            date=date_iso,
            lake_root=str(root),
            partition=outcome.partition if outcome else "",
            rows=len(added),
            generation=outcome.generation if outcome else None,
            committed=bool(outcome and outcome.generation is not None),
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=int(now_ns()),
            exit_code=code,
            source_revisions=(
                outcome.revisions
                if outcome and outcome.revisions
                else sorted(set(state["revisions"]))
            )[:2000],
            degraded_rows=sum(r.get("quality") == "DEGRADED" for r in added),
            id_scheme="canonical",
            unresolved_symbols=unresolved[:MAX_UNRESOLVED_LINES]
            + (
                [f"… {len(unresolved) - MAX_UNRESOLVED_LINES} more"]
                if len(unresolved) > MAX_UNRESOLVED_LINES
                else []
            ),
            skipped=[*state["skipped"], *(outcome.notes if outcome else [])],
            gc=outcome.gc if outcome else None,
            error=error,
        )
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
        else:
            try:
                path = write_manifest(root, manifest)
            except OSError:
                print("[ingest_open_data] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            print(
                f"[ingest_open_data] {manifest.partition or '-'} rows={manifest.rows} "
                f"generation={manifest.generation} exit={code} manifest={path}"
            )
        if error:
            print(f"[ingest_open_data] {error}", file=sys.stderr)
        return code

    def resolver(tickers: Iterable[str]) -> dict[str, str]:
        found, _missing = resolve_many(
            args.symbol_master,
            market,
            {(t, None) for t in tickers},
            provider=args.symbol_provider,
            at_ns=started,
        )
        return {symbol: instrument for (symbol, _venue), instrument in found.items()}

    def resolver_at(tickers: Iterable[str], at_ns: int) -> dict[str, str]:
        found, _missing = resolve_many(
            args.symbol_master,
            market,
            {(t, None) for t in tickers},
            provider=args.symbol_provider,
            at_ns=at_ns,
        )
        return {symbol: instrument for (symbol, _venue), instrument in found.items()}

    if failure is not None:
        return emit(EXIT_PROVIDER, error=failure)
    if noop:
        return emit(EXIT_OK)
    owned = client is None
    http_client = client if client is not None else httpx.Client()
    collected: Collected | None = None
    try:
        try:
            http = _http_for(args, env, http_client, sleep, now_ns)
            source = build_source(
                args,
                http,
                env,
                now_ns,
                started,
                resolver,
                ledger,
                http_client,
                sleep,
                resolver_at=resolver_at,
            )
            collected = source.collect()
            state["version"] = getattr(
                sys.modules[type(source).__module__], "PROVIDER_VERSION", "1.0.0"
            )
            state["skipped"].extend(collected.skipped)
            state["revisions"].extend(collected.revisions)
            rows, unresolved, dropped = resolve_pending(
                collected, args.symbol_master, args.symbol_provider, started
            )
            unresolved = sorted({*unresolved, *collected.unresolved})
            state["unresolved"] = unresolved
            if dropped:
                state["skipped"].append(
                    f"판정 못 한 종목의 행 묶음 {dropped}개 — 행 없음(unresolved_symbols)"
                )
            for dataset, extra in collected.rows.items():
                rows.setdefault(dataset, []).extend(extra)
            if collected.failure and not rows and collected.chunks is None:
                raise ProviderError(collected.failure)
            if not rows and collected.chunks is None:
                if unresolved:
                    raise ProviderError(f"쓸 행 0 — 판정 못 한 종목 {len(unresolved)}개")
                return emit(EXIT_OK)
        except (ProviderError, ValueError, OSError, RuntimeError) as exc:
            if collected is not None and collected.chunks is not None:
                collected.chunks.close()
            return emit(EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")

        def commit_groups(batches: Mapping[str, list[dict[str, Any]]]) -> int:
            for dataset, items in sorted(batches.items()):
                groups: dict[str, list[dict[str, Any]]] = {}
                for row in items:
                    groups.setdefault(partition_of(dataset, row, market, args.source), []).append(
                        row
                    )
                root = roots["features" if dataset == "features" else "canonical"]
                for partition, part in sorted(groups.items()):
                    try:
                        skip = _known_release(root, dataset, partition, part, args.force_merge)
                        if skip is not None:
                            outcome = PartitionOutcome(dataset, partition, len(part), notes=[skip])
                        else:
                            outcome = commit_partition(
                                root,
                                dataset,
                                partition,
                                part,
                                writer_id=WRITER,
                                dry_run=args.dry_run,
                                gc_args=args,
                                now_ns=now_ns,
                                label="ingest_open_data",
                            )
                    except (ValueError, RuntimeError, OSError) as exc:
                        return emit(
                            EXIT_LAKE,
                            dataset,
                            PartitionOutcome(dataset, partition, len(part)),
                            error=f"{type(exc).__name__}: {exc} (넣으려던 행 {len(part)})",
                        )
                    code = emit(EXIT_OK, dataset, outcome)
                    if code:
                        return code
            return EXIT_OK

        code = commit_groups(rows)
        if code:
            return code
        if collected.chunks is not None:
            seen = len(collected.skipped)
            try:
                for dataset, chunk in collected.chunks:
                    # 청크를 만들며 원천이 남긴 사유(해마다 간선 수·절단 수)도 그 청크의 manifest 에.
                    state["skipped"].extend(collected.skipped[seen:])
                    seen = len(collected.skipped)
                    code = commit_groups({dataset: chunk})
                    del chunk
                    if code:
                        return code
            except (ProviderError, ValueError, OSError) as exc:
                state["skipped"].extend(collected.skipped[seen:])
                return emit(EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")
            finally:
                collected.chunks.close()
        return EXIT_OK
    finally:
        if owned:
            http_client.close()


def _known_release(root: Path, dataset: str, partition: str, rows, force: bool) -> str | None:
    """relations: 이번 행을 만든 응답 계보가 이미 그 파티션 generation 계보에 전부 있으면 재관측(행을 읽지 않는다)."""
    if dataset != "relations" or force or not hasattr(stockcore, "lake_generation_lineage"):
        return None
    lineage = lineage_of(rows)
    if not lineage:
        return None
    current = stockcore.lake_generation_lineage(str(root), dataset, partition)
    if current is None or not lineage <= set(current["source_revisions"]):
        return None
    return (
        f"같은 릴리스({', '.join(sorted(lineage))[:200]})가 이미 generation {current['generation']} 계보에 있다 — "
        "재관측(판정 노드가 바뀌었으면 --force-merge)"
    )


def _today(at_ns: int, market: str) -> date:
    return datetime.fromtimestamp(at_ns / 1e9, ZONES[market]).date()


if __name__ == "__main__":
    raise SystemExit(main())
