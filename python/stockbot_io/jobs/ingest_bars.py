"""one-shot 일봉 수집 job (`plan/impl/IMP-50-DATA.md` §17 · `ARCHITECTURE.md`:56).

    spawn → provider 하나만 load → fetch → normalize → lake commit → manifest → exit

재시도는 하지 않는다(스케줄러 소관). 종료코드는 네 가지다.

===== ===============================================================
0     커밋 성공, 재관측(새 행·표지 없음), dry-run 성공, 또는 `--allow-empty` 로 선언한 0행
2     provider·정규화 실패(HTTP·응답 형식·행 계약·자격 부재·설명 없는 0행·마감 전 거래일)
3     lake 실패(CAS 패배·schema 불일치·I/O·quarantine·정정으로 설명되지 않는 충돌)
4     커밋은 했지만 결손 종목이 `--max-missing` 보다 많다(부분 수집 — 나중에 다시 돌리면 채운다)
===== ===============================================================

provider 는 둘이다(`_PROVIDERS`): ``krx`` = KRX Open API 보드 전체(KR, `AUTH_KEY`) · ``kis_us`` = KIS 해외
기간별시세(US, 시세 전용 `KIS_QUOTE_*` 키, 커밋된 유니버스 파일의 종목·거래소).

파티션은 거래일이 아니라 **기간**이다 — `D1` = 한 달(`stock_domain::lake::bars_period`). 같은
달의 이전 거래일이 이미 커밋돼 있으므로 커밋은 누적 스냅샷이다: 기존 세대를 읽어 이번 행과 합친
뒤(`snapshot_for_commit`) 전체를 다음 세대로 쓴다. lake 세대는 델타가 아니다.

그래서 커밋이 durable 해지면 같은 파티션에 gc 를 돌린다(`manifest.run_partition_gc`, 기본 유예
24h · `--gc-grace-hours` · `--no-gc`). 돌리지 않으면 밀려난 세대가 거래일 수만큼 남는다 —
실측 16.9×(`docs/research/2026-09-21-lake-partition-bench/` §결론 4). 단 **현재 `--pin-evidence`와 별도 trusted
`--pin-binding-sha256` 없이는 gc가 돌지 않는다** — replay·trial 이 이름한 세대를 모르는 채로 지우지 않기 위해서다.
gc 결과·건너뛴 사유는 manifest 의 `gc` 필드에 남고, **gc 실패는 수집 성공을 뒤집지 않는다**
(데이터는 이미 durable, 종료코드 유지).

정정: 같은 원천이 이미 커밋된 봉을 다른 값으로 다시 주면 기존 행은 그대로 두고 `revision + 1` 행을
이번 수신 시각으로 덧붙인다(`normalize.bars.merge_with_committed`, IMP-50 §8·§9). manifest 의
`revised_bars` 가 무엇이 어떻게 바뀌었는지 말한다. 다른 원천의 다른 값은 거부(종료코드 3)다.

체결 없음·결손: `bars.v1` 가격 열은 non-nullable 이라 행이 될 수 없으므로, 같은 커밋의 generation
계보(`source_revisions`)에 표지로 남는다 — ``coverage:D1:<date>:<source>:<scope>`` 한 줄(그날을 수집했다)
과 ``bar-status:D1:<date>:NO_TRADE|MISSING:<instrument_id>``(`normalize.bars` 표지 규칙). job manifest 가
아니라 세대 자체가 말하므로 lake reader 가 job 기록 없이 구분한다.

멱등: 같은 거래일을 다시 돌려 새 행도 새 표지도 없으면 두 경우다. 응답 계보가 이미 세대에 있으면
`expected_prev = CURRENT - 1` 로 커밋해 lake 의 재시도 경로에 들어간다 — 바이트와 계보가 같으면 **같은
generation** 이 돌아온다. 응답 바이트만 달라 계보가 새로우면(행은 같은데 원문의 다른 칸이 바뀐 경우)
커밋하지 않는다 — 행을 만들지 않은 계보는 세대에 넣지 않고 manifest `skipped` 에 남긴다.

자격은 환경변수 **이름**으로만 받는다(KRX = `--api-key-env`, KIS = `KIS_QUOTE_*`). env 파일을 로드하지
않고(`load_dotenv` 기본 탐색 금지), 값은 로그·manifest·예외 메시지 어디에도 넣지 않는다.

`--symbol-master <lake-root>` 를 주면 provider 심볼을 커밋된 symbol master(S8 E-5b)로 판정해
불투명 영구 `instrument_id` 로 바꿔 쓴다. 판정이 UNKNOWN·AMBIGUOUS 인 심볼은 **커밋에서 빠지고**
manifest 의 `unresolved_symbols` 에 사유와 함께 남는다 — 파서가 id 를 지어내면 한 종목이 영구 id
두 개를 갖는다(GPT-PROPOSAL-0003 §1). 기본값은 현행 그대로 raw provider 심볼이고, 어느 쪽인지는
manifest 의 `id_scheme` 과 generation 의 `source_revisions` 에 있는 `id-scheme:` 항목이 말한다.
"""

