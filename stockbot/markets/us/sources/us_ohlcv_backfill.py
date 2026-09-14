"""W6-f — US 전유니버스 일봉 **다년 백필**(원장 심화): 계획 → 수집(spool) → 병합(write-through).

## 왜 필요한가 (실측 근거)

``data/us/state/us_market_ohlcv_history/`` 원장은 2026-09-06 현재 **511 파일**(2024-08-22 ~
2026-09-04)이고, 그중 **501 파일이 단일 백필**(``fetched_at`` = ``2026-08-24T08:03:09Z``)이다.
즉 US 는 15 개월치 한 덩어리이며 그 이전 이력이 아예 없다. 이 깊이로는

  * US 종목 방향 등급(KR ``trade.learn.measurement.stock_direction_grade`` 의 자매)이 요구하는
    **월 관측 24개** 계약(``min_observations=24``)을 채울 수 없고,
  * breadth 250 관측 계약도 창이 모자라며,
  * KR/US 교차 국면 측정은 같은 기간을 잡지 못한다.

그래서 이 모듈은 **같은 원장 파일 계약**(:class:`UsMarketOhlcvStore`)에 과거 날짜를 채운다.
새 스키마·새 저장소를 만들지 않는다 — 쓰기는 전부 그 store 의 ``write_through`` 한 지점을 지난다
(커버리지 floor·불변성·PIT·atomic 이 전부 그 계약에 이미 있다).

## 3 단 분리 (그리고 왜 spool 이 있는가)

``plan`` → ``fetch`` → ``merge``.

yfinance 의 다중 티커 ``download`` 는 **티커 1개당 HTTP 1회**다(1.5.2
``yfinance/multi.py::_download_one`` → ``Ticker.history`` — 배치는 스레드 묶음일 뿐 요청을
합치지 않는다). 따라서 네트워크 비용은 *기간*이 아니라 *심볼 수*에 비례한다: 10년을 한 번에
받는 것이 1년씩 10번 받는 것보다 **10배 싸다**. 그래서 fetch 는 심볼축으로 한 번만 돈다.

그런데 전 유니버스(~6.2k) × 10년 = **~1,500만 봉**이라 파이썬 객체로 메모리에 다 들고 있을 수
없고(수 GB), 원장 파일은 **날짜축**이라 한 날짜를 쓰려면 그 날짜의 전 심볼이 모여야 한다.
그래서 fetch 는 받은 즉시 **월 샤드**(``<spool>/<YYYYMM>/batch_NNNN.json``)로 흩뿌리고, merge 는
한 달씩만 모아 세운다. 부수 효과가 곧 두 번째 목적이다: 배치 단위 **재시작 복구**(진행 스탬프
``_progress.json``) — 6천 심볼 수집이 90% 에서 끊겨도 다시 받지 않는다.

## 조정기준 봉합(seam) — 이 모듈의 핵심 안전장치

원장 파일은 각자 ``price_basis``(=``adjusted``)와 ``fetched_at`` 을 각인한다. 그런데
``auto_adjust=True`` 는 **fetch 시점 기준**이라, 2026-08-24 에 받은 기존 파일과 오늘 받는 새
파일 사이에 분할·배당이 끼면 같은 심볼의 series 가 그 경계에서 계단처럼 튄다.
:meth:`UsMarketOhlcvStore.history_fetch_with_integrity` 는 ``price_basis`` **문자열**만 비교하므로
(두 파일 다 ``adjusted``) 이 봉합면을 **탐지하지 못한다** — 즉 원장만 믿으면 조용히 오염된다.

이 백필은 그 구멍을 측정으로 막는다. 10년 fetch 는 기존 원장이 이미 가진 날짜도 함께 돌려주므로,
**겹치는 날짜의 종가를 기존 파일과 대조**하면 조정기준 일치 여부가 그 자리에서 사실로 확정된다
(:class:`OverlapReference`). 임계를 넘는 심볼(=그 사이 분할/대형 배당)은 **spool 단계에서 통째로
제외**한다 — 새 날짜에 그 심볼을 쓰면 불변 원장에 봉합면이 영구 동결되기 때문이다. 제외분은
심볼·대조날짜·드리프트와 함께 진행 스탬프에 남는다(조용한 누락 0).

## 정직성 계약

* 상장폐지·티커 변경 종목은 **오늘의 상장 목록에 없으므로 애초에 유니버스에 없다** → 이 원장은
  구조적으로 **생존편향**을 갖는다. 지어내지 않고, 계획·영수증에 그 사실과 유니버스 출처를
  각인한다. 소비자(방향 등급 US 판)는 KR 자매처럼 ``membership_basis`` 로 이 사실을 날라야 한다.
* 심볼 수집 실패는 ``empty_symbols`` 로 전부 열거된다(0 채움·직전값 캐리 금지).
* 샤드가 깨지면 merge 는 **멈춘다**. 불변 원장에 얇은 횡단면을 굳히는 것보다 낫다.
* fetch 커버리지가 임계 미만이면 merge 자체를 거부한다 — 열화 패스가 과거 전 구간을 영구 결측으로
  동결하는 것이 이 원장에서 가장 비싼 사고다(``us_scan`` 의 ``degraded`` 판정과 같은 이유).

네트워크는 fetch 단계에만 있다. plan·merge 는 콜 0. 주문 경로 무접촉.
"""
from __future__ import annotations

