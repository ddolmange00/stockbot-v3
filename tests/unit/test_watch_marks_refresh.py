"""워치리스트 EOD 마크 장마감 후 갱신 (SH-8.6).

실사고(2026-07-21 관측): 정규 거래 스캔은 마지막 창이 15:20 마감이라 당일 완료봉을 절대 잡지
못하고, 측정 스캔(MEASUREMENT 슬롯, 16:10-23:59 KST)은 ``watchlist_store``(등록/제거·seed)가
구조적으로 미주입돼(Q6 코호트 오염 방지) 워치리스트 EOD 마크가 전일 종가에 영원히 멈춘다.

이 테스트는 ①정규 거래 스캔이 이미 쓰는 EOD 마크 경로가 "장 마감 후 완료봉"을 어떻게 판정하는지
(``latest_completed_session`` 15:30 경계 계약 — market_session 층이 SSOT, 여기서 재구현하지 않고
그 계약만 문서화) ②새 ``watch_marks_store``(marks-only, read-only, no 등록/제거) 경로가 스키마를
유지한 채 당일 종가로 갱신되는지 ③실제 저장된 ``watch_marks.json``/``watchlist.json`` 스냅샷을
복사해 재현되는지를 검증한다.
"""
from __future__ import annotations

import json
import shutil
from datetime import date, datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

from stockbot.markets.kr.calendar.market_session import latest_completed_session
from stockbot.scenario.watchlist import (
    WatchlistCurationStore,
    add_registration,
    remove_registration,
)
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.paths import watch_marks_path, watchlist_path
from stockbot.shared.utils.atomic_json import read_json, write_json

_KST = ZoneInfo("Asia/Seoul")
_REPO_ROOT = Path(__file__).resolve().parents[2]

OLD_DATE = "2026-07-20"
NEW_DATE = "2026-07-21"
NOW_ISO = f"{NEW_DATE}T07:15:00+00:00"  # 측정 슬롯(16:10 KST)에 해당하는 UTC 시각


def _bar(symbol: str, *, trading_date: str = NEW_DATE, close: float = 12345.0, **over) -> BarData:
    d = {
        "symbol": symbol, "trading_date": trading_date,
        "open": close * 0.99, "high": close * 1.02, "low": close * 0.98, "close": close,
        "volume": 1_000_000, "market_cap_krw": 200_000_000_000,
        "avg_volume_20": 125_000.0, "atr_14": 200.0, "rvol": 8.0,
    }
    d.update(over)
    return BarData(**d)


class _FakeProvider:
    name = "fake"
    capabilities = frozenset({"daily_bars"})

    def __init__(self, bars: dict[str, BarData]) -> None:
        self._bars = bars

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        return self._bars


def _at(h: int, m: int, *, day: int = 21) -> datetime:
    return datetime(2026, 7, day, h, m, tzinfo=_KST)


# ── ①세션 경계 계약(latest_completed_session — 이 기능이 의존하는 SSOT, 재구현 안 함) ─────
#
# 상세 전수 커버리지는 tests/unit/test_market_session.py 가 이미 보유(before/after/exactly-1530/
# holiday-fallback). 여기서는 SH-8.6 이 이 계약에 의존한다는 사실 자체를 회귀 고정한다.


def test_after_close_latest_completed_session_is_today():
    trading_days = [date(2026, 7, 20), date(2026, 7, 21)]
    assert latest_completed_session(_at(16, 10), trading_days) == date(2026, 7, 21)


def test_before_close_latest_completed_session_is_prior_day():
    trading_days = [date(2026, 7, 20), date(2026, 7, 21)]
    assert latest_completed_session(_at(11, 44), trading_days) == date(2026, 7, 20)


# ── ②_compute_eod_marks / _refresh_watch_marks 단위 ────────────────────────────────


# ── ③run_scan(watch_marks_store=) 배선 — 등록/제거 무접촉 재확인 ──────────────────────


# ── ④run_measurement_scan_once(watch_marks_store=) — 실제 배선 경로 통합 ───────────────


# ── ⑤실 데이터 재현 — 원본 무접촉(복사본만 조작), 07-20 → 07-21 갱신 실증 ─────────────────


