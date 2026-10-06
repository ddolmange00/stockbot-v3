"""SC-2 ``scripts/run_core_screen.py`` — 조립 → 스냅샷 → forward 리포트 관통(무네트워크).

잠그는 계약:
  · 세 원천(밸류·업종 캐시 + lake KR D1)만으로 **네트워크 0**에 산출물 2개가 나온다.
  · 모멘텀 앵커는 **거래일 캘린더**로 잡힌다(t-252 ~ t-147) — 위치 인덱스가 아니라 날짜.
  · 거래일이 모자라면 **만들지 않고 사유와 함께 exit 1**(짧은 창으로 대체 산출 금지).
  · 밸류·업종 캐시의 as-of 가 그대로 스냅샷에 각인된다(신선도를 오늘로 갈아끼우지 않는다).
  · 같은 거래일 재실행은 그날 파일을 덮어쓰고 forward 리포트는 전량 재생된다(부분 상태 없음).

일봉은 2026-10-04(CLEAN-5)부터 per-date JSON 원장이 아니라 lake ``bars/market=KR/tf=D1`` 이다 — fixture 는
보드 적재와 같은 방식으로 임시 lake 에 커밋한다(``tests/unit/_kr_lake.seed_kr_d1``).
"""
from __future__ import annotations

import json
from datetime import date, timedelta

import pytest
from scripts.run_core_screen import main

from stockbot.markets.kr.sources.kis_sector_master import (
    MasterRow,
    build_value_snapshot,
    save_master_cache,
    save_sector_names_cache,
    save_value_master_cache,
)
from stockbot.shared.calendar_sessions import exchange_sessions
from stockbot.shared.contracts.core_screen import core_screen_dates, load_latest_core_screen
from stockbot.shared.paths import (
    core_screen_forward_path,
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
)
from tests.unit._kr_lake import seed_kr_d1

_SYMBOLS = [f"{i:06d}" for i in range(1, 41)]
_PIT = 1_700_000_000_000_000_000  # 2023-11 — every fixture row is known to the reader


def _master_row(code: str, index: int) -> MasterRow:
    """마스터 1행 — 손익/ROE 를 종목마다 다르게 줘 cross-section 이 변별 가능하게 한다."""
    return MasterRow(
        code=code,
        name=f"종목{code}",
        group_code="ST",
        sector_large="1000",
        sector_mid="1011",
        sector_small="0000",
        base_price=10_000,
        listed_shares_k=1_000,
        market_cap_100m=1_000 + index,
        revenue_100m=500 + index * 10,
        operating_profit_100m=50 + index,
        pretax_profit_100m=45 + index,
        net_income_100m=40 + index,
        roe_pct=5.0 + index * 0.1,
        fiscal_period_end="20260331",
        par_value=500,
        list_date="20100101",
        settle_month=12,
    )


def _day(text: str) -> date:
    return date(int(text[:4]), int(text[4:6]), int(text[6:]))


def _sessions_until(end: str, count: int) -> list[str]:
    """``end`` 까지의 마지막 ``count`` KRX 거래일(YYYYMMDD, 오름차순)."""
    days = exchange_sessions("KR", _day(end) - timedelta(days=count * 2 + 30), _day(end))
    return [d.strftime("%Y%m%d") for d, _close in days][-count:]


def _sessions_after(start: str, count: int) -> list[str]:
    days = exchange_sessions("KR", _day(start) + timedelta(days=1), _day(start) + timedelta(days=count * 2 + 30))
    return [d.strftime("%Y%m%d") for d, _close in days][:count]


def _close(i: int, step: int) -> float:
    # 종목마다 다른 추세 — 모멘텀 cross-section 이 평평하지 않게(점프가 없어 view 에 cut 이 없다).
    return 1_000.0 + 0.5 * i * step


def _seed_bars(tmp_path, dates: list[str], first_step: int) -> None:
    bars = {
        code: [
            [day, _close(i, step), _close(i, step), _close(i, step), _close(i, step), 1_000 + i]
            for step, day in enumerate(dates, start=first_step)
        ]
        for i, code in enumerate(_SYMBOLS)
    }
    seed_kr_d1(tmp_path / "lake" / "canonical", bars, pit_ns=_PIT, turnover=False)


