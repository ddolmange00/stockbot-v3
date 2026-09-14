"""SC-2 ``scripts/run_core_screen.py`` — 캐시 조립 → 스냅샷 → forward 리포트 관통(무네트워크).

잠그는 계약:
  · 세 캐시(밸류·업종·일봉)만으로 **네트워크 0**에 산출물 2개가 나온다.
  · 모멘텀 앵커는 **거래일 캘린더**로 잡힌다(t-252 ~ t-147) — 위치 인덱스가 아니라 날짜.
  · 캐시 거래일이 모자라면 **만들지 않고 사유와 함께 exit 1**(짧은 창으로 대체 산출 금지).
  · 밸류·업종 캐시의 as-of 가 그대로 스냅샷에 각인된다(신선도를 오늘로 갈아끼우지 않는다).
  · 같은 거래일 재실행은 그날 파일을 덮어쓰고 forward 리포트는 전량 재생된다(부분 상태 없음).
"""
from __future__ import annotations

import json

import pytest
from scripts.run_core_screen import main

from stockbot.markets.kr.sources.kis_sector_master import (
    MasterRow,
    build_value_snapshot,
    save_master_cache,
    save_sector_names_cache,
    save_value_master_cache,
)
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.markets.kr.sources.krx_ohlcv_cache import (
    PRICE_BASIS_RAW,
    SOURCE_INJECTED,
    MarketOhlcvCache,
)
from stockbot.shared.contracts.core_screen import load_latest_core_screen
from stockbot.shared.paths import (
    core_screen_forward_path,
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
    market_ohlcv_cache_dir,
)

_SYMBOLS = [f"{i:06d}" for i in range(1, 41)]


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


def _write_caches(
    tmp_path, *, trading_days: int, master_asof: str | None = None
) -> list[str]:
    state_dir = tmp_path / "state"
    # 합성 거래일 캘린더(달력 공백은 무관 — 캐시에 있는 날짜의 순서가 곧 거래일이다).
    dates = [f"2025{m:02d}{d:02d}" for m in range(1, 13) for d in range(1, 29)][:trading_days]
    # 마스터 as-of 는 기본으로 **가격 캐시 마지막 거래일과 같게** 둔다 — 신선도 게이트(F2)가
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

    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(state_dir), ["KOSPI"], prefix="KR",
        by_ticker_fetch=lambda *a: {},
    )
    for step, date in enumerate(dates):
        rows = {}
        for i, code in enumerate(_SYMBOLS):
            # 종목마다 다른 추세 — 모멘텀 cross-section 이 평평하지 않게.
            close = 1_000.0 * (1.0 + 0.0005 * i * step)
            rows[code] = OhlcvSnapshotRow(
                ticker=code, open=close, high=close, low=close, close=close,
                volume=1_000.0 + i, market_cap_krw=close * 1e6,
            )
        cache.store_snapshots(
            date, rows, source=SOURCE_INJECTED,
            price_basis=PRICE_BASIS_RAW, overwrite=True,
        )
    return dates


def test_script_produces_screen_and_forward_from_caches_only(tmp_path, capsys):
    dates = _write_caches(tmp_path, trading_days=260)

    rc = main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--print-top", "3", "--top-n", "5",
    ])

    assert rc == 0
    read = load_latest_core_screen(tmp_path / "observe")
    assert read.snapshot is not None
    snapshot = read.snapshot
    # 등재일 = 캐시의 마지막 거래일 · 재무 as-of 는 캐시의 것 그대로.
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

    rc = main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
    ])

    assert rc == 1
    assert not (tmp_path / "observe" / "core_screen").exists()
    assert "백필" in capsys.readouterr().out


def test_script_refuses_without_a_value_master(tmp_path, capsys):
    rc = main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
    ])

    assert rc == 1
    assert "밸류 마스터" in capsys.readouterr().out


def test_rerun_overwrites_the_same_trading_date_and_regenerates_forward(tmp_path):
    _write_caches(tmp_path, trading_days=260)
    argv = [
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--print-top", "0", "--top-n", "5",
    ]

    assert main(argv) == 0
    assert main(argv) == 0

    files = sorted((tmp_path / "observe" / "core_screen").glob("KR_*.json"))
    assert len(files) == 1  # 같은 거래일은 한 파일
    forward = json.loads(core_screen_forward_path(tmp_path / "learning").read_text("utf-8"))
    assert forward["screen_count"] == 1


