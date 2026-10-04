#!/usr/bin/env python3
"""미장 유니버스 v2 생성 — US 명부(`us_universe_master.v1`)를 lake D1 으로 걸러 `stockbot_universe.v1` 파일을 쓴다.

    .venv/Scripts/python.exe scripts/ops/build_us_universe.py --out-dir <임시 경로> \\
        (--floor <USD> [--floor <USD> ...] | --measure [--candidates 1e6,2e6,...]) \\
        [--as-of YYYY-MM-DD] [--known-at <RFC3339>] [--master FILE] [--lake-root DIR] [--benchmarks FILE]

왜: 러너의 US 유니버스는 지금 레거시 차트 시리즈 135 종목(`python/stockbot_io/universe/
us_legacy_chart_series.v1.json`, 선별이 아니라 물려받은 집합)이다. 명부 전 종목의 D1 이 lake 에 들어온 뒤
(`scripts/ops/backfill_us_daily.py`), 같은 명부를 측정 가능한 규칙으로 거른 판본을 만든다.

거르는 순서(종목마다 첫 번째로 걸린 사유 하나 — 사유별 건수의 합 = 명부 종목 수):

1. ``venue_unmapped`` — 상장소의 KIS 거래소 코드가 없다(ARCA·BATS 등). 배포(`stock-host` deploy.rs)는
   ``kis_excd`` ∉ NAS·NYS·AMS 를 거부한다. 표와 사유 문구는 일봉 백필의 :func:`backfill_us_daily.load_roster`
   그대로다(추측 금지).
2. ``non_common`` — 비일반주식. **명부에는 종목 유형 필드가 없다**: 생산자(`nasdaq_universe.
   refresh_us_universe_master`)가 이미 ETF=Y · Test Issue · 점/``$`` 접미(우선주·워런트·유닛·권리) ·
   설명부(Warrant/Right/Unit/Notes due/Closed End Fund)를 잘라낸 보통주 후보만 싣고, 그 판정 판본이
   ``filter_revision`` 이다. 여기서는 같은 함수(``_classify_symbol`` · ``_is_non_common_security_name``)를 다시
   적용해 옛 판본 명부의 잔여만 잡는다. ADR · 접미 없는 우선주 · 우선주 예탁증서(…P/…M Depositary
   Shares) · 설명부가 없는 NYSE 폐쇄형 펀드는 기존 코드에 판정 규칙이 없으므로 새로 만들지 않는다 —
   산출 파일의 ``observations`` 에 이름 패턴 건수로만 보인다(실측 2026-10-02 · 하한 10M: 통과 멤버에
   GOOGM·MCHPP·SATA·STRC 같은 우선주와 JPC·NUV 같은 폐쇄형 펀드가 남는다).
3. ``benchmark`` — 기준지수(`benchmarks.v1.json`, US = SPY)는 맥락이지 멤버가 아니다(deploy 거부).
4. ``no_d1`` — as-of 이하에 lake US D1 행이 하나도 없다.
5. ``insufficient_bars`` — as-of 이하 봉이 20 개 미만(신규 상장 등).
6. ``missing_bars`` — 봉은 20 개 이상인데 as-of 로 끝나는 최근 20 XNYS 세션 중 봉이 없는 세션이 있다
   (as-of 봉 없음 = 거래정지·상장폐지·수집 결손 포함). 창을 종목의 최근 20봉이 아니라 **세션**으로 잡는
   이유: 빈 날을 건너뛴 20봉 평균은 거래대금을 부풀린다.
7. ``invalid_values`` — 창 안의 봉이 OHLCV 계약(`daily_bar_issue_values`: NaN/Inf · 0 이하 가격 · 음수
   거래량 · 고저 모순)을 어긴다. 0 이나 통과로 바꾸지 않는다.
8. ``price_below_1`` — as-of 종가 < $1.
9. ``adv_below_floor`` — 20 세션 평균 거래대금(종가×거래량) < 하한.

하한은 **기본값이 없다**(정본 STRATEGY §2 의 1,000만 USD 는 대표님 결정 대기): ``--floor`` 로 준 값마다
파일 하나, ``--measure`` 는 후보 하한별 통과 종목 수 표만 낸다(파일은 측정표 JSON 하나).

시점: as-of(기본 = lake 의 최신 완료 거래일 — XNYS 마감이 지났고 coverage 표지가 있고 행 수가 최근 최대의
절반 이상인 세션) **이하** 봉만 읽는다. ``--known-at`` 은 읽는 시각이다(그 뒤에 들어온 행·정정은 안 읽는다,
기본 = 지금). 지난 as-of 를 지금 시각으로 읽으면 그 뒤의 백필·정정이 섞인다 — 파일에 두 값이 다 각인된다.

거래대금 기준: lake 행 그대로(``bars_daily_panel`` — 각 봉의 그 시각 최고 revision). 원천이 섞여 있다
(KIS 원가 ``kis_overseas_dailyprice`` · 이관분 수정주가 ``kis_us_daily_history`` · ``yfinance_adjusted_history``).
분할 조정 가격×조정 거래량 = 원가 거래대금이고, 배당 조정분만 약간 작게 나온다 — 창 안 봉의 원천 구성을
메타데이터에 남긴다.

쓰기 = ``--out-dir`` 아래뿐(운영 ``data/`` 를 기본값으로 두지 않는다). 네트워크 0 · 자격 0 · lake 쓰기 0.
종료코드: 0 = 완료 · 1 = 사용법 · 입력 형식 · lake 결손(창 안 세션이 lake 단면이 아님).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import re
import sys
import time
from collections import Counter
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
_REPO = _OPS.parents[1]
for _path in (str(_OPS), str(_REPO / "python"), str(_REPO)):
    if _path not in sys.path:
        sys.path.insert(0, _path)

import backfill_us_daily  # noqa: E402  (같은 폴더 — 명부 판독·KIS 거래소 표)
from stockbot_io.fsio import atomic_write_json  # noqa: E402
from stockbot_io.normalize.sessions import exchange_sessions  # noqa: E402
from stockbot_io.universe import (  # noqa: E402
    DEFAULT_BENCHMARKS,
    SCHEMA,
    load_benchmarks,
    load_universe,
)

from stockbot.markets.us.sources.nasdaq_universe import (  # noqa: E402
    _classify_symbol,
    _is_non_common_security_name,
)
from stockbot.shared.contracts.daily_bar import daily_bar_issue_values  # noqa: E402

MARKET = "US"
TZ = ZoneInfo("America/New_York")
UNIVERSE_ID = "US_SCREENED_COMMON"
VERSION = "2.0.0"
MEASURE_SCHEMA = "us_universe_floor_measure.v1"
#: 거래대금 창 · 최소 봉 수(세션).
ADV_SESSIONS = 20
MIN_CLOSE_USD = 1.0
#: 측정 모드의 후보 하한(USD) — 측정용 목록이지 하한 기본값이 아니다.
DEFAULT_CANDIDATES = (1e6, 2e6, 5e6, 10e6, 20e6, 50e6)
#: lake 단면 세션 = coverage 표지 ∧ 행 수 ≥ 이 비율 × 탐색 구간 최대 행 수(`kr_lake_daily.MIN_ROW_COVERAGE` 와 같은 값).
MIN_ROW_COVERAGE = 0.5
#: 기본 as-of 를 찾을 때 거슬러 보는 달력 일수.
PROBE_DAYS = 45

REASONS: tuple[tuple[str, str], ...] = (
    ("venue_unmapped", "KIS 거래소 코드 없음(ARCA·BATS 등 — deploy 거부)"),
    ("non_common", "비일반주식(명부 생산자 분류 재적용)"),
    ("benchmark", "기준지수(멤버 금지)"),
    ("no_d1", "D1 없음(as-of 이하 행 0)"),
    ("insufficient_bars", f"봉 부족(as-of 이하 < {ADV_SESSIONS}봉)"),
    ("missing_bars", f"결측: 최근 {ADV_SESSIONS} 세션 중 봉 없는 세션(as-of 봉 없음 포함)"),
    ("invalid_values", "결측: 창 안 봉의 NaN/Inf·비정상 값"),
    ("price_below_1", f"as-of 종가 < ${MIN_CLOSE_USD:g}"),
    ("adv_below_floor", f"{ADV_SESSIONS} 세션 평균 거래대금 < 하한"),
)
REASON_CODES = tuple(code for code, _ in REASONS)
_ADR_RE = re.compile(r"depositary|\bADS\b|\bADR\b", re.IGNORECASE)
_PREFERRED_RE = re.compile(r"preferred|\bpfd\b", re.IGNORECASE)
_FUND_RE = re.compile(r"\bfund\b", re.IGNORECASE)


# ── 입력 ────────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class RosterRow:
    """명부 한 종목. ``kis_excd`` 가 None 이면 ``venue_reason`` 이 그 이유."""

    symbol: str
    name: str
    listing_exchange: str
    kis_excd: str | None
    venue_reason: str | None


def read_roster(path: Path) -> tuple[list[RosterRow], dict[str, Any]]:
    """명부 → 행(심볼 순) · 명부 출처. 거래소 판정은 ``backfill_us_daily.load_roster`` 그대로다."""
    roster = backfill_us_daily.load_roster(path)
    excd = dict(roster.members)
    unsupported = dict(roster.unsupported)
    doc = json.loads(path.read_text(encoding="utf-8"))
    rows: dict[str, RosterRow] = {}
    for item in doc["symbols"]:
        if not isinstance(item, dict):
            continue
        symbol = str(item.get("symbol") or "").strip().upper()
        if not symbol or symbol in rows:
            continue
        rows[symbol] = RosterRow(
            symbol=symbol,
            name=str(item.get("name") or "").strip(),
            listing_exchange=str(item.get("exchange") or "").strip().upper(),
            kis_excd=excd.get(symbol),
            venue_reason=unsupported.get(symbol),
        )
    source = {
        "path": str(path),
        "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        "schema_version": doc.get("schema_version"),
        "source": doc.get("source"),
        "source_date": doc.get("source_date"),
        "fetched_at_utc": doc.get("fetched_at_utc"),
        "filter_revision": doc.get("filter_revision"),
        "symbols": len(rows),
    }
    return [rows[s] for s in sorted(rows)], source


# ── 판정(순수 함수) ───────────────────────────────────────────────────────────


@dataclass(frozen=True)
class Verdict:
    """한 종목의 판정. ``reason`` None = 하한 전 모든 조건 통과."""

    row: RosterRow
    reason: str | None
    detail: str = ""
    close: float | None = None
    adv_usd: float | None = None
    sources: tuple[str, ...] = ()


def classify(
    rows: Sequence[RosterRow],
    bars: Mapping[str, Mapping[str, Sequence[Any]]],
    window: Sequence[str],
    *,
    earlier_bars: Mapping[str, int],
    excluded_ids: Iterable[str] = (),
) -> list[Verdict]:
    """명부 행마다 첫 번째로 걸린 사유를 낸다(하한은 :func:`apply_floor`).

    ``bars`` = ``stockcore.bars_daily_panel`` 의 ``bars``(창 구간), ``window`` = as-of 로 끝나는 최근
    :data:`ADV_SESSIONS` XNYS 세션(``YYYYMMDD`` 오름차순, 마지막 = as-of), ``earlier_bars`` = 창 첫날
    이전의 봉 수(창이 비거나 덜 찬 종목만 필요 — 없으면 0). as-of 뒤 날짜의 봉은 판정 전에 버린다.
    """
    if len(window) != ADV_SESSIONS or list(window) != sorted(set(window)):
        raise ValueError(f"window 는 서로 다른 {ADV_SESSIONS} 세션의 오름차순이어야 한다")
    as_of = window[-1]
    in_window = set(window)
    excluded = set(excluded_ids)
    out: list[Verdict] = []
    for row in rows:
        if row.kis_excd is None:
            out.append(Verdict(row, "venue_unmapped", row.venue_reason or row.listing_exchange))
            continue
        if _classify_symbol(row.symbol) is None or _is_non_common_security_name(row.name):
            out.append(Verdict(row, "non_common", row.name))
            continue
        if row.symbol in excluded:
            out.append(Verdict(row, "benchmark"))
            continue
        lane = bars.get(row.symbol)
        by_day: dict[str, tuple[Any, Any, Any, Any, Any, str]] = {}
        if lane is not None:
            for day, o, h, low, c, v, src in zip(
                lane["days"], lane["open"], lane["high"], lane["low"], lane["close"],
                lane["volume"], lane.get("source") or [""] * len(lane["days"]), strict=True,
            ):
                if day > as_of:
                    continue  # as-of 뒤 봉 = 미래 정보
                if day in in_window:
                    by_day[day] = (o, h, low, c, v, src)
        earlier = int(earlier_bars.get(row.symbol, 0))
        total = earlier + len(by_day)
        if total == 0:
            out.append(Verdict(row, "no_d1"))
            continue
        if total < ADV_SESSIONS:
            out.append(Verdict(row, "insufficient_bars", f"{total}봉"))
            continue
        missing = [day for day in window if day not in by_day]
        if missing:
            stale = " · as-of 봉 없음" if as_of in missing else ""
            out.append(Verdict(row, "missing_bars", f"{len(missing)}세션 결측{stale}"))
            continue
        issues = [
            f"{day}:{issue}"
            for day in window
            if (issue := daily_bar_issue_values(*by_day[day][:5])) is not None
        ]
        if issues:
            out.append(Verdict(row, "invalid_values", ", ".join(issues[:3])))
            continue
        close = float(by_day[as_of][3])
        sources = tuple(sorted({by_day[day][5] for day in window}))
        adv = math.fsum(float(by_day[day][3]) * float(by_day[day][4]) for day in window) / ADV_SESSIONS
        if close < MIN_CLOSE_USD:
            out.append(Verdict(row, "price_below_1", f"{close:.4f}", close, adv, sources))
            continue
        out.append(Verdict(row, None, "", close, adv, sources))
    return out


def apply_floor(verdicts: Sequence[Verdict], floor_usd: float) -> tuple[list[Verdict], Counter[str]]:
    """하한 적용 → (멤버, 사유별 건수 — 9 사유 전부, 0 포함)."""
    if not (math.isfinite(floor_usd) and floor_usd > 0):
        raise ValueError(f"하한은 양의 유한수다({floor_usd!r})")
    counts: Counter[str] = Counter(dict.fromkeys(REASON_CODES, 0))
    members: list[Verdict] = []
    for verdict in verdicts:
        if verdict.reason is not None:
            counts[verdict.reason] += 1
        elif verdict.adv_usd is None or verdict.adv_usd < floor_usd:
            counts["adv_below_floor"] += 1
        else:
            members.append(verdict)
    return members, counts


def floor_label(floor_usd: float) -> str:
    """파일 이름용(1e7 → ``10M``, 2.5e6 → ``2.5M``)."""
    millions = floor_usd / 1e6
    return f"{millions:g}M"


# ── lake 읽기 ────────────────────────────────────────────────────────────────


def _iso(yyyymmdd: str) -> str:
    return f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:8]}"


def _ymd(day: date) -> str:
    return day.strftime("%Y%m%d")


def cross_sections(panel: Mapping[str, Any]) -> list[str]:
    """coverage 표지가 있고 행 수가 구간 최대의 :data:`MIN_ROW_COVERAGE` 이상인 세션(오름차순)."""
    rows: Mapping[str, int] = panel["session_rows"]
    covered = set(panel["covered"])
    reference = max(rows.values(), default=0)
    floor = math.ceil(MIN_ROW_COVERAGE * reference) if reference else 1
    return sorted(day for day, count in rows.items() if day in covered and count >= floor)


def closed_sessions(start: date, end: date, now_ns: int) -> list[str]:
    """XNYS 세션 중 마감이 ``now_ns`` 이전인 것(``YYYYMMDD`` 오름차순)."""
    return [_ymd(day) for day, close_ns in exchange_sessions(MARKET, start, end) if close_ns <= now_ns]


def earliest_partition(lake_root: Path) -> date:
    """lake US D1 의 첫 월 파티션 1일."""
    base = lake_root / "bars" / f"market={MARKET}" / "tf=D1"
    periods = sorted(p.name.removeprefix("period=") for p in base.glob("period=*") if p.is_dir())
    if not periods:
        raise ValueError(f"{base}: 월 파티션이 없다")
    return date.fromisoformat(f"{periods[0]}-01")


@dataclass(frozen=True)
class LakeRead:
    as_of: str
    window: list[str]
    bars: dict[str, Any]
    earlier_bars: dict[str, int]
    generations: list[tuple[str, int]]
    unknown_yet: int
    history_from: str


def read_lake(
    lake_root: Path,
    symbols: Sequence[str],
    *,
    as_of: str | None,
    known_at_ns: int,
) -> LakeRead:
    """as-of 를 정하고(기본 = 최신 완료 단면 세션) 창 + 창 이전 봉 수를 읽는다."""
    import stockcore  # PyO3 lake 판독기 — 없으면 판정 불가(빈 결과가 아니다)

    root = str(lake_root)
    today = datetime.fromtimestamp(known_at_ns / 1e9, TZ).date()
    if as_of is None:
        probe = stockcore.bars_daily_panel(
            root, MARKET, (today - timedelta(days=PROBE_DAYS)).isoformat(), today.isoformat(),
            symbols=[], known_at_ns=known_at_ns,
        )
        closed = set(closed_sessions(today - timedelta(days=PROBE_DAYS), today, known_at_ns))
        candidates = [day for day in cross_sections(probe) if day in closed]
        if not candidates:
            raise ValueError(f"최근 {PROBE_DAYS}일에 lake US D1 완료 단면 세션이 없다")
        as_of = candidates[-1]
    as_of_day = date.fromisoformat(_iso(as_of))
    sessions = closed_sessions(as_of_day - timedelta(days=ADV_SESSIONS * 2 + 30), as_of_day, known_at_ns)
    if not sessions or sessions[-1] != as_of:
        raise ValueError(f"as-of {as_of} 는 known-at 기준 마감된 XNYS 세션이 아니다")
    window = sessions[-ADV_SESSIONS:]
    if len(window) != ADV_SESSIONS:
        raise ValueError(f"달력이 {ADV_SESSIONS} 세션을 덮지 못한다")
    panel = stockcore.bars_daily_panel(
        root, MARKET, _iso(window[0]), _iso(as_of), symbols=list(symbols), known_at_ns=known_at_ns
    )
    # 창 첫날의 행 수 기준점이 같은 판독 안에서 정해지도록, 단면은 창 구간 최대 행 수로 잰다.
    sections = set(cross_sections(panel))
    holes = [day for day in window if day not in sections]
    if holes:
        raise ValueError(
            f"창 세션 {', '.join(holes)} 이 lake 단면이 아니다(coverage 표지 없음 또는 행 수 부족) — "
            "결손 lake 로 거래대금을 재지 않는다"
        )
    bars: dict[str, Any] = panel["bars"]
    generations = [tuple(g) for g in panel["generations"]]
    unknown = int(panel["unknown_yet"])
    short = [s for s in symbols if len(bars.get(s, {}).get("days", ())) < ADV_SESSIONS]
    history_from = earliest_partition(lake_root)
    earlier: dict[str, int] = {}
    before = date.fromisoformat(_iso(window[0])) - timedelta(days=1)
    if short and history_from <= before:
        history = stockcore.bars_daily_panel(
            root, MARKET, history_from.isoformat(), before.isoformat(),
            symbols=short, known_at_ns=known_at_ns,
        )
        earlier = {s: len(lane["days"]) for s, lane in history["bars"].items()}
        generations += [tuple(g) for g in history["generations"]]
        unknown += int(history["unknown_yet"])
    return LakeRead(
        as_of=as_of,
        window=window,
        bars=bars,
        earlier_bars=earlier,
        generations=sorted(set(generations)),
        unknown_yet=unknown,
        history_from=history_from.isoformat(),
    )


# ── 산출 ────────────────────────────────────────────────────────────────────


def _sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def provenance(
    *, master: Mapping[str, Any], lake_root: Path, read: LakeRead, known_at_ns: int,
    benchmarks_path: Path,
) -> dict[str, Any]:
    import exchange_calendars

    generations = [[partition, generation] for partition, generation in read.generations]
    return {
        "master": dict(master),
        "lake": {
            "root": str(lake_root),
            "dataset": f"bars/market={MARKET}/tf=D1",
            "reader": "stockcore.bars_daily_panel",
            "generations_sha256": _sha256_text(json.dumps(generations, separators=(",", ":"))),
            "generations": generations,
            "history_from": read.history_from,
            "rows_unknown_at_known_at": read.unknown_yet,
        },
        "benchmarks": {
            "path": str(benchmarks_path),
            "sha256": hashlib.sha256(benchmarks_path.read_bytes()).hexdigest(),
        },
        "calendar": f"XNYS exchange_calendars {exchange_calendars.__version__}",
        "generator": {
            "script": "scripts/ops/build_us_universe.py",
            "sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        },
        "known_at_utc": datetime.fromtimestamp(known_at_ns / 1e9, UTC).isoformat(),
        "known_at_ns": known_at_ns,
    }


def observations(members: Sequence[Verdict]) -> dict[str, Any]:
    """판정하지 않은 유형의 설명부 패턴 건수(필터 아님)."""
    sources = Counter(src for m in members for src in m.sources)
    return {
        "note": (
            "counted, not filtered: no existing classifier decides ADRs, suffix-less preferred or "
            "depositary shares of preferred, or closed-end funds whose name lacks the Nasdaq "
            "'Closed End Fund' descriptor"
        ),
        "name_matches_depositary_or_ads": sum(1 for m in members if _ADR_RE.search(m.row.name)),
        "name_matches_preferred": sum(1 for m in members if _PREFERRED_RE.search(m.row.name)),
        "name_matches_fund": sum(1 for m in members if _FUND_RE.search(m.row.name)),
        "window_bar_sources_by_member": dict(sorted(sources.items())),
        "members_with_mixed_window_sources": sum(1 for m in members if len(m.sources) > 1),
    }


def universe_document(
    members: Sequence[Verdict], counts: Mapping[str, int], *, floor_usd: float, read: LakeRead,
    prov: Mapping[str, Any], roster_total: int,
) -> dict[str, Any]:
    labels = dict(REASONS)
    return {
        "schema": SCHEMA,
        "universe_id": UNIVERSE_ID,
        "version": VERSION,
        "market": MARKET,
        "id_scheme": "raw",
        "as_of": _iso(read.as_of),
        "construction_rule": (
            f"us_universe_master common-stock candidates with a KIS exchange code (NAS/NYS/AMS), the "
            f"producer's non-common cuts re-applied, the benchmark excluded; a lake US D1 bar on each of "
            f"the {ADV_SESSIONS} XNYS sessions ending at as_of {_iso(read.as_of)} (rows known at "
            f"known_at, nothing after as_of), every bar inside the OHLCV contract, as_of close >= "
            f"${MIN_CLOSE_USD:g}, mean(close x volume) over those {ADV_SESSIONS} sessions >= "
            f"{floor_usd:,.0f} USD. The floor is a candidate, not an owner decision."
        ),
        "filters": {
            "adv_floor_usd": floor_usd,
            "adv_window_sessions": ADV_SESSIONS,
            "adv_definition": "mean over the window sessions of close * volume, lake row values",
            "min_close_usd": MIN_CLOSE_USD,
            "window_sessions": [_iso(d) for d in read.window],
        },
        "kis_excd_map": dict(backfill_us_daily.KIS_EXCD_BY_LISTING),
        "inputs": dict(prov),
        "counts": {
            "roster": roster_total,
            "members": len(members),
            "excluded": {code: int(counts.get(code, 0)) for code in REASON_CODES},
            "reason_labels": labels,
        },
        "observations": observations(members),
        "members": [
            {
                "instrument_id": m.row.symbol,
                "symbol": m.row.symbol,
                "kis_excd": m.row.kis_excd,
                "listing_exchange": m.row.listing_exchange,
                "name": m.row.name,
                "close_as_of": m.close,
                "adv20_usd": round(m.adv_usd or 0.0, 2),
            }
            for m in sorted(members, key=lambda v: v.row.symbol)
        ],
    }


def measure_table(verdicts: Sequence[Verdict], candidates: Sequence[float]) -> list[dict[str, Any]]:
    """후보 하한별 통과 종목 수 · 미달 수."""
    out = []
    for floor in candidates:
        members, counts = apply_floor(verdicts, floor)
        out.append({
            "floor_usd": floor,
            "label": floor_label(floor),
            "members": len(members),
            "adv_below_floor": counts["adv_below_floor"],
        })
    return out


def _quantiles(values: Sequence[float]) -> dict[str, float]:
    if not values:
        return {}
    ordered = sorted(values)
    pick = lambda q: ordered[min(len(ordered) - 1, int(q * (len(ordered) - 1) + 0.5))]  # noqa: E731
    return {f"p{int(q * 100)}": round(pick(q), 2) for q in (0.1, 0.25, 0.5, 0.75, 0.9)}


def _parse_known_at(raw: str | None) -> int:
    if raw is None:
        return time.time_ns()
    stamp = datetime.fromisoformat(raw)
    if stamp.tzinfo is None:
        raise ValueError("--known-at 은 시간대가 있는 RFC3339 여야 한다")
    return int(stamp.timestamp() * 1_000_000_000)


def _parse_amount(raw: str) -> float:
    value = float(raw)
    if not (math.isfinite(value) and value > 0):
        raise argparse.ArgumentTypeError(f"양의 유한수가 아니다: {raw}")
    return value


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/build_us_universe.py",
        description="US 명부를 lake D1 으로 걸러 stockbot_universe.v1 파일(하한별)·측정표를 쓴다",
    )
    parser.add_argument("--out-dir", required=True, help="산출 자리(운영 data/ 아님)")
    parser.add_argument(
        "--floor", action="append", type=_parse_amount, default=[],
        help="20 세션 평균 거래대금 하한(USD). 여러 번 = 하한마다 파일 하나. 기본값 없음",
    )
    parser.add_argument("--measure", action="store_true", help="후보 하한별 통과 종목 수 표")
    parser.add_argument(
        "--candidates", default=",".join(f"{c:g}" for c in DEFAULT_CANDIDATES),
        help="측정 후보 하한(USD, 쉼표)",
    )
    parser.add_argument("--as-of", default=None, help="마지막 세션 YYYY-MM-DD(기본 = lake 최신 완료 단면)")
    parser.add_argument("--known-at", default=None, help="읽는 시각 RFC3339(기본 = 지금)")
    parser.add_argument(
        "--master", default=str(_REPO / "data" / "state" / "us_universe_master.json"),
        help="US 명부(us_universe_master.v1, 읽기만)",
    )
    parser.add_argument(
        "--lake-root", default=str(_REPO / "data" / "lake" / "canonical"), help="canonical lake(읽기만)"
    )
    parser.add_argument("--benchmarks", default=str(DEFAULT_BENCHMARKS), help="benchmarks.v1.json")
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if not args.floor and not args.measure:
        print("--floor 또는 --measure 가 필요하다(하한 기본값 없음)", file=sys.stderr)
        return 1
    try:
        candidates = [_parse_amount(x) for x in args.candidates.split(",") if x.strip()]
        known_at_ns = _parse_known_at(args.known_at)
        as_of = date.fromisoformat(args.as_of).strftime("%Y%m%d") if args.as_of else None
        master_path, lake_root = Path(args.master), Path(args.lake_root)
        benchmarks_path = Path(args.benchmarks)
        rows, master = read_roster(master_path)
        benchmark_ids = {b.instrument_id for b in load_benchmarks(benchmarks_path).values() if b.market == MARKET}
        read = read_lake(lake_root, [r.symbol for r in rows], as_of=as_of, known_at_ns=known_at_ns)
    except (ValueError, OSError, argparse.ArgumentTypeError) as exc:
        print(f"입력 오류: {exc}", file=sys.stderr)
        return 1

    verdicts = classify(rows, read.bars, read.window, earlier_bars=read.earlier_bars, excluded_ids=benchmark_ids)
    prov = provenance(
        master=master, lake_root=lake_root, read=read, known_at_ns=known_at_ns, benchmarks_path=benchmarks_path
    )
    out_dir = Path(args.out_dir)
    pre_floor = [v for v in verdicts if v.reason is None]
    base_counts = Counter(v.reason for v in verdicts if v.reason is not None)
    labels = dict(REASONS)
    print(
        f"# as-of {_iso(read.as_of)} · 창 {_iso(read.window[0])}..{_iso(read.as_of)} · known-at "
        f"{prov['known_at_utc']} · 명부 {len(rows)} (source_date {master['source_date']}, "
        f"{master['filter_revision']})"
    )
    print("## 하한 전 제외 사유")
    for code in REASON_CODES[:-1]:
        print(f"  {code:18} {base_counts.get(code, 0):6d}  {labels[code]}")
    print(f"  {'하한 전 통과':18} {len(pre_floor):6d}")

    if args.measure:
        table = measure_table(verdicts, candidates)
        print("## 후보 하한별 통과 종목 수(하한 전 통과 코호트 기준)")
        print(f"  {'하한':>8} {'통과':>6} {'미달':>6}")
        for line in table:
            print(f"  {line['label']:>8} {line['members']:6d} {line['adv_below_floor']:6d}")
        measure_doc = {
            "schema": MEASURE_SCHEMA,
            "as_of": _iso(read.as_of),
            "pre_floor_excluded": {code: int(base_counts.get(code, 0)) for code in REASON_CODES[:-1]},
            "pre_floor_cohort": len(pre_floor),
            "adv20_usd_quantiles_of_cohort": _quantiles([v.adv_usd for v in pre_floor if v.adv_usd is not None]),
            "table": table,
            "inputs": prov,
        }
        path = out_dir / f"us_universe_floor_measure.asof{read.as_of}.json"
        atomic_write_json(path, measure_doc)
        print(f"측정표 → {path}")

    for floor in args.floor:
        members, counts = apply_floor(verdicts, floor)
        if not members:
            print(f"하한 {floor_label(floor)}: 멤버 0 — 파일을 쓰지 않는다", file=sys.stderr)
            return 1
        doc = universe_document(
            members, counts, floor_usd=floor, read=read, prov=prov, roster_total=len(rows)
        )
        path = out_dir / f"us_screened_common.v2.asof{read.as_of}.adv{floor_label(floor)}.json"
        atomic_write_json(path, doc)
        loaded = load_universe(path)  # 수집 job 이 읽는 판독기로 되읽어 형식을 확인한다
        print(
            f"하한 {floor_label(floor)}: 멤버 {len(loaded.members)} · 미달 {counts['adv_below_floor']} → "
            f"{path} ({loaded.ref})"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
