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

from stockbot.app.scan.scan_orchestration import run_measurement_scan_once
from stockbot.app.scan.scan_orchestrator import (
    _compute_eod_marks,
    _refresh_watch_marks,
    run_scan,
)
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


def test_compute_eod_marks_schema():
    records = {}
    records = add_registration(records, "005930", "manual", "t", on_date=OLD_DATE)
    bars = {"005930": _bar("005930", trading_date=NEW_DATE, close=71000.0)}
    marks = _compute_eod_marks(records, bars)
    assert marks == {"005930": {"close": 71000.0, "trading_date": NEW_DATE}}


def test_compute_eod_marks_skips_inactive_and_absent():
    records = {}
    records = add_registration(records, "005930", "manual", "t", on_date=OLD_DATE)
    records = add_registration(records, "000660", "manual", "t", on_date=OLD_DATE)
    records = remove_registration(records, "000660", "test-deactivate", on_date=OLD_DATE)
    bars = {"005930": _bar("005930"), "999999": _bar("999999")}  # 000660 bulk 부재
    marks = _compute_eod_marks(records, bars)
    assert set(marks) == {"005930"}                              # inactive·bulk-부재 정직 생략


def test_refresh_watch_marks_updates_trading_date_read_only(tmp_path: Path):
    """등록/제거 무접촉(read-only) — 스토어 파일이 이 함수 호출로 전혀 갱신되지 않는다."""
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    records = add_registration({}, "005930", "manual", "owner-pick", on_date=OLD_DATE)
    store.save(records)
    before_mtime = store.path.stat().st_mtime_ns
    before_content = store.path.read_text(encoding="utf-8")

    # 전일 마크 시뮬레이션(정규 거래 스캔이 남긴 것과 동형 스키마).
    write_json(watch_marks_path(tmp_path), {
        "schema_version": "watch_marks.v1", "generated_at_utc": f"{OLD_DATE}T02:44:00+00:00",
        "trading_date": OLD_DATE, "marks": {"005930": {"close": 70000.0, "trading_date": OLD_DATE}},
    })

    bars = {"005930": _bar("005930", trading_date=NEW_DATE, close=71500.0)}
    _refresh_watch_marks(store, bars, trading_date=NEW_DATE, observe_dir=tmp_path, run_id="r1")

    payload = read_json(watch_marks_path(tmp_path))
    assert payload["schema_version"] == "watch_marks.v1"
    assert set(payload) == {"schema_version", "generated_at_utc", "trading_date", "marks"}
    assert payload["marks"]["005930"] == {"close": 71500.0, "trading_date": NEW_DATE}  # 07-20→07-21

    # 큐레이션 스토어는 손끝 하나 안 댐(등록/제거 무접촉 불변식).
    assert store.path.stat().st_mtime_ns == before_mtime
    assert store.path.read_text(encoding="utf-8") == before_content


def test_refresh_watch_marks_fail_soft_on_broken_store(tmp_path: Path):
    class _BrokenStore:
        def load(self):
            raise OSError("boom")

    _refresh_watch_marks(
        _BrokenStore(), {"005930": _bar("005930")}, trading_date=NEW_DATE,
        observe_dir=tmp_path, run_id="r1",
    )  # must not raise
    assert not watch_marks_path(tmp_path).exists()


# ── ③run_scan(watch_marks_store=) 배선 — 등록/제거 무접촉 재확인 ──────────────────────


def test_run_scan_watch_marks_store_refreshes_without_curation(tmp_path: Path):
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    records = add_registration({}, "005930", "manual", "owner-pick", on_date=OLD_DATE)
    store.save(records)
    before = store.path.read_text(encoding="utf-8")

    # 이번 스캔엔 등록 자격을 갖춘 신규 후보(999999)도 있지만, watchlist_store(등록/제거) 가
    # 아니라 watch_marks_store(마크 전용)만 주입했으므로 등록되면 안 된다(Q6 동형 무접촉).
    bars = {
        "005930": _bar("005930", trading_date=NEW_DATE, close=71500.0),
        "999999": _bar("999999", trading_date=NEW_DATE, close=5000.0),
    }
    run_scan(_FakeProvider(bars), "KR", "CLOSE", NEW_DATE, tmp_path, watch_marks_store=store)

    marks = read_json(watch_marks_path(tmp_path.parent))["marks"]
    assert marks["005930"]["trading_date"] == NEW_DATE
    assert "999999" not in marks               # 미등록 심볼은 애초에 active 가 아니므로 marks에도 없음
    assert store.path.read_text(encoding="utf-8") == before    # 큐레이션 스토어 불변


# ── ④run_measurement_scan_once(watch_marks_store=) — 실제 배선 경로 통합 ───────────────