from __future__ import annotations

import argparse
import inspect
import os
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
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
from ..normalize.bars import (
    BAR_STATUS_MISSING,
    MALFORMED_REASON_PREFIX,
    BAR_STATUS_NO_TRADE,
    COVERAGE_SCOPE_ALL,
    BarConflictError,
    call_kernel,
    coverage_marker,
    listed_scope,
    session_close_ns,
    session_open_ns,
)
from ..providers.base import ProviderAdapter, ProviderError, RawRequest, source_revisions

EXIT_OK = 0
EXIT_PROVIDER = 2
EXIT_LAKE = 3
EXIT_PARTIAL = 4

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
    상태 자체라 조용히 하나를 고르지 않고 드러낸다(`stock_data::bars_ingest::snapshot::id_scheme_of`).
    """
    return stockcore.bars_id_scheme_of(list(source_revisions))


#: `stock_domain::lake::bars_partition` 이 돌려주는 domain 경로의 접두. lake API 는 dataset
#: 아래의 상대 파티션을 받으므로 여기서 떼어낸다(접두가 바뀌면 조용히 통과하지 않고 오류다).
_DOMAIN_PREFIX = f"lake/canonical/{DATASET}/"

#: provider id → (market, timeframe, version). provider 모듈은 `_build_provider` 안에서만
#: import 해 프로세스가 고른 하나만 싣는다(§17: "24h worker 에 모든 provider 를 import 시키지
#: 않는다"). 여기 적힌 version 은 provider 객체의 `version` 과 대조하므로 갈라지면 즉시 드러난다.
_PROVIDERS: dict[str, tuple[str, str, str]] = {
    "krx": ("KR", "D1", "1.0.0"),
    "kis_us": ("US", "D1", "1.0.0"),
}
#: provider id → 기본 writer id(`--writer-id` 생략 시).
_WRITER_IDS: dict[str, str] = {
    "krx": "stockbot_io.krx_daily",
    "kis_us": "stockbot_io.kis_us_daily",
}


def build_parser() -> argparse.ArgumentParser:
    """CLI 계약."""
    parser = argparse.ArgumentParser(
        prog="python -m stockbot_io.jobs.ingest_bars",
        description="provider 일봉 → canonical lake 한 번 수집하고 종료한다",
    )
    parser.add_argument("--provider", required=True, choices=sorted(_PROVIDERS))
    parser.add_argument("--market", required=True, help="시장 코드(KR·US)")
    parser.add_argument("--date", required=True, help="거래일 YYYY-MM-DD(그 시장 현지 날짜)")
    parser.add_argument("--lake-root", required=True, help="lake 루트 디렉터리")
    parser.add_argument("--symbols", default=None, help="쉼표 구분 종목 목록(생략 = 전체)")
    parser.add_argument(
        "--api-key-env",
        default="KRX_OPENAPI_KEY",
        help="krx: API 키를 담은 환경변수 이름(값이 아니라 이름)",
    )
    parser.add_argument(
        "--token-cache-dir",
        default=None,
        help="kis_us: KIS 토큰 캐시 디렉터리(필수 — 레거시와 같은 파일·잠금으로 발급 한도를 나눠 쓴다)",
    )
    parser.add_argument(
        "--universe",
        default=None,
        help="kis_us: 유니버스 파일(stockbot_universe.v1). 생략 = 커밋된 US 기본 유니버스",
    )
    parser.add_argument(
        "--max-missing",
        type=int,
        default=0,
        help="결손 종목이 이 수를 넘으면 커밋 뒤 종료코드 4(기본 0)",
    )
    parser.add_argument("--writer-id", default=None)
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



#: 연장 시간(장전·장후) 분봉 dataset — `stock_domain::lake::BARS_EXT_DATASET`.
EXT_DATASET = "bars_ext"
_EXT_DOMAIN_PREFIX = f"lake/canonical/{EXT_DATASET}/"


def bars_ext_partition(market: str, timeframe: str, date_iso: str) -> str:
    """`bars_ext` dataset 아래 상대 파티션(`market=KR/tf=M1/date=2026-10-02`) — `stockcore.bars_ext_partition`."""
    domain_path = stockcore.bars_ext_partition(market, timeframe, date_iso)
    if not domain_path.startswith(_EXT_DOMAIN_PREFIX):
        raise RuntimeError(f"bars_ext 파티션 경로가 {_EXT_DOMAIN_PREFIX} 로 시작하지 않는다: {domain_path}")
    return domain_path[len(_EXT_DOMAIN_PREFIX) :]

@dataclass
class _ProviderContext:
    """provider 를 만드는 데 필요한 것 — 자격은 provider 마다 다르다."""

    client: httpx.Client
    now_ns: Callable[[], int]
    environ: Mapping[str, str]
    sleep: Callable[[float], None]
    api_key: str = ""
    token_cache_dir: Path | None = None
    venues: dict[str, str] = field(default_factory=dict)
    #: KIS 클라이언트(토큰 사실을 manifest 에 남기려고 보관).
    kis: Any = None


def _token_of(ctx: _ProviderContext) -> dict[str, Any] | None:
    """KIS 토큰 사실(새로 발급했는가 · 캐시에 못 쓴 사유). KIS 를 쓰지 않는 provider 는 None."""
    if ctx.kis is None:
        return None
    return {"issued": ctx.kis.issued_token, "cache_error": ctx.kis.cache_error}


def _build_provider(name: str, ctx: _ProviderContext) -> ProviderAdapter:
    """고른 provider 하나만 import 해서 만든다."""
    if name == "krx":
        from ..providers.kr.krx_daily import KrxDailyProvider

        return KrxDailyProvider(ctx.api_key, ctx.client, now_ns=ctx.now_ns)
    if name == "kis_us":
        from ..providers.kis import KisQuoteClient, QuoteCredentials
        from ..providers.us.kis_daily import KisUsDailyProvider

        ctx.kis = KisQuoteClient(
            QuoteCredentials.from_env(ctx.environ),
            ctx.client,
            token_cache_dir=ctx.token_cache_dir,
            sleep=ctx.sleep,
        )
        return KisUsDailyProvider(ctx.kis, ctx.venues, now_ns=ctx.now_ns)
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


def resolve_statuses(
    lake_root: Path | None,
    market: str,
    provider: str,
    statuses: Mapping[str, str],
    ts_ns: int,
) -> tuple[dict[str, str], list[str]]:
    """행이 없는 봉(체결 없음·결손)의 심볼 → id. `lake_root` 가 None 이면 raw 표기 그대로다.

    판정 규칙은 :func:`resolve_rows` 와 같다(그 봉의 시각, 판정 실패는 빠지고 사유가 남는다).
    """
    if lake_root is None or not statuses:
        return dict(statuses), []
    symbols = sorted(statuses)
    verdicts = stockcore.symbol_resolve(
        str(lake_root), market, symbols, provider=provider, at_ns=ts_ns
    )
    resolved: dict[str, str] = {}
    unresolved: list[str] = []
    for verdict in verdicts:
        symbol = verdict["symbol"]
        if verdict["status"] != "RESOLVED":
            unresolved.append(f"{symbol}: {verdict['reason']}")
            continue
        resolved[verdict["instrument_id"]] = statuses[symbol]
    return resolved, sorted(unresolved)


@dataclass(frozen=True)
class LakeSnapshot:
    """다음 generation 으로 쓸 스냅샷과, 그것을 쓰는 자리."""

    #: 파티션 전체 행(기존 세대 + 이번 수집).
    rows: list[dict[str, Any]]
    #: 계보 합집합. 세대 안의 행이 여러 실행에서 왔으므로 출처도 전부 남는다.
    source_revisions: list[str]
    #: 첫 관측 `pit_available_at_ns` 를 유지한 행 수.
    carried_pit_rows: int
    #: 이번 수집이 새로 넣은 행 수(새 봉 + 정정).
    added_rows: int
    #: CAS 자리. `None` = 커밋하지 않는다(새 행·표지 없이 응답 계보만 새롭다). 아래 참조.
    expected_prev: int | None
    #: 정정으로 덧붙인 revision 과, 체결 없음 → 체결로 바뀐 봉.
    revised: list[str] = field(default_factory=list)
    #: 이번에 체결 없음이라 했으나 이미 체결 행이 커밋된 봉의 종목 — 건너뛰고 센다(저장된 행 유지, 표지 없음).
    no_trade_conflicts: list[str] = field(default_factory=list)


@dataclass
class SnapshotCommit:
    """:func:`commit_snapshot` 의 결과 — :class:`LakeSnapshot` 의 계획 값과 커밋 요약, 파티션 행은 없다."""

    #: 다음 세대의 파티션 행 수(기존 세대 + 이번 수집).
    partition_rows: int
    source_revisions: list[str]
    carried_pit_rows: int
    added_rows: int
    #: `None` = 쓰지 않았다(:class:`LakeSnapshot` 와 같은 규칙).
    expected_prev: int | None
    revised: list[str]
    no_trade_conflicts: list[str]
    #: `stockcore.lake_commit_bars` 와 같은 manifest 요약, 쓰지 않았으면 `None`.
    commit: dict[str, Any] | None


def commit_snapshot(
    lake_root: Path,
    market: str,
    timeframe: str,
    date_iso: str,
    rows: list[dict[str, Any]],
    revisions: list[str],
    current: int | None,
    id_scheme: str = ID_SCHEME_RAW,
    *,
    writer_id: str,
    coverage: str | None = None,
    statuses: Mapping[str, str] | None = None,
    extra_markers: Sequence[str] = (),
    extended: bool = False,
) -> SnapshotCommit:
    """:func:`snapshot_for_commit` + `stockcore.lake_commit_bars` 를 한 번의 Rust 호출로
    (`stockcore.bars_snapshot_commit`) — 규칙·계보·CAS 는 같고, 파티션 행이 파이썬 dict 로 오가지 않는다.

    왜(리드 46 2026-10-13): KR 분봉 하루 파티션은 약 60만 행이다. 두 단계로 부르면 병합된 파티션 전체가 dict 로
    돌아왔다가(행당 약 2.3 KB 실측, af 하네스) 커밋에서 다시 읽혀, 4종목 재수집이 16 초 만에 여유 메모리를
    3.38 GB 에서 0.21 GB 로 떨어뜨렸다. 여기서 파이썬을 건너는 것은 이번 수집 행뿐이다.
    """
    out = call_kernel(
        stockcore.bars_snapshot_commit,
        str(lake_root),
        market,
        timeframe,
        date_iso,
        rows,
        list(revisions),
        current,
        day_ts=session_open_ns(market, date_iso),
        id_scheme=id_scheme,
        writer_id=writer_id,
        coverage=coverage,
        statuses=list((statuses or {}).items()),
        extra_markers=list(extra_markers),
        extended=extended,
    )
    return SnapshotCommit(
        partition_rows=int(out["partition_rows"]),
        source_revisions=list(out["source_revisions"]),
        carried_pit_rows=int(out["carried_pit_rows"]),
        added_rows=int(out["added_rows"]),
        expected_prev=out["expected_prev"],
        revised=list(out["revised"]),
        no_trade_conflicts=list(out.get("no_trade_conflicts") or []),
        commit=out["commit"],
    )


def snapshot_for_commit(
    lake_root: Path,
    market: str,
    timeframe: str,
    date_iso: str,
    rows: list[dict[str, Any]],
    revisions: list[str],
    current: int | None,
    id_scheme: str = ID_SCHEME_RAW,
    *,
    coverage: str | None = None,
    statuses: Mapping[str, str] | None = None,
    extra_markers: Sequence[str] = (),
    extended: bool = False,
) -> LakeSnapshot:
    """커밋할 스냅샷을 만든다 — 기간 파티션이라 기존 세대를 읽어 합쳐야 한다.

    `extended=True` = 정규장 `bars` 가 아니라 연장 시간 분봉의 `bars_ext` 파티션(`bars_ext_partition`)을
    읽어 합친다 — 규칙은 같다.

    계산은 Rust 다(`stock_data::bars_ingest::snapshot`, `stockcore.bars_snapshot` — 커밋된 세대도 Rust 가
    직접 읽어 파티션 행이 파이썬 dict 로 오가지 않는다). 여기서는 달력(그날 개장 = 일봉 `ts_ns`)만 정한다.

    `D1` 파티션은 한 달(`stock_domain::lake::bars_period`)이고 lake 세대는 **스냅샷**이므로,
    같은 달의 둘째 날을 이번 행만으로 커밋하면 첫째 날 행이 사라진다. 그래서 커밋된 세대를 다시
    읽어 `merge_with_committed` 규칙으로 합치고, 계보도 합집합으로 이어받는다.

    `coverage` 는 이번 수집의 ``coverage:`` 표지, `statuses` 는 행이 없는 봉(`instrument_id` →
    `NO_TRADE`·`MISSING`)이다. `extra_markers` 는 그 밖의 표지(여러 날을 한 번에 넣는 기준지수 이력의
    날짜별 ``coverage:``, `jobs/ingest_benchmarks.py`)다. 표지도 계보에 들어간다. 커밋된 세대와 대조한다:

    * 이미 행(체결)이 있는 봉을 이번에 `NO_TRADE` 라고 하면 **건너뛰고 센다**(`no_trade_conflicts`, 리드 결정
      2026-10-07) — `bars.v1` 은 가격 없는 revision 을 쓸 수 없고 한쪽을 고르지 않으므로 저장된 행을 두고 표지를
      쓰지 않는다. 한 종목의 불일치가 파티션의 다른 봉 커밋을 막지 않고, 실행은 부분 성공(4)으로 드러난다.
    * 이미 행이나 `NO_TRADE` 가 있는 봉의 `MISSING` 은 버린다 — 이번에 다시 못 받았을 뿐 새 사실이 아니다.
    * 커밋된 `NO_TRADE` 봉에 이번에 행이 오면 행이 들어가고 `revised` 에 남는다(reader 는 행을 쓴다).

    `expected_prev`:

    * 파티션이 비었으면 **0** — 첫 세대.
    * 새 행이나 새 표지가 있으면 **`CURRENT`** — 다음 세대를 CAS 로 발행한다.
    * 둘 다 없고 이번 응답 계보도 이미 세대에 있으면 **`CURRENT - 1`** — lake 의 멱등 경로로 들어가
      같은 바이트·같은 계보면 기존 generation 을 그대로 돌려받는다.
    * 둘 다 없는데 응답 계보만 새로우면 **None** — 커밋하지 않는다.

    격리된 파일이 있으면 read-back 이 짧다는 뜻이고, 짧은 스냅샷에 합치면 그 행들이 다음 세대에서
    사라진다. 그래서 병합하지 않고 오류다.

    `id_scheme` 이 커밋된 세대의 표기와 다르면 **합치지 않고 오류**다. 누적 커밋은 기존 행과
    이번 행을 한 세대에 담으므로, 표기가 다르면 그 세대가 provider 심볼과 불투명 영구 id 를
    동시에 갖게 된다. 둘은 생긴 게 같고 뜻이 다르므로 나중 reader 가 구분할 방법이 없다 —
    컷오버는 명시적인 세대 마이그레이션 한 번이지 옵션 바뀐 재실행이 아니다
    (GPT-PROPOSAL-0003 §1).
    """
    day_ts = session_open_ns(market, date_iso)
    out = call_kernel(
        stockcore.bars_snapshot,
        str(lake_root),
        market,
        timeframe,
        date_iso,
        rows,
        list(revisions),
        current,
        day_ts=day_ts,
        id_scheme=id_scheme,
        coverage=coverage,
        statuses=list((statuses or {}).items()),
        extra_markers=list(extra_markers),
        extended=extended,
    )
    return LakeSnapshot(
        rows=out["rows"],
        source_revisions=out["source_revisions"],
        carried_pit_rows=out["carried_pit_rows"],
        added_rows=out["added_rows"],
        expected_prev=out["expected_prev"],
        revised=out["revised"],
        no_trade_conflicts=list(out.get("no_trade_conflicts") or []),
    )


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    """job 본문. 반환값이 프로세스 종료코드다."""
    args = build_parser().parse_args(argv)
    env = os.environ if environ is None else environ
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
    writer_id = args.writer_id or _WRITER_IDS[args.provider]
    # pid 까지 넣어야 같은 나노초에 뜬 두 프로세스가 서로의 실행 기록을 덮어쓰지 않는다.
    job_id = f"{args.provider}-{market}-{args.date}-{started_at_ns}-{os.getpid()}"
    try:
        partition = bars_partition(market, timeframe, args.date)
    except ValueError as exc:
        # 인자 자체가 틀린 경우(usage)는 argparse 실패와 같은 자리다 — manifest 를 남길 실행이
        # 아직 없고, 파티션이 없으니 어디에 남길지도 정해지지 않는다.
        print(f"[ingest_bars] --date {args.date}: {exc}", file=sys.stderr)
        return EXIT_PROVIDER

    token: dict[str, Any] | None = None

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
        missing_symbols: list[str] | None = None,
        revised_bars: list[str] | None = None,
        skipped: list[str] | None = None,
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
            skipped=skipped or [],
            revised_bars=revised_bars or [],
            missing_symbols=missing_symbols or [],
            gc=gc,
            token=token,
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

    # 확정되지 않은 봉을 받지 않는다. 장중 응답은 그날의 부분 봉이고(KIS), lake reader 도 마감 전
    # 수신을 PIT 위반으로 거부한다(`lake_daily.rs` occurred <= available).
    try:
        close_ns = session_close_ns(market, args.date)
    except ValueError as exc:
        return finish(exit_code=EXIT_PROVIDER, error=f"session calendar: {exc}")
    if started_at_ns < close_ns:
        return finish(
            exit_code=EXIT_PROVIDER,
            error=(
                f"{args.date} {market} 정규장이 아직 끝나지 않았다(마감 {close_ns} > 지금 "
                f"{started_at_ns}) — 확정되지 않은 일봉은 받지 않는다"
            ),
        )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    ctx = _ProviderContext(client=http_client, now_ns=now_ns, environ=env, sleep=sleep)
    if args.provider == "krx":
        ctx.api_key = env.get(args.api_key_env, "")
        if not ctx.api_key:
            if owns_client:
                http_client.close()
            return finish(
                exit_code=EXIT_PROVIDER,
                error=f"환경변수 {args.api_key_env} 가 비어 있다 — 키는 env 이름으로만 받는다",
            )
    elif args.provider == "kis_us":
        if not args.token_cache_dir:
            if owns_client:
                http_client.close()
            # 캐시 없이 돌면 실행마다 발급한다 — 발급 한도(분당 1회)를 레거시·다른 job 과 나눠 쓰지 못한다.
            return finish(exit_code=EXIT_PROVIDER, error="--provider kis_us 는 --token-cache-dir 이 필요하다")
        from ..universe import US_DEFAULT_UNIVERSE, UniverseError, load_universe

        try:
            universe = load_universe(Path(args.universe) if args.universe else US_DEFAULT_UNIVERSE)
        except (OSError, UniverseError) as exc:
            if owns_client:
                http_client.close()
            return finish(exit_code=EXIT_PROVIDER, error=f"유니버스를 읽지 못했다: {exc}")
        if universe.market != market:
            if owns_client:
                http_client.close()
            return finish(
                exit_code=EXIT_PROVIDER,
                error=f"유니버스 {universe.ref} 는 {universe.market} 것이다",
            )
        ctx.token_cache_dir = Path(args.token_cache_dir)
        ctx.venues = universe.venues()
        # 요청 목록을 명시한다 — coverage 표지의 범위가 "보드 전체"가 아니라 이 목록이다.
        symbols = symbols if symbols is not None else universe.symbols()

    try:
        try:
            provider = _build_provider(args.provider, ctx)
        except ProviderError as exc:
            return finish(exit_code=EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")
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
            # Review E4-3 (lead 46 2026-10-13): one damaged instrument row is that instrument's MISSING
            # (stated in the lineage, a hole downstream), never the whole day's refusal — the run ends
            # partial (4) naming it. A provider without the option refuses as before.
            if "malformed_as_missing" in inspect.signature(provider.normalize_report).parameters:
                report = provider.normalize_report(raw, malformed_as_missing=True)
            else:
                report = provider.normalize_report(raw)
        except (ProviderError, ValueError) as exc:
            token = _token_of(ctx)
            return finish(exit_code=EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")
        token = _token_of(ctx)

        # 어느 표기의 세대인지는 계보가 말한다. 한 세대가 두 표기를 섞으면 안 된다.
        revisions = sorted({*source_revisions(raw), f"{ID_SCHEME_MARKER_PREFIX}{id_scheme}"})
        # A board that answered nothing is not covered (review E4-1): no marker, so the day stays
        # uncovered and a later run takes it again; the rows that came commit and the run is partial.
        empty_boards = sorted(report.empty_sources) if symbols is None else []
        coverage = (
            None
            if empty_boards
            else coverage_marker(
                timeframe,
                args.date,
                provider.provider_id,
                COVERAGE_SCOPE_ALL if symbols is None else listed_scope(symbols),
            )
        )
        raw_statuses = dict.fromkeys(report.no_trade_symbols, BAR_STATUS_NO_TRADE)
        raw_statuses.update(dict.fromkeys(report.missing, BAR_STATUS_MISSING))
        missing_list = [f"{symbol}: {reason}" for symbol, reason in sorted(report.missing.items())]
        rows: list[dict[str, Any]] = report.rows
        unresolved: list[str] = []
        statuses = dict(raw_statuses)
        if symbol_master is not None and (rows or raw_statuses):
            try:
                resolved = resolve_rows(symbol_master, market, args.symbol_provider, rows)
                statuses, unresolved_statuses = resolve_statuses(
                    symbol_master,
                    market,
                    args.symbol_provider,
                    raw_statuses,
                    session_open_ns(market, args.date),
                )
            except RuntimeError as exc:  # 원장 자체를 읽을 수 없다
                return finish(
                    exit_code=EXIT_LAKE,
                    error=f"symbol master 를 읽지 못했다: {exc}",
                    rows=len(rows),
                    source_revisions=revisions,
                    no_trade_symbols=report.no_trade_symbols,
                    degraded_rows=report.degraded_rows,
                    missing_symbols=missing_list,
                )
            rows = resolved.rows
            unresolved = sorted(set(resolved.unresolved) | set(unresolved_statuses))
        common: dict[str, Any] = {
            "rows": len(rows),
            "source_revisions": revisions,
            "no_trade_symbols": report.no_trade_symbols,
            "degraded_rows": report.degraded_rows,
            "unresolved_symbols": unresolved,
            "missing_symbols": missing_list,
        }
        malformed = sorted(
            symbol for symbol, why in report.missing.items() if why.startswith(MALFORMED_REASON_PREFIX)
        )
        # A damaged row is partial whatever --max-missing allows: the source sent something broken.
        partial = len(report.missing) > args.max_missing or bool(malformed) or bool(empty_boards)
        if not rows:
            # `--allow-empty` 은 원천이 0행을 준 경우만 받는다 — 심볼 판정 실패·요청 종목 전부 결손은 선언으로
            # 숨기지 않는다(그 둘은 아래 사유로 실패한다).
            if args.allow_empty and not unresolved and not report.missing:
                return finish(exit_code=EXIT_OK, **common)
            reason = (
                f"{args.date} 행 0개 — 원천이 휴장일·미발행·인증 문제를 0행으로 줄 수 있다. "
                "예상한 상황이면 --allow-empty 로 선언한다"
            )
            if unresolved:
                # 0행의 원인이 provider 가 아니라 심볼 판정이면 그렇게 말한다.
                reason = (
                    f"{args.date} 남은 행 0개 — symbol master 가 {len(unresolved)}개 심볼을 "
                    "판정하지 못했다. manifest 의 unresolved_symbols 참조"
                )
            elif report.missing:
                reason = (
                    f"{args.date} 행 0개 — 요청한 {len(report.missing)}개 종목 모두 결손. "
                    "manifest 의 missing_symbols 참조"
                )
            return finish(exit_code=EXIT_PROVIDER, error=reason, **common)
        if args.dry_run:
            return finish(exit_code=EXIT_PARTIAL if partial else EXIT_OK, **common)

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
                coverage=coverage,
                statuses=statuses,
            )
        except BarConflictError as exc:
            # 정정으로 설명되지 않는 충돌. 누적 커밋은 새 바이트라 lake 의 재시도 검증에 걸리지
            # 않으므로 여기서 막지 않으면 조용한 덮어쓰기가 된다.
            return finish(exit_code=EXIT_LAKE, error=f"커밋된 세대와 충돌: {exc}", **common)
        except ValueError as exc:  # 행 계약 위반 = 정규화 결함
            return finish(exit_code=EXIT_PROVIDER, error=f"행 계약 위반: {exc}", **common)
        except RuntimeError as exc:  # LakeError
            return finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)

        conflicts_note = (
            [
                f"체결 없음 충돌 {len(snapshot.no_trade_conflicts)}종목 — 이미 체결 행이 커밋된 봉을 원천이 지금 체결 없음이라 한다: "
                f"{', '.join(snapshot.no_trade_conflicts[:10])} — 저장된 행을 두고 표지를 쓰지 않았다(건너뜀)"
            ]
            if snapshot.no_trade_conflicts
            else []
        )
        exit_code = EXIT_PARTIAL if partial or snapshot.no_trade_conflicts else EXIT_OK
        if snapshot.expected_prev is None:
            return finish(
                exit_code=exit_code,
                generation=current,
                committed=False,
                carried_pit_rows=snapshot.carried_pit_rows,
                skipped=[
                    "재관측: 새 행·새 표지가 없고 응답 계보만 새롭다 — 커밋하지 않는다"
                    "(행을 만들지 않은 계보는 세대에 넣지 않는다)",
                    *conflicts_note,
                ],
                **common,
            )
        try:
            summary = stockcore.lake_commit_bars(
                str(lake_root),
                market,
                timeframe,
                args.date,
                snapshot.rows,
                writer_id=writer_id,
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
            exit_code=exit_code,
            generation=int(summary["generation"]),
            committed=True,
            carried_pit_rows=snapshot.carried_pit_rows,
            revised_bars=snapshot.revised,
            skipped=conflicts_note,
            gc=gc_report,
            error=(
                f"결손 {len(report.missing)}개(손상 {len(malformed)}) — --max-missing {args.max_missing}"
                + (f" · 빈 보드 {', '.join(empty_boards)} — coverage 표지를 쓰지 않았다" if empty_boards else "")
                + ", 커밋은 했다. 다시 돌리면 받은 종목은 그대로 두고 결손만 채운다"
            )
            if partial
            else None,
            **common,
        )
    finally:
        if owns_client:
            http_client.close()


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    raise SystemExit(main())
