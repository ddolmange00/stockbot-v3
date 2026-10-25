"""시가 갭 예보(`scripts/ops/data_jobs/open_gap_forecast.py`) — 계약 행동만(무네트워크 · tmp_path · 합성 lake).

* 미래 정보 금지: 가용 시각이 대상 세션 08:00 KST 뒤인 입력은 거부된다(구조 시각 · revision 기록 시각 둘 다).
* 목표 정렬: 세션 t 의 갭은 t 의 미장 창 W(t) 입력과 짝지어진다(한 줄 밀리면 계수가 사라진다) · 공휴일 창은 달력으로.
* 검증 관문: 통과해야만 예보, 못 하면 지표와 사유만 · 실가동 입력이 마감 전에 기록되지 않았으면 예보 없음.
* 권한은 언제나 OBSERVE_ONLY.
"""
from __future__ import annotations

import importlib.util
import itertools
import json
import random
import sys
from datetime import UTC, date, datetime, timedelta
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"


def _load(name: str):
    if str(_JOBS) not in sys.path:
        sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location(f"refdata_job_{name}", _JOBS / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


ogf = _load("open_gap_forecast")
xc = pytest.importorskip("exchange_calendars")
CALENDARS = {"XKRX": xc.get_calendar("XKRX"), "XNYS": xc.get_calendar("XNYS")}
KR = ogf.KR_LANE


def _utc(text: str) -> datetime:
    return datetime.fromisoformat(text).astimezone(UTC)


# ── 미래 정보 금지 ───────────────────────────────────────────────────────────


def test_an_input_available_after_0800_kst_is_refused() -> None:
    cutoff = ogf.cutoff_for(KR, date(2026, 10, 26))
    assert cutoff == _utc("2026-10-26T08:00:00+09:00")
    # 미장 10-23(금) 정규장 = 10-24 05:00 KST 마감 + 15분 → 받아들인다.
    ogf.require_available("SPY 2026-10-23", ogf.bar_available_at(CALENDARS["XNYS"], date(2026, 10, 23)), cutoff)
    # 미장 10-26 세션 = 10-27 05:00 KST 마감 → 거부.
    with pytest.raises(ogf.LookAheadRefused):
        ogf.require_available("SPY 2026-10-26", ogf.bar_available_at(CALENDARS["XNYS"], date(2026, 10, 26)), cutoff)
    # 국장 대상 세션 자신의 일봉(15:45 KST) → 거부.
    with pytest.raises(ogf.LookAheadRefused):
        ogf.require_available("KOSPI 2026-10-26", ogf.bar_available_at(CALENDARS["XKRX"], date(2026, 10, 26)), cutoff)
    # 경계: 정확히 08:00 도 거부(엄격히 앞이어야 한다).
    with pytest.raises(ogf.LookAheadRefused):
        ogf.require_available("edge", cutoff, cutoff)


def test_the_builder_refuses_a_bar_dated_after_the_cutoff_even_when_the_lake_has_it() -> None:
    bar = ogf.BarRev(date(2026, 10, 26), 100.0, 101.0, 0, None, "kis_overseas_dailyprice", "HEALTHY")
    builder = ogf.FeatureBuilder(KR, CALENDARS, {"SPY": {date(2026, 10, 26): [bar]}})
    with pytest.raises(ogf.LookAheadRefused):
        builder._bar("SPY", "XNYS", date(2026, 10, 26), ogf.cutoff_for(KR, date(2026, 10, 26)), live=False, now=None)


def test_a_revision_recorded_after_the_cutoff_is_not_used_and_live_needs_a_recorded_one() -> None:
    cutoff = ogf.cutoff_for(KR, date(2026, 10, 26))
    ns = lambda text: int(_utc(text).timestamp() * 1e9)  # noqa: E731
    early = ogf.BarRev(date(2026, 10, 23), 1, 10.0, 0, ns("2026-10-24T07:00:00+09:00"), "kis", "HEALTHY")
    late = ogf.BarRev(date(2026, 10, 23), 1, 11.0, 1, ns("2026-10-26T08:00:00+09:00"), "kis", "HEALTHY")
    picked, basis = ogf.pick_asof([early, late], cutoff, live=True)
    assert (picked.revision, basis) == (0, "PIT")
    backfill = ogf.BarRev(date(2015, 1, 2), 1, 10.0, 0, ns("2026-10-03T21:00:00+09:00"), "tiingo_eod", "DEGRADED")
    assert ogf.pick_asof([backfill], ogf.cutoff_for(KR, date(2015, 1, 5)), live=True) is None
    assert ogf.pick_asof([backfill], ogf.cutoff_for(KR, date(2015, 1, 5)), live=False)[1] == "STRUCTURAL_BACKFILL"
    # live: "지금" 뒤 기록도 쓰지 않는다
    assert ogf.pick_asof([early], cutoff, live=True, now=_utc("2026-10-24T06:00:00+09:00")) is None


# ── 목표 정렬 ───────────────────────────────────────────────────────────────


def test_the_us_window_follows_the_calendars_across_holidays() -> None:
    window = lambda p, t: ogf.leader_window(KR, CALENDARS, p, t)  # noqa: E731
    assert window(date(2026, 10, 23), date(2026, 10, 26)) == [date(2026, 10, 23)]
    # 추석(국장 09-24~25 휴장): 09-28 의 창 = 미장 09-23 · 09-24 · 09-25
    assert window(date(2026, 9, 23), date(2026, 9, 28)) == [date(2026, 9, 23), date(2026, 9, 24), date(2026, 9, 25)]
    # 미 추수감사절(11-26 휴장): 국장 11-27 의 창은 비고, 11-30 의 창 = 11-27(13:00 ET 조기 마감)
    assert window(date(2026, 11, 26), date(2026, 11, 27)) == []
    assert window(date(2026, 11, 27), date(2026, 11, 30)) == [date(2026, 11, 27)]


def test_the_target_is_open_over_the_calendar_previous_close_highest_revision() -> None:
    def bar(day: str, open_: float, close: float, revision: int = 0) -> ogf.BarRev:
        return ogf.BarRev(date.fromisoformat(day), open_, close, revision, None, "kis_index_daily", "HEALTHY")

    series = {
        date(2026, 10, 21): [bar("2026-10-21", 100, 100)],
        date(2026, 10, 22): [bar("2026-10-22", 101, 110), bar("2026-10-22", 101, 120, 1)],
        date(2026, 10, 23): [bar("2026-10-23", 126, 130)],
        date(2026, 10, 27): [bar("2026-10-27", 131, 131)],  # 10-26 이 lake 에 없다 → 10-27 목표 없음
    }
    targets = ogf.gap_targets(KR, CALENDARS, series)
    assert targets[date(2026, 10, 23)] == (date(2026, 10, 22), pytest.approx(5.0))  # 126 / 120 (rev 1) - 1
    assert targets[date(2026, 10, 22)][1] == pytest.approx(1.0)
    assert date(2026, 10, 27) not in targets


# ── 합성 lake ───────────────────────────────────────────────────────────────

SYMBOLS = ("SPY", "QQQ", *ogf.SEMIS)


def _synthetic_lake(start: date, end: date, *, beta: float, seed: int = 7) -> dict[tuple[str, str, str], list[dict]]:
    """US D1 for SYMBOLS and KOSPI D1 where gap(t) = beta·spy_post(W(t)) + noise (or pure noise, beta 0)."""
    rng = random.Random(seed)
    rows: dict[tuple[str, str, str], list[dict]] = {}
    us = CALENDARS["XNYS"].sessions_in_range(start.isoformat(), end.isoformat())
    price = dict.fromkeys(SYMBOLS, 100.0)
    post: dict[date, float] = {}

    def add(market: str, instrument: str, session: date, open_: float, close: float, close_at: datetime) -> None:
        tz = "Asia/Seoul" if market == "KR" else "America/New_York"
        stamp = datetime.combine(session, datetime.min.time()).replace(tzinfo=__import__("zoneinfo").ZoneInfo(tz))
        rows.setdefault((market, instrument, session.strftime("%Y-%m")), []).append({
            "instrument_id": instrument, "ts_ns": int(stamp.timestamp() * 1e9), "open": round(open_ * 10_000),
            "close": round(close * 10_000), "price_scale": 4, "revision": 0, "quality": "HEALTHY",
            "source_id": "synthetic", "pit_available_at_ns": int((close_at + timedelta(hours=1)).timestamp() * 1e9),
        })

    for stamp in us:
        session = stamp.date()
        close_at = CALENDARS["XNYS"].session_close(session.isoformat()).to_pydatetime()
        move = rng.gauss(0, 1.0)
        for symbol in SYMBOLS:
            gap = rng.gauss(0, 0.3)
            own = move + rng.gauss(0, 0.5)
            open_ = price[symbol] * (1 + gap / 100)
            close = open_ * (1 + own / 100)
            price[symbol] = close
            add("US", symbol, session, open_, close, close_at)
            if symbol == "SPY":
                post[session] = 100 * __import__("math").log(close / open_)
    kr = [s.date() for s in CALENDARS["XKRX"].sessions_in_range(start.isoformat(), end.isoformat())]
    level = 2500.0
    first = kr[0]
    add("KR", "KOSPI", first, level, level, CALENDARS["XKRX"].session_close(first.isoformat()).to_pydatetime())
    for prev, session in itertools.pairwise(kr):
        window = ogf.leader_window(KR, CALENDARS, prev, session)
        signal = sum(post.get(s, 0.0) for s in window)  # one-session windows dominate; multi = sum of posts ≈ post
        gap = beta * signal + rng.gauss(0, 0.3)
        open_ = level * (1 + gap / 100)
        close = open_ * (1 + rng.gauss(0, 0.8) / 100)
        close_at = CALENDARS["XKRX"].session_close(session.isoformat()).to_pydatetime()
        add("KR", "KOSPI", session, open_, close, close_at)
        level = close
    return rows


def _reader(lake: dict[tuple[str, str, str], list[dict]]):
    def read_bars(root: str, market: str, tf: str, date_iso: str, instrument: str) -> dict:
        assert tf == "D1"
        return {"rows": [r for r in lake.get((market, instrument, date_iso[:7]), []) if r["instrument_id"] == instrument]}

    return read_bars


def _run(tmp_path: Path, lake: dict, now: datetime) -> dict:
    code = ogf.main(
        ["--data-root", str(tmp_path)], now=now, read_bars=_reader(lake), calendars=CALENDARS, history_start="2023-01",
    )
    assert code == 0
    return json.loads((tmp_path / "state" / "open_gap_forecast.json").read_text(encoding="utf-8"))


NOW = _utc("2025-12-01T07:40:00+09:00")  # 월 07:40 KST → 대상 2025-12-01, 미장 창 = 11-28(금)


def test_the_gap_pairs_with_its_own_window_and_a_passing_spec_forecasts(tmp_path: Path) -> None:
    lake = _synthetic_lake(date(2023, 1, 2), date(2025, 11, 28), beta=0.8)
    doc = _run(tmp_path, lake, NOW)
    assert doc["schema"] == "open_gap_forecast.v1" and doc["authority"] == "OBSERVE_ONLY"
    assert doc["status"] == "OBSERVED", doc["blank_reason"]
    assert doc["target_session"] == "2025-12-01"
    model = doc["model"]
    # 정렬: spy_post 계수가 합성 기울기 0.8 근처 — 한 세션 밀린 짝이면 0 근처가 된다.
    assert model["coefficients"]["spy_post"] + model["coefficients"].get("qqq_post", 0) + model["coefficients"].get(
        "semis_post", 0) == pytest.approx(0.8, abs=0.15)
    assert doc["interval_low"] < doc["forecast_pct"] < doc["interval_high"]
    assert 0.0 <= doc["prob_gap_up"] <= 1.0
    assert model["validation"]["passed"] is True and model["walk_forward_window"]["n"] == ogf.EVAL_SESSIONS
    assert doc["validation_summary"].startswith("과거 250세션 순차 검증(")
    assert doc["validation_summary"].endswith(f"{model['round']}차 명세 {model['spec']}")
    spy = doc["inputs_used"]["spy_post"]
    assert spy["sessions"] == ["2025-11-28"] and spy["source"] and spy["as_of"]
    assert all(b["basis"] == "PIT" for b in spy["bars"])
    # 데스크 규칙(모든 null 에 사유): 모델 블록·입력 행 안에는 null 이 없다(재지 않은 값은 키가 없다).
    def nulls(value, path="$"):
        if isinstance(value, dict):
            return [p for k, v in value.items() for p in nulls(v, f"{path}.{k}")]
        if isinstance(value, list):
            return [p for i, v in enumerate(value) for p in nulls(v, f"{path}[{i}]")]
        return [path] if value is None else []

    assert nulls(doc["model"]) == [] and nulls(doc["inputs_used"]) == []
    validation = json.loads((tmp_path / "learning" / "open_gap" / "KR_validation.json").read_text(encoding="utf-8"))
    assert [r["round"] for r in validation["rounds"]] == [1, 2]
    assert {s["id"] for r in validation["rounds"] for s in r["specs"]} == {"A", "B", "C", "E", "B2", "C2", "E2"}
    assert validation["chosen"] == model["spec"]


def test_no_forecast_when_the_walk_forward_does_not_beat_zero(tmp_path: Path) -> None:
    lake = _synthetic_lake(date(2023, 1, 2), date(2025, 11, 28), beta=0.0, seed=11)
    doc = _run(tmp_path, lake, NOW)
    assert doc["status"] == "UNAVAILABLE_VALIDATION_FAILED"
    assert doc["forecast_pct"] is None and doc["interval_low"] is None and doc["prob_gap_up"] is None
    assert "순차 검증을 통과한 명세 없음" in doc["blank_reason"]
    assert doc["validation_summary"] and doc["authority"] == "OBSERVE_ONLY"


def test_no_forecast_when_the_live_input_was_not_recorded_before_the_cutoff(tmp_path: Path) -> None:
    lake = _synthetic_lake(date(2023, 1, 2), date(2025, 11, 28), beta=0.8)
    for key, rows in lake.items():
        if key[0] == "US":
            for row in rows:
                if row["ts_ns"] >= int(_utc("2025-11-28T00:00:00-05:00").timestamp() * 1e9):
                    row["pit_available_at_ns"] = int(_utc("2025-12-01T08:30:00+09:00").timestamp() * 1e9)
    doc = _run(tmp_path, lake, NOW)
    assert doc["status"] == "UNAVAILABLE_INPUT_MISSING"
    assert doc["forecast_pct"] is None and "2025-11-28" in doc["blank_reason"]