def _write_caches(
    tmp_path, *, trading_days: int, master_asof: str | None = None, end: str = "20250910"
) -> list[str]:
    state_dir = tmp_path / "state"
    dates = _sessions_until(end, trading_days)
    # 마스터 as-of 는 기본으로 **가격 마지막 거래일과 같게** 둔다 — 신선도 게이트(F2)가
    # 검사하는 것이 바로 이 두 날짜의 간격이라, 어긋나면 fixture 가 게이트에 걸린다(그게 정상).
    asof = master_asof or dates[-1]
    fetched = f"{asof[:4]}-{asof[4:6]}-{asof[6:]}T05:00:00+00:00"
    markets = {"KOSPI": {code: _master_row(code, i) for i, code in enumerate(_SYMBOLS)}}
    save_master_cache(
        kis_sector_master_cache_path(state_dir), markets,
        fetched_at_utc=fetched, asof=asof,
    )
    save_sector_names_cache(
        kis_sector_names_cache_path(state_dir), {"1011": "유통"},
        fetched_at_utc=fetched, asof=asof,
    )
    save_value_master_cache(
        kis_value_master_cache_path(state_dir),
        build_value_snapshot(markets, fetched_at_utc=fetched, asof=asof),
    )
    _seed_bars(tmp_path, dates, 0)
    return dates


def _argv(tmp_path, *extra: str) -> list[str]:
    return [
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--lake-root", str(tmp_path / "lake" / "canonical"),
        "--analysis-root", str(tmp_path / "lake" / "analysis"),
        *extra,
    ]


def test_script_produces_screen_and_forward_from_disk_only(tmp_path, capsys):
    dates = _write_caches(tmp_path, trading_days=260)

    rc = main(_argv(tmp_path, "--print-top", "3", "--top-n", "5"))

    assert rc == 0
    read = load_latest_core_screen(tmp_path / "observe")
    assert read.snapshot is not None
    snapshot = read.snapshot
    # 등재일 = lake 의 마지막 거래일 · 재무 as-of 는 캐시의 것 그대로.
    assert snapshot.price_asof == dates[-1]
    assert snapshot.trading_date == f"{dates[-1][:4]}-{dates[-1][4:6]}-{dates[-1][6:]}"
    assert snapshot.value_asof == dates[-1] and snapshot.sector_asof == dates[-1]
    # 모멘텀 창 = 거래일 캘린더의 t-252 ~ t-147.
    last = len(dates) - 1
    assert snapshot.momentum_window == (dates[last - 252], dates[last - 147])
    assert snapshot.universe_count == len(_SYMBOLS)
    assert snapshot.ranked_count == len(_SYMBOLS)
    assert snapshot.rows[0].sector == "유통"
    assert snapshot.rows[0].axis_values["momentum_12_7"] is not None
    assert snapshot.rows[0].median_turnover_krw is not None

    forward = json.loads(core_screen_forward_path(tmp_path / "learning").read_text("utf-8"))
    assert forward["screen_count"] == 1
    assert [h["status"] for h in forward["evaluations"][0]["horizons"]] == [
        "PENDING", "PENDING", "PENDING",
    ]  # 등재일이 캘린더 마지막이라 전 지평 미도래(날조 금지)
    out = capsys.readouterr().out
    assert "core screen" in out and "forward 측정" in out


def test_script_refuses_when_the_calendar_is_too_short(tmp_path, capsys):
    _write_caches(tmp_path, trading_days=120)

    rc = main(_argv(tmp_path))

    assert rc == 1
    assert core_screen_dates(tmp_path / "observe") == []  # 스크린을 만들지 않았다
    assert "적재" in capsys.readouterr().out


def test_script_refuses_without_a_value_master(tmp_path, capsys):
    rc = main(_argv(tmp_path))

    assert rc == 1
    assert "밸류 마스터" in capsys.readouterr().out


def test_script_refuses_another_market(tmp_path, capsys):
    _write_caches(tmp_path, trading_days=260)

    assert main(_argv(tmp_path, "--market", "US")) == 1
    assert "KR 전용" in capsys.readouterr().out


def test_rerun_overwrites_the_same_trading_date_and_regenerates_forward(tmp_path):
    _write_caches(tmp_path, trading_days=260)
    argv = _argv(tmp_path, "--print-top", "0", "--top-n", "5")

    assert main(argv) == 0
    assert main(argv) == 0

    assert len(core_screen_dates(tmp_path / "observe")) == 1  # 같은 거래일은 한 스크린
    forward = json.loads(core_screen_forward_path(tmp_path / "learning").read_text("utf-8"))
    assert forward["screen_count"] == 1