import hashlib
import logging
import math
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_ohlcv_history_store import (
    STORE_PRICE_BASIS,
    UsMarketOhlcvStore,
)
from stockbot.markets.us.sources.yf_bar_provider import BulkBarsResult
from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json

logger = logging.getLogger(__name__)

#: 계약 개정 키. 진행 스탬프·샤드에 실린다(계약이 바뀌면 이어받지 않고 새 spool 을 판다).
BACKFILL_REVISION = "us_ohlcv_backfill.r1"

PROGRESS_FILENAME = "_progress.json"
SHARD_PREFIX = "batch_"

#: yfinance ``period`` — 심볼당 HTTP 1회이므로 깊이를 늘려도 콜 수는 그대로다.
DEFAULT_PERIOD = "10y"
DEFAULT_YEARS = 10
#: 한 배치의 심볼 수. 스캔(200)보다 보수적 — 10년 응답은 2년의 ~5배라 배치가 크면 스레드 풀이
#: 오래 물린다. 콜 수와는 **무관**하다(배치는 스레드 묶음일 뿐).
DEFAULT_BATCH_SIZE = 100
DEFAULT_BATCH_SLEEP_SEC = 2.0
#: 조정기준 일치 판정 임계(|log(new/old)|). 며칠 사이의 분기배당 재조정은 보통 0.5~1.5% 라
#: 2% 를 넘는 것은 사실상 분할·대형 특별배당이다. 밴드별 분포를 항상 함께 내므로(진행 스탬프)
#: 이 값이 맞는지는 관측으로 재판정할 수 있다.
DEFAULT_BASIS_TOLERANCE_LOG = 0.02
#: 대조에 쓰는 기존 원장 날짜 수(가장 오래된 N + 가장 최근 M).
#: 가장 오래된 쪽이 **실제 봉합면**(새로 쓰는 날짜의 바로 다음 날짜)이라 우선한다.
DEFAULT_OVERLAP_EARLIEST = 10
DEFAULT_OVERLAP_LATEST = 3
#: merge 진입 조건 = 이번 수집이 유니버스의 이 비율 이상을 실제로 받아왔을 것.
DEFAULT_MIN_SYMBOL_COVERAGE = 0.90
#: 날짜 파일 생성 최소 행 수(**절대값** — store 의 비율 floor 는 이 백필에서 쓰지 않는다.
#: 그 floor 의 분모 "오늘의 유니버스"는 10년 전 날짜에 맞지 않기 때문이다. :func:`run_merge_phase`
#: 주석 참조). 실측 기준선: 기존 원장의 날짜별 행 수는 5,273~6,161 이었다(2026-09-06).
DEFAULT_MIN_ROWS_PER_DATE = 500

BASIS_AGREED = "AGREED"
BASIS_SEAM = "SEAM"
BASIS_UNVERIFIED = "UNVERIFIED"

_DRIFT_BANDS: tuple[float, ...] = (0.001, 0.005, 0.01, 0.02)


class UsOhlcvBackfillError(RuntimeError):
    """백필을 **멈춰야 하는** 상태(계약 불일치·샤드 손상·커버리지 미달)."""


@dataclass(frozen=True)
class BackfillSymbol:
    """백필 대상 1종목 — 두 축을 함께 나른다(원장 키 ≠ 조회 키)."""

    symbol: str      # canonical 상장 심볼(원장·후보·분석 축, 예 ``BRK.A``)
    yf_symbol: str   # yfinance 조회 키(예 ``BRK-A``)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 봉 ↔ 저장 행(샤드 안에서만 쓰는 표현 — 원장 파일 형식은 store 가 소유한다)
# ══════════════════════════════════════════════════════════════════════════════════════


def _bar_to_row(bar: DailyBar) -> list[float] | None:
    """DailyBar → [o,h,l,c,v]. 유효성 게이트는 저장소 공용 술어 하나만 쓴다."""
    if daily_bar_issue_values(bar.open, bar.high, bar.low, bar.close, bar.volume) is not None:
        return None
    return [bar.open, bar.high, bar.low, bar.close, bar.volume]


def _row_to_bar(date_str: str, value: object) -> DailyBar | None:
    if not isinstance(value, (list, tuple)) or len(value) != 5:
        return None
    try:
        o, h, low_, c, v = (float(x) for x in value)
    except (TypeError, ValueError):
        return None
    if daily_bar_issue_values(o, h, low_, c, v) is not None:
        return None
    return DailyBar(date=date_str, open=o, high=h, low=low_, close=c, volume=v)


def _is_yyyymmdd(value: object) -> bool:
    return isinstance(value, str) and len(value) == 8 and value.isdigit()


def _month_end(month: str) -> date:
    """``YYYYMM`` → 그 달의 마지막 **달력일**(거래일 여부는 캘린더가 따로 판정)."""
    year, mon = int(month[:4]), int(month[4:6])
    first_of_next = date(year + 1, 1, 1) if mon == 12 else date(year, mon + 1, 1)
    return first_of_next - timedelta(days=1)


