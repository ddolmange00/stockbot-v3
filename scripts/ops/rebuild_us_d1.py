#!/usr/bin/env python3
"""미장 일봉 이력 재구축(T4.11) — yfinance 이관 행뿐인 US D1 키를 KIS 원가로 다시 받아, 대조가 통과한 lane 만 전환한다.

    <python> scripts/ops/rebuild_us_d1.py --phase probe|plan|fetch|stage|parity|confirm|commit \\
        --lake-root data/lake/canonical --state-dir data/state [--work-dir DIR] [--env-file env/trade.env] [phase 인자]

설계 = `docs/research/2026-10-18-us-d1-rebuild.md`. 요약:

* 원천 = KIS 해외 기간별시세 ``HHDFS76240000`` ``MODP=0``(매일 적재와 같은 TR·같은 원천 ``kis_overseas_dailyprice``),
  100행씩 ``BYMD`` 로 거슬러(`KisBenchmarkDailyProvider.fetch_range`). 수정주가는 저장하지 않는다 — 조정은 읽을 때
  커널(`stock_data::adjust`)이 원장으로 한다.
* 실 lake 에는 ``commit`` 만 쓴다. 그 전 단계는 전부 ``--work-dir``(기본 ``<state-dir>/us_d1_rebuild``) 안이다.

단계(설치 순서, 각 단계는 실패하면 0 이 아닌 종료코드로 멈춘다):

=========  ====================================================================================================
``probe``  **KIS 호출 1회** — ``--probe-symbol``(AAPL·NAS)의 ``BYMD = --depth-from``(2016-09-06) 쪽. 그날 이하의 행이
           있고 가장 늦은 행이 그날 10일 안이면 ``DEPTH_OK``, 아니면 ``DEPTH_SHORT``(종료 6 — 이 깊이로는 받지 않는다).
           ``probe.json`` 에 행 수·날짜·지연(ms).
``plan``   실 lake 를 읽기만(월마다 Rust 스캔 `bars_bar_sources`) — 최고 revision 이 yfinance 인 키를 종목마다
           (첫 날·끝 날·키 수)로 세고 명부(`us_universe_master.json`)의 KIS 거래소를 붙인다. ``plan.json``.
``fetch``  종목마다 그 Yahoo 구간을 KIS 원가로 받아 불변 Parquet 청크(``fetch/chunk-*.parquet`` + ``chunks.json`` sha256)에
           쌓는다. 이어 하기(``fetch/progress.json``). ``--key-slot 1``(``KIS_QUOTE_*``) · ``--key-slot 2``(``KIS_QUOTE_2_*``,
           파일에 없으면 1 만 쓰고 로그에 적는다) — 키마다 스레드 하나. 체결 없음(거래량 0 평봉)도 그 칸 그대로 받는다.
``stage``  청크 → 별도 lake(``stage/<digest16>/canonical``) — 월마다 한 세대, 실 lake 에서 지금도 yfinance 가 최고 revision
           인 키·종목의 Yahoo 구간 안의 행만. 같은 키를 두 번 받았으면 늦게 받은 행.
``parity`` 실 lake 의 US 원장(``corporate_actions``·``break_verdicts``·``symbol_master`` 현재 세대)을 stage 루트에 그대로
           복사하고, A = `bars_view_panel(실 lake)` · B = `bars_view_panel(stage)`(+ 저장 패널)를 같은 시각으로 읽어
           `stockbot_io.d1_rebuild_parity` 규칙으로 종목마다 판정한다. ``parity/<시각>/{lanes,steps}.parquet`` + ``summary.json``.
``confirm`` (선택, KIS 호출) ``LEDGER_GAP`` 계단마다 KIS ``MODP=1`` 한 쪽 — 같은 응답 안 수정가/원가 비의 걸음이 Yahoo 의
           계수와 1 % 안으로 같으면 확인. 먼저 알려진 사례(NVDA 10:1 2024-06-10)를 확인한다(아니면 종료 7). 결과 =
           `stockbot_io.jobs.commit_fact_check_actions` 입력 형식 CSV(리드 검토 → dry-run → ``--apply``). 원장에 직접 쓰지 않는다.
``commit`` **전환(게이트)** — 최신(또는 ``--parity-dir``) 대조의 ``PASS`` 종목만, 실 lake 월 파티션마다 한 번
           (`ingest_bars.commit_snapshot`, 누적 스냅샷 · 잠금 = ``ingest_daily.US.lock``). 행 = KIS 원가(C0: yfinance r0
           위의 r1 정정 — r0 는 바이트 그대로), 그 lane 범위 안에서 KIS 가 주지 않은 Yahoo 세션 = ``MISSING`` 표지
           (`d1_session` 규칙 7), 날마다 ``coverage:`` 표지, 계보 요약 한 줄. 대조의 규칙 판·stage digest·원장 세대가 지금과
           다르거나, 대조가 CLEAN 이 아닌데 ``--only-passed`` 가 없으면 아무것도 쓰지 않고 종료 1. ``--dry-run`` = 계획 수치만.
=========  ====================================================================================================

자격 = ``--env-file`` 에서 그 단계가 쓰는 이름만(`ingest_daily.read_env_file`, 계좌·주문 이름이 있으면 거부). 값은 로그·
manifest·청크 어디에도 없다. 메모리: 단계마다 여유가 ``--min-free-gb``(2.5) 아래면 멈춘다(이어 하기 가능).

종료코드: 0 완료 · 1 사용법·게이트 거부·자격 파일 · 2 provider(자격·네트워크) · 3 lake · 4 부분(남은 종목·메모리 정지) ·
6 깊이 부족(probe) · 7 수정주가 뜻 확인 실패(confirm). 판단 권한 0: 시세 사실만 다룬다. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import csv
import ctypes
import hashlib
import json
import math
import os
import shutil
import sys
import threading
import time
import uuid
from collections import deque
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import asdict, dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import backfill_us_daily  # noqa: E402  (같은 폴더 — 커밋 잠금 대기를 같이 쓴다)
import httpx  # noqa: E402
import ingest_daily  # noqa: E402  (같은 폴더 — 로그·달력·잠금·자격 파일 읽기)
import pyarrow as pa  # noqa: E402
import pyarrow.compute as pc  # noqa: E402
import pyarrow.dataset as pads  # noqa: E402
import pyarrow.parquet as pq  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io import d1_rebuild_parity as parity_rule  # noqa: E402
from stockbot_io.fsio import atomic_write_json  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.manifest import (  # noqa: E402
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from stockbot_io.normalize.bars import (  # noqa: E402
    BAR_STATUS_MISSING,
    BARS_COLUMNS,
    BarConflictError,
    NormalizeError,
    bar_status_marker,
    coverage_marker,
    listed_scope,
)
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    QuoteCredentials,
)
from stockbot_io.providers.kis_benchmark_daily import KisBenchmarkDailyProvider  # noqa: E402
from stockbot_io.providers.us.kis_daily import PROVIDER_ID, PROVIDER_VERSION  # noqa: E402
from stockbot_io.universe import Benchmark, load_us_master_roster  # noqa: E402

MARKET = "US"
TIMEFRAME = "D1"
TZ = ZoneInfo("America/New_York")
WRITER_ID = "stockbot_io.us_d1_rebuild"
STAGE_WRITER_ID = "stockbot_io.us_d1_rebuild.stage"
JOB_VERSION = "1.0.0"
DIGEST_ENDPOINT = "dailyprice-rebuild-digest"
YAHOO = parity_rule.YAHOO_SOURCE
PROBE_SCHEMA = "us_d1_rebuild_probe.v1"
PLAN_SCHEMA = "us_d1_rebuild_plan.v1"
PROGRESS_SCHEMA = "us_d1_rebuild_progress.v1"
CHUNKS_SCHEMA = "us_d1_rebuild_chunks.v1"
STAGE_SCHEMA = "us_d1_rebuild_stage.v1"
SUMMARY_SCHEMA = "us_d1_rebuild_parity.v1"
CONFIRM_SCHEMA = "us_d1_rebuild_confirm.v1"
COMMIT_SCHEMA = "us_d1_rebuild_commit.v1"

EXIT_OK = 0
EXIT_USAGE = 1
EXIT_PROVIDER = 2
EXIT_LAKE = 3
EXIT_PARTIAL = 4
EXIT_DEPTH_SHORT = 6
EXIT_SEMANTICS = 7
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}

#: 첫 Yahoo 키(f1 · 이 단위 실측 2026-10-18).
DEPTH_FROM = date(2016, 9, 6)
#: 깊이 판정 — 가장 늦은 행이 목표일 이만큼 안이어야 그날에 자료가 있다.
DEPTH_SLACK_DAYS = 10
PROBE_SYMBOL = ("AAPL", "NAS")
#: confirm 의 뜻 확인 사례 — NVDA 10:1, 2024-06-10 첫 거래(이후:이전 = 10:1).
SEMANTICS_CASE = ("NVDA", "NAS", "2024-06-10", 10, 1)
#: 러너 창(설계 노트 §6 수준 변화 지표).
RUNNER_WINDOW_SESSIONS = 756
#: 원장 — B 뷰가 같은 원장으로 읽도록 stage 루트에 그대로 복사하는 데이터셋.
LEDGER_DATASETS = ("corporate_actions", "break_verdicts", "symbol_master")
#: 처음 이만큼 연속 호출 실패(성공 0)면 자격·네트워크로 보고 멈춘다.
ABORT_AFTER_FAILURES = 5
#: fetch 진행 — 다시 부르지 않는 상태.
DONE_STATUSES = frozenset({"ok", "empty", "rejected"})
#: 슬롯 → 자격 이름 접두(owner decision e 2026-10-12: 두 키 모두 시세·데이터 전용).
SLOT_PREFIX = {1: "KIS_QUOTE_", 2: "KIS_QUOTE_2_"}
QUOTE_NAMES = ("APP_KEY", "APP_SECRET", "ENV", "BASE_URL")
#: 정규화가 끝 날짜 이하 최근 N 행만 남기는 상한 — 재구축은 전부 남긴다.
ALL_SESSIONS = 10**7

_PA_TYPES = {
    "instrument_id": pa.string(),
    "market": pa.string(),
    "ts_ns": pa.int64(),
    "open": pa.int64(),
    "high": pa.int64(),
    "low": pa.int64(),
    "close": pa.int64(),
    "price_scale": pa.int32(),
    "volume": pa.int64(),
    "turnover": pa.int64(),
    "pit_available_at_ns": pa.int64(),
    "quality": pa.string(),
    "source_id": pa.string(),
    "revision": pa.int64(),
}
#: 청크 = `bars` 14 열 + 그 행을 준 응답의 계보 한 줄.
CHUNK_SCHEMA = pa.schema(
    [(name, _PA_TYPES[name]) for name in BARS_COLUMNS] + [("page", pa.string())]
)


# ── 공통 ──────────────────────────────────────────────────────────────────


def ny_day(ts_ns: int) -> str:
    """일봉 라벨의 세션 날짜(뉴욕, ISO)."""
    return datetime.fromtimestamp(int(ts_ns) // 1_000_000_000, TZ).date().isoformat()


def compact(iso: str) -> str:
    return iso.replace("-", "")


def dashed(ymd: str) -> str:
    return f"{ymd[:4]}-{ymd[4:6]}-{ymd[6:]}" if len(ymd) == 8 and "-" not in ymd else ymd


def month_bounds_ns(month: str) -> tuple[int, int]:
    """``YYYY-MM`` → [그달 1일 0시, 다음 달 1일 0시) 뉴욕, UTC ns."""
    year, mon = (int(x) for x in month.split("-"))
    start = datetime(year, mon, 1, tzinfo=TZ)
    end = datetime(year + (mon == 12), 1 if mon == 12 else mon + 1, 1, tzinfo=TZ)
    return int(start.timestamp()) * 1_000_000_000, int(end.timestamp()) * 1_000_000_000


def free_gb() -> float:
    """물리 메모리 여유(GB). Windows = GlobalMemoryStatusEx, 그 밖 = /proc/meminfo(없으면 무한)."""
    if sys.platform == "win32":

        class _Status(ctypes.Structure):
            _fields_ = [
                ("dwLength", ctypes.c_ulong),
                ("dwMemoryLoad", ctypes.c_ulong),
                ("ullTotalPhys", ctypes.c_ulonglong),
                ("ullAvailPhys", ctypes.c_ulonglong),
                ("ullTotalPageFile", ctypes.c_ulonglong),
                ("ullAvailPageFile", ctypes.c_ulonglong),
                ("ullTotalVirtual", ctypes.c_ulonglong),
                ("ullAvailVirtual", ctypes.c_ulonglong),
                ("sullAvailExtendedVirtual", ctypes.c_ulonglong),
            ]

        status = _Status()
        status.dwLength = ctypes.sizeof(_Status)
        if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
            return status.ullAvailPhys / 2**30
        return math.inf
    try:
        for line in Path("/proc/meminfo").read_text().splitlines():
            if line.startswith("MemAvailable:"):
                return int(line.split()[1]) / 2**20
    except OSError:
        pass
    return math.inf


class Log:
    """`ingest_daily._Log` + 잠금(두 키의 스레드가 한 파일에 줄을 섞지 않게)."""

    def __init__(self, path: Path, now_ns: Callable[[], int]) -> None:
        self._log = ingest_daily._Log(path, now_ns)
        self._lock = threading.Lock()

    def __call__(self, message: str) -> None:
        with self._lock:
            self._log(f"[rebuild_us_d1] {message}")


def load_json(path: Path, schema: str) -> dict[str, Any] | None:
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return doc if isinstance(doc, dict) and doc.get("schema") == schema else None


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def committed_months(lake_root: Path) -> list[str]:
    """US D1 월 파티션 중 커밋된 것(``CURRENT`` 있음), ``YYYY-MM`` 오름차순."""
    base = lake_root / "bars" / f"market={MARKET}" / f"tf={TIMEFRAME}"
    if not base.is_dir():
        return []
    return sorted(
        entry.name.split("=", 1)[1]
        for entry in base.iterdir()
        if entry.is_dir() and entry.name.startswith("period=") and (entry / "CURRENT").is_file()
    )


def current_generations(root: Path, dataset: str, market: str = MARKET) -> dict[str, int]:
    """``<dataset>/market=<M>/<partition>`` → 현재 generation(``CURRENT``). 데이터셋이 없으면 빈 표."""
    base = root / dataset / f"market={market}"
    out: dict[str, int] = {}
    if not base.is_dir():
        return out
    for part in sorted(p for p in base.iterdir() if p.is_dir()):
        current = part / "CURRENT"
        if current.is_file():
            out[f"{dataset}/market={market}/{part.name}"] = int(current.read_text().strip())
    return out


def ledger_generations(root: Path) -> dict[str, int]:
    out: dict[str, int] = {}
    for dataset in LEDGER_DATASETS:
        out.update(current_generations(root, dataset))
    return out


def copy_current(
    src_root: Path, dst_root: Path, dataset: str, market: str = MARKET
) -> dict[str, int]:
    """`src_root` 의 `dataset` 현재 세대(``CURRENT`` + ``gen-N/`` + 그 manifest)를 `dst_root` 에 바이트 그대로.

    stage 루트의 B 뷰가 실 lake 와 같은 원장을 읽게 하는 복사다(읽는 쪽이 sha256 으로 검증한다). 원본은 읽기만 한다.
    `dst_root` 의 그 데이터셋은 이 job 이 만든 복사본이므로 먼저 지운다."""
    target = dst_root / dataset / f"market={market}"
    if target.exists():
        shutil.rmtree(target)
    out: dict[str, int] = {}
    for name, gen in current_generations(src_root, dataset, market).items():
        part = name.split("/", 2)[2]
        src = src_root / dataset / f"market={market}" / part
        dst = target / part
        (dst / "_manifests").mkdir(parents=True, exist_ok=True)
        shutil.copytree(src / f"gen-{gen}", dst / f"gen-{gen}")
        manifest = f"gen-{gen:010d}.json"
        shutil.copy2(src / "_manifests" / manifest, dst / "_manifests" / manifest)
        shutil.copy2(src / "CURRENT", dst / "CURRENT")
        out[name] = gen
    return out


def load_credentials(
    env_file: str | None,
    slots: Sequence[int],
    environ: Mapping[str, str],
    log: Callable[[str], None],
) -> dict[int, QuoteCredentials]:
    """슬롯 → 시세 전용 자격. 슬롯 1 이 없으면 `ProviderError`, 2 가 없으면 로그에 적고 뺀다(값은 읽기만, 출력 없음)."""
    names: list[str] = []
    for slot in slots:
        prefix = SLOT_PREFIX[slot]
        names += [prefix + n for n in QUOTE_NAMES]
        names += [prefix + v[len("KIS_QUOTE_") :] for v in FORBIDDEN_QUOTE_VARS]
    env: dict[str, str] = dict(environ)
    if env_file:
        env.update(ingest_daily.read_env_file(Path(env_file), names))
    out: dict[int, QuoteCredentials] = {}
    for slot in slots:
        prefix = SLOT_PREFIX[slot]
        mapped = {
            "KIS_QUOTE_" + name[len(prefix) :]: value
            for name, value in env.items()
            if name.startswith(prefix) and (slot != 1 or not name.startswith(SLOT_PREFIX[2]))
        }
        if slot != 1 and not any(mapped.get("KIS_QUOTE_" + n) for n in QUOTE_NAMES):
            log(f"키 슬롯 {slot}({prefix}*) 이름이 자격 파일에 없다 — 슬롯 1 만 쓴다")
            continue
        out[slot] = QuoteCredentials.from_env(mapped)
    if 1 not in out:
        raise ProviderError("키 슬롯 1(KIS_QUOTE_*)이 없다")
    return out


def lane_provider(
    kis: KisQuoteClient, symbol: str, excd: str, now_ns: Callable[[], int]
) -> KisBenchmarkDailyProvider:
    return KisBenchmarkDailyProvider(
        kis,
        Benchmark(
            market=MARKET,
            instrument_id=symbol,
            source=PROVIDER_ID,
            kis_index_code=None,
            kis_excd=excd,
        ),
        now_ns=now_ns,
    )


@dataclass
class Context:
    args: argparse.Namespace
    lake_root: Path
    state_dir: Path
    work: Path
    log: Log
    now_ns: Callable[[], int]
    environ: Mapping[str, str]
    client: httpx.Client | None
    sessions: ingest_daily.Sessions
    sleep: Callable[[float], None]
    free_gb: Callable[[], float]

    def memory_ok(self, where: str) -> bool:
        free = self.free_gb()
        if free < self.args.min_free_gb:
            self.log(
                f"메모리 여유 {free:.2f} GB < {self.args.min_free_gb} GB — {where} 에서 멈춘다(다시 돌리면 이어 한다)"
            )
            return False
        return True

    def kis(self, credentials: QuoteCredentials, http: httpx.Client) -> KisQuoteClient:
        token_dir = Path(self.args.token_cache_dir) if self.args.token_cache_dir else self.state_dir
        return KisQuoteClient(credentials, http, token_cache_dir=token_dir, sleep=self.sleep)


# ── probe ─────────────────────────────────────────────────────────────────


def run_probe(ctx: Context) -> int:
    args = ctx.args
    depth = date.fromisoformat(args.depth_from)
    try:
        creds = load_credentials(args.env_file, [1], ctx.environ, ctx.log)
    except (OSError, ProviderError) as exc:
        ctx.log(f"probe 자격: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    http = ctx.client or httpx.Client()
    try:
        try:
            kis = ctx.kis(creds[1], http)
        except ProviderError as exc:
            ctx.log(f"probe 자격: {exc}")
            return EXIT_USAGE
        provider = lane_provider(kis, args.probe_symbol, args.probe_excd, ctx.now_ns)
        started = time.monotonic()
        try:
            raw = provider.fetch_range(depth.isoformat(), depth.isoformat(), max_pages=1)
        except ProviderError as exc:
            ctx.log(f"probe 호출 실패: {exc}")
            return EXIT_PROVIDER
        elapsed_ms = int((time.monotonic() - started) * 1000)
    finally:
        if ctx.client is None:
            http.close()
    payload = raw.payloads[0]
    rows = payload.body.get("output2")
    days = sorted(
        str(r.get("xymd"))
        for r in (rows if isinstance(rows, list) else [])
        if isinstance(r, dict) and len(str(r.get("xymd") or "")) == 8
    )
    target = depth.strftime("%Y%m%d")
    slack = (depth - timedelta(days=DEPTH_SLACK_DAYS)).strftime("%Y%m%d")
    ok = bool(days) and days[0] <= target and days[-1] >= slack
    verdict = "DEPTH_OK" if ok else "DEPTH_SHORT"
    doc = {
        "schema": PROBE_SCHEMA,
        "verdict": verdict,
        "depth_from": depth.isoformat(),
        "symbol": args.probe_symbol,
        "excd": args.probe_excd,
        "bymd": target,
        "rows": len(days),
        "oldest": dashed(days[0]) if days else None,
        "newest": dashed(days[-1]) if days else None,
        "elapsed_ms": elapsed_ms,
        "payload_sha256": payload.sha256,
        "fetched_at_ns": payload.fetched_at_ns,
        "token_issued": kis.issued_token,
    }
    atomic_write_json(ctx.work / "probe.json", doc)
    ctx.log(f"probe {verdict}: {json.dumps(doc, ensure_ascii=False)}")
    return EXIT_OK if ok else EXIT_DEPTH_SHORT


# ── plan ──────────────────────────────────────────────────────────────────


def run_plan(ctx: Context) -> int:
    args = ctx.args
    roster_path = Path(args.roster) if args.roster else ctx.state_dir / "us_universe_master.json"
    try:
        roster = load_us_master_roster(roster_path)
    except (OSError, ValueError) as exc:
        ctx.log(f"명부를 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    members = dict(roster.members)
    unsupported = dict(roster.unsupported)
    first: dict[str, int] = {}
    last: dict[str, int] = {}
    keys: dict[str, int] = {}
    months = committed_months(ctx.lake_root)
    generations: dict[str, int] = {}
    for month in months:
        if not ctx.memory_ok(f"plan {month}"):
            return EXIT_PARTIAL
        partition = ingest_bars.bars_partition(MARKET, TIMEFRAME, f"{month}-01")
        try:
            generations[partition] = stockcore.lake_current_generation(
                str(ctx.lake_root), ingest_bars.DATASET, partition
            )
            sources = stockcore.bars_bar_sources(
                str(ctx.lake_root), MARKET, TIMEFRAME, f"{month}-01"
            )
        except (RuntimeError, ValueError) as exc:
            ctx.log(f"lake 를 읽지 못했다({month}): {exc}")
            return EXIT_LAKE
        for (instrument, ts), source in sources.items():
            if source != YAHOO:
                continue
            ts = int(ts)
            keys[instrument] = keys.get(instrument, 0) + 1
            first[instrument] = min(first.get(instrument, ts), ts)
            last[instrument] = max(last.get(instrument, ts), ts)
        del sources
    instruments: dict[str, dict[str, Any]] = {}
    for symbol in sorted(keys, key=lambda s: (-keys[s], s)):
        group = (
            "supported"
            if symbol in members
            else "unsupported"
            if symbol in unsupported
            else "not_in_roster"
        )
        instruments[symbol] = {
            "first": ny_day(first[symbol]),
            "last": ny_day(last[symbol]),
            "keys": keys[symbol],
            "excd": members.get(symbol),
            "group": group,
            "reason": unsupported.get(symbol),
        }
    groups: dict[str, dict[str, int]] = {}
    for info in instruments.values():
        slot = groups.setdefault(info["group"], {"instruments": 0, "keys": 0})
        slot["instruments"] += 1
        slot["keys"] += info["keys"]
    doc = {
        "schema": PLAN_SCHEMA,
        "created_at_ns": ctx.now_ns(),
        "lake_root": str(ctx.lake_root),
        "roster": str(roster_path),
        "roster_source_date": roster.source_date,
        "months": len(months),
        "live_generations": generations,
        "yahoo_keys": sum(keys.values()),
        "groups": groups,
        "pages_estimate": sum(
            i["keys"] // 100 + 1 for i in instruments.values() if i["group"] == "supported"
        ),
        "instruments": instruments,
    }
    atomic_write_json(ctx.work / "plan.json", doc)
    ctx.log(
        f"plan: Yahoo 키 {doc['yahoo_keys']} · 종목 {len(instruments)} · {json.dumps(groups)} · 쪽 어림 {doc['pages_estimate']}"
    )
    return EXIT_OK


def load_plan(ctx: Context) -> dict[str, Any] | None:
    plan = load_json(ctx.work / "plan.json", PLAN_SCHEMA)
    if plan is None:
        ctx.log("plan.json 이 없다 — --phase plan 먼저")
    return plan


# ── fetch ─────────────────────────────────────────────────────────────────


def fetch_lane(
    provider: KisBenchmarkDailyProvider, symbol: str, first: str, last: str
) -> tuple[str, list[tuple[Any, ...]]]:
    """한 종목의 Yahoo 구간 [first, last] → (상태, 청크 행). 상태 = ``ok:<행>:<쪽>:<KIS 첫 날>`` · ``empty:<쪽>`` ·
    ``rejected:<정규화 거부>``. 호출 실패(`ProviderError`)는 올린다."""
    raw = provider.fetch_range(first, last)
    pages = len(raw.payloads)
    try:
        history = provider.normalize_history(raw, ALL_SESSIONS, keep_no_trade=True)
    except NormalizeError as exc:
        return f"rejected:{exc}", []
    out: list[tuple[Any, ...]] = []
    seen: list[str] = []
    for row in [*history.rows, *history.no_trade_rows.values()]:
        day = ny_day(row["ts_ns"])
        seen.append(day)
        if first <= day <= last:
            out.append((*(row[c] for c in BARS_COLUMNS), history.lineage[day]))
    if not out:
        return f"empty:{pages}", []
    return f"ok:{len(out)}:{pages}:{min(seen)}", out


def write_chunk(path: Path, rows: Sequence[tuple[Any, ...]]) -> str:
    """청크 행 → Parquet(임시 파일 뒤 교체). 반환 = sha256."""
    columns = list(zip(*rows, strict=True)) if rows else [[] for _ in CHUNK_SCHEMA]
    table = pa.Table.from_arrays(
        [pa.array(list(col), type=CHUNK_SCHEMA.field(i).type) for i, col in enumerate(columns)],
        schema=CHUNK_SCHEMA,
    )
    tmp = path.with_suffix(".parquet.tmp")
    pq.write_table(table, tmp)
    os.replace(tmp, path)
    return file_sha256(path)


def chunks_digest(chunks: Iterable[Mapping[str, Any]]) -> str:
    lines = sorted(f"{c['file']}:{c['sha256']}" for c in chunks)
    return hashlib.sha256("\n".join(lines).encode("utf-8")).hexdigest()


def run_fetch(ctx: Context) -> int:
    args = ctx.args
    plan = load_plan(ctx)
    if plan is None:
        return EXIT_USAGE
    fetch_dir = ctx.work / "fetch"
    fetch_dir.mkdir(parents=True, exist_ok=True)
    progress_path = fetch_dir / "progress.json"
    chunks_path = fetch_dir / "chunks.json"
    progress: dict[str, str] = dict(
        (load_json(progress_path, PROGRESS_SCHEMA) or {}).get("symbols") or {}
    )
    chunks: list[dict[str, Any]] = list(
        (load_json(chunks_path, CHUNKS_SCHEMA) or {}).get("chunks") or []
    )
    todo = [
        (symbol, info)
        for symbol, info in plan["instruments"].items()
        if info["group"] == "supported"
        and progress.get(symbol, "").split(":", 1)[0] not in DONE_STATUSES
    ]
    if args.symbols:
        wanted = {s.strip().upper() for s in args.symbols.split("+") if s.strip()}
        todo = [item for item in todo if item[0] in wanted]
    left_over = todo[args.max_symbols :] if args.max_symbols > 0 else []
    todo = todo[: args.max_symbols] if args.max_symbols > 0 else todo
    ctx.log(
        f"fetch: 이번 {len(todo)} · 끝난 {sum(1 for v in progress.values() if v.split(':', 1)[0] in DONE_STATUSES)}"
    )
    if not todo:
        return EXIT_OK
    try:
        creds = load_credentials(
            args.env_file, sorted(set(args.key_slot or [1])), ctx.environ, ctx.log
        )
    except (OSError, ProviderError) as exc:
        ctx.log(f"fetch 자격: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    lock = threading.Lock()
    queue: deque[tuple[str, dict[str, Any]]] = deque(todo)
    buffer_rows: list[tuple[Any, ...]] = []
    buffer_status: dict[str, str] = {}
    failed: dict[str, str] = {}
    state: dict[str, Any] = {"stop": None, "consecutive": 0, "success": False, "calls": 0}
    clients: dict[int, tuple[httpx.Client, KisQuoteClient]] = {}
    for slot, credentials in creds.items():
        http = ctx.client or httpx.Client()
        try:
            clients[slot] = (http, ctx.kis(credentials, http))
        except ProviderError as exc:
            if ctx.client is None:
                http.close()
                for owned, _kis in clients.values():
                    owned.close()
            ctx.log(f"fetch 자격(슬롯 {slot}): {exc}")
            return EXIT_USAGE
    ctx.log(f"fetch: 키 슬롯 {sorted(clients)}")

    def flush(slot: int) -> None:
        # 잠금 안에서만 부른다.
        if not buffer_status:
            return
        name = f"chunk-{len(chunks) + 1:05d}.parquet"
        sha = write_chunk(fetch_dir / name, buffer_rows)
        chunks.append(
            {
                "file": name,
                "sha256": sha,
                "rows": len(buffer_rows),
                "symbols": sorted(buffer_status),
                "slot": slot,
                "written_at_ns": ctx.now_ns(),
            }
        )
        atomic_write_json(chunks_path, {"schema": CHUNKS_SCHEMA, "chunks": chunks})
        progress.update(buffer_status)
        atomic_write_json(progress_path, {"schema": PROGRESS_SCHEMA, "symbols": progress})
        ctx.log(
            f"fetch: {name} 행 {len(buffer_rows)} · 종목 {len(buffer_status)} · 누적 청크 {len(chunks)}"
        )
        buffer_rows.clear()
        buffer_status.clear()

    def worker(slot: int, kis: KisQuoteClient) -> None:
        first_call = True
        while True:
            with lock:
                if state["stop"] is not None or not queue:
                    return
                symbol, info = queue.popleft()
            if not ctx.memory_ok(f"fetch {symbol}"):
                with lock:
                    queue.appendleft((symbol, info))
                    state["stop"] = state["stop"] or "memory"
                return
            if not first_call:
                ctx.sleep(args.pause_seconds)
            first_call = False
            provider = lane_provider(kis, symbol, str(info["excd"]), ctx.now_ns)
            try:
                status, rows = fetch_lane(provider, symbol, info["first"], info["last"])
            except ProviderError as exc:
                with lock:
                    failed[symbol] = str(exc)
                    state["consecutive"] += 1
                    if not state["success"] and state["consecutive"] >= ABORT_AFTER_FAILURES:
                        state["stop"] = (
                            f"처음 {state['consecutive']}종목이 모두 호출 실패(마지막: {exc})"
                        )
                continue
            with lock:
                state["success"] = True
                state["consecutive"] = 0
                buffer_rows.extend(rows)
                buffer_status[symbol] = status
                if len(buffer_status) >= args.chunk_symbols:
                    flush(slot)

    threads = [
        threading.Thread(target=worker, args=(slot, kis), daemon=True)
        for slot, (_h, kis) in clients.items()
    ]
    try:
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        with lock:
            flush(min(clients))
    finally:
        if ctx.client is None:
            for http, _kis in clients.values():
                http.close()
    left = len(queue) + len(left_over)
    counts: dict[str, int] = {}
    for status in progress.values():
        key = status.split(":", 1)[0]
        counts[key] = counts.get(key, 0) + 1
    short = sum(
        1
        for symbol, status in progress.items()
        if status.startswith("ok:")
        # 다시 돌린 plan 에서 빠진 종목(이미 전환됨)도 진행에는 남아 있다.
        and status.rsplit(":", 1)[-1] > (plan["instruments"].get(symbol) or {}).get("first", "~")
    )
    ctx.log(
        "fetch done "
        + json.dumps(
            {
                "progress": counts,
                "kis_starts_after_yahoo": short,
                "failed": len(failed),
                "failed_first": sorted(failed.items())[:5],
                "left": left,
                "stop": state["stop"],
                "chunks": len(chunks),
                "rate_limit_retries": sum(kis.rate_limit_retries for _h, kis in clients.values()),
            },
            ensure_ascii=False,
        )
    )
    if state["stop"] not in (None, "memory"):
        return EXIT_PROVIDER
    if failed or left or state["stop"] == "memory":
        return EXIT_PARTIAL
    return EXIT_OK


# ── stage ─────────────────────────────────────────────────────────────────


def load_chunks(ctx: Context, *, verify: bool) -> tuple[list[dict[str, Any]], str] | None:
    doc = load_json(ctx.work / "fetch" / "chunks.json", CHUNKS_SCHEMA)
    if doc is None or not doc.get("chunks"):
        ctx.log("받은 청크가 없다 — --phase fetch 먼저")
        return None
    chunks = list(doc["chunks"])
    if verify:
        for chunk in chunks:
            path = ctx.work / "fetch" / chunk["file"]
            if not path.is_file() or file_sha256(path) != chunk["sha256"]:
                ctx.log(f"청크 {chunk['file']} 가 기록된 sha256 과 다르다 — 쓰지 않는다")
                return None
    return chunks, chunks_digest(chunks)


def stage_dir_of(ctx: Context, digest: str) -> Path:
    return ctx.work / "stage" / digest[:16]


def load_stage(ctx: Context, digest: str) -> dict[str, Any] | None:
    doc = load_json(stage_dir_of(ctx, digest) / "STAGE.json", STAGE_SCHEMA)
    return doc if doc is not None and doc.get("digest") == digest else None


def run_stage(ctx: Context) -> int:
    plan = load_plan(ctx)
    loaded = load_chunks(ctx, verify=True)
    if plan is None or loaded is None:
        return EXIT_USAGE
    chunks, digest = loaded
    if load_stage(ctx, digest) is not None:
        ctx.log(f"stage {digest[:16]} 이 이미 있다 — 그대로 쓴다")
        return EXIT_OK
    final = stage_dir_of(ctx, digest)
    building = final.with_name(final.name + ".tmp")
    if building.exists():
        shutil.rmtree(building)  # 이 job 이 만들다 만 stage
    root = building / "canonical"
    spans = {
        s: (i["first"], i["last"])
        for s, i in plan["instruments"].items()
        if i["group"] == "supported"
    }
    paths = [str(ctx.work / "fetch" / c["file"]) for c in chunks]
    dataset = pads.dataset(paths, format="parquet", schema=CHUNK_SCHEMA)
    ts = dataset.to_table(columns=["ts_ns"]).column("ts_ns")
    if len(ts) == 0:
        ctx.log("청크에 행이 없다")
        return EXIT_USAGE
    lo_day, hi_day = ny_day(pc.min(ts).as_py()), ny_day(pc.max(ts).as_py())
    del ts
    months: list[str] = []
    cursor = date.fromisoformat(lo_day[:7] + "-01")
    while cursor.isoformat()[:7] <= hi_day[:7]:
        months.append(cursor.isoformat()[:7])
        cursor = (cursor + timedelta(days=32)).replace(day=1)
    live_months = set(committed_months(ctx.lake_root))
    result: dict[str, Any] = {}
    counts = {"rows": 0, "no_trade_rows": 0, "not_yahoo": 0, "outside_span": 0, "duplicates": 0}
    live_generations: dict[str, int | None] = {}
    for month in months:
        if not ctx.memory_ok(f"stage {month}"):
            return EXIT_PARTIAL
        lo, hi = month_bounds_ns(month)
        table = dataset.to_table(filter=(pads.field("ts_ns") >= lo) & (pads.field("ts_ns") < hi))
        if table.num_rows == 0:
            continue
        partition = ingest_bars.bars_partition(MARKET, TIMEFRAME, f"{month}-01")
        try:
            if month in live_months:
                live_generations[partition] = stockcore.lake_current_generation(
                    str(ctx.lake_root), ingest_bars.DATASET, partition
                )
                live = stockcore.bars_bar_sources(
                    str(ctx.lake_root), MARKET, TIMEFRAME, f"{month}-01"
                )
            else:
                live = {}
        except (RuntimeError, ValueError) as exc:
            ctx.log(f"lake 를 읽지 못했다({month}): {exc}")
            return EXIT_LAKE
        best: dict[tuple[str, int], dict[str, Any]] = {}
        for row in table.to_pylist():
            key = (row["instrument_id"], int(row["ts_ns"]))
            span = spans.get(row["instrument_id"])
            day = ny_day(row["ts_ns"])
            if live.get(key) != YAHOO:
                counts["not_yahoo"] += 1
                continue
            if span is None or not span[0] <= day <= span[1]:
                counts["outside_span"] += 1
                continue
            held = best.get(key)
            if held is not None:
                counts["duplicates"] += 1
                if int(held["pit_available_at_ns"]) >= int(row["pit_available_at_ns"]):
                    continue
            best[key] = row
        del table, live
        if not best:
            continue
        pages = sorted({row.pop("page") for row in best.values()})
        rows = [best[key] for key in sorted(best)]
        no_trade = sum(1 for row in rows if int(row["volume"]) == 0)
        try:
            out = stockcore.lake_commit_bars(
                str(root),
                MARKET,
                TIMEFRAME,
                f"{month}-01",
                rows,
                writer_id=STAGE_WRITER_ID,
                source_revisions=[
                    f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}",
                    *pages,
                ],
                expected_prev=0,
            )
        except (RuntimeError, ValueError) as exc:
            ctx.log(f"stage 커밋 거부({month}): {exc}")
            return EXIT_LAKE
        result[month] = {
            "generation": out.get("generation"),
            "rows": len(rows),
            "no_trade_rows": no_trade,
            "pages": len(pages),
        }
        counts["rows"] += len(rows)
        counts["no_trade_rows"] += no_trade
    doc = {
        "schema": STAGE_SCHEMA,
        "digest": digest,
        "chunks": len(chunks),
        "built_at_ns": ctx.now_ns(),
        "months": result,
        "counts": counts,
        "live_generations": live_generations,
    }
    atomic_write_json(building / "STAGE.json", doc)
    if final.exists():
        shutil.rmtree(final)  # 같은 digest 의 불완전한 옛 stage(STAGE.json 이 없거나 다르다)
    os.replace(building, final)
    ctx.log(f"stage {digest[:16]}: 월 {len(result)} · {json.dumps(counts)}")
    return EXIT_OK


# ── parity ────────────────────────────────────────────────────────────────


def window_start(ctx: Context, at_ns: int) -> str | None:
    """`at_ns` 에 마감된 최근 :data:`RUNNER_WINDOW_SESSIONS` XNYS 거래일의 첫 날(``YYYYMMDD``)."""
    today = datetime.fromtimestamp(at_ns / 1e9, TZ).date()
    try:
        sessions = [
            d
            for d, close in ctx.sessions(MARKET, today - timedelta(days=1_200), today)
            if close <= at_ns
        ]
    except (ValueError, KeyError, ImportError) as exc:
        ctx.log(f"러너 창을 정하지 못했다: {exc}")
        return None
    if len(sessions) < RUNNER_WINDOW_SESSIONS:
        return None
    return sessions[-RUNNER_WINDOW_SESSIONS].strftime("%Y%m%d")


def _panels(
    ctx: Context, root: Path, start: str, end: str, symbols: list[str], at_ns: int
) -> tuple[dict, dict]:
    view = stockcore.bars_view_panel(
        str(root), MARKET, start, end, known_at_ns=at_ns, symbols=symbols
    )
    stored = stockcore.bars_daily_panel(
        str(root), MARKET, start, end, symbols=symbols, known_at_ns=at_ns
    )
    return view, stored


def run_parity(ctx: Context) -> int:
    args = ctx.args
    plan = load_plan(ctx)
    loaded = load_chunks(ctx, verify=False)
    if plan is None or loaded is None:
        return EXIT_USAGE
    _chunks, digest = loaded
    stage = load_stage(ctx, digest)
    if stage is None:
        ctx.log(f"청크 digest {digest[:16]} 의 stage 가 없다 — --phase stage 먼저")
        return EXIT_USAGE
    stage_root = stage_dir_of(ctx, digest) / "canonical"
    at_ns = ctx.now_ns()
    ledger: dict[str, int] = {}
    for dataset in LEDGER_DATASETS:
        ledger.update(copy_current(ctx.lake_root, stage_root, dataset))
    if ledger != ledger_generations(ctx.lake_root):
        ctx.log("원장이 복사하는 동안 바뀌었다 — 다시 돌린다")
        return EXIT_LAKE
    progress = dict(
        (load_json(ctx.work / "fetch" / "progress.json", PROGRESS_SCHEMA) or {}).get("symbols")
        or {}
    )
    window = window_start(ctx, at_ns)
    supported = {s: i for s, i in plan["instruments"].items() if i["group"] == "supported"}
    if args.symbols:
        wanted = {s.strip().upper() for s in args.symbols.split("+") if s.strip()}
        supported = {s: i for s, i in supported.items() if s in wanted}
    results: list[parity_rule.LaneResult] = []
    to_compare: list[str] = []
    for symbol, _info in supported.items():
        status = progress.get(symbol, "")
        if status.startswith("ok:"):
            to_compare.append(symbol)
        else:
            reason = status or "받지 않았다"
            results.append(
                parity_rule.LaneResult(
                    instrument_id=symbol, verdict=parity_rule.NOT_FETCHED, reasons=[reason]
                )
            )
    a_end = datetime.fromtimestamp(at_ns / 1e9, TZ).date().isoformat()
    generations: dict[str, dict[str, int]] = {"live": {}, "stage": {}}
    refused: dict[str, str] = {}

    def compare(chunk: list[str]) -> list[parity_rule.LaneResult]:
        start = min(supported[s]["first"] for s in chunk)
        b_end = max(supported[s]["last"] for s in chunk)
        a_view, a_stored = _panels(ctx, ctx.lake_root, start, a_end, chunk, at_ns)
        b_view, b_stored = _panels(ctx, stage_root, start, b_end, chunk, at_ns)
        for name, panel in (("live", a_view), ("stage", b_view)):
            for partition, gen in panel.get("generations") or []:
                generations[name][str(partition)] = int(gen)
        wanted = set(chunk)
        no_trade: dict[str, set[str]] = {}
        for instrument, day in (b_stored.get("d1_sessions") or {}).get("no_trade") or []:
            if instrument in wanted:
                no_trade.setdefault(str(instrument), set()).add(compact(str(day)))
        out = []
        for symbol in chunk:
            out.append(
                parity_rule.compare_lane(
                    symbol,
                    a_view=parity_rule.Lane.from_panel(a_view["bars"].get(symbol)),
                    a_stored=parity_rule.Lane.from_panel(a_stored["bars"].get(symbol)),
                    b_view=parity_rule.Lane.from_panel(b_view["bars"].get(symbol)),
                    b_stored=parity_rule.Lane.from_panel(b_stored["bars"].get(symbol)),
                    b_no_trade=no_trade.get(symbol, ()),
                    window_start=window,
                )
            )
        return out

    size = max(1, args.parity_chunk)
    for offset in range(0, len(to_compare), size):
        chunk = to_compare[offset : offset + size]
        if not ctx.memory_ok(f"parity {offset}"):
            return EXIT_PARTIAL
        try:
            results.extend(compare(chunk))
        except (RuntimeError, ValueError) as exc:
            ctx.log(f"parity: 묶음 {offset} 를 커널이 거부했다({exc}) — 종목마다 다시")
            for symbol in chunk:
                try:
                    results.extend(compare([symbol]))
                except (RuntimeError, ValueError) as one:
                    refused[symbol] = str(one)
                    results.append(
                        parity_rule.LaneResult(
                            instrument_id=symbol,
                            verdict=parity_rule.VIEW_REFUSED,
                            reasons=[str(one)],
                        )
                    )
        ctx.log(f"parity: {min(offset + size, len(to_compare))}/{len(to_compare)}")
    stamp = datetime.fromtimestamp(at_ns / 1e9, UTC).strftime("%Y%m%dT%H%M%SZ")
    out_dir = ctx.work / "parity" / stamp
    out_dir.mkdir(parents=True, exist_ok=True)
    write_lanes(out_dir / "lanes.parquet", results, progress)
    write_steps(out_dir / "steps.parquet", results)
    summary = parity_rule.summarize(results)
    examples: dict[str, list[str]] = {}
    for r in results:
        if r.verdict != parity_rule.PASS and len(examples.setdefault(r.verdict, [])) < 20:
            examples[r.verdict].append(f"{r.instrument_id}: {'; '.join(r.reasons)[:200]}")
    doc = {
        "schema": SUMMARY_SCHEMA,
        **summary,
        "at_ns": at_ns,
        "stamp": stamp,
        "stage_digest": digest,
        "ledger_generations": ledger,
        "generations_read": generations,
        "window_start": window,
        "plan_groups": plan["groups"],
        "lanes": len(results),
        "view_refused": dict(sorted(refused.items())[:50]),
        "examples": examples,
    }
    atomic_write_json(out_dir / "summary.json", doc)
    ctx.log(
        f"parity {stamp}: clean={doc['clean']} verdicts={json.dumps(doc['verdicts'])} classes={json.dumps(doc['step_classes'])}"
    )
    return EXIT_OK


def write_lanes(
    path: Path, results: Sequence[parity_rule.LaneResult], progress: Mapping[str, str]
) -> None:
    rows = []
    for r in results:
        record = asdict(r)
        record.pop("steps")
        record["reasons"] = "; ".join(r.reasons)
        record["classes"] = json.dumps(r.classes, sort_keys=True)
        record["fetch_status"] = progress.get(r.instrument_id)
        rows.append(record)
    schema = pa.schema(
        [
            ("instrument_id", pa.string()), ("verdict", pa.string()), ("reasons", pa.string()),
            ("yahoo_sessions", pa.int64()), ("yahoo_in_span", pa.int64()), ("outside_span", pa.int64()),
            ("shared", pa.int64()), ("no_trade_covered", pa.int64()), ("missing", pa.int64()),
            ("gained_bars", pa.int64()), ("tol_median", pa.float64()),
            ("span_first", pa.string()), ("span_last", pa.string()), ("classes", pa.string()),
            ("bar_value_sessions", pa.int64()), ("level_change_window", pa.float64()),
            ("level_change_all", pa.float64()), ("turnover_gained", pa.int64()),
            ("volume_ratio_median", pa.float64()), ("cuts_added", pa.int64()), ("cuts_removed", pa.int64()),
            ("pending_added", pa.int64()), ("pending_removed", pa.int64()), ("seam_day", pa.string()),
            ("seam_now", pa.float64()), ("seam_raw", pa.float64()), ("fetch_status", pa.string()),
        ]
    )  # fmt: skip
    pq.write_table(pa.Table.from_pylist(rows, schema=schema), path)


STEP_SCHEMA = pa.schema(
    [
        ("instrument_id", pa.string()), ("day", pa.string()), ("prev_day", pa.string()), ("cls", pa.string()),
        ("s", pa.float64()), ("m_a", pa.float64()), ("m_b", pa.float64()), ("tol", pa.float64()),
        ("a_prev_stored", pa.float64()), ("a_stored", pa.float64()), ("b_prev_stored", pa.float64()),
        ("b_stored", pa.float64()), ("hint_num", pa.int64()), ("hint_den", pa.int64()),
    ]
)  # fmt: skip


def write_steps(path: Path, results: Sequence[parity_rule.LaneResult]) -> None:
    rows = []
    for r in results:
        for step in r.steps:
            record = asdict(step)
            hint = record.pop("hint")
            record["instrument_id"] = r.instrument_id
            record["hint_num"], record["hint_den"] = (hint[0], hint[1]) if hint else (None, None)
            rows.append(record)
    pq.write_table(pa.Table.from_pylist(rows, schema=STEP_SCHEMA), path)


def newest_parity(ctx: Context) -> Path | None:
    base = ctx.work / "parity"
    if ctx.args.parity_dir:
        return Path(ctx.args.parity_dir)
    found = (
        sorted(p for p in base.iterdir() if (p / "summary.json").is_file()) if base.is_dir() else []
    )
    return found[-1] if found else None


# ── confirm ───────────────────────────────────────────────────────────────


def adjusted_closes(
    provider: KisBenchmarkDailyProvider, start: str, end: str
) -> tuple[dict[str, float], Any]:
    """KIS ``MODP=1`` 한 쪽 → 날(ISO) → 수정 종가. 저장하지 않는다(같은 응답 안의 비율 증거)."""
    raw = provider.fetch_range(start, end, modp="1", max_pages=1)
    history = provider.normalize_history(raw, ALL_SESSIONS)
    closes = {
        ny_day(row["ts_ns"]): int(row["close"]) / 10 ** int(row["price_scale"])
        for row in history.rows
    }
    return closes, raw.payloads[0]


def run_confirm(ctx: Context) -> int:
    args = ctx.args
    parity_dir = newest_parity(ctx)
    if parity_dir is None or not (parity_dir / "steps.parquet").is_file():
        ctx.log("대조 결과가 없다 — --phase parity 먼저")
        return EXIT_USAGE
    plan = load_plan(ctx)
    if plan is None:
        return EXIT_USAGE
    steps = [
        s
        for s in pq.read_table(parity_dir / "steps.parquet").to_pylist()
        if s["cls"] == parity_rule.LEDGER_GAP
    ]
    if args.max_candidates > 0:
        steps = steps[: args.max_candidates]
    try:
        creds = load_credentials(args.env_file, [1], ctx.environ, ctx.log)
    except (OSError, ProviderError) as exc:
        ctx.log(f"confirm 자격: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    http = ctx.client or httpx.Client()
    confirmed: list[dict[str, str]] = []
    unconfirmed: list[str] = []
    at = datetime.fromtimestamp(ctx.now_ns() / 1e9, UTC)
    checked = at.strftime("%Y-%m-%dT%H:%MZ")
    today = at.astimezone(TZ).date()
    try:
        try:
            kis = ctx.kis(creds[1], http)
        except ProviderError as exc:
            ctx.log(f"confirm 자격: {exc}")
            return EXIT_USAGE
        # 뜻 확인: 알려진 분할이 KIS 수정가/원가 비에 그 계수로 보여야 한다.
        symbol, excd, ex, num, den = SEMANTICS_CASE
        provider = lane_provider(kis, symbol, excd, ctx.now_ns)
        try:
            end = (date.fromisoformat(ex) + timedelta(days=10)).isoformat()
            raw0 = provider.fetch_range(ex, end, max_pages=1)
            raw_closes = {
                ny_day(r["ts_ns"]): int(r["close"]) / 10 ** int(r["price_scale"])
                for r in provider.normalize_history(raw0, ALL_SESSIONS).rows
            }
            adj, _payload = adjusted_closes(provider, ex, end)
        except (ProviderError, NormalizeError) as exc:
            ctx.log(f"confirm 뜻 확인 호출 실패: {exc}")
            return EXIT_PROVIDER
        step = _kis_step(raw_closes, adj, ex)
        if step is None or abs(math.log(step / (num / den))) > math.log1p(0.01):
            ctx.log(
                f"KIS MODP=1 이 {symbol} {ex} {num}:{den} 를 보이지 않는다(걸음 {step}) — 확인하지 않는다"
            )
            return EXIT_SEMANTICS
        ctx.log(f"confirm 뜻 확인: {symbol} {ex} KIS 걸음 x{step:.4f}")
        for i, s in enumerate(steps):
            if i:
                ctx.sleep(args.pause_seconds)
            info = plan["instruments"].get(s["instrument_id"]) or {}
            day, prev = dashed(s["day"]), dashed(s["prev_day"])
            end = min(date.fromisoformat(day) + timedelta(days=10), today).isoformat()
            provider = lane_provider(kis, s["instrument_id"], str(info.get("excd")), ctx.now_ns)
            try:
                adj, payload = adjusted_closes(provider, prev, end)
            except (ProviderError, NormalizeError) as exc:
                unconfirmed.append(f"{s['instrument_id']} {day}: 호출·정규화 {exc}")
                continue
            factor = 1 / s["s"]
            if prev not in adj or day not in adj or adj[prev] <= 0 or adj[day] <= 0:
                unconfirmed.append(f"{s['instrument_id']} {day}: 수정가 쪽에 {prev}·{day} 가 없다")
                continue
            kis_step = (s["b_prev_stored"] / adj[prev]) / (s["b_stored"] / adj[day])
            if abs(math.log(kis_step / factor)) > math.log1p(0.01):
                unconfirmed.append(
                    f"{s['instrument_id']} {day}: KIS 걸음 x{kis_step:.4f} ≠ 대조 x{factor:.4f}"
                )
                continue
            ratio = parity_rule.simple_ratio(kis_step)
            if ratio is None:
                unconfirmed.append(
                    f"{s['instrument_id']} {day}: KIS 걸음 x{kis_step:.4f} 이 단순비가 아니다"
                )
                continue
            confirmed.append(
                {
                    "ticker": s["instrument_id"],
                    "action_kind": "SPLIT" if ratio[0] > ratio[1] else "REVERSE_SPLIT",
                    "ex_date": day,
                    "record_date": "",
                    "pay_date": "",
                    "ratio_num": str(ratio[0]),
                    "ratio_den": str(ratio[1]),
                    "cash_amount": "",
                    "currency": "",
                    "quality": "DEGRADED",
                    "evidence_ref": f"KIS HHDFS76240000 MODP=1 {info.get('excd')}:{s['instrument_id']} sha256 {payload.sha256[:16]}",
                    "evidence_url": "",
                    "checked_at_utc": checked,
                    "corrects_action_id": "",
                    "note": (
                        f"Derived, not an issuer filing: KIS's own adjusted/raw close ratio steps x{kis_step:.4f} into {day} "
                        f"(raw {s['b_prev_stored']} -> {s['b_stored']}); the Yahoo migration adjusted x{factor:.4f} there "
                        f"(parity {parity_dir.name}). Review against an SEC filing before --apply"
                        + (
                            " - a ratio under 2:1 may be a stock dividend (BONUS_ISSUE), not a split."
                            if 1 < ratio[0] / ratio[1] < 2
                            else "."
                        )
                    ),
                }
            )
    finally:
        if ctx.client is None:
            http.close()
    out_dir = ctx.work / "confirm" / parity_dir.name
    out_dir.mkdir(parents=True, exist_ok=True)
    csv_path = out_dir / "split_candidates.csv"
    with open(csv_path, "w", encoding="utf-8", newline="") as handle:
        fields = list(confirmed[0]) if confirmed else ["ticker", "action_kind", "ex_date", "record_date", "pay_date",
                                                         "ratio_num", "ratio_den", "cash_amount", "currency", "quality",
                                                         "evidence_ref", "evidence_url", "checked_at_utc",
                                                         "corrects_action_id", "note"]  # fmt: skip
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        writer.writerows(confirmed)
    atomic_write_json(
        out_dir / "confirm.json",
        {
            "schema": CONFIRM_SCHEMA,
            "parity": parity_dir.name,
            "candidates": len(steps),
            "confirmed": len(confirmed),
            "unconfirmed": unconfirmed,
            "csv": str(csv_path),
        },
    )
    ctx.log(
        f"confirm: 후보 {len(steps)} · 확인 {len(confirmed)} · 미확인 {len(unconfirmed)} → {csv_path}"
    )
    return EXIT_OK


def _kis_step(raw: Mapping[str, float], adj: Mapping[str, float], ex: str) -> float | None:
    """ex 바로 앞 세션 → ex 의 (원가/수정가) 비의 걸음."""
    before = sorted(d for d in raw if d < ex and d in adj)
    if not before or ex not in raw or ex not in adj or adj[ex] <= 0 or adj[before[-1]] <= 0:
        return None
    prev = before[-1]
    return (raw[prev] / adj[prev]) / (raw[ex] / adj[ex])


# ── commit ────────────────────────────────────────────────────────────────


@dataclass
class MonthPlan:
    """한 실 lake 월 파티션에 쓸 것."""

    rows: list[dict[str, Any]] = field(default_factory=list)
    markers: list[str] = field(default_factory=list)
    pages: list[str] = field(default_factory=list)
    missing: int = 0
    coverage_days: int = 0
    changed_since_parity: int = 0
    last_day: str | None = None


def plan_month(
    stage_rows: Sequence[Mapping[str, Any]],
    stage_pages: Sequence[str],
    live_sources: Mapping[tuple[str, int], str],
    spans: Mapping[str, tuple[str, str]],
) -> MonthPlan:
    """한 달의 전환 계획(순수 — 바인딩 없이 시험한다).

    * 행 = `spans`(PASS lane)의 stage 행 중 실 lake 에서 지금도 yfinance 가 최고 revision 인 키(아니면 센다);
    * ``MISSING`` = 그 lane 범위 안의 Yahoo 키 중 stage 행이 없는 것(규칙 7 이 뷰에서 뺀다);
    * ``coverage:`` = 날마다, 그날 Yahoo 키를 가진 PASS lane 중 범위가 그날을 덮는 것들의 목록."""
    out = MonthPlan(
        pages=sorted(
            p for p in stage_pages if not p.startswith(ingest_bars.ID_SCHEME_MARKER_PREFIX)
        )
    )
    staged: set[tuple[str, int]] = set()
    for row in stage_rows:
        key = (str(row["instrument_id"]), int(row["ts_ns"]))
        if key[0] not in spans:
            continue
        staged.add(key)
        if live_sources.get(key) != YAHOO:
            out.changed_since_parity += 1
            continue
        out.rows.append({c: row[c] for c in BARS_COLUMNS})
    covered: dict[str, set[str]] = {}
    for (instrument, ts), source in sorted(live_sources.items()):
        span = spans.get(instrument)
        if source != YAHOO or span is None:
            continue
        day = ny_day(ts)
        if not span[0] <= day <= span[1]:
            continue
        covered.setdefault(day, set()).add(instrument)
        if (instrument, int(ts)) not in staged:
            out.missing += 1
            out.markers.append(bar_status_marker(TIMEFRAME, day, instrument, BAR_STATUS_MISSING))
    for day, lanes in sorted(covered.items()):
        out.markers.append(
            coverage_marker(TIMEFRAME, day, PROVIDER_ID, listed_scope(sorted(lanes)))
        )
    out.coverage_days = len(covered)
    days = sorted({ny_day(r["ts_ns"]) for r in out.rows} | set(covered))
    out.last_day = days[-1] if days else None
    return out


def rebuild_digest(end_iso: str, pages: Sequence[str]) -> str:
    ordered = sorted(set(pages))
    digest = hashlib.sha256("\n".join(ordered).encode("utf-8")).hexdigest()
    return f"{PROVIDER_ID}:{end_iso}:{DIGEST_ENDPOINT}:{len(ordered)}:{digest}"


def gate(
    ctx: Context, parity_dir: Path
) -> tuple[dict[str, Any], dict[str, tuple[str, str]], dict[str, Any]] | str:
    """전환 게이트 — 통과하면 (요약, PASS lane 범위, stage 기록), 아니면 거부 사유(아무것도 쓰지 않는다)."""
    summary = load_json(parity_dir / "summary.json", SUMMARY_SCHEMA)
    if summary is None:
        return f"{parity_dir} 에 대조 요약이 없다"
    if summary.get("rule") != parity_rule.PARITY_RULE:
        return f"대조 규칙 {summary.get('rule')} ≠ 지금 {parity_rule.PARITY_RULE} — 다시 대조한다"
    loaded = load_chunks(ctx, verify=False)
    if loaded is None:
        return "청크 기록이 없다"
    _chunks, digest = loaded
    if summary.get("stage_digest") != digest:
        return f"대조의 stage {str(summary.get('stage_digest'))[:16]} ≠ 지금 청크 {digest[:16]} — stage·parity 를 다시"
    stage = load_stage(ctx, digest)
    if stage is None:
        return f"stage {digest[:16]} 가 없다"
    now = ledger_generations(ctx.lake_root)
    if summary.get("ledger_generations") != now:
        return "원장(corporate_actions·break_verdicts·symbol_master) 세대가 대조 뒤 바뀌었다 — 다시 대조한다"
    if not summary.get("clean") and not ctx.args.only_passed:
        return f"대조가 CLEAN 이 아니다({json.dumps(summary.get('verdicts'))}) — PASS 만 쓰려면 --only-passed"
    lanes = pq.read_table(
        parity_dir / "lanes.parquet",
        columns=["instrument_id", "verdict", "span_first", "span_last"],
    )
    spans = {
        r["instrument_id"]: (dashed(r["span_first"]), dashed(r["span_last"]))
        for r in lanes.to_pylist()
        if r["verdict"] == parity_rule.PASS and r["span_first"] and r["span_last"]
    }
    if not spans:
        return "PASS 종목이 없다"
    return summary, spans, stage


def run_commit(ctx: Context) -> int:
    args = ctx.args
    parity_dir = newest_parity(ctx)
    if parity_dir is None:
        ctx.log("대조 결과가 없다 — --phase parity 먼저")
        return EXIT_USAGE
    checked = gate(ctx, parity_dir)
    if isinstance(checked, str):
        ctx.log(f"commit 거부: {checked}")
        return EXIT_USAGE
    summary, spans, stage = checked
    stage_root = stage_dir_of(ctx, summary["stage_digest"]) / "canonical"
    commit_dir = ctx.work / "commit" / parity_dir.name
    progress_path = commit_dir / ("progress-dry-run.json" if args.dry_run else "progress.json")
    progress = dict((load_json(progress_path, COMMIT_SCHEMA) or {}).get("months") or {})
    months = sorted(
        stage["months"], reverse=True
    )  # 최근 달부터 — 어느 순간에도 이음매는 lane 마다 하나
    started = ctx.now_ns()
    ctx.log(
        f"commit {'dry-run ' if args.dry_run else ''}{parity_dir.name}: PASS {len(spans)} · 월 {len(months)}"
    )
    results: list[int] = []
    totals = {"rows": 0, "missing": 0, "changed_since_parity": 0, "carried": 0, "added": 0}
    for month in months:
        if month in progress:
            continue
        if not ctx.memory_ok(f"commit {month}"):
            results.append(EXIT_PARTIAL)
            break
        partition = ingest_bars.bars_partition(MARKET, TIMEFRAME, f"{month}-01")
        try:
            read = stockcore.lake_read_bars(str(stage_root), MARKET, TIMEFRAME, f"{month}-01")
            if read["quarantined"]:
                raise RuntimeError(f"stage {month}: 격리된 파일 {read['quarantined']}")
            current = stockcore.lake_current_generation(
                str(ctx.lake_root), ingest_bars.DATASET, partition
            )
            live = (
                stockcore.bars_bar_sources(str(ctx.lake_root), MARKET, TIMEFRAME, f"{month}-01")
                if current is not None
                else {}
            )
        except (RuntimeError, ValueError) as exc:
            ctx.log(f"lake 를 읽지 못했다({month}): {exc}")
            results.append(EXIT_LAKE)
            break
        planned = plan_month(read["rows"], read.get("source_revisions") or [], live, spans)
        del read, live
        if not planned.rows and not planned.markers:
            progress[month] = {"rows": 0, "skipped": "PASS lane 의 Yahoo 키 없음"}
            continue
        end_iso = summary["stamp"][:4] + "-" + summary["stamp"][4:6] + "-" + summary["stamp"][6:8]
        revisions = [
            f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}",
            rebuild_digest(end_iso, planned.pages),
        ]
        fields: dict[str, Any] = {
            "rows": len(planned.rows),
            "source_revisions": planned.pages,
            "missing_symbols": [m.rsplit(":", 1)[-1] for m in planned.markers if ":MISSING:" in m][:50],
            "skipped": [
                f"대조 뒤 yfinance 가 아니게 된 키 {planned.changed_since_parity}개는 쓰지 않음"
            ] if planned.changed_since_parity else [],
        }  # fmt: skip
        refused: Exception | None = None
        try:
            with backfill_us_daily._wait_lock(
                ctx.state_dir / f"ingest_daily.{MARKET}.lock",
                lambda: ctx.now_ns() / 1e9,
                args.lock_wait_seconds,
                ctx.sleep,
            ):
                try:
                    # One Rust call: the merged partition never becomes Python dicts (ingest_bars.commit_snapshot).
                    snapshot = ingest_bars.commit_snapshot(
                        ctx.lake_root,
                        MARKET,
                        TIMEFRAME,
                        planned.last_day or f"{month}-01",
                        planned.rows,
                        revisions,
                        current,
                        id_scheme=ingest_bars.ID_SCHEME_RAW,
                        writer_id=WRITER_ID,
                        extra_markers=planned.markers,
                        write=not args.dry_run,
                    )
                except (BarConflictError, ValueError, RuntimeError) as exc:
                    refused = exc
        except RuntimeError as exc:  # 잠금
            ctx.log(f"{exc}")
            results.append(EXIT_USAGE)
            break
        if refused is not None:
            results.append(
                _commit_manifest(
                    ctx,
                    partition,
                    month,
                    started,
                    EXIT_LAKE,
                    error=f"커밋 거부: {refused}",
                    **fields,
                )
            )
            break
        gc_report = None
        if snapshot.commit is not None and not args.no_gc:
            gc_report = run_partition_gc(
                ctx.lake_root,
                ingest_bars.DATASET,
                partition,
                label="rebuild_us_d1",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=ctx.now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
            )
        results.append(
            _commit_manifest(
                ctx, partition, month, started, EXIT_OK,
                generation=int(snapshot.commit["generation"]) if snapshot.commit else current,
                committed=snapshot.commit is not None,
                carried_pit_rows=snapshot.carried_pit_rows,
                revised_bars=[f"정정 {len(snapshot.revised)}개", *snapshot.revised[:20]],
                gc=gc_report,
                **fields,
            )
        )  # fmt: skip
        progress[month] = {
            "rows": len(planned.rows),
            "added": snapshot.added_rows,
            "carried": snapshot.carried_pit_rows,
            "missing": planned.missing,
            "coverage_days": planned.coverage_days,
            "changed_since_parity": planned.changed_since_parity,
            "generation": snapshot.commit["generation"] if snapshot.commit else None,
        }
        for key, value in (
            ("rows", len(planned.rows)),
            ("missing", planned.missing),
            ("changed_since_parity", planned.changed_since_parity),
            ("carried", snapshot.carried_pit_rows),
            ("added", snapshot.added_rows),
        ):
            totals[key] += value
        atomic_write_json(
            progress_path, {"schema": COMMIT_SCHEMA, "parity": parity_dir.name, "months": progress}
        )
        ctx.log(f"commit {month}: {json.dumps(progress[month])}")
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    ctx.log(
        f"commit done exit={worst} {json.dumps(totals)} — carried = 값이 같아 Yahoo r0 가 그대로 남은 키(출처는 yfinance)"
    )
    return int(worst)


def _commit_manifest(
    ctx: Context, partition: str, month: str, started: int, exit_code: int, **fields: Any
) -> int:
    manifest = JobManifest(
        job_id=f"us-d1-rebuild-{month}-{started}-{uuid.uuid4().hex}",
        provider=PROVIDER_ID,
        version=PROVIDER_VERSION,
        market=MARKET,
        timeframe=TIMEFRAME,
        date=f"{month}-01",
        lake_root=str(ctx.lake_root),
        partition=partition,
        started_at_ns=started,
        finished_at_ns=ctx.now_ns(),
        exit_code=exit_code,
        dry_run=bool(ctx.args.dry_run),
        id_scheme=ingest_bars.ID_SCHEME_RAW,
        **{"generation": None, "committed": False, **fields},
    )
    write_manifest(ctx.lake_root, manifest)
    return exit_code


# ── 진입 ──────────────────────────────────────────────────────────────────

PHASES: dict[str, Callable[[Context], int]] = {
    "probe": run_probe,
    "plan": run_plan,
    "fetch": run_fetch,
    "stage": run_stage,
    "parity": run_parity,
    "confirm": run_confirm,
    "commit": run_commit,
}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/rebuild_us_d1.py",
        description="US D1 의 Yahoo 이관 키를 KIS 원가로 재구축하고, 대조를 통과한 lane 만 전환한다",
    )
    parser.add_argument("--phase", required=True, choices=sorted(PHASES))
    parser.add_argument("--lake-root", required=True, help="실 canonical lake(data/lake/canonical)")
    parser.add_argument("--state-dir", required=True, help="로그·잠금·토큰 캐시·명부(data/state)")
    parser.add_argument(
        "--work-dir", default=None, help="이 job 의 작업 자리(기본 <state-dir>/us_d1_rebuild)"
    )
    parser.add_argument("--env-file", default=None, help="자격 파일(이 단계가 쓰는 이름만 읽는다)")
    parser.add_argument("--token-cache-dir", default=None, help="KIS 토큰 캐시(기본 --state-dir)")
    parser.add_argument(
        "--min-free-gb", type=float, default=2.5, help="메모리 여유 하한(GB, 기본 2.5)"
    )
    parser.add_argument("--symbols", default=None, help="'+' 구분 — 이 종목만(fetch·parity)")
    # probe
    parser.add_argument("--depth-from", default=DEPTH_FROM.isoformat())
    parser.add_argument("--probe-symbol", default=PROBE_SYMBOL[0])
    parser.add_argument("--probe-excd", default=PROBE_SYMBOL[1])
    # plan
    parser.add_argument(
        "--roster", default=None, help="US 명부(기본 <state-dir>/us_universe_master.json)"
    )
    # fetch
    parser.add_argument("--key-slot", type=int, action="append", choices=sorted(SLOT_PREFIX))
    parser.add_argument("--chunk-symbols", type=int, default=200)
    parser.add_argument("--max-symbols", type=int, default=0)
    parser.add_argument("--pause-seconds", type=float, default=0.1)
    # parity
    parser.add_argument("--parity-chunk", type=int, default=200)
    # confirm · commit
    parser.add_argument("--parity-dir", default=None, help="대조 결과 폴더(기본 가장 최근)")
    parser.add_argument("--max-candidates", type=int, default=0)
    parser.add_argument(
        "--only-passed", action="store_true", help="대조가 CLEAN 이 아니어도 PASS 종목만 쓴다"
    )
    parser.add_argument("--dry-run", action="store_true", help="commit: 계획 수치만, 쓰지 않음")
    parser.add_argument("--lock-wait-seconds", type=float, default=900.0)
    add_gc_arguments(parser)
    return parser


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: ingest_daily.Sessions = ingest_daily.exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
    memory: Callable[[], float] = free_gb,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir = Path(args.state_dir)
    work = Path(args.work_dir) if args.work_dir else state_dir / "us_d1_rebuild"
    work.mkdir(parents=True, exist_ok=True)
    run_day = datetime.fromtimestamp(now_ns() / 1e9, TZ).date()
    log = Log(state_dir / "logs" / "rebuild_us_d1" / f"{MARKET}-{run_day.isoformat()}.log", now_ns)
    log(f"start phase={args.phase} lake={args.lake_root} work={work} dry_run={args.dry_run}")
    ctx = Context(
        args=args,
        lake_root=Path(args.lake_root),
        state_dir=state_dir,
        work=work,
        log=log,
        now_ns=now_ns,
        environ=dict(os.environ if environ is None else environ),
        client=client,
        sessions=sessions,
        sleep=sleep,
        free_gb=memory,
    )
    code = PHASES[args.phase](ctx)
    log(f"phase={args.phase} exit={code}")
    return code


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