def test_forward_measures_once_the_horizon_arrives(tmp_path):
    """lake 가 더 자라면(지평 도래) 같은 스냅샷이 **재판정**된다 — 리포트는 파생물이라 전량 재생."""
    dates = _write_caches(tmp_path, trading_days=260)
    argv = _argv(tmp_path, "--print-top", "0", "--top-n", "5")
    assert main(argv) == 0
    screen_date = load_latest_core_screen(tmp_path / "observe").snapshot.trading_date

    # 등재일 이후 6 거래일을 lake 에 더하고(기존 series 를 그대로 잇는다), 다시 돌린다.
    _seed_bars(tmp_path, _sessions_after(dates[-1], 6), len(dates))

    assert main(argv) == 0

    forward = json.loads(core_screen_forward_path(tmp_path / "learning").read_text("utf-8"))
    prior = next(e for e in forward["evaluations"] if e["screen_date"] == screen_date)
    horizon5 = next(h for h in prior["horizons"] if h["horizon_days"] == 5)
    assert horizon5["status"] == "MEASURED"
    top = next(
        c for c in horizon5["cells"]
        if c["basis"] == "CLOSE_TO_CLOSE" and c["group"] == "TOP"
    )
    assert top["n"] == 5 and top["listed"] == 5   # 표본이 통째로 빠지지 않았다
    assert top["mean_return"] is not None and top["hit_rate"] is not None
    control = next(
        c for c in horizon5["cells"]
        if c["basis"] == "CLOSE_TO_CLOSE" and c["group"] == "CONTROL"
    )
    assert control["n"] > 0
    # 합성 가격은 상위군이 더 가파르게 오르도록 만들어져 있다 — 차이가 계산되고 부호가 맞는다.
    assert horizon5["spreads"]["CLOSE_TO_CLOSE"]["mean"] == pytest.approx(
        top["mean_return"] - control["mean_return"], abs=1e-6
    )
    assert horizon5["spreads"]["CLOSE_TO_CLOSE"]["mean"] > 0


# ── F2 신선도 게이트 · F17 forward 증발 차단(2026-08-04 검수 수리) ──────────────────


def test_script_refuses_when_prices_lag_the_value_master(tmp_path, capsys):
    """재무는 오늘 것인데 가격이 2세션 이상 전이면 두 축의 as-of 가 벌어진다 — 만들지 않는다."""
    dates = _write_caches(tmp_path, trading_days=260)
    assert dates[-1] == "20250910"
    # 가격 마지막 거래일 이후 영업일 2일 뒤로 마스터 as-of 를 민다.
    _write_caches(tmp_path, trading_days=260, master_asof="20250912")

    rc = main(_argv(tmp_path))

    assert rc == 1
    out = capsys.readouterr().out
    assert "뒤처졌다" in out and "적재" in out
    assert core_screen_dates(tmp_path / "observe") == []  # 스크린을 만들지 않았다


def test_script_allows_a_one_session_lag(tmp_path):
    """하루 차이(장마감 후 마스터 갱신)는 정상 운영 상태다 — 거부하면 매일 못 돌린다."""
    dates = _write_caches(tmp_path, trading_days=260)
    assert dates[-1] == "20250910"
    _write_caches(tmp_path, trading_days=260, master_asof="20250911")

    rc = main(_argv(tmp_path, "--print-top", "0", "--top-n", "5"))

    assert rc == 0


def test_the_lag_counts_exchange_sessions_not_weekdays():
    """2026-10-02(금) 가격 · 10-06(화) 밸류 마스터 — 10-05 는 대체공휴일이라 1세션 뒤처짐(월~금이면 2)."""
    from scripts.run_core_screen import sessions_between

    assert sessions_between("20261002", "20261006") == 1
    assert sessions_between("20250910", "20250912") == 2
    assert sessions_between("20261006", "20261006") == 0
    assert sessions_between("20261006", "20261002") is None


def test_measured_horizons_survive_when_the_screen_calendar_moves_past_them(tmp_path):
    """F17: 오래된 등재일이 스크린용 캘린더(최근 263거래일) 밖으로 밀려도 판정은 사라지지 않는다."""
    dates = _write_caches(tmp_path, trading_days=260, end="20240628")
    argv = _argv(tmp_path, "--print-top", "0", "--top-n", "5")
    assert main(argv) == 0
    first_screen = load_latest_core_screen(tmp_path / "observe").snapshot.trading_date

    # 거래일을 300개 더 붙여 첫 등재일을 스크린 캘린더(263) 밖으로 밀어낸다.
    extra = _sessions_after(dates[-1], 300)
    _seed_bars(tmp_path, extra, len(dates))
    _write_caches(tmp_path, trading_days=260, master_asof=extra[-1], end="20240628")

    assert main(argv) == 0

    forward = json.loads(core_screen_forward_path(tmp_path / "learning").read_text("utf-8"))
    old = next(
        (e for e in forward["evaluations"] if e["screen_date"] == first_screen), None
    )
    assert old is not None, "오래된 등재일 판정이 리포트에서 통째로 사라졌다"
    assert not old["blank_reason"], f"등재일 판정 불가로 강등됐다: {old['blank_reason']}"