def universe_digest(symbols: Sequence[BackfillSymbol]) -> str:
    """유니버스 신원 — 진행 스탬프 재개 시 "같은 작업인가"를 판정하는 키."""
    payload = "\n".join(
        f"{s.symbol}|{s.yf_symbol}" for s in sorted(symbols, key=lambda s: s.symbol)
    )
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def ordered_batches(
    symbols: Sequence[BackfillSymbol], *, batch_size: int
) -> list[list[BackfillSymbol]]:
    """canonical 심볼 오름차순 고정 배치. **결정적**이어야 재개 인덱스가 같은 심볼을 가리킨다."""
    if batch_size < 1:
        raise ValueError("batch_size must be >= 1")
    ordered = sorted(symbols, key=lambda s: s.symbol)
    return [ordered[i : i + batch_size] for i in range(0, len(ordered), batch_size)]


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 계획(콜 0)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class BackfillPlan:
    """이 백필이 **무엇을 만들고 무엇을 비용으로 쓰는가** — 실행 전에 확정되는 사실."""

    start: str
    end: str
    price_basis: str
    symbol_count: int
    batch_size: int
    batch_count: int
    http_requests_per_pass: int
    sessions: tuple[str, ...]
    existing: tuple[str, ...]
    missing: tuple[str, ...]
    months: tuple[str, ...]
    mean_existing_bytes: int | None
    est_new_bytes: int | None
    basis_probed: int
    basis_conflicts: tuple[str, ...]

    def as_dict(self) -> dict[str, Any]:
        return {
            "start": self.start,
            "end": self.end,
            "price_basis": self.price_basis,
            "symbol_count": self.symbol_count,
            "batch_size": self.batch_size,
            "batch_count": self.batch_count,
            "http_requests_per_pass": self.http_requests_per_pass,
            "sessions": len(self.sessions),
            "existing": len(self.existing),
            "missing": len(self.missing),
            "months": len(self.months),
            "first_missing": self.missing[0] if self.missing else None,
            "last_missing": self.missing[-1] if self.missing else None,
            "mean_existing_bytes": self.mean_existing_bytes,
            "est_new_bytes": self.est_new_bytes,
            "basis_probed": self.basis_probed,
            "basis_conflicts": list(self.basis_conflicts),
        }


