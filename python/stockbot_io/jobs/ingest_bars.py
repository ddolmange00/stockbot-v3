"""one-shot 일봉 수집 job (`plan/impl/IMP-50-DATA.md` §17 · `ARCHITECTURE.md`:56).

    spawn → provider 하나만 load → fetch → normalize → lake commit → manifest → exit

재시도는 하지 않는다(스케줄러 소관). 종료코드는 세 가지다.

===== ===============================================================
0     커밋 성공, dry-run 성공, 또는 `--allow-empty` 로 선언한 0행
2     provider·정규화 실패(HTTP·응답 형식·행 계약·API 키 부재·설명 없는 0행)
3     lake 실패(CAS 패배·schema 불일치·I/O·quarantine)
===== ===============================================================

멱등: 같은 거래일을 다시 돌리면 `expected_prev = CURRENT - 1` 로 커밋해 lake 의 재시도 경로에
들어간다. 바이트와 계보가 같으면 **같은 generation** 이 돌아오고 새 세대는 생기지 않으며,
내용이 달라졌으면 `RetryContentMismatch` 로 거부된다(정정은 revision 으로 올려야 한다,
`IMP-50-DATA.md` §9). 이 규칙은 `rust/stock-migrate/src/bars.rs` 의 이관기와 같다.

API 키는 `--api-key-env` 가 지목한 환경변수에서만 읽는다. env 파일을 로드하지 않고
(`.claude/rules/security.md` "load_dotenv 기본 탐색 금지"), 값은 로그·manifest·예외 메시지 어디에도
넣지 않는다.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

import httpx
import stockcore

from ..manifest import JobManifest, write_manifest
from ..providers.base import ProviderAdapter, ProviderError, RawRequest, source_revisions

EXIT_OK = 0
EXIT_PROVIDER = 2
EXIT_LAKE = 3

DATASET = "bars"
#: `stock_domain::lake::bars_partition` 이 돌려주는 domain 경로의 접두. lake API 는 dataset
#: 아래의 상대 파티션을 받으므로 여기서 떼어낸다(접두가 바뀌면 조용히 통과하지 않고 오류다).
_DOMAIN_PREFIX = f"lake/canonical/{DATASET}/"

#: provider id → (market, timeframe, version). provider 모듈은 `_build_provider` 안에서만
#: import 해 프로세스가 고른 하나만 싣는다(§17: "24h worker 에 모든 provider 를 import 시키지
#: 않는다"). 여기 적힌 version 은 provider 객체의 `version` 과 대조하므로 갈라지면 즉시 드러난다.
_PROVIDERS: dict[str, tuple[str, str, str]] = {"krx": ("KR", "D1", "1.0.0")}


def build_parser() -> argparse.ArgumentParser:
    """CLI 계약."""
    parser = argparse.ArgumentParser(
        prog="python -m stockbot_io.jobs.ingest_bars",
        description="provider 일봉 → canonical lake 한 번 수집하고 종료한다",
    )
    parser.add_argument("--provider", required=True, choices=sorted(_PROVIDERS))
    parser.add_argument("--market", required=True, help="시장 코드(KR·US)")
    parser.add_argument("--date", required=True, help="거래일 YYYY-MM-DD")
    parser.add_argument("--lake-root", required=True, help="lake 루트 디렉터리")
    parser.add_argument("--symbols", default=None, help="쉼표 구분 종목 목록(생략 = 전체)")
    parser.add_argument(
        "--api-key-env",
        default="KRX_OPENAPI_KEY",
        help="API 키를 담은 환경변수 이름(값이 아니라 이름)",
    )
    parser.add_argument("--writer-id", default="stockbot_io.krx_daily")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="fetch·normalize·검증만 하고 커밋하지 않는다",
    )
    parser.add_argument(
        "--allow-empty",
        action="store_true",
        help="행 0개를 정상 종료로 본다(휴장일처럼 호출자가 0행을 예상할 때만)",
    )
    return parser


def bars_partition(market: str, timeframe: str, date_iso: str) -> str:
    """dataset 아래 상대 파티션(`market=KR/tf=D1/date=2026-09-19`)."""
    domain_path = stockcore.bars_partition(market, timeframe, date_iso)
    if not domain_path.startswith(_DOMAIN_PREFIX):
        raise RuntimeError(f"bars 파티션 경로가 {_DOMAIN_PREFIX} 로 시작하지 않는다: {domain_path}")
    return domain_path[len(_DOMAIN_PREFIX) :]


def _build_provider(
    name: str,
    *,
    api_key: str,
    client: httpx.Client,
    now_ns: Callable[[], int],
) -> ProviderAdapter:
    """고른 provider 하나만 import 해서 만든다."""
    if name == "krx":
        from ..providers.kr.krx_daily import KrxDailyProvider

        return KrxDailyProvider(api_key, client, now_ns=now_ns)
    raise ProviderError(f"알 수 없는 provider: {name}")


def _expected_prev(current: int | None) -> int:
    """커밋이 들어갈 자리. `CURRENT - 1` 이라 재실행이 lake 의 멱등 경로로 들어간다."""
    if current is None:
        return 0
    if current < 1:
        raise RuntimeError(f"CURRENT 가 {current} 다 — 어떤 커밋도 쓰지 않는 값")
    return current - 1


def carry_forward_available_at(
    lake_root: Path,
    market: str,
    timeframe: str,
    date_iso: str,
    rows: list[dict[str, Any]],
    current: int | None,
) -> int:
    """이미 커밋된 봉의 `pit_available_at_ns` 를 그대로 유지한다. 반환 = 승계한 행 수.

    `pit_available_at_ns` 는 "이 값이 우리에게 **알려진** 순간"이다. 같은 봉을 다시 받아온다고
    해서 그 순간이 옮겨가지는 않으므로, 이미 커밋된 (instrument, ts, revision) 은 첫 관측 시각을
    유지한다. 이 규칙이 없으면 단순 재실행이 매번 다른 바이트를 만들어 lake 가 계보는 같은데
    내용이 다른 커밋으로 거부한다(`RetryContentMismatch`) — 즉 멱등이 깨진다.

    새 봉·revision 이 올라간 봉은 이번 응답의 수신 시각을 갖는다(첫 관측이므로).
    """
    if current is None:
        return 0
    outcome = stockcore.lake_read_bars(str(lake_root), market, timeframe, date_iso)
    prior = {
        (row["instrument_id"], row["ts_ns"], row["revision"]): row["pit_available_at_ns"]
        for row in outcome["rows"]
    }
    carried = 0
    for row in rows:
        known = prior.get((row["instrument_id"], row["ts_ns"], row["revision"]))
        if known is None:
            continue
        row["pit_available_at_ns"] = known
        carried += 1
    return carried


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
) -> int:
    """job 본문. 반환값이 프로세스 종료코드다."""
    args = build_parser().parse_args(argv)
    started_at_ns = now_ns()
    market, timeframe, provider_version = _PROVIDERS[args.provider]
    if args.market != market:
        print(
            f"[ingest_bars] provider {args.provider} 는 {market} 만 다룬다 (--market {args.market})",
            file=sys.stderr,
        )
        return EXIT_PROVIDER

    lake_root = Path(args.lake_root)
    symbols = tuple(s.strip() for s in args.symbols.split(",") if s.strip()) if args.symbols else None
    # pid 까지 넣어야 같은 나노초에 뜬 두 프로세스가 서로의 실행 기록을 덮어쓰지 않는다.
    job_id = f"{args.provider}-{market}-{args.date}-{started_at_ns}-{os.getpid()}"
    try:
        partition = bars_partition(market, timeframe, args.date)
    except ValueError as exc:
        # 인자 자체가 틀린 경우(usage)는 argparse 실패와 같은 자리다 — manifest 를 남길 실행이
        # 아직 없고, 파티션이 없으니 어디에 남길지도 정해지지 않는다.
        print(f"[ingest_bars] --date {args.date}: {exc}", file=sys.stderr)
        return EXIT_PROVIDER

    def finish(
        *,
        exit_code: int,
        rows: int = 0,
        generation: int | None = None,
        committed: bool = False,
        source_revisions: list[str] | None = None,
        no_trade_symbols: list[str] | None = None,
        degraded_rows: int = 0,
        carried_pit_rows: int = 0,
        error: str | None = None,
    ) -> int:
        manifest = JobManifest(
            job_id=job_id,
            provider=args.provider,
            version=provider_version,
            market=market,
            timeframe=timeframe,
            date=args.date,
            lake_root=str(lake_root),
            partition=partition,
            rows=rows,
            generation=generation,
            committed=committed,
            dry_run=bool(args.dry_run),
            started_at_ns=started_at_ns,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            source_revisions=source_revisions or [],
            no_trade_symbols=no_trade_symbols or [],
            degraded_rows=degraded_rows,
            carried_pit_rows=carried_pit_rows,
            error=error,
        )
        path = write_manifest(lake_root, manifest)
        stream = sys.stdout if exit_code == EXIT_OK else sys.stderr
        print(
            f"[ingest_bars] {job_id} rows={rows} generation={generation} "
            f"committed={committed} exit={exit_code} manifest={path}",
            file=stream,
        )
        if error:
            print(f"[ingest_bars] {error}", file=sys.stderr)
        return exit_code

    api_key = os.environ.get(args.api_key_env, "")
    if not api_key:
        return finish(
            exit_code=EXIT_PROVIDER,
            error=f"환경변수 {args.api_key_env} 가 비어 있다 — 키는 env 이름으로만 받는다",
        )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        provider = _build_provider(
            args.provider, api_key=api_key, client=http_client, now_ns=now_ns
        )
        if provider.version != provider_version:
            return finish(
                exit_code=EXIT_PROVIDER,
                error=(
                    f"provider {args.provider} 판본 불일치: 레지스트리 {provider_version} · "
                    f"구현 {provider.version}"
                ),
            )
        request = RawRequest(market=market, date_iso=args.date, symbols=symbols)
        try:
            raw = provider.fetch(request)
            report = provider.normalize_report(raw)
        except (ProviderError, ValueError) as exc:
            return finish(exit_code=EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")

        revisions = source_revisions(raw)
        rows: list[dict[str, Any]] = report.rows
        common = {
            "rows": len(rows),
            "source_revisions": revisions,
            "no_trade_symbols": report.no_trade_symbols,
            "degraded_rows": report.degraded_rows,
        }
        if not rows:
            if args.allow_empty:
                return finish(exit_code=EXIT_OK, **common)
            return finish(
                exit_code=EXIT_PROVIDER,
                error=(
                    f"{args.date} 행 0개 — KRX 는 휴장일·미발행·인증 문제를 모두 0행으로 준다. "
                    "예상한 상황이면 --allow-empty 로 선언한다"
                ),
                **common,
            )
        if args.dry_run:
            return finish(exit_code=EXIT_OK, **common)

        try:
            current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
            carried = carry_forward_available_at(
                lake_root, market, timeframe, args.date, rows, current
            )
            summary = stockcore.lake_commit_bars(
                str(lake_root),
                market,
                timeframe,
                args.date,
                rows,
                writer_id=args.writer_id,
                source_revisions=revisions,
                expected_prev=_expected_prev(current),
            )
        except ValueError as exc:  # 행 계약 위반 = 정규화 결함
            return finish(exit_code=EXIT_PROVIDER, error=f"행 계약 위반: {exc}", **common)
        except RuntimeError as exc:  # LakeError
            return finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)
        return finish(
            exit_code=EXIT_OK,
            generation=int(summary["generation"]),
            committed=True,
            carried_pit_rows=carried,
            **common,
        )
    finally:
        if owns_client:
            http_client.close()


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    raise SystemExit(main())
