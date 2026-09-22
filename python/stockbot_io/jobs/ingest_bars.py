"""one-shot 일봉 수집 job (`plan/impl/IMP-50-DATA.md` §17 · `ARCHITECTURE.md`:56).

    spawn → provider 하나만 load → fetch → normalize → lake commit → manifest → exit

재시도는 하지 않는다(스케줄러 소관). 종료코드는 세 가지다.

===== ===============================================================
0     커밋 성공, dry-run 성공, 또는 `--allow-empty` 로 선언한 0행
2     provider·정규화 실패(HTTP·응답 형식·행 계약·API 키 부재·설명 없는 0행)
3     lake 실패(CAS 패배·schema 불일치·I/O·quarantine)
===== ===============================================================

파티션은 거래일이 아니라 **기간**이다 — `D1` = 한 달(`stock_domain::lake::bars_period`). 같은
달의 이전 거래일이 이미 커밋돼 있으므로 커밋은 누적 스냅샷이다: 기존 세대를 읽어 이번 행과 합친
뒤(`snapshot_for_commit`) 전체를 다음 세대로 쓴다. lake 세대는 델타가 아니다.

그래서 커밋이 durable 해지면 같은 파티션에 gc 를 돌린다(`manifest.run_partition_gc`, 기본 유예
24h · `--gc-grace-hours` · `--no-gc`). 돌리지 않으면 밀려난 세대가 거래일 수만큼 남는다 —
실측 16.9×(`docs/research/2026-09-21-lake-partition-bench/` §결론 4). 단 **현재 `--pin-evidence`와 별도 trusted
`--pin-binding-sha256` 없이는 gc가 돌지 않는다** — replay·trial 이 이름한 세대를 모르는 채로 지우지 않기 위해서다.
gc 결과·건너뛴 사유는 manifest 의 `gc` 필드에 남고, **gc 실패는 수집 성공을 뒤집지 않는다**
(데이터는 이미 durable, 종료코드 0 유지).

멱등: 같은 거래일을 다시 돌리면 새 행이 0개이므로 `expected_prev = CURRENT - 1` 로 커밋해 lake 의
재시도 경로에 들어간다. 바이트와 계보가 같으면 **같은 generation** 이 돌아오고 새 세대는 생기지
않는다. 이미 커밋된 봉이 다른 값으로 다시 오면 `BarConflictError` 로 거부한다(정정은 revision 을
올려야 한다, `IMP-50-DATA.md` §9). 이 규칙은 `rust/stock-migrate/src/bars.rs` 의 이관기와 같다.

API 키는 `--api-key-env` 가 지목한 환경변수에서만 읽는다. env 파일을 로드하지 않고
(`.claude/rules/security.md` "load_dotenv 기본 탐색 금지"), 값은 로그·manifest·예외 메시지 어디에도
넣지 않는다.

`--symbol-master <lake-root>` 를 주면 provider 심볼을 커밋된 symbol master(S8 E-5b)로 판정해
불투명 영구 `instrument_id` 로 바꿔 쓴다. 판정이 UNKNOWN·AMBIGUOUS 인 심볼은 **커밋에서 빠지고**
manifest 의 `unresolved_symbols` 에 사유와 함께 남는다 — 파서가 id 를 지어내면 한 종목이 영구 id
두 개를 갖는다(GPT-PROPOSAL-0003 §1). 기본값은 현행 그대로 raw provider 심볼이고, 어느 쪽인지는
manifest 의 `id_scheme` 과 generation 의 `source_revisions` 에 있는 `id-scheme:` 항목이 말한다.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import httpx
import stockcore

from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..normalize.bars import BarConflictError, merge_with_committed
from ..providers.base import ProviderAdapter, ProviderError, RawRequest, source_revisions

EXIT_OK = 0
EXIT_PROVIDER = 2
EXIT_LAKE = 3

DATASET = "bars"
#: 기본 id 표기 — provider 심볼 그대로. 오늘 디스크의 모든 세대가 이 표기다.
ID_SCHEME_RAW = "raw"
#: `--symbol-master` 를 준 실행의 id 표기 — 불투명 영구 id.
ID_SCHEME_CANONICAL = "canonical"
#: generation 계보에 남기는 표기 항목의 접두(`stock_symbol::ID_SCHEME_MARKER_PREFIX`).
ID_SCHEME_MARKER_PREFIX = "id-scheme:"


def id_scheme_of(source_revisions: list[str]) -> str | None:
    """계보가 선언한 id 표기. 항목이 없으면 `None`, 둘 이상이면 그 목록을 그대로 돌려준다.

    표기 항목이 없는 세대는 canonical 경로가 생기기 전에 쓰인 것이므로 **raw** 다 —
    호출자가 그렇게 해석한다. 둘 이상이면 이미 섞인 세대이고, 그건 이 검사가 막으려는
    상태 자체라 조용히 하나를 고르지 않고 드러낸다.
    """
    found = sorted(
        {rev[len(ID_SCHEME_MARKER_PREFIX) :] for rev in source_revisions if rev.startswith(ID_SCHEME_MARKER_PREFIX)}
    )
    if not found:
        return None
    if len(found) == 1:
        return found[0]
    return " + ".join(found)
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
        "--symbol-master",
        default=None,
        help="symbol master lake 루트. 주면 provider 심볼을 영구 instrument_id 로 바꿔 커밋한다",
    )
    parser.add_argument(
        "--symbol-provider",
        default="kis",
        help="symbol master 에 등록된 provider id(`--symbol-master` 와 함께만 의미가 있다)",
    )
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
    add_gc_arguments(parser)
    return parser


def bars_partition(market: str, timeframe: str, date_iso: str) -> str:
    """dataset 아래 상대 파티션(`D1` 거래일 2026-09-19 → `market=KR/tf=D1/period=2026-09`).

    거래일을 기간으로 절삭하는 것은 `stockcore.bars_partition`(= `stock_domain::lake`)이다.
    여기서 문자열을 자르면 같은 규칙이 두 곳에 생긴다.
    """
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


@dataclass(frozen=True)
class ResolvedRows:
    """symbol master 판정 결과 — 통과한 행과, 빠진 심볼의 사유."""

    #: `instrument_id` 가 영구 id 로 바뀐 행.
    rows: list[dict[str, Any]]
    #: `"<symbol>: <사유>"` 목록, 심볼 순. 조용한 누락을 막기 위한 기록이다.
    unresolved: list[str]


def resolve_rows(
    lake_root: Path,
    market: str,
    provider: str,
    rows: list[dict[str, Any]],
) -> ResolvedRows:
    """행의 `instrument_id` 를 커밋된 symbol master 로 판정해 바꾼다.

    판정은 행마다 **그 봉의 `ts_ns`** 로 한다. 지금 시각으로 물으면 이름이 바뀐 종목의 과거
    봉이 오늘의 주인에게 붙는다. UNKNOWN·AMBIGUOUS 는 예외가 아니라 값이므로 그 행만 빠지고
    사유가 남는다 — 여기서 id 를 지어내면 한 종목이 영구 id 두 개를 갖는다.
    """
    kept: list[dict[str, Any]] = []
    unresolved: dict[str, str] = {}
    # 같은 (symbol, ts_ns) 를 두 번 묻지 않도록 봉 시각별로 묶는다. 원장 읽기는 호출마다
    # 일어나므로 시각 하나에 한 번이 최소 호출이다.
    by_ts: dict[int, list[dict[str, Any]]] = {}
    for row in rows:
        by_ts.setdefault(int(row["ts_ns"]), []).append(row)
    for ts_ns in sorted(by_ts):
        group = by_ts[ts_ns]
        symbols = sorted({str(row["instrument_id"]) for row in group})
        verdicts = {
            v["symbol"]: v
            for v in stockcore.symbol_resolve(
                str(lake_root), market, symbols, provider=provider, at_ns=ts_ns
            )
        }
        for row in group:
            symbol = str(row["instrument_id"])
            verdict = verdicts[symbol]
            if verdict["status"] != "RESOLVED":
                unresolved.setdefault(symbol, f"{symbol}: {verdict['reason']}")
                continue
            kept.append({**row, "instrument_id": verdict["instrument_id"]})
    return ResolvedRows(rows=kept, unresolved=[unresolved[k] for k in sorted(unresolved)])


@dataclass(frozen=True)
class LakeSnapshot:
    """다음 generation 으로 쓸 스냅샷과, 그것을 쓰는 자리."""

    #: 파티션 전체 행(기존 세대 + 이번 수집).
    rows: list[dict[str, Any]]
    #: 계보 합집합. 세대 안의 행이 여러 실행에서 왔으므로 출처도 전부 남는다.
    source_revisions: list[str]
    #: 첫 관측 `pit_available_at_ns` 를 유지한 행 수.
    carried_pit_rows: int
    #: 이번 수집이 새로 넣은 행 수.
    added_rows: int
    #: CAS 자리. 아래 `snapshot_for_commit` 참조.
    expected_prev: int


def snapshot_for_commit(
    lake_root: Path,
    market: str,
    timeframe: str,
    date_iso: str,
    rows: list[dict[str, Any]],
    revisions: list[str],
    current: int | None,
    id_scheme: str = ID_SCHEME_RAW,
) -> LakeSnapshot:
    """커밋할 스냅샷을 만든다 — 기간 파티션이라 기존 세대를 읽어 합쳐야 한다.

    `D1` 파티션은 한 달(`stock_domain::lake::bars_period`)이고 lake 세대는 **스냅샷**이므로,
    같은 달의 둘째 날을 이번 행만으로 커밋하면 첫째 날 행이 사라진다. 그래서 커밋된 세대를 다시
    읽어 `merge_with_committed` 로 합치고, 계보도 합집합으로 이어받는다.

    `expected_prev` 세 가지:

    * 파티션이 비었으면 **0** — 첫 세대.
    * 새 행이 없으면(같은 날 재실행) **`CURRENT - 1`** — lake 의 멱등 경로로 들어가 같은 바이트·
      같은 계보면 기존 generation 을 그대로 돌려받는다. 세대가 늘지 않는다.
    * 새 행이 있으면(같은 달 다음 거래일) **`CURRENT`** — 다음 세대를 CAS 로 발행한다.

    격리된 파일이 있으면 read-back 이 짧다는 뜻이고, 짧은 스냅샷에 합치면 그 행들이 다음 세대에서
    사라진다. 그래서 병합하지 않고 오류다.

    `id_scheme` 이 커밋된 세대의 표기와 다르면 **합치지 않고 오류**다. 누적 커밋은 기존 행과
    이번 행을 한 세대에 담으므로, 표기가 다르면 그 세대가 provider 심볼과 불투명 영구 id 를
    동시에 갖게 된다. 둘은 생긴 게 같고 뜻이 다르므로 나중 reader 가 구분할 방법이 없다 —
    컷오버는 명시적인 세대 마이그레이션 한 번이지 옵션 바뀐 재실행이 아니다
    (GPT-PROPOSAL-0003 §1).
    """
    if current is None:
        merged = merge_with_committed([], rows)
        return LakeSnapshot(
            rows=merged.rows,
            source_revisions=sorted(set(revisions)),
            carried_pit_rows=0,
            added_rows=merged.added_rows,
            expected_prev=0,
        )
    if current < 1:
        raise RuntimeError(f"CURRENT 가 {current} 다 — 어떤 커밋도 쓰지 않는 값")

    outcome = stockcore.lake_read_bars(str(lake_root), market, timeframe, date_iso)
    if outcome["quarantined"]:
        raise RuntimeError(
            f"generation {outcome['generation']} 에 격리된 파일이 있다 — 짧아진 스냅샷 위에 "
            f"누적하면 그 행들이 사라진다: {outcome['quarantined']}"
        )
    committed_scheme = id_scheme_of(outcome["source_revisions"])
    # 표기 항목이 없는 세대 = canonical 경로 이전에 쓰인 것 = raw. 기본값을 채우는 게
    # 아니라 바이트에 대한 사실이다.
    committed_scheme = ID_SCHEME_RAW if committed_scheme is None else committed_scheme
    if committed_scheme != id_scheme:
        raise RuntimeError(
            f"generation {outcome['generation']} 은 {committed_scheme} instrument_id 를 담고 "
            f"이번 실행은 {id_scheme} 로 쓴다 — 한 세대가 두 표기를 섞을 수 없다"
        )
    merged = merge_with_committed(outcome["rows"], rows)
    return LakeSnapshot(
        rows=merged.rows,
        source_revisions=sorted(set(outcome["source_revisions"]) | set(revisions)),
        carried_pit_rows=merged.carried_pit_rows,
        added_rows=merged.added_rows,
        expected_prev=current - 1 if merged.added_rows == 0 else current,
    )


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
    symbol_master = Path(args.symbol_master) if args.symbol_master else None
    id_scheme = ID_SCHEME_CANONICAL if symbol_master else ID_SCHEME_RAW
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
        unresolved_symbols: list[str] | None = None,
        gc: dict[str, Any] | None = None,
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
            id_scheme=id_scheme,
            unresolved_symbols=unresolved_symbols or [],
            gc=gc,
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

        # 어느 표기의 세대인지는 계보가 말한다. 한 세대가 두 표기를 섞으면 안 된다.
        revisions = sorted({*source_revisions(raw), f"{ID_SCHEME_MARKER_PREFIX}{id_scheme}"})
        rows: list[dict[str, Any]] = report.rows
        unresolved: list[str] = []
        if symbol_master is not None and rows:
            try:
                resolved = resolve_rows(symbol_master, market, args.symbol_provider, rows)
            except RuntimeError as exc:  # 원장 자체를 읽을 수 없다
                return finish(
                    exit_code=EXIT_LAKE,
                    error=f"symbol master 를 읽지 못했다: {exc}",
                    rows=len(rows),
                    source_revisions=revisions,
                    no_trade_symbols=report.no_trade_symbols,
                    degraded_rows=report.degraded_rows,
                )
            rows = resolved.rows
            unresolved = resolved.unresolved
        common = {
            "rows": len(rows),
            "source_revisions": revisions,
            "no_trade_symbols": report.no_trade_symbols,
            "degraded_rows": report.degraded_rows,
            "unresolved_symbols": unresolved,
        }
        if not rows:
            if args.allow_empty:
                return finish(exit_code=EXIT_OK, **common)
            reason = (
                f"{args.date} 행 0개 — KRX 는 휴장일·미발행·인증 문제를 모두 0행으로 준다. "
                "예상한 상황이면 --allow-empty 로 선언한다"
            )
            if unresolved:
                # 0행의 원인이 provider 가 아니라 심볼 판정이면 그렇게 말한다.
                reason = (
                    f"{args.date} 남은 행 0개 — symbol master 가 {len(unresolved)}개 심볼을 "
                    "판정하지 못했다. manifest 의 unresolved_symbols 참조"
                )
            return finish(exit_code=EXIT_PROVIDER, error=reason, **common)
        if args.dry_run:
            return finish(exit_code=EXIT_OK, **common)

        try:
            current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
            snapshot = snapshot_for_commit(
                lake_root,
                market,
                timeframe,
                args.date,
                rows,
                revisions,
                current,
                id_scheme=id_scheme,
            )
        except BarConflictError as exc:
            # 이미 커밋된 봉을 다른 값으로 덮으려는 시도. 누적 커밋은 새 바이트라 lake 의
            # 재시도 검증에 걸리지 않으므로 여기서 막지 않으면 조용한 덮어쓰기가 된다.
            return finish(exit_code=EXIT_LAKE, error=f"커밋된 세대와 충돌: {exc}", **common)
        except ValueError as exc:  # 행 계약 위반 = 정규화 결함
            return finish(exit_code=EXIT_PROVIDER, error=f"행 계약 위반: {exc}", **common)
        except RuntimeError as exc:  # LakeError
            return finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)

        try:
            summary = stockcore.lake_commit_bars(
                str(lake_root),
                market,
                timeframe,
                args.date,
                snapshot.rows,
                writer_id=args.writer_id,
                source_revisions=snapshot.source_revisions,
                expected_prev=snapshot.expected_prev,
            )
        except ValueError as exc:  # 행 계약 위반 = 정규화 결함
            return finish(exit_code=EXIT_PROVIDER, error=f"행 계약 위반: {exc}", **common)
        except RuntimeError as exc:  # LakeError
            return finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)

        # 커밋이 durable 해진 뒤에만. 기간 파티션은 매 거래일 그 달 전체를 다시 쓰므로
        # (세대 = 스냅샷) 이 호출이 없으면 세대가 거래일 수만큼 남는다(실측 16.9×).
        gc_report = (
            None
            if args.no_gc
            else run_partition_gc(
                lake_root,
                DATASET,
                partition,
                label="ingest_bars",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=(
                    Path(args.pin_authority_db) if args.pin_authority_db else None
                ),
            )
        )
        return finish(
            exit_code=EXIT_OK,
            generation=int(summary["generation"]),
            committed=True,
            carried_pit_rows=snapshot.carried_pit_rows,
            gc=gc_report,
            **common,
        )
    finally:
        if owns_client:
            http_client.close()


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    raise SystemExit(main())
