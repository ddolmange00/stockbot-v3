#!/usr/bin/env python3
"""세션 매물대(`volume_profiles.v1`) 생산 — 정규장 봉에서 종목·세션마다 한 행 (STR-32 §1-1 E2, WP4a).

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/build_session_profiles.py --market KR \\
        --lake-root data/lake/canonical --state-dir data/state --from 2026-08-20 --to 2026-10-12 \\
        [--source lake_m1|creon_kr_5m] [--creon-db C:/Users/ddolm/orca/data/bars/kr.sqlite3] \\
        [--only 005930,000660] [--compare] [--dry-run] [gc 인자]
    … --market KR --lake-root data/lake/canonical --state-dir data/state --last-sessions 3   (일일 증분)

일일 증분(``--last-sessions N``, 46 2026-10-13): ``--from``/``--to`` 대신 lake M1 에 커밋된 최근 N 세션. 분봉 적재
래퍼(``bin/minute-kr-daily.cmd``·``bin/minute-us.cmd``)가 적재 뒤 순서대로 부른다 — 같은 값은 재관측(쓰지 않음), 분봉이
정정됐으면 다음 revision. 앵커 VWAP 의 세션 합(Σ 2×칸 하한×거래량, Σ 거래량)은 따로 저장하지 않는다: 러너가 이 행에서
바로 만든다(`stock_lake::volume_profiles::BookSession::sum`).

왜: 레벨 엔진의 매물대 창(마지막 주요 스윙 이후·셋업 베이스·60세션)은 세션 매물대의 합이다. 원봉을 매번 다시 읽지 않고
세션마다 한 번 쌓아 둔다(46 승인 2026-10-13: 모양 (C) = 종목·세션 한 행, `volumes` = List<Int64>, 월 파티션).

원천(``--source``):

* ``lake_m1`` — lake `bars/…/tf=M1/date=<D>` 의 CURRENT 세대(정규장 + 종가 단일가, 분마다 가장 높은 revision).
  `bars_ext`(장후)는 넣지 않는다 — 정민님 결정 2026-10-12 15:1x: 커널 거래량은 정규장만.
* ``creon_kr_5m`` — 크레온 5분봉 보관본(``--creon-db``, 읽기 전용; 2021-07-22~2026-09-01, 원주가·원 정규장 거래량 —
  af 실측 2026-10-12: 종가 100 % KRX 일치). 봉 끝 라벨이라 5분을 당겨 봉 시작으로 둔다. 상장 종목만 있다(상폐 없음 =
  생존 편향) — `source_revision` 에 적는다.

같은 세션에 두 원천이 있으면 M1 이 M5 를 정정하고, 그 반대는 하지 않는다(`merge_volume_profile_rows`).

계산은 Rust 다(`stockcore.volume_profile_session` = `stock_data::structure::volume_profile::session_profile`):
격자 = 그 세션 고가의 호가단위, 봉 거래량을 그 봉의 [저가, 고가] 칸에 정수로 고르게 나눈다.

``--compare`` (KR, 겹침 구간): 원천 동일성 검사(46 결정 2026-10-13) — 같은 종목·세션의 lake M1 을 5분으로 묶은
매물대와 크레온 5분 매물대를 같은 함수로 견준다. 합격 조건: 총 거래량 ±0.5 %, POC 같은 칸 ±1, 가치 영역(VA) 겹침
≥ 90 % (칸 구간의 교집합/합집합). 같은 굵기끼리라야 원천을 잰다 — M1 대 M5 는 5분 봉 거래량이 [저가, 고가] 칸에 고르게
펴져 POC·VA 가 움직이므로(af 실측 08-20~09-01: 같은 lake 분봉끼리도 50.8 %) 합격 조건이 아니라 ``granularity_effect``
(lake M1 대 그 5분 묶음) 측정값으로만 남긴다. 실패마다 원인 코드: ``CREON_OFFHOURS_CLOSE_FOLDED`` · ``CREON_OFFHOURS_OPEN_FOLDED`` · ``CREON_OFFHOURS_OPEN_CLOSE_FOLDED`` (그 사이 거래량은 맞고 크레온의
마지막 봉·첫 봉만 크다 — 크레온이 KRX 장후·장전 시간외 종가 체결을 15:30 봉·09:00 봉에 접어 넣는다, af SB-43c
2026-10-13 거래대금 대조; lake 결함 아님), ``TOTAL_MISMATCH`` (그 밖의 총 거래량 차이), ``SHAPE``
(총 거래량은 맞고 POC·VA 만 다르다). 커밋하지 않는다.

``--dry-run`` = 커밋이 적용할 Rust 행 규칙으로 판정까지(`commit_partition` → `stockcore.lake_validate_rows`),
쓰지는 않는다. 새 휠(`volume_profile_session`·`volume_profiles` 계약)을 쓰므로 그 휠의 PYTHONPATH 로 돌린다.

종료코드: 0 = 완료 · 1 = 사용법·잠금 · 3 = lake 거부 · 5 = 비교 합격 조건 미달. 판단 권한 0. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
import time
from collections import defaultdict
from collections.abc import Callable, Iterable, Iterator, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import ingest_daily  # noqa: E402  (실행 잠금)
import numpy as np  # noqa: E402
import pyarrow as pa  # noqa: E402
import pyarrow.compute as pc  # noqa: E402
import pyarrow.parquet as pq  # noqa: E402
import stockcore  # noqa: E402
from session_daily_check import daily_check_of, unchecked_report  # noqa: E402
from stockbot_io.jobs._open_commit import commit_partition  # noqa: E402
from stockbot_io.manifest import add_gc_arguments  # noqa: E402

DATASET = "volume_profiles"
WRITER_ID = "stockbot_io.session_profiles"
TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
SOURCES = ("lake_m1", "creon_kr_5m")
#: 크레온 5분봉 보관본의 봉 끝 라벨 → 봉 시작.
CREON_BAR_S = 300
#: KR 정규장(봉 시작 기준): 09:00 ≤ 시작 ≤ 15:30 (15:30 = 종가 단일가 봉).
KR_OPEN = (9, 0)
KR_LAST_START = (15, 30)
#: KR 종가 단일가 창(봉 시작 기준) — 15:20~15:30 은 접속 매매가 없고 15:30 에 한 번 체결된다.
KR_AUCTION_FROM = (15, 20)
#: ``--compare`` 의 같은 굵기 = 5분.
ROLLUP_S = 300
#: 합격 조건(46 승인 2026-10-13).
TOTAL_TOL = 0.005
POC_TOL_BINS = 1
VA_OVERLAP_MIN = 0.90
EXIT_OK, EXIT_USAGE, EXIT_LAKE, EXIT_COMPARE = 0, 1, 3, 5


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="scripts/ops/build_session_profiles.py", description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)  # fmt: skip
    p.add_argument("--market", choices=("KR", "US"), required=True)
    p.add_argument("--lake-root", required=True)
    p.add_argument("--state-dir", required=True)
    p.add_argument("--from", dest="start", default=None)
    p.add_argument("--to", dest="end", default=None)
    p.add_argument("--last-sessions", type=int, default=None,
                   help="the latest N lake M1 sessions instead of --from/--to (lake_m1 only)")  # fmt: skip
    p.add_argument("--source", choices=SOURCES, default="lake_m1")
    p.add_argument("--creon-db", default=None)
    p.add_argument("--only", default=None, help="comma-separated tickers")
    p.add_argument("--compare", action="store_true")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--env-file", default=None, help=argparse.SUPPRESS)
    add_gc_arguments(p)
    return p


def log(msg: str) -> None:
    print(f"[session_profiles] {msg}", flush=True)


# ── 원천: lake M1 ─────────────────────────────────────────────────────────────


# Σ 정규장 분봉 ↔ 일봉(리드 2026-10-19 ①): lake M1 매물대 행은 `session_daily_check` 의 판정이 HEALTHY 가 아니면 DEGRADED,
# 일봉 읽기는 행의 ``source_revision`` 에, 비율 · 원인은 실행 보고의 ``daily_check`` 칸(크레온 5분봉 = 대조 안 함, 건수만).

#: ``(lake_root, dataset, partition) → (generation, files) | None`` — a committed partition's current files after the lake's
#: own checks (G2-T4 3); tests inject a lister of hand-written files.
FilesOf = Callable[[Path, str, str], "tuple[int, list[str]] | None"]


def verified_files(lake_root: Path, dataset: str, partition: str) -> tuple[int, list[str]] | None:
    """The partition's current generation files as the lake reader verifies them (`stockcore.lake_verified_files` —
    manifest, sha256, contract schema, footer rows; a file that fails refuses the read, never a part of it). ``None`` =
    none committed. Never a ``gen-<N>`` directory listed by hand (G2-T4 3)."""
    got = stockcore.lake_verified_files(str(lake_root), dataset, partition)
    if got is None:
        return None
    return int(got["generation"]), [str(f) for f in got["files"]]


def read_verified(
    lake_root: Path, dataset: str, partition: str, columns: list[str], files_of: FilesOf
) -> tuple[pa.Table, int] | None:
    """The verified files of the partition, read columnar (``columns``), and their generation; ``None`` = none committed."""
    got = files_of(lake_root, dataset, partition)
    if got is None:
        return None
    generation, files = got
    tables = [pq.read_table(f, columns=columns) for f in files]
    if not tables:
        return None
    return (pa.concat_tables(tables) if len(tables) > 1 else tables[0]), generation


def _m1_partitions(lake_root: Path, market: str, day: str) -> list[str]:
    """The day's committed M1 partitions below ``bars``: the day's own (``date=<D>``), else its buckets
    (``date=<D>/bucket=<NN>`` — G2-T4 3: a bucketed day is read, never dropped)."""
    folder = lake_root / "bars" / f"market={market}" / "tf=M1" / f"date={day}"
    base = f"market={market}/tf=M1/date={day}"
    if (folder / "CURRENT").exists():
        return [base]
    if not folder.exists():
        return []
    return sorted(
        f"{base}/{p.name}"
        for p in folder.iterdir()
        if p.name.startswith("bucket=") and (p / "CURRENT").exists()
    )


def lake_m1_days(lake_root: Path, market: str, start: str, end: str) -> list[str]:
    """The committed M1 days in [start, end] — a day committed whole or in buckets."""
    folder = lake_root / "bars" / f"market={market}" / "tf=M1"
    if not folder.exists():
        return []
    days = sorted(
        p.name[5:]
        for p in folder.iterdir()
        if p.name.startswith("date=") and _m1_partitions(lake_root, market, p.name[5:])
    )
    return [d for d in days if start <= d <= end]


def lake_m1_sessions(
    lake_root: Path, market: str, day: str, only: set[str] | None, files_of: FilesOf | None = None
) -> tuple[dict[str, dict[str, Any]], str]:
    """그날 종목 → 봉 열(ts·OHLC·volume·scale·그 봉들의 품질 ``qualities``), 그리고 원천 표기(세대 포함). 파일은 lake 리더가
    검증한 것만 읽는다(G2-T4 3), 날짜가 버킷으로 나뉘었으면 버킷 전부."""
    files_of = files_of or verified_files
    cols = [
        "instrument_id",
        "ts_ns",
        "revision",
        "open",
        "high",
        "low",
        "close",
        "volume",
        "price_scale",
    ]
    tables: list[pa.Table] = []
    lineage: list[str] = []
    for partition in _m1_partitions(lake_root, market, day):
        got = read_verified(lake_root, "bars", partition, [*cols, "quality"], files_of)
        if got is None:
            continue
        table, generation = got
        tables.append(table)
        lineage.append(f"bars/{partition}@gen-{generation}")
    source = " + ".join(lineage) or f"bars/market={market}/tf=M1/date={day}@none"
    if not tables:
        return {}, source
    t = pa.concat_tables(tables) if len(tables) > 1 else tables[0]
    if only:
        t = t.filter(pc.is_in(t["instrument_id"], value_set=pa.array(sorted(only))))
    if t.num_rows == 0:
        return {}, source
    # the highest revision of each minute: sort, keep the last of each (instrument, ts)
    t = t.sort_by(
        [("instrument_id", "ascending"), ("ts_ns", "ascending"), ("revision", "ascending")]
    )
    inst = t["instrument_id"].to_numpy(zero_copy_only=False)
    ts = t["ts_ns"].to_numpy()
    keep = np.append((inst[1:] != inst[:-1]) | (ts[1:] != ts[:-1]), True)
    t = t.filter(pa.array(keep))
    inst = t["instrument_id"].to_numpy(zero_copy_only=False)
    starts = np.flatnonzero(np.append(True, inst[1:] != inst[:-1]))
    ends = np.append(starts[1:], len(inst))
    arrays = {c: t[c].to_numpy() for c in cols[1:]}
    qualities = t["quality"].to_numpy(zero_copy_only=False)
    out: dict[str, dict[str, Any]] = {}
    for a, b in zip(starts, ends, strict=True):
        scale = set(arrays["price_scale"][a:b].tolist())
        if len(scale) != 1:
            log(f"{day} {inst[a]}: price_scale 가 섞였다 {sorted(scale)} — 건너뜀")
            continue
        out[str(inst[a])] = {
            "ts_ns": arrays["ts_ns"][a:b].tolist(),
            "open": arrays["open"][a:b].tolist(),
            "high": arrays["high"][a:b].tolist(),
            "low": arrays["low"][a:b].tolist(),
            "close": arrays["close"][a:b].tolist(),
            "volume": arrays["volume"][a:b].tolist(),
            "scale": scale.pop(),
            "qualities": sorted(set(qualities[a:b].tolist())),
        }
    return out, source


# ── 원천: 크레온 5분봉 ──────────────────────────────────────────────────────────


def creon_sessions(
    con: sqlite3.Connection, first: date, last: date, only: set[str] | None
) -> tuple[dict[str, dict[str, dict[str, Any]]], dict[str, str]]:
    """세션(ISO) → 종목 → 봉 열, 그리고 종목 → 원천 표기. 정규장 시작 09:00~15:30 봉만(``--compare`` 용 — 구간 전체를
    한 번에 쥔다)."""
    out: dict[str, dict[str, dict[str, Any]]] = defaultdict(dict)
    lineage: dict[str, str] = {}
    for ticker, source, days in creon_symbol_days(con, first, last, only):
        lineage[ticker] = source
        for day, cols in days.items():
            out[day][ticker] = cols
    return out, lineage


def creon_symbol_days(
    con: sqlite3.Connection, first: date, last: date, only: set[str] | None
) -> Iterator[tuple[str, str, dict[str, dict[str, Any]]]]:
    """종목마다 (종목, 원천 표기, 세션(ISO) → 봉 열) — 한 종목씩 읽어 넘긴다. 생산 경로는 받은 종목의 매물대를 바로
    계산하고 봉을 버린다: 한 달 보드(약 2,500종목 × 1,700봉)를 파이썬 정수 목록으로 쥐면 프로세스가 1.2 → 2.1 GB 로
    자랐다(af 2026-10-13 크레온 백필 실측, 리드 46)."""
    tz = TZ["KR"]
    lo = int(datetime(first.year, first.month, first.day, tzinfo=tz).timestamp())
    hi = int(datetime(last.year, last.month, last.day, tzinfo=tz).timestamp()) + 86_400
    symbols = [
        r[0] for r in con.execute("select symbol, fetched_at from coverage where timeframe='5m'")
    ]
    fetched = dict(
        con.execute("select symbol, fetched_at from coverage where timeframe='5m'").fetchall()
    )
    for symbol in symbols:
        ticker = symbol[1:] if symbol.startswith("A") else symbol
        if len(ticker) != 6 or (only and ticker not in only):
            continue
        rows = con.execute(
            "select ts, open, high, low, close, volume from bars where symbol=? and timeframe='5m' and ts>? and ts<=? order by ts",
            (symbol, lo, hi),
        ).fetchall()
        if not rows:
            continue
        # The archive folds KRX off-hours closing-price trades into its first bar (08:30-08:40 at the
        # previous close) and last bar (15:40-16:00 at the close) — af SB-43c 2026-10-13, turnover-exact.
        source = f"creon:kr.sqlite3:5m:{symbol}:fetched={fetched.get(symbol)}:listed-only:krx-offhours-close-folded"
        days: dict[str, dict[str, Any]] = {}
        for end_s, o, h, low, c, v in rows:
            start = datetime.fromtimestamp(end_s - CREON_BAR_S, tz)
            if not (KR_OPEN <= (start.hour, start.minute) <= KR_LAST_START):
                continue
            day = start.date().isoformat()
            cols = days.setdefault(
                day,
                {
                    "ts_ns": [],
                    "open": [],
                    "high": [],
                    "low": [],
                    "close": [],
                    "volume": [],
                    "scale": 0,
                },
            )
            cols["ts_ns"].append((end_s - CREON_BAR_S) * 1_000_000_000)
            for key, value in (("open", o), ("high", h), ("low", low), ("close", c), ("volume", v)):
                cols[key].append(int(value))
        if days:
            yield ticker, source, days


# ── 행 ──────────────────────────────────────────────────────────────────────


def profile_of(market: str, bar_source: str, cols: dict[str, Any]) -> dict[str, Any] | None:
    return stockcore.volume_profile_session(
        market, bar_source, cols["ts_ns"], cols["open"], cols["high"], cols["low"], cols["close"],
        cols["volume"], int(cols["scale"]),
    )  # fmt: skip


def row_quality(qualities: Iterable[str] | None, *, folded: bool = False) -> str:
    """행 품질 = 입력 봉 품질 중 가장 나쁜 것(AGENTS §3 — 원천이 낮은데 파생 행이 HEALTHY 면 정상 둔갑): 모든 봉이 HEALTHY
    일 때만 HEALTHY, 하나라도 아니면 DEGRADED(세션 파생 데이터셋의 두 값 — `volume_profiles` · `session_deltas`). 크레온 5분봉
    (``folded``)은 KRX 장전 · 장후 시간외 종가 체결을 첫 봉 · 마지막 봉에 접어 넣으므로(af SB-43c, 거래대금 대조) 그 두 봉이
    정규장 것이 아니다 — DEGRADED."""
    if folded:
        return "DEGRADED"
    seen = set(qualities or ())
    return "HEALTHY" if seen == {"HEALTHY"} else "DEGRADED"


def row_of(market: str, ticker: str, day: str, bar_source: str, source_id: str, source_revision: str,
           prof: dict[str, Any], now: int, quality: str) -> dict[str, Any]:  # fmt: skip
    return {
        "profile_id": "",  # set by the merge (market:ticker:session:r<revision>)
        "market": market,
        "instrument_id": ticker,
        "id_scheme": "TICKER",
        "session_date": day,
        "bar_source": bar_source,
        "price_scale": int(prof["price_scale"]),
        "bin_width": int(prof["bin_width"]),
        "first_bin": int(prof["first_bin"]),
        "volumes": [int(v) for v in prof["volumes"]],
        "total_volume": int(prof["total_volume"]),
        "session_bars": int(prof["session_bars"]),
        "first_bar_ns": int(prof["first_bar_ns"]),
        "last_bar_ns": int(prof["last_bar_ns"]),
        "source_id": source_id,
        "source_revision": source_revision,
        "available_at_ns": now,
        "ingested_at_ns": now,
        "quality": quality,
        "revision": 0,
        "supersedes": None,
    }


def rolled_up(cols: dict[str, Any], seconds: int = ROLLUP_S) -> dict[str, Any]:
    """분봉 열 → ``seconds`` 봉 열(봉 시작 = 그 칸의 시작, OHLC·거래량 합). 크레온 5분과 같은 굵기로 견주려고."""
    out: dict[str, Any] = {k: [] for k in ("ts_ns", "open", "high", "low", "close", "volume")}
    out["scale"] = cols["scale"]
    width = seconds * 1_000_000_000
    for i, ts in enumerate(cols["ts_ns"]):
        start = ts // width * width
        if out["ts_ns"] and out["ts_ns"][-1] == start:
            out["high"][-1] = max(out["high"][-1], cols["high"][i])
            out["low"][-1] = min(out["low"][-1], cols["low"][i])
            out["close"][-1] = cols["close"][i]
            out["volume"][-1] += cols["volume"][i]
            continue
        out["ts_ns"].append(start)
        for key in ("open", "high", "low", "close", "volume"):
            out[key].append(cols[key][i])
    return out


def auction_split(cols: dict[str, Any]) -> tuple[int, int, int]:
    """(첫 5분 거래량, 그 사이 거래량, 단일가 창 거래량) — 봉 시작 09:00~09:04 는 첫 5분(크레온 첫 봉), 15:20 이후는
    단일가 창(크레온 마지막 봉)."""
    tz = TZ["KR"]
    opening = middle = closing = 0
    for ts, volume in zip(cols["ts_ns"], cols["volume"], strict=True):
        start = datetime.fromtimestamp(ts / 1_000_000_000, tz)
        if (start.hour, start.minute) >= KR_AUCTION_FROM:
            closing += volume
        elif (start.hour, start.minute) < (KR_OPEN[0], KR_OPEN[1] + 5):
            opening += volume
        else:
            middle += volume
    return opening, middle, closing


def fail_cause(verdict: dict[str, Any], lake: dict[str, Any], archive: dict[str, Any]) -> str:
    """실패한 쌍의 원인 코드(모듈 문서 ``--compare``): 그 사이 거래량이 맞고 크레온의 첫 봉·마지막 봉만 크면 크레온이
    접어 넣은 KRX 시간외 종가 체결이다(장전 08:30~08:40 = 첫 봉, 장후 15:40~16:00 = 마지막 봉; af SB-43c)."""
    if verdict["total_diff"] <= TOTAL_TOL:
        return "SHAPE"
    lake_open, lake_mid, lake_close = auction_split(lake)
    arch_open, arch_mid, arch_close = auction_split(archive)
    if abs(lake_mid - arch_mid) > TOTAL_TOL * max(arch_mid, 1):
        return "TOTAL_MISMATCH"
    open_fold, close_fold = arch_open > lake_open, arch_close > lake_close
    if lake_open > arch_open or lake_close > arch_close or not (open_fold or close_fold):
        return "TOTAL_MISMATCH"
    if open_fold and close_fold:
        return "CREON_OFFHOURS_OPEN_CLOSE_FOLDED"
    return "CREON_OFFHOURS_CLOSE_FOLDED" if close_fold else "CREON_OFFHOURS_OPEN_FOLDED"


def compare_one(a: dict[str, Any], b: dict[str, Any]) -> dict[str, Any]:
    """두 원천 매물대의 합격 조건(모듈 문서)."""
    total = abs(a["total_volume"] - b["total_volume"]) / max(b["total_volume"], 1)
    same_grid = a["bin_width"] == b["bin_width"]
    poc = abs(a["poc_bin"] - b["poc_bin"]) if same_grid else None
    lo, hi = max(a["val_bin"], b["val_bin"]), min(a["vah_bin"], b["vah_bin"])
    union = max(a["vah_bin"], b["vah_bin"]) - min(a["val_bin"], b["val_bin"]) + 1
    overlap = (max(0, hi - lo + 1) / union) if same_grid else None
    ok = same_grid and total <= TOTAL_TOL and poc <= POC_TOL_BINS and overlap >= VA_OVERLAP_MIN
    return {"total_diff": round(total, 5), "same_grid": same_grid, "poc_diff_bins": poc,
            "va_overlap": None if overlap is None else round(overlap, 4), "ok": bool(ok)}  # fmt: skip


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    args = build_parser().parse_args(argv)
    market, lake_root, state_dir = args.market, Path(args.lake_root), Path(args.state_dir)
    only = {s.strip() for s in args.only.split(",") if s.strip()} if args.only else None
    if (args.source == "creon_kr_5m" or args.compare) and (market != "KR" or not args.creon_db):
        log("creon_kr_5m 과 --compare 는 KR 과 --creon-db 가 필요하다")
        return EXIT_USAGE
    if args.last_sessions is not None:
        if args.start or args.end or args.source != "lake_m1" or args.last_sessions < 1:
            log("--last-sessions N(≥1) 은 lake_m1 에서 --from/--to 없이 쓴다")
            return EXIT_USAGE
        held = lake_m1_days(lake_root, market, "0000-00-00", "9999-99-99")
        if not held:
            log(f"lake M1 {market} 에 커밋된 세션이 없다")
            return EXIT_USAGE
        args.start, args.end = held[-args.last_sessions :][0], held[-1]
    elif not (args.start and args.end):
        log("--from 과 --to, 또는 --last-sessions 가 필요하다")
        return EXIT_USAGE
    report: dict[str, Any] = {"market": market, "source": args.source, "from": args.start, "to": args.end,
                              "dry_run": bool(args.dry_run), "compare": bool(args.compare)}  # fmt: skip
    con = (
        sqlite3.connect(f"file:{Path(args.creon_db).as_posix()}?mode=ro", uri=True)
        if args.creon_db
        else None
    )

    if args.compare:
        days = lake_m1_days(lake_root, market, args.start, args.end)
        first, last = date.fromisoformat(days[0]), date.fromisoformat(days[-1])
        creon, _ = creon_sessions(con, first, last, only)
        results, fails, causes, granular = [], [], defaultdict(int), []
        for day in days:
            lake, _ = lake_m1_sessions(lake_root, market, day, only)
            for ticker in sorted(set(lake) & set(creon.get(day, {}))):
                lake5 = rolled_up(lake[ticker])
                fine = profile_of(market, "M1", lake[ticker])
                a = profile_of(market, "M5", lake5)
                b = profile_of(market, "M5", creon[day][ticker])
                if fine is None or a is None or b is None:
                    continue
                verdict = compare_one(a, b)
                results.append(verdict)
                granular.append(compare_one(fine, a)["ok"])
                if not verdict["ok"]:
                    cause = fail_cause(verdict, lake5, creon[day][ticker])
                    causes[cause] += 1
                    if len(fails) < 50:
                        fails.append({"day": day, "ticker": ticker, "cause": cause, **verdict})
        passed = sum(r["ok"] for r in results)

        def share(n: int, of: int) -> float | None:
            return round(n / of, 4) if of else None

        report["compare_result"] = {
            "basis": "lake M1 rolled to 5m vs creon 5m (same grain)",
            "pairs": len(results), "passed": passed, "share": share(passed, len(results)),
            "causes": dict(sorted(causes.items())), "first_fails": fails,
            "granularity_effect": {"basis": "lake M1 vs the same bars rolled to 5m (not a pass condition)",
                                   "pairs": len(granular), "passed": sum(granular),
                                   "share": share(sum(granular), len(granular))},
        }  # fmt: skip
        log(f"compare: {passed}/{len(results)} instrument-days pass {dict(causes)}")
        return finish(
            state_dir,
            market,
            report,
            EXIT_OK if results and passed == len(results) else EXIT_COMPARE,
        )

    # build rows per month partition
    now = now_ns()
    by_partition: dict[str, list[dict[str, Any]]] = defaultdict(list)
    sessions = 0
    if args.source == "lake_m1":
        days = lake_m1_days(lake_root, market, args.start, args.end)
        # Σ minutes ↔ the daily bar (lead 2026-10-19 ①, `session_daily_check`): a session short of its daily bar is DEGRADED.
        history = lake_m1_days(lake_root, market, "0000-01-01", days[-1]) if days else []
        check = daily_check_of(lake_root, market, days, history, now)
        for day in days:
            lake, lineage = lake_m1_sessions(lake_root, market, day, only)
            d1 = check.lineage(day) if lake else ""
            for ticker, cols in lake.items():
                prof = profile_of(market, "M1", cols)
                if prof is None:
                    continue
                verdict = check.verdict(day, ticker, int(prof["total_volume"]))
                quality = row_quality(cols.get("qualities")) if verdict.healthy else "DEGRADED"
                part = stockcore.canonical_partition(DATASET, day, market=market)
                by_partition[part].append(
                    row_of(market, ticker, day, "M1", "lake_m1", f"{lineage} + {d1}", prof, now, quality)
                )
                sessions += 1
        report["daily_check"] = check.report()
    else:
        first, last = date.fromisoformat(args.start), date.fromisoformat(args.end)
        month = date(first.year, first.month, 1)
        while month <= last:
            nxt = (month.replace(day=28) + timedelta(days=4)).replace(day=1)
            a, b = max(first, month), min(last, nxt - timedelta(days=1))
            for ticker, source, days in creon_symbol_days(con, a, b, only):
                for day, cols in days.items():
                    prof = profile_of(market, "M5", cols)
                    if prof is None:
                        continue
                    part = stockcore.canonical_partition(DATASET, day, market=market)
                    by_partition[part].append(row_of(market, ticker, day, "M5", "creon_kr_5m", source, prof, now,
                                                     row_quality(None, folded=True)))  # fmt: skip
                    sessions += 1
            report["daily_check"] = unchecked_report(sessions)
            code = commit_all(lake_root, state_dir, market, by_partition, args, now_ns, report)
            by_partition.clear()
            if code != EXIT_OK:
                return finish(state_dir, market, report, code)
            month = nxt
        report["sessions"] = sessions
        return finish(state_dir, market, report, EXIT_OK)
    report["sessions"] = sessions
    code = commit_all(lake_root, state_dir, market, by_partition, args, now_ns, report)
    return finish(state_dir, market, report, code)


def commit_all(lake_root: Path, state_dir: Path, market: str, by_partition: dict[str, list[dict[str, Any]]],
               args: Any, now_ns: Callable[[], int], report: dict[str, Any]) -> int:  # fmt: skip
    commits = report.setdefault("partitions", [])
    try:
        with ingest_daily._run_lock(
            state_dir / f"session_profiles.{market}.lock", lambda: now_ns() / 1e9
        ):
            for part, rows in sorted(by_partition.items()):
                try:
                    outcome = commit_partition(lake_root, DATASET, part, rows, writer_id=WRITER_ID,
                                               dry_run=bool(args.dry_run), gc_args=args, now_ns=now_ns,
                                               label="session_profiles")  # fmt: skip
                except (RuntimeError, ValueError, OSError) as exc:
                    commits.append({"partition": part, "rows": len(rows), "error": str(exc)})
                    log(f"{part}: 거부 — {exc}")
                    return EXIT_LAKE
                commits.append({"partition": part, "rows": len(rows), "added": len(outcome.added),
                                "generation": outcome.generation, "notes": outcome.notes})  # fmt: skip
                log(
                    f"{part}: rows {len(rows)} added {len(outcome.added)} generation {outcome.generation} {outcome.notes}"
                )
    except RuntimeError as exc:  # 잠금
        log(str(exc))
        return EXIT_USAGE
    return EXIT_OK


def finish(state_dir: Path, market: str, report: dict[str, Any], code: int) -> int:
    report["exit"] = code
    folder = state_dir / "logs" / "session_profiles"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now().strftime("%Y%m%dT%H%M%S")
    path = folder / f"{market}-{stamp}{'-dry' if report.get('dry_run') else ''}.json"
    path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"report {path} exit={code}")
    return code


if __name__ == "__main__":
    sys.exit(main())