def plan_backfill(
    store: UsMarketOhlcvStore,
    symbols: Sequence[BackfillSymbol],
    *,
    calendar: UsTradingCalendar,
    start: date,
    latest_completed: date,
    batch_size: int = DEFAULT_BATCH_SIZE,
    price_basis: str = STORE_PRICE_BASIS,
    basis_probe_limit: int | None = None,
) -> BackfillPlan:
    """무엇이 결측이고 비용이 얼마인가. 네트워크 0, 쓰기 0.

    ``basis_probe_limit`` = 기존 파일의 ``price_basis`` 를 몇 개나 실제로 열어 확인할지.
    ``None`` = 전부(권장 — 표본으로는 "전부 같다"를 말할 수 없다). 하나라도 이 백필이 쓸 기준과
    다르면 ``basis_conflicts`` 에 날짜가 실리고, 호출자는 그 상태로 진행하면 안 된다(혼합 금지).
    """
    if start > latest_completed:
        raise ValueError("start must be <= latest_completed")
    sessions = tuple(
        d.strftime("%Y%m%d") for d in calendar.trading_days_between(start, latest_completed)
    )
    start_str = sessions[0] if sessions else start.strftime("%Y%m%d")
    end_str = sessions[-1] if sessions else latest_completed.strftime("%Y%m%d")
    have = set(store.load_cached_trading_days())
    existing = tuple(d for d in sessions if d in have)
    missing = tuple(d for d in sessions if d not in have)
    months = tuple(sorted({d[:6] for d in missing}))

    sizes = [p.stat().st_size for p in store.cache_dir.glob("US_*.json")]
    mean_bytes = int(sum(sizes) / len(sizes)) if sizes else None
    # 상한 추정: 과거 날짜는 그때 상장돼 있던 심볼만 담기므로 실제로는 이보다 작다.
    est_new = mean_bytes * len(missing) if mean_bytes is not None else None

    probe_dates = sorted(have)
    if basis_probe_limit is not None:
        probe_dates = probe_dates[:basis_probe_limit]
    conflicts = tuple(d for d in probe_dates if store.price_basis(d) != price_basis)

    batches = ordered_batches(symbols, batch_size=batch_size)
    return BackfillPlan(
        start=start_str,
        end=end_str,
        price_basis=price_basis,
        symbol_count=len(symbols),
        batch_size=batch_size,
        batch_count=len(batches),
        # yfinance 1.5.2 는 티커당 요청 1회다(multi.py::_download_one). 배치는 스레드 묶음.
        http_requests_per_pass=len(symbols),
        sessions=sessions,
        existing=existing,
        missing=missing,
        months=months,
        mean_existing_bytes=mean_bytes,
        est_new_bytes=est_new,
        basis_probed=len(probe_dates),
        basis_conflicts=conflicts,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 조정기준 대조(겹치는 날짜 = 공짜 기준선)
# ══════════════════════════════════════════════════════════════════════════════════════


class OverlapReference:
    """기존 원장이 이미 가진 날짜의 저장 종가 — 이번 fetch 의 조정기준 대조 기준선.

    :meth:`classify` 는 심볼 하나의 이번 봉들을 받아 세 판정 중 하나를 낸다:

    ``AGREED``      대조 가능한 날짜 전부에서 |log(new/old)| < tolerance → 같은 기준.
    ``SEAM``        한 날짜라도 임계 이상 → 그 사이 분할·대형 배당. **쓰지 않는다.**
    ``UNVERIFIED``  대조할 접점이 없음(기존 원장에 그 심볼의 그 날짜 봉이 없음) → 봉합 위험을
                    확인할 수 없다는 사실 그대로 기록하고 쓴다. 기존 원장에 아예 없던 심볼이면
                    봉합면 자체가 없고, 있는데 접점만 없는 경우는 수치로 남는다.
    """

    def __init__(
        self,
        closes_by_date: Mapping[str, Mapping[str, float]],
        *,
        tolerance_log: float = DEFAULT_BASIS_TOLERANCE_LOG,
    ) -> None:
        if tolerance_log <= 0:
            raise ValueError("tolerance_log must be > 0")
        self._closes = {d: dict(rows) for d, rows in closes_by_date.items()}
        self._tolerance = tolerance_log

    @property
    def dates(self) -> tuple[str, ...]:
        return tuple(sorted(self._closes))

    @property
    def tolerance_log(self) -> float:
        return self._tolerance

    @classmethod
    def from_store(
        cls,
        store: UsMarketOhlcvStore,
        symbols: Sequence[str],
        *,
        earliest: int = DEFAULT_OVERLAP_EARLIEST,
        latest: int = DEFAULT_OVERLAP_LATEST,
        tolerance_log: float = DEFAULT_BASIS_TOLERANCE_LOG,
    ) -> OverlapReference:
        """가장 오래된 ``earliest`` 개 + 가장 최근 ``latest`` 개 날짜를 기준선으로 읽는다.

        오래된 쪽을 우선하는 이유: 이 백필이 만드는 날짜는 전부 기존 원장의 **앞**이라, 실제
        이어붙는 봉합면이 그 가장 오래된 날짜다.
        """
        available = store.load_cached_trading_days()
        head = available[: earliest] if earliest > 0 else []
        tail = available[len(available) - latest :] if latest > 0 else []
        closes: dict[str, dict[str, float]] = {}
        for date_str in sorted({*head, *tail}):
            series = store.bar_series(symbols, start=date_str, end=date_str)
            rows = {
                symbol: bars[0].close
                for symbol, bars in series.items()
                if bars and bars[0].close > 0
            }
            if rows:
                closes[date_str] = rows
        return cls(closes, tolerance_log=tolerance_log)

    def classify(
        self, symbol: str, bars: Sequence[DailyBar]
    ) -> tuple[str, float | None, str | None]:
        """(판정, 최대 |log 드리프트|, 그 날짜). 대조 접점이 없으면 ``(UNVERIFIED, None, None)``."""
        fetched = {bar.date: bar.close for bar in bars}
        worst_drift: float | None = None
        worst_date: str | None = None
        for date_str, rows in self._closes.items():
            stored = rows.get(symbol)
            new = fetched.get(date_str)
            if stored is None or new is None or stored <= 0 or new <= 0:
                continue
            drift = abs(math.log(new / stored))
            if worst_drift is None or drift > worst_drift:
                worst_drift, worst_date = drift, date_str
        if worst_drift is None:
            return BASIS_UNVERIFIED, None, None
        if worst_drift >= self._tolerance:
            return BASIS_SEAM, worst_drift, worst_date
        return BASIS_AGREED, worst_drift, worst_date


def drift_band_label(drift: float) -> str:
    """드리프트 분포 라벨 — 임계가 맞는지 관측으로 재판정할 수 있게 항상 함께 센다."""
    for edge in _DRIFT_BANDS:
        if drift < edge:
            return f"<{edge}"
    return f">={_DRIFT_BANDS[-1]}"


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. spool(월 샤드) — fetch 와 merge 사이의 유일한 매개
# ══════════════════════════════════════════════════════════════════════════════════════


def shard_path(spool_dir: str | Path, month: str, batch_index: int) -> Path:
    return Path(spool_dir) / month / f"{SHARD_PREFIX}{batch_index:04d}.json"


def spool_batch(
    spool_dir: str | Path,
    batch_index: int,
    panel: Mapping[str, Sequence[DailyBar]],
    *,
    start: str,
    end: str,
) -> dict[str, int]:
    """한 배치의 봉을 월 샤드로 흩뿌린다. ``[start, end]`` 밖의 봉은 버린다(요청 창 밖 = 대상 아님).

    반환 = ``{"rows", "dropped_out_of_range", "dropped_invalid", "months", "symbols"}``.
    """
    if not (_is_yyyymmdd(start) and _is_yyyymmdd(end)):
        raise ValueError("start/end must be YYYYMMDD")
    by_month: dict[str, dict[str, dict[str, list[float]]]] = {}
    rows = out_of_range = invalid = 0
    for symbol, bars in panel.items():
        for bar in bars:
            if not _is_yyyymmdd(bar.date) or bar.date < start or bar.date > end:
                out_of_range += 1
                continue
            row = _bar_to_row(bar)
            if row is None:
                invalid += 1
                continue
            by_month.setdefault(bar.date[:6], {}).setdefault(symbol, {})[bar.date] = row
            rows += 1
    for month, symbol_rows in by_month.items():
        write_json(
            shard_path(spool_dir, month, batch_index),
            {
                "revision": BACKFILL_REVISION,
                "month": month,
                "batch": batch_index,
                "symbols": symbol_rows,
            },
            indent=None,
        )
    return {
        "rows": rows,
        "dropped_out_of_range": out_of_range,
        "dropped_invalid": invalid,
        "months": len(by_month),
        "symbols": len(panel),
    }


def spool_months(spool_dir: str | Path) -> tuple[str, ...]:
    root = Path(spool_dir)
    if not root.exists():
        return ()
    return tuple(
        sorted(
            p.name for p in root.iterdir() if p.is_dir() and len(p.name) == 6 and p.name.isdigit()
        )
    )


def read_month_panel(spool_dir: str | Path, month: str) -> dict[str, tuple[DailyBar, ...]]:
    """한 달의 샤드 전부 → ``{canonical 심볼: 오름차순 DailyBar}``.

    **손상된 샤드는 건너뛰지 않고 멈춘다**: 불변 원장에서 얇은 횡단면 하나가 그 날짜를 영구
    점유하므로, 조용한 부분 병합이 결측보다 비싸다.
    """
    root = Path(spool_dir) / month
    if not root.exists():
        raise UsOhlcvBackfillError(f"spool month directory missing: {root}")
    merged: dict[str, dict[str, DailyBar]] = {}
    for path in sorted(root.glob(f"{SHARD_PREFIX}*.json")):
        try:
            payload = read_json_or_none(path)
        except JSON_STATE_READ_ERRORS as exc:
            raise UsOhlcvBackfillError(f"unreadable spool shard {path}: {exc}") from exc
        if not isinstance(payload, dict) or payload.get("revision") != BACKFILL_REVISION:
            raise UsOhlcvBackfillError(f"foreign or corrupt spool shard {path}")
        if payload.get("month") != month:
            raise UsOhlcvBackfillError(f"shard {path} declares month {payload.get('month')!r}")
        symbols = payload.get("symbols")
        if not isinstance(symbols, dict):
            raise UsOhlcvBackfillError(f"shard {path} has no symbols map")
        for symbol, rows in symbols.items():
            if not isinstance(rows, dict):
                raise UsOhlcvBackfillError(f"shard {path} symbol {symbol!r} is not a date map")
            for date_str, value in rows.items():
                bar = _row_to_bar(date_str, value)
                if bar is None:
                    raise UsOhlcvBackfillError(f"shard {path} symbol {symbol!r} {date_str} invalid")
                merged.setdefault(symbol, {})[date_str] = bar
    return {
        symbol: tuple(sorted(rows.values(), key=lambda b: b.date))
        for symbol, rows in merged.items()
    }


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 진행 스탬프(재시작 복구)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass
class FetchProgress:
    """수집 진행 상태 + 이번 백필의 **조정기준 시각**. 배치마다 atomic 으로 갱신된다."""

    revision: str
    period: str
    start: str
    end: str
    universe_digest: str
    batch_size: int
    batch_count: int
    fetched_at: str
    batches_done: list[int] = field(default_factory=list)
    requested: int = 0
    returned: int = 0
    rows_spooled: int = 0
    #: 봉 계약 위반으로 버려진 행(yfinance 소급조정의 ULP 오차 등) — 조용한 결측이 아니라 수치로.
    rows_dropped_invalid: int = 0
    rows_dropped_out_of_range: int = 0
    empty_symbols: list[str] = field(default_factory=list)
    basis_agreed: int = 0
    basis_unverified: list[str] = field(default_factory=list)
    basis_seam: list[dict[str, Any]] = field(default_factory=list)
    drift_bands: dict[str, int] = field(default_factory=dict)

    @property
    def complete(self) -> bool:
        return set(self.batches_done) == set(range(self.batch_count))

    def as_dict(self) -> dict[str, Any]:
        return {
            "revision": self.revision,
            "period": self.period,
            "start": self.start,
            "end": self.end,
            "universe_digest": self.universe_digest,
            "batch_size": self.batch_size,
            "batch_count": self.batch_count,
            "fetched_at": self.fetched_at,
            "batches_done": sorted(self.batches_done),
            "requested": self.requested,
            "returned": self.returned,
            "rows_spooled": self.rows_spooled,
            "rows_dropped_invalid": self.rows_dropped_invalid,
            "rows_dropped_out_of_range": self.rows_dropped_out_of_range,
            "empty_symbols": sorted(self.empty_symbols),
            "basis_agreed": self.basis_agreed,
            "basis_unverified": sorted(self.basis_unverified),
            "basis_seam": self.basis_seam,
            "drift_bands": dict(sorted(self.drift_bands.items())),
        }

    @classmethod
    def from_dict(cls, payload: Mapping[str, Any]) -> FetchProgress:
        return cls(
            revision=str(payload.get("revision") or ""),
            period=str(payload.get("period") or ""),
            start=str(payload.get("start") or ""),
            end=str(payload.get("end") or ""),
            universe_digest=str(payload.get("universe_digest") or ""),
            batch_size=int(payload.get("batch_size") or 0),
            batch_count=int(payload.get("batch_count") or 0),
            fetched_at=str(payload.get("fetched_at") or ""),
            batches_done=[int(i) for i in payload.get("batches_done") or []],
            requested=int(payload.get("requested") or 0),
            returned=int(payload.get("returned") or 0),
            rows_spooled=int(payload.get("rows_spooled") or 0),
            rows_dropped_invalid=int(payload.get("rows_dropped_invalid") or 0),
            rows_dropped_out_of_range=int(payload.get("rows_dropped_out_of_range") or 0),
            empty_symbols=[str(s) for s in payload.get("empty_symbols") or []],
            basis_agreed=int(payload.get("basis_agreed") or 0),
            basis_unverified=[str(s) for s in payload.get("basis_unverified") or []],
            basis_seam=[dict(row) for row in payload.get("basis_seam") or []],
            drift_bands={str(k): int(v) for k, v in (payload.get("drift_bands") or {}).items()},
        )


def progress_path(spool_dir: str | Path) -> Path:
    return Path(spool_dir) / PROGRESS_FILENAME


def load_progress(spool_dir: str | Path) -> FetchProgress | None:
    try:
        payload = read_json_or_none(progress_path(spool_dir))
    except JSON_STATE_READ_ERRORS as exc:
        raise UsOhlcvBackfillError(f"unreadable backfill progress stamp: {exc}") from exc
    return FetchProgress.from_dict(payload) if isinstance(payload, dict) else None


def save_progress(spool_dir: str | Path, progress: FetchProgress) -> None:
    write_json(progress_path(spool_dir), progress.as_dict(), indent=None)


def _assert_resumable(existing: FetchProgress, fresh: FetchProgress) -> None:
    """이어받기 전 신원 대조. 하나라도 다르면 **다른 작업**이므로 섞지 않는다."""
    for attr in ("revision", "period", "start", "end", "universe_digest", "batch_size"):
        old, new = getattr(existing, attr), getattr(fresh, attr)
        if old != new:
            raise UsOhlcvBackfillError(
                f"spool belongs to a different backfill ({attr}: {old!r} != {new!r}) — "
                "use a fresh spool directory"
            )


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 수집(fetch) — 유일한 네트워크 단계
# ══════════════════════════════════════════════════════════════════════════════════════


def run_fetch_phase(
    symbols: Sequence[BackfillSymbol],
    *,
    spool_dir: str | Path,
    start: str,
    end: str,
    fetch: Callable[[list[str]], BulkBarsResult],
    overlap: OverlapReference | None = None,
    period: str = DEFAULT_PERIOD,
    batch_size: int = DEFAULT_BATCH_SIZE,
    batch_sleep: float = DEFAULT_BATCH_SLEEP_SEC,
    sleep: Callable[[float], None] = time.sleep,
    now: datetime | None = None,
    on_batch: Callable[[int, FetchProgress], None] | None = None,
) -> FetchProgress:
    """심볼 배치를 돌며 봉을 받아 월 샤드로 쌓는다. 이미 끝난 배치는 다시 받지 않는다.

    ``fetch`` = yf 심볼 목록 → :class:`BulkBarsResult`(주입 — 테스트는 네트워크 0).
    ``now`` = 이번 수집의 시작 시각(tz-aware). **모든 새 날짜 파일의 조정기준 시각**이 되므로
    재개할 때는 처음 스탬프의 값을 그대로 이어 쓴다(한 백필 = 한 기준).
    """
    if not (_is_yyyymmdd(start) and _is_yyyymmdd(end)):
        raise ValueError("start/end must be YYYYMMDD")
    moment = now or datetime.now(tz=UTC)
    if moment.tzinfo is None:
        raise ValueError("now must be timezone-aware (adjustment basis is a fact)")
    batches = ordered_batches(symbols, batch_size=batch_size)
    fresh = FetchProgress(
        revision=BACKFILL_REVISION,
        period=period,
        start=start,
        end=end,
        universe_digest=universe_digest(symbols),
        batch_size=batch_size,
        batch_count=len(batches),
        fetched_at=moment.astimezone(UTC).isoformat(),
    )
    progress = load_progress(spool_dir)
    if progress is None:
        progress = fresh
        Path(spool_dir).mkdir(parents=True, exist_ok=True)
        save_progress(spool_dir, progress)
    else:
        _assert_resumable(progress, fresh)

    done = set(progress.batches_done)
    for index, batch in enumerate(batches):
        if index in done:
            continue
        result = fetch([s.yf_symbol for s in batch])
        panel: dict[str, tuple[DailyBar, ...]] = {}
        for member in batch:
            bars = tuple(result.bars.get(member.yf_symbol, ()))
            if not bars:
                progress.empty_symbols.append(member.symbol)
                continue
            if overlap is not None:
                verdict, drift, worst_date = overlap.classify(member.symbol, bars)
                if drift is not None:
                    band = drift_band_label(drift)
                    progress.drift_bands[band] = progress.drift_bands.get(band, 0) + 1
                if verdict == BASIS_SEAM:
                    # 조정기준이 갈렸다 — 이 심볼의 과거 날짜를 쓰면 봉합면이 영구 동결된다.
                    progress.basis_seam.append(
                        {
                            "symbol": member.symbol,
                            "overlap_date": worst_date,
                            "abs_log_drift": drift,
                        }
                    )
                    continue
                if verdict == BASIS_UNVERIFIED:
                    progress.basis_unverified.append(member.symbol)
                else:
                    progress.basis_agreed += 1
            panel[member.symbol] = bars
        counts = spool_batch(spool_dir, index, panel, start=start, end=end)
        progress.requested += len(batch)
        progress.returned += len(panel)
        progress.rows_spooled += counts["rows"]
        progress.rows_dropped_invalid += counts["dropped_invalid"]
        progress.rows_dropped_out_of_range += counts["dropped_out_of_range"]
        progress.batches_done.append(index)
        save_progress(spool_dir, progress)
        if on_batch is not None:
            on_batch(index, progress)
        if batch_sleep and index + 1 < len(batches):
            sleep(batch_sleep)
    return progress


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 병합(merge) — spool → 원장 write-through
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class MonthPreview:
    """한 달의 병합 예정 상태(쓰기 전에 확정 가능한 사실)."""

    month: str
    symbols: int
    dates_new: tuple[str, ...]
    dates_existing: tuple[str, ...]
    dates_thin: tuple[str, ...]          # 행 수가 최소치 미만 → 만들지 않는다
    dates_off_calendar: tuple[str, ...]  # 캘린더가 거래일로 보지 않는 날짜(달력 결함 신호)
    rows_by_date: dict[str, int]

    def as_dict(self) -> dict[str, Any]:
        return {
            "month": self.month,
            "symbols": self.symbols,
            "dates_new": len(self.dates_new),
            "dates_existing": len(self.dates_existing),
            "dates_thin": list(self.dates_thin),
            "dates_off_calendar": list(self.dates_off_calendar),
            "rows_min": min(self.rows_by_date.values()) if self.rows_by_date else 0,
            "rows_max": max(self.rows_by_date.values()) if self.rows_by_date else 0,
        }


def preview_month(
    store: UsMarketOhlcvStore,
    panel: Mapping[str, Sequence[DailyBar]],
    *,
    month: str,
    calendar: UsTradingCalendar,
    latest_completed: date,
    min_rows_per_date: int,
) -> MonthPreview:
    """쓰지 않고 세기만 한다 — dry-run 표와 실적용 영수증이 같은 계산을 공유한다."""
    cutoff = latest_completed.strftime("%Y%m%d")
    rows_by_date: dict[str, int] = {}
    for bars in panel.values():
        for bar in bars:
            if bar.date > cutoff:
                continue
            rows_by_date[bar.date] = rows_by_date.get(bar.date, 0) + 1
    new: list[str] = []
    existing: list[str] = []
    thin: list[str] = []
    off_calendar: list[str] = []
    have = set(store.load_cached_trading_days())
    for date_str in sorted(rows_by_date):
        parsed = date(int(date_str[:4]), int(date_str[4:6]), int(date_str[6:8]))
        if not calendar.is_trading_day(parsed):
            off_calendar.append(date_str)
            continue
        if date_str in have:
            existing.append(date_str)
        elif rows_by_date[date_str] < min_rows_per_date:
            thin.append(date_str)
        else:
            new.append(date_str)
    return MonthPreview(
        month=month,
        symbols=len(panel),
        dates_new=tuple(new),
        dates_existing=tuple(existing),
        dates_thin=tuple(thin),
        dates_off_calendar=tuple(off_calendar),
        rows_by_date=rows_by_date,
    )


@dataclass(frozen=True)
class MergeReport:
    applied: bool
    months: tuple[MonthPreview, ...]
    write_counts: dict[str, int]
    symbol_coverage: float
    fetched_at: str

    def as_dict(self) -> dict[str, Any]:
        return {
            "applied": self.applied,
            "months": [m.as_dict() for m in self.months],
            "dates_new_total": sum(len(m.dates_new) for m in self.months),
            "dates_existing_total": sum(len(m.dates_existing) for m in self.months),
            "dates_thin_total": sum(len(m.dates_thin) for m in self.months),
            "dates_off_calendar_total": sum(len(m.dates_off_calendar) for m in self.months),
            "write_counts": dict(self.write_counts),
            "symbol_coverage": self.symbol_coverage,
            "fetched_at": self.fetched_at,
        }


def run_merge_phase(
    store: UsMarketOhlcvStore,
    *,
    spool_dir: str | Path,
    calendar: UsTradingCalendar,
    latest_completed: date,
    universe_size: int,
    apply: bool,
    min_symbol_coverage: float = DEFAULT_MIN_SYMBOL_COVERAGE,
    min_rows_per_date: int = DEFAULT_MIN_ROWS_PER_DATE,
    chunk_dates: int = 64,
) -> MergeReport:
    """월별로 spool 을 세워 store 에 write-through 한다. ``apply=False`` 면 세기만 한다(쓰기 0).

    진입 조건 두 가지는 **불변 원장이라서** 있다(한 번 쓰면 못 고친다):

    1. 수집이 끝나지 않았으면 거부 — 남은 배치의 심볼이 과거 전 구간에서 영구 결측이 된다.
    2. 심볼 커버리지가 ``min_symbol_coverage`` 미만이면 거부 — 열화 패스를 굳히지 않는다.

    ``universe_size`` 는 원장 envelope 의 ``requested_symbol_count`` 로만 각인된다(그 날짜의
    커버리지를 사후에 읽기 위한 분모). 날짜 생성의 최소 행 수는 ``min_rows_per_date`` **절대값**
    으로 여기서 판정한다 — 이유는 아래 필터 주석 참조.
    """
    progress = load_progress(spool_dir)
    if progress is None:
        raise UsOhlcvBackfillError(f"no backfill progress stamp under {spool_dir}")
    if progress.revision != BACKFILL_REVISION:
        raise UsOhlcvBackfillError(f"spool revision {progress.revision!r} != {BACKFILL_REVISION!r}")
    if not progress.complete:
        pending = sorted(set(range(progress.batch_count)) - set(progress.batches_done))
        raise UsOhlcvBackfillError(
            f"fetch incomplete — {len(pending)} batch(es) pending (first={pending[:5]})"
        )
    if progress.requested <= 0:
        raise UsOhlcvBackfillError("progress stamp has requested=0")
    coverage = progress.returned / progress.requested
    if coverage < min_symbol_coverage:
        raise UsOhlcvBackfillError(
            f"symbol coverage {coverage:.4f} < {min_symbol_coverage} — refusing to freeze a "
            "degraded pass into an immutable ledger"
        )
    if universe_size <= 0:
        raise ValueError("universe_size must be > 0")
    fetched_at = datetime.fromisoformat(progress.fetched_at)
    if fetched_at.tzinfo is None:
        raise UsOhlcvBackfillError("progress fetched_at is not timezone-aware")

    previews: list[MonthPreview] = []
    totals: dict[str, int] = {}
    for month in spool_months(spool_dir):
        panel = read_month_panel(spool_dir, month)
        if not panel:
            continue
        month_days = calendar.trading_days_between(
            date(int(month[:4]), int(month[4:6]), 1), min(latest_completed, _month_end(month))
        )
        if not month_days:
            continue
        cap = month_days[-1]
        preview = preview_month(
            store,
            panel,
            month=month,
            calendar=calendar,
            latest_completed=cap,
            min_rows_per_date=min_rows_per_date,
        )
        previews.append(preview)
        if not apply:
            continue
        if preview.dates_thin:
            # 얇은 횡단면은 **여기서** 걷어낸다. store 의 비율 floor 는 쓰지 않는다:
            # ①그 floor 의 분모는 "오늘의 유니버스"라 2016 년 날짜에는 맞지 않고(그때 상장돼
            # 있던 종목만 있는 것이 정상) ②비율↔절대 왕복 변환은 ceil 반올림에서 preview 표와
            # 실제 판정이 한 행씩 어긋난다. 열화 패스 방어는 이 백필에서 **fetch 커버리지 게이트**
            # (위 ``min_symbol_coverage``)가 맡는다 — 실패 단위가 날짜가 아니라 심볼이라서다.
            thin = set(preview.dates_thin)
            panel = {
                symbol: kept
                for symbol, bars in panel.items()
                if (kept := tuple(b for b in bars if b.date not in thin))
            }
        counts = store.write_through(
            panel,
            latest_completed=cap,
            fetched_at=fetched_at,
            requested_symbols=universe_size,
            min_row_coverage=0.0,
            chunk_dates=chunk_dates,
        ).as_counts()
        for key, value in counts.items():
            totals[key] = totals.get(key, 0) + value
        logger.info("us_ohlcv backfill merged %s: %s", month, counts)
    return MergeReport(
        applied=apply,
        months=tuple(previews),
        write_counts=totals,
        symbol_coverage=coverage,
        fetched_at=progress.fetched_at,
    )


__all__ = [
    "BACKFILL_REVISION",
    "BASIS_AGREED",
    "BASIS_SEAM",
    "BASIS_UNVERIFIED",
    "DEFAULT_BASIS_TOLERANCE_LOG",
    "DEFAULT_BATCH_SIZE",
    "DEFAULT_BATCH_SLEEP_SEC",
    "DEFAULT_MIN_ROWS_PER_DATE",
    "DEFAULT_MIN_SYMBOL_COVERAGE",
    "DEFAULT_OVERLAP_EARLIEST",
    "DEFAULT_OVERLAP_LATEST",
    "DEFAULT_PERIOD",
    "DEFAULT_YEARS",
    "PROGRESS_FILENAME",
    "BackfillPlan",
    "BackfillSymbol",
    "FetchProgress",
    "MergeReport",
    "MonthPreview",
    "OverlapReference",
    "UsOhlcvBackfillError",
    "drift_band_label",
    "load_progress",
    "ordered_batches",
    "plan_backfill",
    "preview_month",
    "progress_path",
    "read_month_panel",
    "run_fetch_phase",
    "run_merge_phase",
    "save_progress",
    "shard_path",
    "spool_batch",
    "spool_months",
    "universe_digest",
]