def test_forward_measures_once_the_horizon_arrives(tmp_path):
    """캐시가 더 자라면(지평 도래) 같은 스냅샷이 **재판정**된다 — 리포트는 파생물이라 전량 재생."""
    dates = _write_caches(tmp_path, trading_days=260)
    argv = [
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--print-top", "0", "--top-n", "5",
    ]
    assert main(argv) == 0
    screen_date = load_latest_core_screen(tmp_path / "observe").snapshot.trading_date

    # 등재일 이후 6 거래일을 캐시에 추가하고, 스크린은 다시 만들지 않는다(--skip-forward 없이
    # 재실행하면 새 등재일이 생기므로 forward 만 갱신되는 경로를 쓴다).
    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(tmp_path / "state"), ["KOSPI"], prefix="KR",
        by_ticker_fetch=lambda *a: {},
    )
    for offset in range(1, 7):
        date = f"20260{offset + 1:01d}01"
        step = len(dates) - 1 + offset
        rows = {}
        for i, code in enumerate(_SYMBOLS):
            # 기존 series 를 그대로 이어간다 — 점프를 주면 캐시의 corporate-action 가드가
            # 그 구간을 통째로 비워(정상 동작) 표본이 0 이 된다.
            close = 1_000.0 * (1.0 + 0.0005 * i * step)
            rows[code] = OhlcvSnapshotRow(
                ticker=code, open=close, high=close, low=close, close=close,
                volume=1_000.0 + i, market_cap_krw=close * 1e6,
            )
        cache.store_snapshots(
            date, rows, source=SOURCE_INJECTED,
            price_basis=PRICE_BASIS_RAW, overwrite=True,
        )
    assert dates[-1] < "20260201"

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
    # 가격 마지막 거래일 이후 영업일 2일 뒤로 마스터 as-of 를 민다.
    later = "20251010" if dates[-1] == "20251008" else dates[-1]
    _write_caches(tmp_path, trading_days=260, master_asof=later)

    rc = main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
    ])

    assert rc == 1
    out = capsys.readouterr().out
    assert "뒤처졌다" in out and "백필" in out
    assert not (tmp_path / "observe" / "core_screen").exists()


def test_script_allows_a_one_session_lag(tmp_path):
    """하루 차이(장마감 후 마스터 갱신)는 정상 운영 상태다 — 거부하면 매일 못 돌린다."""
    dates = _write_caches(tmp_path, trading_days=260)
    assert dates[-1] == "20251008"
    _write_caches(tmp_path, trading_days=260, master_asof="20251009")

    rc = main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--print-top", "0", "--top-n", "5",
    ])

    assert rc == 0


def test_measured_horizons_survive_when_the_screen_calendar_moves_past_them(tmp_path):
    """F17: 오래된 등재일이 스크린용 캘린더(최근 263거래일) 밖으로 밀려도 판정은 사라지지 않는다."""
    dates = _write_caches(tmp_path, trading_days=260)
    argv = [
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--print-top", "0", "--top-n", "5",
    ]
    assert main(argv) == 0
    first_screen = load_latest_core_screen(tmp_path / "observe").snapshot.trading_date

    # 거래일을 300개 더 붙여 첫 등재일을 스크린 캘린더(263) 밖으로 밀어낸다.
    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(tmp_path / "state"), ["KOSPI"], prefix="KR",
        by_ticker_fetch=lambda *a: {},
    )
    extra = [f"2026{m:02d}{d:02d}" for m in range(1, 13) for d in range(1, 29)][:300]
    for offset, date in enumerate(extra, start=1):
        step = len(dates) - 1 + offset
        rows = {
            code: OhlcvSnapshotRow(
                ticker=code, open=1_000.0 * (1.0 + 0.0005 * i * step),
                high=1_000.0 * (1.0 + 0.0005 * i * step),
                low=1_000.0 * (1.0 + 0.0005 * i * step),
                close=1_000.0 * (1.0 + 0.0005 * i * step),
                volume=1_000.0 + i, market_cap_krw=1e9,
            )
            for i, code in enumerate(_SYMBOLS)
        }
        cache.store_snapshots(
            date, rows, source=SOURCE_INJECTED,
            price_basis=PRICE_BASIS_RAW, overwrite=True,
        )
    _write_caches(tmp_path, trading_days=260, master_asof=extra[-1])

    assert main(argv) == 0

    forward = json.loads(core_screen_forward_path(tmp_path / "learning").read_text("utf-8"))
    old = next(
        (e for e in forward["evaluations"] if e["screen_date"] == first_screen), None
    )
    assert old is not None, "오래된 등재일 판정이 리포트에서 통째로 사라졌다"
    assert not old["blank_reason"], f"등재일 판정 불가로 강등됐다: {old['blank_reason']}"
    assert [h["status"] for h in old["horizons"]] == ["MEASURED", "MEASURED", "MEASURED"]


def test_snapshot_rows_carry_the_fiscal_vintage(tmp_path):
    """F3: 재무 기준일·누적 개월이 행까지 흐르고 스냅샷에 분포가 각인된다."""
    _write_caches(tmp_path, trading_days=260)
    main([
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--print-top", "0", "--top-n", "5",
    ])

    snapshot = load_latest_core_screen(tmp_path / "observe").snapshot
    assert snapshot.rows[0].fiscal_period_end == "20260331"
    assert snapshot.rows[0].months_accumulated == 3
    assert snapshot.fiscal_vintage_counts == {"2026Q1": len(_SYMBOLS)}
    assert snapshot.effective_axis_exposure["price_yield"] == pytest.approx(0.5833, abs=1e-3)