def test_measurement_scan_watch_marks_store_end_to_end(tmp_path: Path):
    store = WatchlistCurationStore(watchlist_path(tmp_path / "state"))
    records = add_registration({}, "005930", "manual", "owner-pick", on_date=OLD_DATE)
    store.save(records)

    # WATCH_UNIVERSE(300억/10억)를 통과하는 소형주 bulk — 005930 은 워치 등록 심볼이므로
    # bulk 에만 있으면 되고, 측정 universe 필터를 통과할 필요는 없다(EOD 마크는 bulk 원본에서 조인).
    bars = {"005930": _bar("005930", trading_date=NEW_DATE, close=71500.0,
                            market_cap_krw=200_000_000_000)}
    run_measurement_scan_once(
        _FakeProvider(bars),
        market="KR", trading_date=NEW_DATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "measurement_candidates", reject_dir=tmp_path / "rej",
        watch_marks_store=store,
    )
    payload = read_json(watch_marks_path(tmp_path))            # observe_dir = output_dir.parent
    assert payload["marks"]["005930"] == {"close": 71500.0, "trading_date": NEW_DATE}

    # Q6 불변식 재확인: 측정 진입점엔 curation(watchlist_store) 파라미터 자체가 없다.
    import inspect
    assert "watchlist_store" not in inspect.signature(run_measurement_scan_once).parameters
    assert "watch_marks_store" in inspect.signature(run_measurement_scan_once).parameters


# ── ⑤실 데이터 재현 — 원본 무접촉(복사본만 조작), 07-20 → 07-21 갱신 실증 ─────────────────


def test_real_watch_marks_snapshot_advances_trading_date(tmp_path: Path, capsys):
    """`data/observe/watch_marks.json`(원본 read-only) 복사본에 실제 워치 심볼로 07-21 종가
    bars 를 태워 07-20 → 07-21 갱신을 재현한다. 원본 파일은 이 테스트에서 절대 쓰지 않는다."""
    real_marks_path = _REPO_ROOT / "data" / "observe" / "watch_marks.json"
    real_watchlist_path = _REPO_ROOT / "data" / "state" / "watchlist.json"
    if not real_marks_path.exists() or not real_watchlist_path.exists():
        import pytest
        pytest.skip("실 데이터 스냅샷 부재(격리 환경) — 계약 테스트는 위 ①~④가 담당")

    observe_copy = tmp_path / "observe"
    state_copy = tmp_path / "state"
    observe_copy.mkdir()
    state_copy.mkdir()
    shutil.copy(real_marks_path, observe_copy / "watch_marks.json")
    shutil.copy(real_watchlist_path, state_copy / "watchlist.json")

    original_bytes = real_marks_path.read_bytes()   # 원본 무접촉 증명용 — 조작 **전** 에 떠 둔다

    before = json.loads((observe_copy / "watch_marks.json").read_text(encoding="utf-8"))
    before_dates = {sym: m["trading_date"] for sym, m in before["marks"].items()}
    # ⚠️ 하드코딩 금지(2026-07-22 수리): 구 버전은 `== {OLD_DATE}`(07-20 고정)를 걸어, **봇이 돌아
    # 마크가 07-21 로 전진하자 즉시 깨졌다.** 살아있는 데이터에 고정 날짜를 assert 하는 테스트는
    # 시간이 지나면 반드시 실패한다 — 검증하려는 것(갱신 동작)과 무관한 이유로.
    # 기준일은 **파일에서 읽어** 잡고, 목표일은 그보다 뒤인 합성일로 만든다.
    assert before_dates, "실 데이터에 마크가 없다(스냅샷 손상)"
    base_date = max(before_dates.values())
    next_date = (date.fromisoformat(base_date) + timedelta(days=1)).isoformat()

    store = WatchlistCurationStore(watchlist_path(state_copy))
    records = store.load()
    active_symbols = [sym for sym, rec in records.items() if rec.active]
    assert active_symbols                                             # 실측: 50건 active

    # "다음 측정 스캔"이 잡았을 07-21 완료봉을 active 워치 심볼 전원에 합성(가격은 이전 mark+1틱 —
    # 날조 아님·재현 목적의 합성 fixture, 실측 가격이 아님을 여기서 명시).
    bars = {
        sym: _bar(sym, trading_date=next_date,
                  close=before["marks"].get(sym, {}).get("close", 10000.0) + 1.0)
        for sym in active_symbols
    }
    _refresh_watch_marks(store, bars, trading_date=next_date, observe_dir=observe_copy, run_id="sim")

    after = json.loads((observe_copy / "watch_marks.json").read_text(encoding="utf-8"))
    after_dates = {sym: m["trading_date"] for sym, m in after["marks"].items()}

    print(f"[SH-8.6 sim] before trading_date set = {set(before_dates.values())}")
    print(f"[SH-8.6 sim] after  trading_date set = {set(after_dates.values())}")
    print(f"[SH-8.6 sim] symbols refreshed = {len(after_dates)} (active watch symbols = {len(active_symbols)})")

    capsys.readouterr()  # print 는 -s 실행 시 터미널에 그대로 노출(정보용) — assert 대상 아님
    assert set(after_dates.values()) == {next_date}                 # 기준일 → 다음일 갱신 실증
    assert base_date not in set(after_dates.values())               # 옛 날짜가 남지 않았다
    assert len(after_dates) == len(active_symbols)                  # active 전원 갱신(bulk 전원 포함)
    # 원본 파일 무접촉 — ⚠️ 구 버전은 `read_bytes() == read_bytes()` 로 **같은 파일을 두 번 읽어
    # 비교**해 항상 참이었다(거짓 위안). 조작 전에 떠 둔 바이트와 비교해야 실효가 있다.
    assert real_marks_path.read_bytes() == original_bytes
