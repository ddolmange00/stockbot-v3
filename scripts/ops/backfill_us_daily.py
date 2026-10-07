#!/usr/bin/env python3
"""미장 일봉 이력 채움 — 관계망(아틀라스) US 명부 전 종목의 D1 을 최근 N 거래일만큼 lake 에 넣는다.

    <python> scripts/ops/backfill_us_daily.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--sessions 520] [--to YYYY-MM-DD] [--roster FILE] [--screener FILE] \\
        [--symbols A,B] [--limit N] [--max-symbols N] [--chunk-symbols 500] [--pause-seconds 0.1] \\
        [--dry-run] [gc 인자 = ingest_daily 와 같다]

왜: 관계망(`/api/v1/atlas/*`)의 US 멤버는 `data/state/us_universe_master.json`(NASDAQ Symbol Directory,
보통주 약 6,200) 전부인데, lake 의 US D1(`bars/market=US/tf=D1`)은 러너 유니버스
(`universe/us_legacy_chart_series.v1.json`, 135 종목)와 기준지수 SPY 뿐이다. 그래서 미장 섹터 구성 종목의
20·60 세션 수익률·섹터 대비·자리 열이 비어 있다. 매일 적재(`ingest_daily.py --market US`)는 러너
유니버스만 받는다 — 이 작업이 명부 전 종목의 이력을 채우고, 작은 `--sessions` 로 매일 돌리면 이어서 갱신한다.

하는 일:

1. 명부(`--roster`, 기본 ``<state-dir>/us_universe_master.json``)의 종목에 KIS 거래소 코드를 붙인다 —
   러너 유니버스 파일과 같은 표(``NASDAQ→NAS · NYSE→NYS · AMEX→AMS``). 그 밖의 상장소(ARCA·BATS 등)는
   추측하지 않고 `unsupported` 로 남긴다(`providers/us/kis_daily.py` "거래소를 추측하지 않는다").
   순서 = NASDAQ 스크리너 시총 큰 순(`--screener`, 없으면 심볼 순) — 끊겨도 큰 종목부터 차 있다.
2. XNYS 달력에서 마감 + `--settle-minutes` 가 지난 최근 `--sessions` 거래일을 창으로 잡는다(뉴욕 날짜).
3. 종목마다 KIS 해외 기간별시세(`HHDFS76240000`, 원가 `MODP=0` — 매일 적재와 같은 TR·같은 원천
   ``kis_overseas_dailyprice``)를 한 번에 100행씩 거슬러 받는다(`providers.kis_benchmark_daily` 의 이력
   페이저를 그대로 쓴다 — 520 세션 ≈ 6콜/종목). 정규화 규칙도 그 모듈의 것이다(끝 날짜 뒤 행 버림 ·
   봉 기하 · 전부 0 = 봉 아님). 전부 0 인 날이 XNYS 거래일이면 체결 없음 표지(`bar-status:…:NO_TRADE`).
4. **이미 있는 사실은 바꾸지 않는다**(러너가 읽는 같은 lake 다):
   * 다른 원천의 행이 이미 있는 봉(이관분 ``kis_us_daily_history`` = 수정주가 등)은 받은 행을 버린다.
   * 그 종목에 다른 원천의 행이 있으면 그 원천의 **마지막 날까지**는 쓰지 않는다 — 수정주가 이력 사이의
     빈 날을 원가 행으로 메우면 한 시계열에 두 가격 기준이 섞인다. 그 뒤의 날만(매일 적재가 원가로
     쌓는 자리) 쓴다.
   * 같은 원천(``kis_overseas_dailyprice``)의 같은 값 = 재관측(행·수신 시각 그대로), 다른 값 = 정정
     (`merge_with_committed` — 기존 행 그대로 두고 `revision + 1`).
   * 원천이 체결 없음(거래량 0)이라 한 날에 이미 행이 있으면 표지를 쓰지 않는다. 저장된 봉도 거래량 0 이면 같은
     말이다(읽기 규칙 6 이 체결 없음으로 읽는다). 저장된 봉이 체결 봉이면 이 확인이 그 (잠정) 봉을 확정하지 못한
     것이다 — 행은 그대로 두고 manifest ``skipped`` 에 "체결 없음 충돌" 로 적고 종료코드 4(`ingest_bars` 와 같은 규칙).
5. `--chunk-symbols` 종목마다 한 번, 창의 월 파티션마다 커밋한다(`ingest_bars.snapshot_for_commit` —
   누적 스냅샷 · CAS). 날짜마다 ``coverage:D1:<날>:kis_overseas_dailyprice:LISTED:<n>:<sha16>`` 표지(그날
   이력이 그날을 덮은 종목 목록). 세대 계보에는 청크·파티션마다 응답 계보의 요약 한 줄
   (``kis_overseas_dailyprice:<끝날>:dailyprice-history-digest:<쪽수>:<sha256>``)을 넣고, 요약된 응답
   계보(`<provider>:<끝날>:dailyprice:<EXCD>:<SYMB>:<BYMD>:<sha256>`) 전부는 같은 파티션의 job manifest
   ``source_revisions`` 에 남긴다 — 6천 종목 × 쪽의 계보를 세대마다 되풀이해 싣지 않기 위해서다.
6. 이어 하기: 청크가 모든 파티션에 커밋되면 그 종목들을 ``<state-dir>/backfill_us_daily/
   progress-<끝날>-<세션>.json`` 에 적는다. 같은 창으로 다시 돌리면 적힌 종목(행 있음·빈 이력)은 부르지
   않는다. 호출 실패 종목은 적지 않으므로 다시 부른다. 진행 파일이 없어져도 lake 는 멱등이다(같은 값 =
   새 세대 없음) — 호출만 다시 든다.

잠금 = 매일 적재와 같은 ``<state-dir>/ingest_daily.US.lock`` 을 **커밋하는 동안만** 쥔다(몇 시간 걸리는
받기 동안 매일 적재를 막지 않는다). 쥐지 못하면 `--lock-wait-seconds` 동안 기다린다.
자격 = `--env-file` 에서 ``KIS_QUOTE_*``(시세 전용, 계좌 변수가 있으면 거부)만. 값은 로그·manifest 에 없다.
로그 = ``<state-dir>/logs/backfill_us_daily/US-<실행일>.log``.

종료코드: 0 = 명부의 지원 종목을 모두 받았다(이번에 또는 이미) · 2 = provider 실패(자격·네트워크 — 멈춤,
다시 돌리면 이어 한다) · 3 = lake 실패 · 4 = 남은 종목이 있다(`--max-symbols` 상한 · 종목별 호출 실패) ·
1 = 사용법·달력·잠금·자격 파일.

판단 권한 0: 시세 사실만 적재한다. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import httpx  # noqa: E402
import ingest_daily  # noqa: E402  (같은 폴더 — 잠금·로그·달력·자격 파일 읽기를 같이 쓴다)
import stockcore  # noqa: E402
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
    BAR_STATUS_NO_TRADE,
    BARS_COLUMNS,
    BarConflictError,
    NormalizeError,
    bar_status_marker,
    call_kernel,
    coverage_marker,
    listed_scope,
    session_open_ns,
)
from stockbot_io.providers.base import ProviderError, source_revision  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    QuoteCredentials,
)
from stockbot_io.providers.kis_benchmark_daily import (  # noqa: E402
    MAX_HISTORY_SESSIONS,
    KisBenchmarkDailyProvider,
)
from stockbot_io.providers.us.kis_daily import PROVIDER_ID, PROVIDER_VERSION  # noqa: E402
from stockbot_io.universe import (  # noqa: E402
    KIS_EXCD_BY_LISTING,  # noqa: F401  (build_us_universe 가 backfill_us_daily.KIS_EXCD_BY_LISTING 로 읽는다)
    US_MASTER_SCHEMA,
    Benchmark,
    UsMasterRoster,
    load_us_master_roster,
)

MARKET = "US"
TIMEFRAME = "D1"
WRITER_ID = "stockbot_io.us_daily_backfill"
TZ = ZoneInfo("America/New_York")
#: 명부 상장소 → KIS 거래소 코드 표와 명부 판본은 `stockbot_io.universe` 의 것이다(여기 이름은 기존 호출자용).
ROSTER_SCHEMA = US_MASTER_SCHEMA
DIGEST_ENDPOINT = "dailyprice-history-digest"
PROGRESS_SCHEMA = "us_daily_backfill_progress.v1"
EXIT_USAGE = 1
EXIT_OK = ingest_bars.EXIT_OK
EXIT_PROVIDER = ingest_bars.EXIT_PROVIDER
EXIT_LAKE = ingest_bars.EXIT_LAKE
EXIT_PARTIAL = ingest_bars.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}
#: 처음 이만큼 연속으로 모든 종목이 호출 실패면 자격·네트워크로 보고 멈춘다(`kis_daily` 와 같은 값).
ABORT_AFTER_FAILURES = 5
#: 진행 상태 — 다시 부르지 않는 것.
DONE_STATUSES = frozenset({"ok", "empty", "rejected"})


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_us_daily.py",
        description="관계망 US 명부 전 종목의 일봉을 최근 N 거래일만큼 lake 에 채운다(있는 사실은 그대로)",
    )
    parser.add_argument("--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)")
    parser.add_argument("--state-dir", required=True, help="로그·잠금·진행·KIS 토큰 캐시 자리(data/state)")
    parser.add_argument("--env-file", default=None, help="자격 파일(KIS_QUOTE_* 이름만 읽는다)")
    parser.add_argument(
        "--roster", default=None, help="US 명부(us_universe_master.v1, 기본 <state-dir>/us_universe_master.json)"
    )
    parser.add_argument(
        "--screener",
        default=None,
        help="NASDAQ 스크리너 캐시(시총 순서용, 기본 <state-dir>/../us/observe/universe/nasdaq_screener.json · 없으면 심볼 순)",
    )
    parser.add_argument("--symbols", default=None, help="쉼표 구분 — 명부 안에서 이 종목만")
    parser.add_argument("--limit", type=int, default=0, help="순서상 앞의 N 종목만(0 = 전부)")
    parser.add_argument(
        "--max-symbols", type=int, default=0, help="이번 실행이 부르는 종목 수 상한(0 = 없음, 나머지는 다음 실행)"
    )
    parser.add_argument(
        "--sessions", type=int, default=520, help=f"채울 최근 거래일 수(기본 520, 1..{MAX_HISTORY_SESSIONS})"
    )
    parser.add_argument("--to", default=None, help="마지막 거래일 YYYY-MM-DD(뉴욕, 생략 = 마감된 최근 거래일)")
    parser.add_argument("--settle-minutes", type=int, default=30, help="마감 뒤 이만큼 지난 날만(기본 30)")
    parser.add_argument("--chunk-symbols", type=int, default=500, help="이만큼 받을 때마다 커밋(기본 500)")
    parser.add_argument("--pause-seconds", type=float, default=0.1, help="종목 사이 쉼(초, 기본 0.1)")
    parser.add_argument("--token-cache-dir", default=None, help="KIS 토큰 캐시(생략 = --state-dir)")
    parser.add_argument(
        "--lock-wait-seconds", type=float, default=900.0, help="커밋 잠금을 기다리는 최대 시간(기본 900)"
    )
    parser.add_argument("--dry-run", action="store_true", help="받고 검증만, 커밋·진행 기록 없음")
    add_gc_arguments(parser)
    return parser


# ── 명부 ───────────────────────────────────────────────────────────────────


#: 명부 판정은 `stockbot_io.universe` 하나다 — 매일 적재(`ingest_daily.py --market US`)도 같은 함수로 종목을 고른다.
Roster = UsMasterRoster
load_roster = load_us_master_roster


def market_caps(path: Path | None) -> dict[str, float]:
    """스크리너 심볼 → 시총(USD). 파일이 없거나 틀리면 빈 표(순서만 심볼 순이 된다)."""
    if path is None or not path.is_file():
        return {}
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    caps: dict[str, float] = {}
    for row in doc.get("rows") or [] if isinstance(doc, dict) else []:
        if not isinstance(row, dict):
            continue
        symbol = str(row.get("symbol") or "").strip().upper().replace("/", ".")
        try:
            cap = float(str(row.get("marketCap") or "").replace(",", ""))
        except ValueError:
            continue
        if symbol and cap > 0 and symbol not in caps:
            caps[symbol] = cap
    return caps


def ordered(members: Iterable[tuple[str, str]], caps: Mapping[str, float]) -> list[tuple[str, str]]:
    """시총 큰 순(시총 없음은 뒤), 같으면 심볼 순."""
    return sorted(members, key=lambda item: (-caps.get(item[0], 0.0), item[0]))


# ── 창 ────────────────────────────────────────────────────────────────────


def pick_sessions(
    now_ns: int,
    *,
    sessions: int,
    to: str | None,
    settle_ns: int,
    calendar: ingest_daily.Sessions,
) -> list[date]:
    """마감 + 여유가 지난 최근 `sessions` XNYS 거래일(오름차순, 뉴욕 날짜). `to` 를 주면 그날 이하."""
    today = datetime.fromtimestamp(now_ns / 1e9, TZ).date()
    end = date.fromisoformat(to) if to else today
    start = end - timedelta(days=sessions * 2 + 30)
    done = [day for day, close_ns in calendar(MARKET, start, end) if close_ns + settle_ns <= now_ns]
    if len(done) < sessions:
        raise ValueError(f"달력이 {sessions}거래일을 덮지 못한다({start}~{end} 에 {len(done)}일)")
    return done[-sessions:]


# ── 진행 ──────────────────────────────────────────────────────────────────


def progress_path(state_dir: Path, end: date, sessions: int) -> Path:
    return state_dir / "backfill_us_daily" / f"progress-{end.isoformat()}-{sessions}.json"


def load_progress(path: Path) -> dict[str, str]:
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    if not isinstance(doc, dict) or doc.get("schema") != PROGRESS_SCHEMA:
        return {}
    symbols = doc.get("symbols")
    return {str(k): str(v) for k, v in symbols.items()} if isinstance(symbols, dict) else {}


def save_progress(path: Path, symbols: Mapping[str, str], *, end: date, sessions: int) -> None:
    atomic_write_json(
        path,
        {
            "schema": PROGRESS_SCHEMA,
            "window_end": end.isoformat(),
            "sessions": sessions,
            "symbols": dict(symbols),
        },
    )


# ── lake 읽기 ─────────────────────────────────────────────────────────────


def other_source_last(
    lake_root: Path, partitions: Mapping[str, list[date]]
) -> dict[str, int]:
    """종목 → 우리 원천이 아닌 행의 가장 늦은 `ts_ns`(창의 월 파티션만). 파티션마다 한 번 읽는다.

    읽기와 집계는 Rust 다(`stock_data::bars_ingest::scan`) — 창의 월 파티션 전부(종목 수천 × 거래일)를
    파이썬 dict 로 읽지 않는다."""
    return call_kernel(
        stockcore.bars_last_ts_of_other_sources,
        str(lake_root),
        MARKET,
        TIMEFRAME,
        [partitions[partition][0].isoformat() for partition in sorted(partitions)],
        PROVIDER_ID,
    )


# ── 한 청크 ───────────────────────────────────────────────────────────────


@dataclass
class Chunk:
    """받은 것 — 파티션마다 행(열 순서 튜플, 메모리 절약)·계보·표지."""

    rows: dict[str, list[tuple[Any, ...]]] = field(default_factory=dict)
    lineage: dict[str, set[str]] = field(default_factory=dict)
    #: 파티션 → 날 → 그날 이력이 덮은 종목.
    covered: dict[str, dict[str, set[str]]] = field(default_factory=dict)
    #: 파티션 → (날, 종목) 체결 없음.
    no_trade: dict[str, set[tuple[str, str]]] = field(default_factory=dict)
    #: 이 청크에서 결론 난 종목 → 상태(`ok:<행>` · `empty` …). 커밋이 끝나야 진행에 옮긴다.
    statuses: dict[str, str] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)

    def symbols(self) -> list[str]:
        return sorted(self.statuses)


def fetch_symbol(
    kis: KisQuoteClient,
    symbol: str,
    excd: str,
    *,
    window: Sequence[date],
    window_partition: Mapping[str, str],
    other_last_ns: int | None,
    now_ns: Callable[[], int],
    chunk: Chunk,
) -> str:
    """한 종목의 창 이력 → 청크. 상태를 돌려준다(`ok:<n>` · `empty` · `rejected:<정규화 거부 사유>`).

    `ProviderError`(호출 실패)는 호출자에게 올린다 — 연속 실패 판정이 호출자 몫이다.
    """
    end_iso = window[-1].isoformat()
    provider = KisBenchmarkDailyProvider(
        kis,
        # 이력 페이저는 종목 하나를 받는다 — 기준지수 전용이 아니다(같은 TR·같은 원가 규칙).
        Benchmark(
            market=MARKET,
            instrument_id=symbol,
            source=PROVIDER_ID,
            kis_index_code=None,
            kis_excd=excd,
        ),
        now_ns=now_ns,
    )
    raw = provider.fetch_history(end_iso, len(window))
    try:
        history = provider.normalize_history(raw, len(window))
    except NormalizeError as exc:
        # 같은 응답이면 다시 불러도 같은 거부다 — 진행에 남겨 같은 창에서 다시 부르지 않는다.
        return f"rejected:{exc}"
    in_window = set(window_partition)
    first_day = min((day for day in history.lineage), default=None)
    skipped_other = 0
    rows = 0
    for row, day in zip(history.rows, sorted(history.lineage), strict=True):
        if day not in in_window:
            continue
        if other_last_ns is not None and int(row["ts_ns"]) <= other_last_ns:
            skipped_other += 1
            continue
        partition = window_partition[day]
        chunk.rows.setdefault(partition, []).append(tuple(row[c] for c in BARS_COLUMNS))
        chunk.lineage.setdefault(partition, set()).add(history.lineage[day])
        rows += 1
    zero_days = [
        day
        for day in history.skipped_zero_days
        if day in in_window
        and (other_last_ns is None or session_open_ns(MARKET, day) > other_last_ns)
    ]
    pages = [source_revision(PROVIDER_ID, end_iso, payload) for payload in raw.payloads]
    for day in zero_days:
        chunk.no_trade.setdefault(window_partition[day], set()).add((day, symbol))
        # 체결 없음 표지의 근거 = 이 종목의 응답들(정규화는 0 행이 어느 쪽에서 왔는지 남기지 않는다).
        chunk.lineage.setdefault(window_partition[day], set()).update(pages)
    if first_day is None and not zero_days:
        return "empty"
    # 그날 이력이 덮은 날 = 이 종목의 첫 날 이후 창의 거래일(다른 원천의 구간 뒤).
    earliest = min([d for d in (first_day, *zero_days) if d is not None])
    for day, partition in window_partition.items():
        if day < earliest:
            continue
        if other_last_ns is not None and session_open_ns(MARKET, day) <= other_last_ns:
            continue
        chunk.covered.setdefault(partition, {}).setdefault(day, set()).add(symbol)
    if skipped_other:
        chunk.notes.append(f"{symbol}: 다른 원천 구간 안의 {skipped_other}행은 쓰지 않음")
    return f"ok:{rows}"


def held_by_session(
    held: Mapping[tuple[str, int], str],
) -> dict[tuple[str, str], list[tuple[int, str]]]:
    """`bars_bar_sources` 의 ``{(종목, ts_ns): 원천}`` → ``{(종목, 세션 날짜(뉴욕 ISO)): [(ts_ns, 원천)]}``.

    일봉의 정체는 (종목, 세션 날짜)다 — 라벨(``ts_ns``)이 아니다(`stock_lake::d1_session`). 라벨로 찾으면 다른 라벨로
    이미 있는 세션을 없다고 읽고 둘째 봉을 쓴다."""
    out: dict[tuple[str, str], list[tuple[int, str]]] = {}
    for (instrument, ts), source in held.items():
        day = datetime.fromtimestamp(int(ts) // 1_000_000_000, TZ).date().isoformat()
        out.setdefault((str(instrument), day), []).append((int(ts), str(source)))
    return out


def session_of(ts_ns: int) -> str:
    """일봉 라벨의 세션 날짜(뉴욕)."""
    return datetime.fromtimestamp(int(ts_ns) // 1_000_000_000, TZ).date().isoformat()


def traded_over_no_trade(lake_root: Path, pairs: Sequence[tuple[str, str]]) -> list[str]:
    """원천이 지금 체결 없음이라 한 ``(날, 종목)`` 중 lake 에 **체결 봉**으로 남아 있는 것 → ``"<날>:<종목>"``.

    저장된 봉의 값(가장 높은 revision)이 거래량 0 이면 읽기 규칙 6(`stock_lake::d1_session`)이 이미 체결 없음으로
    읽으므로 원천과 같은 말이다 — 충돌이 아니다. 체결 봉(거래량 > 0)이거나 그 세션이 읽기에서 판정되지 않으면(갈린
    세션) 이번 확인이 그 봉을 확정하지 못한 것이다. 판독은 Rust(`stockcore.bars_daily_panel`)."""
    if not pairs:
        return []
    start = min(day for day, _ in pairs)
    end = max(day for day, _ in pairs)
    symbols = sorted({symbol for _, symbol in pairs})
    panel = stockcore.bars_daily_panel(str(lake_root), MARKET, start, end, symbols=symbols)
    quiet = {(str(symbol), str(day)) for symbol, day in panel["d1_sessions"]["no_trade"]}
    return [f"{day}:{symbol}" for day, symbol in sorted(pairs) if (symbol, day) not in quiet]


def lineage_digest(end_iso: str, lines: Iterable[str]) -> str:
    ordered_lines = sorted(set(lines))
    digest = hashlib.sha256("\n".join(ordered_lines).encode("utf-8")).hexdigest()
    return f"{PROVIDER_ID}:{end_iso}:{DIGEST_ENDPOINT}:{len(ordered_lines)}:{digest}"


@contextlib.contextmanager
def _wait_lock(path: Path, now_s: Callable[[], float], wait_s: float, sleep: Callable[[float], None]):
    """매일 적재와 같은 잠금 — 쥐지 못하면 `wait_s` 동안 30초 간격으로 다시. 못 쥐면 RuntimeError."""
    deadline = now_s() + wait_s
    while True:
        manager = ingest_daily._run_lock(path, now_s)
        try:
            manager.__enter__()
        except RuntimeError:
            if now_s() >= deadline:
                raise
            sleep(30.0)
            continue
        break
    try:
        yield
    finally:
        manager.__exit__(None, None, None)


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: ingest_daily.Sessions = ingest_daily.exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)
    started = now_ns()
    run_day = datetime.fromtimestamp(started / 1e9, TZ).date()
    log = ingest_daily._Log(
        state_dir / "logs" / "backfill_us_daily" / f"{MARKET}-{run_day.isoformat()}.log", now_ns
    )
    log(
        f"[backfill_us_daily] start lake={lake_root} sessions={args.sessions} to={args.to}"
        f" chunk={args.chunk_symbols} max_symbols={args.max_symbols} dry_run={args.dry_run}"
    )
    if not 1 <= args.sessions <= MAX_HISTORY_SESSIONS:
        log(f"[backfill_us_daily] --sessions 는 1..{MAX_HISTORY_SESSIONS} 이다")
        return EXIT_USAGE
    if args.chunk_symbols < 1:
        log("[backfill_us_daily] --chunk-symbols 는 1 이상이다")
        return EXIT_USAGE

    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        names = ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"]
        try:
            loaded = ingest_daily.read_env_file(Path(args.env_file), [*names, *FORBIDDEN_QUOTE_VARS])
        except OSError as exc:
            log(f"[backfill_us_daily] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}")
            return EXIT_USAGE
        env.update(loaded)
        log(f"[backfill_us_daily] env-file 에서 가져온 이름: {sorted(loaded)}")

    roster_path = Path(args.roster) if args.roster else state_dir / "us_universe_master.json"
    try:
        roster = load_roster(roster_path)
    except (OSError, ValueError) as exc:
        log(f"[backfill_us_daily] 명부를 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    screener = (
        Path(args.screener)
        if args.screener
        # data/state → data/us/observe/universe (미장 스캔이 쓰는 자리, 관계망이 읽는 파일)
        else state_dir.parent / "us" / "observe" / "universe" / "nasdaq_screener.json"
    )
    caps = market_caps(screener)
    todo_all = ordered(roster.members, caps)
    if args.symbols:
        wanted = {s.strip().upper() for s in args.symbols.split(",") if s.strip()}
        unknown = sorted(wanted - {s for s, _ in roster.members} - {s for s, _ in roster.unsupported})
        if unknown:
            log(f"[backfill_us_daily] 명부에 없는 심볼: {unknown}")
            return EXIT_USAGE
        todo_all = [item for item in todo_all if item[0] in wanted]
    if args.limit > 0:
        todo_all = todo_all[: args.limit]
    log(
        f"[backfill_us_daily] 명부 {roster_path} (source_date={roster.source_date}) 지원 {len(roster.members)}"
        f" · 거래소 미정 {len(roster.unsupported)} · 시총 순서 {len(caps)}종목 · 이번 대상 {len(todo_all)}"
    )

    try:
        window = pick_sessions(
            started,
            sessions=args.sessions,
            to=args.to,
            settle_ns=args.settle_minutes * 60 * 1_000_000_000,
            calendar=sessions,
        )
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[backfill_us_daily] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    end = window[-1]
    window_partition = {
        day.isoformat(): ingest_bars.bars_partition(MARKET, TIMEFRAME, day.isoformat()) for day in window
    }
    partitions: dict[str, list[date]] = {}
    for day in window:
        partitions.setdefault(window_partition[day.isoformat()], []).append(day)
    log(f"[backfill_us_daily] 창 {window[0]}~{end} ({len(window)}거래일 · 월 파티션 {len(partitions)})")

    progress_file = progress_path(state_dir, end, args.sessions)
    progress = load_progress(progress_file)
    todo = [(s, x) for s, x in todo_all if progress.get(s, "").split(":", 1)[0] not in DONE_STATUSES]
    log(
        f"[backfill_us_daily] 진행 {progress_file.name}: 이미 끝난 {len(todo_all) - len(todo)} · 남은 {len(todo)}"
    )
    try:
        other_last = other_source_last(lake_root, partitions)
    except (RuntimeError, ValueError) as exc:
        log(f"[backfill_us_daily] lake 를 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_LAKE
    log(f"[backfill_us_daily] 다른 원천 행이 있는 종목 {len(other_last)}(그 구간은 쓰지 않는다)")

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    token_dir = Path(args.token_cache_dir) if args.token_cache_dir else state_dir
    try:
        kis = KisQuoteClient(
            QuoteCredentials.from_env(env), http_client, token_cache_dir=token_dir, sleep=sleep
        )
    except ProviderError as exc:
        if owns_client:
            http_client.close()
        log(f"[backfill_us_daily] 자격: {exc}")
        return EXIT_USAGE

    results: list[int] = []
    budget = args.max_symbols if args.max_symbols > 0 else None
    called = 0
    left: list[str] = []
    failed: dict[str, str] = {}
    rejected: dict[str, str] = {}
    stop: str | None = None
    consecutive_failures = 0
    any_success = False
    end_iso = end.isoformat()

    def finish(partition: str, chunk_no: int, **fields: Any) -> int:
        exit_code = int(fields.pop("exit_code"))
        manifest = JobManifest(
            job_id=f"us-daily-backfill-{partition.rsplit('=', 1)[-1]}-c{chunk_no}-{started}-{uuid.uuid4().hex}",
            provider=PROVIDER_ID,
            version=PROVIDER_VERSION,
            market=MARKET,
            timeframe=TIMEFRAME,
            date=partitions[partition][-1].isoformat(),
            lake_root=str(lake_root),
            partition=partition,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            dry_run=bool(args.dry_run),
            id_scheme=ingest_bars.ID_SCHEME_RAW,
            token={"issued": kis.issued_token, "cache_error": kis.cache_error},
            **{"rows": 0, "generation": None, "committed": False, **fields},
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[backfill_us_daily] c{chunk_no} {partition} rows={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path.name}"
            + (f" — {manifest.error}" if manifest.error else "")
        )
        return exit_code

    def commit(chunk: Chunk, chunk_no: int) -> bool:
        """청크를 파티션마다 커밋. 전부 됐으면 True."""
        ok = True
        for partition in sorted(set(chunk.rows) | set(chunk.no_trade) | set(chunk.covered)):
            days = partitions[partition]
            try:
                current = stockcore.lake_current_generation(
                    str(lake_root), ingest_bars.DATASET, partition
                )
                held: dict[tuple[str, int], str] = {}
                if current is not None:
                    # (종목, ts) → 원천 — 파티션 행을 dict 로 읽지 않고 Rust 가 이 맵만 만든다.
                    held = stockcore.bars_bar_sources(str(lake_root), MARKET, TIMEFRAME, days[0].isoformat())
            except (RuntimeError, ValueError) as exc:
                results.append(finish(partition, chunk_no, exit_code=EXIT_LAKE, error=f"lake 읽기: {exc}"))
                return False
            rows: list[dict[str, Any]] = []
            kept_other = 0
            # 있음 판정은 세션 날짜로(원천·라벨 무관) — 같은 원천·같은 라벨이면 재관측·정정이라 넣는다.
            held_days = held_by_session(held)
            for values in chunk.rows.get(partition, []):
                row = dict(zip(BARS_COLUMNS, values, strict=True))
                labels = held_days.get(
                    (str(row["instrument_id"]), session_of(int(row["ts_ns"]))), []
                )
                if labels and (int(row["ts_ns"]), PROVIDER_ID) not in labels:
                    # 그 세션은 이미 있다(다른 원천 또는 다른 라벨) — 겨루지도, 둘째 봉을 쓰지도 않는다
                    kept_other += 1
                    continue
                rows.append(row)
            markers: list[str] = []
            for day, symbols in sorted(chunk.covered.get(partition, {}).items()):
                markers.append(coverage_marker(TIMEFRAME, day, PROVIDER_ID, listed_scope(sorted(symbols))))
            over_held: list[tuple[str, str]] = []
            for day, symbol in sorted(chunk.no_trade.get(partition, set())):
                if (symbol, day) in held_days:
                    # 행이 이미 있는 봉을 체결 없음이라 하지 않는다(`bars.v1` 은 가격 없는 revision 을 쓸 수 없다) —
                    # 다만 그 행이 체결 봉이면 조용히 넘기지 않는다(아래 `traded_over_no_trade`).
                    over_held.append((day, symbol))
                    continue
                markers.append(bar_status_marker(TIMEFRAME, day, symbol, BAR_STATUS_NO_TRADE))
            try:
                conflicts = traded_over_no_trade(lake_root, over_held) if over_held else []
            except (RuntimeError, ValueError) as exc:
                results.append(finish(partition, chunk_no, exit_code=EXIT_LAKE, error=f"lake 읽기: {exc}"))
                return False
            page_lines = sorted(chunk.lineage.get(partition, set()))
            digest = lineage_digest(end_iso, page_lines)
            skipped = [f"다른 원천이 이미 쓴 봉 {kept_other}개는 그대로"] if kept_other else []
            if len(over_held) > len(conflicts):
                skipped.append(
                    f"체결 없음 {len(over_held) - len(conflicts)}봉은 저장된 행도 거래량 0 — 읽기 규칙 6 이 이미 체결 없음으로 읽는다(표지 없음)"
                )
            if conflicts:
                skipped.append(
                    f"체결 없음 충돌 {len(conflicts)}봉 — 저장된 체결 봉(잠정일 수 있다)을 원천이 지금 체결 없음이라 한다: "
                    f"{', '.join(conflicts[:10])} — 저장된 행을 두고 표지를 쓰지 않았다(확정되지 않음)"
                )
            # 확정 실행이 잠정 체결 봉을 확인하지 못했다 — 부분 성공(4)으로 드러낸다(`ingest_bars` 와 같은 규칙).
            chunk_exit = EXIT_PARTIAL if conflicts else EXIT_OK
            common: dict[str, Any] = {
                "rows": len(rows),
                "source_revisions": page_lines,
                "skipped": skipped,
                "no_trade_symbols": [f"{d}:{s}" for d, s in sorted(chunk.no_trade.get(partition, set()))],
            }
            if args.dry_run:
                results.append(finish(partition, chunk_no, exit_code=chunk_exit, **common))
                continue
            try:
                snapshot = ingest_bars.snapshot_for_commit(
                    lake_root,
                    MARKET,
                    TIMEFRAME,
                    days[-1].isoformat(),
                    rows,
                    [f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}", digest],
                    current,
                    id_scheme=ingest_bars.ID_SCHEME_RAW,
                    extra_markers=markers,
                )
                if snapshot.expected_prev is None:
                    results.append(
                        finish(
                            partition,
                            chunk_no,
                            exit_code=chunk_exit,
                            generation=current,
                            carried_pit_rows=snapshot.carried_pit_rows,
                            **{**common, "skipped": [*skipped, "재관측: 새 행·새 표지 없음 — 커밋 안 함"]},
                        )
                    )
                    continue
                summary = stockcore.lake_commit_bars(
                    str(lake_root),
                    MARKET,
                    TIMEFRAME,
                    days[-1].isoformat(),
                    snapshot.rows,
                    writer_id=WRITER_ID,
                    source_revisions=snapshot.source_revisions,
                    expected_prev=snapshot.expected_prev,
                )
            except (BarConflictError, ValueError, RuntimeError) as exc:
                results.append(
                    finish(partition, chunk_no, exit_code=EXIT_LAKE, error=f"커밋 거부: {exc}", **common)
                )
                ok = False
                break
            gc_report = (
                None
                if args.no_gc
                else run_partition_gc(
                    lake_root,
                    ingest_bars.DATASET,
                    partition,
                    label="backfill_us_daily",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                )
            )
            results.append(
                finish(
                    partition,
                    chunk_no,
                    exit_code=chunk_exit,
                    generation=int(summary["generation"]),
                    committed=True,
                    carried_pit_rows=snapshot.carried_pit_rows,
                    revised_bars=snapshot.revised,
                    gc=gc_report,
                    **common,
                )
            )
        return ok

    chunk = Chunk()
    chunk_no = 0

    def flush() -> bool:
        nonlocal chunk, chunk_no
        if not chunk.statuses:
            return True
        chunk_no += 1
        for note in chunk.notes[:20]:
            log(f"[backfill_us_daily] {note}")
        if len(chunk.notes) > 20:
            log(f"[backfill_us_daily] … 그 밖의 메모 {len(chunk.notes) - 20}")
        try:
            with _wait_lock(
                state_dir / f"ingest_daily.{MARKET}.lock",
                lambda: now_ns() / 1e9,
                args.lock_wait_seconds,
                sleep,
            ):
                ok = commit(chunk, chunk_no)
        except RuntimeError as exc:  # 잠금
            log(f"[backfill_us_daily] {exc}")
            results.append(EXIT_USAGE)
            ok = False
        if ok and not args.dry_run:
            progress.update(chunk.statuses)
            save_progress(progress_file, progress, end=end, sessions=args.sessions)
        log(
            f"[backfill_us_daily] c{chunk_no} 종목 {len(chunk.statuses)} 커밋={'OK' if ok else '실패'}"
            f" · 누적 호출 종목 {called}"
        )
        chunk = Chunk()
        return ok

    try:
        for symbol, excd in todo:
            if stop is not None or (budget is not None and called >= budget):
                left.append(symbol)
                continue
            if called:
                sleep(args.pause_seconds)
            called += 1
            try:
                status = fetch_symbol(
                    kis,
                    symbol,
                    excd,
                    window=window,
                    window_partition=window_partition,
                    other_last_ns=other_last.get(symbol),
                    now_ns=now_ns,
                    chunk=chunk,
                )
            except ProviderError as exc:
                consecutive_failures += 1
                failed[symbol] = str(exc)
                if not any_success and consecutive_failures >= ABORT_AFTER_FAILURES:
                    stop = f"처음 {consecutive_failures}종목이 모두 호출 실패(마지막: {exc}) — 자격·네트워크"
                continue
            if status.startswith("rejected:"):
                rejected[symbol] = status[len("rejected:") :]
            any_success = True
            consecutive_failures = 0
            chunk.statuses[symbol] = status
            if len(chunk.statuses) >= args.chunk_symbols and not flush():
                stop = stop or "lake"
        if stop != "lake" and not flush():
            stop = stop or "lake"
    finally:
        if owns_client:
            http_client.close()

    if stop is not None and stop != "lake":
        results.append(EXIT_PROVIDER)
        log(f"[backfill_us_daily] 멈춤 — {stop}")
    if left or failed:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    counts: dict[str, int] = {}
    for status in progress.values():
        key = status.split(":", 1)[0]
        counts[key] = counts.get(key, 0) + 1
    summary_line = {
        "called_symbols": called,
        "left": len(left),
        "failed": len(failed),
        "failed_first": sorted(failed.items())[:5],
        "rejected": len(rejected),
        "rejected_first": sorted(rejected.items())[:5],
        "unsupported": len(roster.unsupported),
        "progress": counts,
        "token_issued": kis.issued_token,
    }
    log(
        f"[backfill_us_daily] done exit={worst} {json.dumps(summary_line, ensure_ascii=False)}"
        + (" — 다시 돌리면 남은 종목만 부른다" if left or failed else "")
    )
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
