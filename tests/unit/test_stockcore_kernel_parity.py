"""S8 B parity — Python 원본 순수 커널 ↔ Rust `stockcore` 커널 (`plan/impl/IMP-20-KERNEL.md` §11).

3층 fixture 를 커널마다 건다.

① 손계산 — Python 출력을 gold 로 삼지 않는 값. 두 구현이 같이 틀려도 여기서 걸린다.
② Python 원본 ↔ `stockcore` 대조 — 정수·틱 결과는 exact, f64 통계는 명시 tolerance.
③ 결정론 시드 랜덤 20건 — `random.Random(20260920)`, 테스트마다 새 인스턴스라 실행 순서와 무관.

`stockcore` 미설치는 **skip 이 아니라 실패**다. 미설치를 통과로 위장하면 파이프라인이 "parity
PASS" 를 보고하면서 실제로는 아무것도 대조하지 않는다(`maturin develop --release` 선행 =
`DEVELOPMENT.md` §2).

가격 규약: Rust 커널은 정수 틱(`Fixed`)을 쓰고 Python 원본은 `float` 를 쓴다. 이 파일의 fixture 는
scale 0(정수 원) 또는 scale 2/4 의 **정확히 표현되는** 십진수만 만들어, 두 구현의 입력이 같은
실수임을 보장한다 — 입력이 갈리면 출력 차이가 포팅 결함인지 반올림인지 구분할 수 없다.
"""

from __future__ import annotations

import math
import random
from datetime import UTC, date, datetime, timedelta
from zoneinfo import ZoneInfo

import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 설치 실패는 통과가 아니라 결함이다
    pytest.fail(
        "stockcore 가 설치되어 있지 않다 — `cd rust/stock-py && "
        "VIRTUAL_ENV=<repo>/.venv maturin develop --release` 를 먼저 실행한다. "
        f"({exc})",
        pytrace=False,
    )

from stockbot.market_data.bar_integrity import daily_series_integrity as py_daily_integrity
from stockbot.market_data.bars.resample import resample_minute_bars
from stockbot.market_data.indicators.daily_indicators import (
    avg_volume as py_avg_volume,
)
from stockbot.market_data.indicators.daily_indicators import (
    bollinger_bands as py_bollinger,
)
from stockbot.market_data.indicators.daily_indicators import (
    simple_moving_average as py_sma,
)
from stockbot.market_data.indicators.daily_indicators import (
    wilder_atr as py_atr,
)
from stockbot.market_data.indicators.daily_indicators import (
    wilder_rsi as py_rsi,
)
from stockbot.market_data.market_regime import (
    compute_composite_regime as py_composite,
)
from stockbot.market_data.market_regime import (
    compute_trend_state as py_trend,
)
from stockbot.market_data.market_regime import (
    compute_volatility_state as py_vol,
)
from stockbot.market_data.sector_rs import (
    SectorMemberReturn,
    SectorRsParams,
)
from stockbot.market_data.sector_rs import (
    compute_sector_rs_map as py_sector_rs,
)
from stockbot.markets.kr.calendar.market_session import session_phase as py_kr_phase
from stockbot.markets.kr.cost_model import KrCostModel
from stockbot.markets.kr.cost_model import realized_costs_krw as py_kr_costs
from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
from stockbot.markets.kr.kr_tick import (
    is_kr_tick_aligned as py_kr_aligned,
)
from stockbot.markets.kr.kr_tick import (
    kr_tick_size as py_kr_tick,
)
from stockbot.markets.kr.kr_tick import (
    round_to_kr_tick as py_kr_round,
)
from stockbot.markets.us.calendar.us_calendar import (
    add_trading_days as py_add_trading_days,
)
from stockbot.markets.us.calendar.us_calendar import (
    trading_days_between as py_trading_days_between,
)
from stockbot.markets.us.calendar.us_calendar import (
    us_early_close_days as py_us_early,
)
from stockbot.markets.us.calendar.us_calendar import (
    us_market_holidays as py_us_holidays,
)
from stockbot.markets.us.calendar.us_session import us_session_phase as py_us_phase
from stockbot.markets.us.us_cost_model import UsCostModel
from stockbot.markets.us.us_cost_model import realized_costs_usd as py_us_costs
from stockbot.markets.us.us_tick import (
    is_us_tick_aligned as py_us_aligned,
)
from stockbot.markets.us.us_tick import (
    round_to_us_tick as py_us_round,
)
from stockbot.markets.us.us_tick import (
    us_tick_size as py_us_tick,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.quant._numeric import _norm_ppf as py_norm_ppf
from stockbot.shared.quant.candidate_grade import (
    compute_candidate_grade as py_grade,
)
from stockbot.shared.quant.candidate_grade import (
    grade_cutoffs,
    playbook_score_cut,
)
from stockbot.shared.quant.risk_metrics import (
    conditional_value_at_risk as py_cvar,
)
from stockbot.shared.quant.risk_metrics import (
    max_drawdown as py_max_drawdown,
)
from stockbot.shared.quant.risk_metrics import (
    value_at_risk as py_var,
)
from stockbot.shared.quant.setup_geometry import apply_stop_atr_floor as py_stop_floor
from stockbot.shared.quant.slippage import (
    DEFAULT_SIZE_AWARE_SLIPPAGE,
)
from stockbot.shared.quant.slippage import (
    size_aware_slippage_bps as py_size_slip,
)
from stockbot.shared.quant.slippage import (
    square_root_impact_bps as py_sqrt_impact,
)
from stockbot.shared.quant.trade_attribution import compute_mfe_mae as py_mfe_mae
from stockbot.structure.cluster import cluster_levels as py_cluster
from stockbot.structure.swings import (
    SwingParams,
)
from stockbot.structure.swings import (
    contraction_depths as py_depths,
)
from stockbot.structure.swings import (
    detect_swings as py_swings,
)
from stockbot.structure.swings import (
    nearest_swing_levels as py_nearest,
)

# 결정론 시드. 테스트마다 `random.Random(SEED)` 를 새로 만들므로 실행 순서·선택 실행과 무관하다.
SEED = 20260920
N_RANDOM = 20

# f64 통계 비교 허용오차. 두 구현은 같은 연산 순서를 쓰지만 Rust 는 정수 틱에서 f64 로 한 번
# 변환하고 Python 은 처음부터 이진 부동소수라, 마지막 자리 차이는 남는다.
REL = 1e-12
# `norm_ppf` 와 그것을 쓰는 parametric VaR/CVaR 전용. 0 근처에서 상대오차가 정의되지 않는다.
ABS = 1e-12

KST = ZoneInfo("Asia/Seoul")
ET = ZoneInfo("America/New_York")
NS_PER_DAY = 86_400_000_000_000
NS_PER_HOUR = 3_600_000_000_000
BASE_DAY = datetime(2026, 1, 5, tzinfo=UTC)

SWING_KIND = {"HIGH": "H", "LOW": "L"}


def close_to(actual: float, expected: float, *, rel: float = REL, abs_: float = 0.0) -> bool:
    return math.isclose(actual, expected, rel_tol=rel, abs_tol=abs_)


def assert_opt_close(actual, expected, *, label: str, rel: float = REL, abs_: float = 0.0) -> None:
    """`None` 은 `None` 하고만 같다 — 한쪽의 결측을 0 으로 읽지 않는다."""
    if expected is None or actual is None:
        assert actual is expected or (actual is None and expected is None), (
            f"{label}: 한쪽만 None (rust={actual!r}, python={expected!r})"
        )
        return
    assert close_to(actual, expected, rel=rel, abs_=abs_), (
        f"{label}: rust={actual!r} python={expected!r}"
    )


def make_bars(rnd: random.Random, n: int, *, start: int = 10_000) -> tuple[list[DailyBar], list[dict]]:
    """같은 정수 OHLCV 한 벌을 Python `DailyBar` 와 Rust bar dict 두 형태로 만든다."""
    py_bars: list[DailyBar] = []
    rs_bars: list[dict] = []
    price = start
    for i in range(n):
        price = max(600, price + rnd.randint(-300, 300))
        open_ = price + rnd.randint(-50, 50)
        close = price + rnd.randint(-50, 50)
        high = max(open_, close) + rnd.randint(0, 80)
        low = max(1, min(open_, close) - rnd.randint(0, 80))
        volume = rnd.randint(1_000, 500_000)
        day = BASE_DAY + timedelta(days=i)
        py_bars.append(
            DailyBar(
                date=day.strftime("%Y%m%d"),
                open=float(open_),
                high=float(high),
                low=float(low),
                close=float(close),
                volume=float(volume),
            )
        )
        rs_bars.append(
            {
                "ts_ns": int(day.timestamp()) * 1_000_000_000,
                "open": open_,
                "high": high,
                "low": low,
                "close": close,
                "volume": volume,
            }
        )
    return py_bars, rs_bars


# ── indicators ──────────────────────────────────────────────────────────────


def test_atr_hand_fixture() -> None:
    """손계산: TR = 20, 25 → seed (20+25)/2 = 22.5 → (22.5*1 + 10)/2 = 16.25."""
    rs_bars = [
        {"ts_ns": 0, "open": 100, "high": 110, "low": 90, "close": 100, "volume": 1},
        {"ts_ns": NS_PER_DAY, "open": 100, "high": 120, "low": 100, "close": 110, "volume": 1},
        {"ts_ns": 2 * NS_PER_DAY, "open": 110, "high": 130, "low": 105, "close": 120, "volume": 1},
        {"ts_ns": 3 * NS_PER_DAY, "open": 120, "high": 125, "low": 115, "close": 118, "volume": 1},
    ]
    assert stockcore.atr(rs_bars, 2, 0) == {"stat": 16.25, "price_scale": 0}
    assert stockcore.atr(rs_bars, 10, 0) is None  # 워밍업 부족 → None, 0 아님


def test_atr_parity() -> None:
    rnd = random.Random(SEED)
    computed = 0
    for _ in range(N_RANDOM):
        py_bars, rs_bars = make_bars(rnd, rnd.randint(2, 60))
        for period in (2, 14, 20):
            expected = py_atr(py_bars, period)
            actual = stockcore.atr(rs_bars, period, 0)
            if expected is None:
                assert actual is None
                continue
            assert actual is not None
            assert actual["price_scale"] == 0
            assert close_to(actual["stat"], expected)
            computed += 1
    assert computed >= N_RANDOM  # 전 건 None 이면 대조한 값이 없다


def test_avg_volume_hand_fixture_and_parity() -> None:
    rs_bars = [
        {"ts_ns": i * NS_PER_DAY, "open": 10, "high": 10, "low": 10, "close": 10, "volume": v}
        for i, v in enumerate((100, 200, 300))
    ]
    assert stockcore.avg_volume(rs_bars, 3, 0) == 200.0

    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        py_bars, bars = make_bars(rnd, rnd.randint(1, 40))
        for window in (1, 5, 20):
            assert_opt_close(
                stockcore.avg_volume(bars, window, 0),
                py_avg_volume(py_bars, window),
                label=f"avg_volume(window={window})",
            )


def test_rsi_hand_fixture() -> None:
    """손계산 경계: 손실 없는 상승 = 100.0, 완전 평탄 = 50.0 (0 이나 NaN 이 아니다)."""
    assert stockcore.rsi(list(range(100, 116)), 14, 0) == 100.0
    assert stockcore.rsi([100] * 16, 14, 0) == 50.0


def test_rsi_parity() -> None:
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        closes = [rnd.randint(500, 5_000) for _ in range(rnd.randint(2, 60))]
        for period in (2, 14):
            assert_opt_close(
                stockcore.rsi(closes, period, 0),
                py_rsi([float(c) for c in closes], period),
                label=f"rsi(period={period})",
            )


def test_sma_and_bollinger_hand_fixture() -> None:
    assert stockcore.sma([100, 110, 120], 3, 0) == 110.0
    std = math.sqrt(125.0)  # 모집단 분산 (225+25+25+225)/4 = 125
    lower, mid, upper = stockcore.bollinger([100, 110, 120, 130], 4, 2.0, 0)
    assert mid == 115.0
    assert close_to(lower, 115.0 - 2.0 * std)
    assert close_to(upper, 115.0 + 2.0 * std)


def test_sma_and_bollinger_parity() -> None:
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        closes = [rnd.randint(500, 5_000) for _ in range(rnd.randint(1, 60))]
        floats = [float(c) for c in closes]
        for window in (1, 5, 20):
            assert_opt_close(
                stockcore.sma(closes, window, 0),
                py_sma(floats, window),
                label=f"sma(window={window})",
            )
            actual = stockcore.bollinger(closes, window, 2.0, 0)
            expected = py_bollinger(floats, window, 2.0)
            if expected is None:
                assert actual is None
                continue
            assert actual is not None
            for got, want, axis in zip(actual, expected, ("lower", "mid", "upper"), strict=True):
                assert close_to(got, want), f"bollinger {axis}: {got} != {want}"


def test_true_range_hand_fixture_and_exactness() -> None:
    bar = {"ts_ns": 0, "open": 105, "high": 120, "low": 100, "close": 110, "volume": 1}
    assert stockcore.true_range(100, bar, 0) == (20, 0)  # max(20, 20, 0)
    assert stockcore.true_range(130, bar, 0) == (30, 0)  # max(20, 10, 30)


# ── tick grid ───────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("price", "tick"),
    [(1_999, 1), (4_999, 5), (19_999, 10), (49_999, 50), (199_999, 100), (499_999, 500), (500_000, 1_000)],
)
def test_kr_tick_size_hand_fixture(price: int, tick: int) -> None:
    assert stockcore.tick_size("KR", (price, 0)) == (tick, 0)


def test_kr_tick_parity() -> None:
    rnd = random.Random(SEED)
    prices = [1, 2_000, 5_000, 20_000, 50_000, 200_000, 500_000, 71_512]
    prices += [rnd.randint(1, 900_000) for _ in range(N_RANDOM)]
    for price in prices:
        assert stockcore.tick_size("KR", (price, 0)) == (py_kr_tick(float(price)), 0)
        assert stockcore.is_tick_aligned("KR", (price, 0)) is py_kr_aligned(float(price))
        for mode, direction in (("DOWN", "down"), ("UP", "up"), ("NEAREST", "nearest")):
            assert stockcore.round_to_market_tick("KR", (price, 0), mode) == (
                py_kr_round(float(price), direction),
                0,
            )


def test_us_tick_parity() -> None:
    """US 가격은 scale 4($0.0001 격자)로 표현한다 — 그보다 굵은 scale 은 Rust 가 거부한다."""
    rnd = random.Random(SEED)
    raws = [1, 9_999, 10_000, 10_001, 1_500_300, 1_500_349]
    raws += [rnd.randint(1, 5_000_000) for _ in range(N_RANDOM)]
    for raw in raws:
        price = raw / 10_000
        rs_tick, rs_scale = stockcore.tick_size("US", (raw, 4))
        assert rs_scale == 4
        assert rs_tick == round(py_us_tick(price) * 10_000)
        assert stockcore.is_tick_aligned("US", (raw, 4)) is py_us_aligned(price)
        for mode, direction in (("DOWN", "down"), ("UP", "up"), ("NEAREST", "nearest")):
            rounded, scale = stockcore.round_to_market_tick("US", (raw, 4), mode)
            assert scale == 4
            assert rounded == round(py_us_round(price, direction) * 10_000)


# ── cost ────────────────────────────────────────────────────────────────────


def test_kr_cost_parity() -> None:
    model = KrCostModel()
    for market_entry in (True, False):
        for market_exit in (True, False):
            assert close_to(
                stockcore.kr_cost_round_trip_pct(market_entry, market_exit),
                model.round_trip_pct(market_entry=market_entry, market_exit=market_exit),
            )
    # 손계산: 0.015*2 + 0.20 + 0.05*2 = 0.33 %
    assert close_to(stockcore.kr_cost_round_trip_pct(True, True), 0.33)

    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        entry = rnd.randint(1_000, 400_000)
        exit_ = rnd.randint(1_000, 400_000)
        qty = rnd.randint(1, 5_000)
        costs = stockcore.realized_costs_kr((entry, 0), (exit_, 0), qty)
        commission, tax = py_kr_costs(float(entry), float(exit_), qty, model)
        assert close_to(costs["commission"][0] / 10 ** costs["commission"][1], commission)
        assert close_to(costs["tax"][0] / 10 ** costs["tax"][1], tax)


def test_us_cost_parity() -> None:
    model = UsCostModel()
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        raw = rnd.randint(100, 2_000_000)  # scale 2 → $1.00 ~ $20,000.00
        price = raw / 100
        for market_entry in (True, False):
            assert close_to(
                stockcore.us_cost_round_trip_pct((raw, 2), market_entry, True),
                model.round_trip_pct(price=price, market_entry=market_entry, market_exit=True),
            )
        entry_raw = rnd.randint(100, 500_000)
        exit_raw = rnd.randint(100, 500_000)
        qty = rnd.randint(1, 200_000)  # TAF cap($9.79) 양쪽을 다 지나가도록 넓게
        costs = stockcore.realized_costs_us((entry_raw, 2), (exit_raw, 2), qty)
        commission, sec_fee, taf = py_us_costs(entry_raw / 100, exit_raw / 100, qty, model)
        for key, want in (("commission", commission), ("sec_fee", sec_fee), ("taf", taf)):
            got_raw, got_scale = costs[key]
            assert close_to(got_raw / 10**got_scale, want), f"{key}: {got_raw}e-{got_scale} != {want}"


# ── resample ────────────────────────────────────────────────────────────────


def make_minutes(rnd: random.Random, count: int) -> tuple[list[MinuteBar], list[dict]]:
    """09:00 KST 부터 1분 간격 봉. 두 형태가 같은 순간·같은 정수 가격을 가리킨다."""
    py_bars: list[MinuteBar] = []
    rs_bars: list[dict] = []
    session_open_utc = BASE_DAY + timedelta(hours=0)  # 2026-01-05 00:00Z = 09:00 KST
    price = 10_000
    for i in range(count):
        price = max(100, price + rnd.randint(-30, 30))
        open_ = price
        close = price + rnd.randint(-10, 10)
        high = max(open_, close) + rnd.randint(0, 15)
        low = max(1, min(open_, close) - rnd.randint(0, 15))
        volume = rnd.randint(0, 5_000)
        stamp = session_open_utc + timedelta(minutes=i)
        py_bars.append(
            MinuteBar(
                timestamp=stamp.astimezone(KST),
                open=float(open_),
                high=float(high),
                low=float(low),
                close=float(close),
                volume=float(volume),
            )
        )
        rs_bars.append(
            {
                "ts_ns": int(stamp.timestamp()) * 1_000_000_000,
                "open": open_,
                "high": high,
                "low": low,
                "close": close,
                "volume": volume,
            }
        )
    return py_bars, rs_bars


def resample_rust(
    rs_bars: list[dict], target_tf: str, session_policy: str = "EXTENDED"
) -> dict:
    """Python 원본(`resample_minute_bars`)은 받은 테이프를 거르지 않는다 = `EXTENDED`."""
    return stockcore.resample(
        rs_bars,
        0,
        "M1",
        target_tf,
        session_policy,
        "KR",
        True,  # is_trading_day — 2026-01-05(월) 정규장 테이프
        False,  # early_close
        9 * NS_PER_HOUR,  # 세션 오픈 09:00 (현지 자정 기준 offset)
        9 * NS_PER_HOUR,  # KST = UTC+9
        "LEFT",
        "START",
        0,
    )


def resample_bars(rs_bars: list[dict], target_tf: str) -> list[dict]:
    out = resample_rust(rs_bars, target_tf)
    assert out["excluded_by_policy"] == 0, "EXTENDED 는 세션 안의 봉을 하나도 거부하지 않는다"
    return out["bars"]


def test_resample_hand_fixture() -> None:
    """09:00~10:09 의 70 분봉 → 완료 버킷은 [09:00, 10:00) 하나뿐이다(형성 중 버킷 제외)."""
    _, rs_bars = make_minutes(random.Random(SEED), 70)
    rows = resample_bars(rs_bars, "H1")
    assert len(rows) == 1
    row = rows[0]
    assert row["source_bar_count"] == 60
    assert row["excluded_by_policy"] == 0
    assert row["period_minutes"] == 60
    assert row["revision"] == 0
    assert row["ts_ns"] == rs_bars[0]["ts_ns"]
    assert row["open"] == rs_bars[0]["open"]
    assert row["close"] == rs_bars[59]["close"]
    assert row["high"] == max(b["high"] for b in rs_bars[:60])
    assert row["low"] == min(b["low"] for b in rs_bars[:60])
    assert row["volume"] == sum(b["volume"] for b in rs_bars[:60])


def test_resample_session_policy_selects_and_counts() -> None:
    """정책 축(IN-0055 / IMP-20 §6)이 Python 표면까지 연결됐는지.

    09:00 부터 400 분 = 09:00~15:39. KRX 연속매매는 15:20 에 끝나므로 15:20~15:39 의
    20 봉은 `REGULAR_ONLY` 가 거부한다. 거부분은 0 으로 접히지 않고 세어 나온다.
    """
    _, rs_bars = make_minutes(random.Random(SEED), 400)
    closing_bars = 20  # 15:20~15:39

    extended = resample_rust(rs_bars, "M5", "EXTENDED")
    regular = resample_rust(rs_bars, "M5", "REGULAR_ONLY")

    assert extended["excluded_by_policy"] == 0
    assert regular["excluded_by_policy"] == closing_bars
    # 완료 버킷: EXTENDED 는 15:30 까지(15:35 버킷은 15:39 witness 로 미완), REGULAR_ONLY
    # 는 15:15 까지 — 15:20·15:25·15:30 세 버킷이 사라진다.
    assert len(extended["bars"]) - len(regular["bars"]) == 3
    # 남은 버킷은 한 봉도 달라지지 않는다(정책은 빼기만 한다).
    assert regular["bars"] == extended["bars"][: len(regular["bars"])]

    # 미지 정책은 근사하지 않고 거부한다.
    with pytest.raises(ValueError):
        resample_rust(rs_bars, "M5", "EXPLICIT")


def test_resample_parity() -> None:
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        count = rnd.randint(1, 400)
        py_bars, rs_bars = make_minutes(rnd, count)
        for target_tf, minutes in (("M5", 5), ("M15", 15), ("M30", 30), ("H1", 60)):
            expected = resample_minute_bars(py_bars, minutes)
            actual = resample_bars(rs_bars, target_tf)
            assert len(actual) == len(expected), f"{target_tf}: 버킷 수 불일치"
            for got, want in zip(actual, expected, strict=True):
                assert got["ts_ns"] == int(want.timestamp.timestamp()) * 1_000_000_000
                assert got["open"] == want.open
                assert got["high"] == want.high
                assert got["low"] == want.low
                assert got["close"] == want.close
                assert got["volume"] == want.volume
                assert got["period_minutes"] == want.period_minutes


# ── structure ───────────────────────────────────────────────────────────────


def test_cluster_levels_hand_fixture_and_parity() -> None:
    """첫값 기준 greedy: 1.00~1.05 는 한 덩어리, 1.11 은 (1.00 기준 0.11 > tol) 새 덩어리."""
    values = [1.00, 1.05, 1.11, 2.00]
    assert stockcore.cluster_levels(values, 0.1) == [[1.00, 1.05], [1.11], [2.00]]
    assert stockcore.cluster_levels([], 0.1) == []

    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        sample = sorted(round(rnd.uniform(0.0, 50.0), 4) for _ in range(rnd.randint(0, 30)))
        tol = round(rnd.uniform(0.0, 5.0), 4)
        assert stockcore.cluster_levels(sample, tol) == py_cluster(sample, tol)


def test_detect_swings_parity() -> None:
    rnd = random.Random(SEED)
    pivots = 0
    for _ in range(N_RANDOM):
        py_bars, rs_bars = make_bars(rnd, rnd.randint(2, 200))
        volumes = [int(b.volume) for b in py_bars]
        expected = py_swings(py_bars, SwingParams(), volumes=volumes)
        actual = stockcore.detect_swings(rs_bars, 0, None, volumes)
        pivots += len(expected)
        assert len(actual) == len(expected)
        for got, want in zip(actual, expected, strict=True):
            assert got["idx"] == want.idx
            assert SWING_KIND[got["kind"]] == want.kind
            assert got["price"] == (int(want.price), 0)
            assert_opt_close(got["vol_strength"], want.vol_strength, label="vol_strength")
    assert pivots > 0  # pivot 이 하나도 없으면 길이 0 == 0 만 비교한 셈이다


def test_nearest_swing_levels_and_depths_parity() -> None:
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        py_bars, rs_bars = make_bars(rnd, rnd.randint(2, 200))
        probe = int(py_bars[-1].close)
        below, above = stockcore.nearest_swing_levels(rs_bars, 0, probe)
        want_below, want_above = py_nearest(py_bars, float(probe))
        assert below == (None if want_below is None else int(want_below))
        assert above == (None if want_above is None else int(want_above))

        swings = stockcore.detect_swings(rs_bars, 0, None, None)
        got_depths = stockcore.contraction_depths(swings, 0)
        want_depths = py_depths(py_swings(py_bars, SwingParams()))
        assert len(got_depths) == len(want_depths)
        for got, want in zip(got_depths, want_depths, strict=True):
            assert close_to(got, want)


# ── calendar / session ──────────────────────────────────────────────────────

US_CALENDAR = {"market": "US", "revision": "nyse-rule-7.2"}


def dated_hours_fixture() -> dict:
    """Explicit fixture phase policy; only the regular Jan 2 bounds are exchange facts."""
    return {"pre_open": 480, "open_auction": 590, "regular_open": 600,
            "close_auction": 920, "after_hours": 940, "closed": 1200, "session_complete": 930}


def test_dated_calendar_binding_preserves_actual_open_and_rejects_ignored_overrides() -> None:
    hours = dated_hours_fixture()
    calendar = {"market": "KR", "revision": "fixture", "open_days": ["2026-01-02"],
                "range": ["2026-01-01", "2026-01-03"], "session_hours": {"2026-01-02": hours}}
    assert stockcore.calendar_session_hours(calendar, "2026-01-02") == hours
    with pytest.raises(ValueError):
        stockcore.calendar_session_hours({**US_CALENDAR, "session_hours": {"2026-01-02": hours}}, "2026-01-02")
    with pytest.raises(ValueError):
        stockcore.calendar_session_hours({**calendar, "session_hours": {"2026-01-03": hours}}, "2026-01-02")


@pytest.mark.parametrize("field,value", [("regular_open", True), ("closed", 1440),
                                            ("close_auction", 590), ("unknown", 1)])
def test_dated_calendar_binding_refuses_malformed_phase_fields(field: str, value: int) -> None:
    hours = {**dated_hours_fixture(), field: value}
    with pytest.raises((ValueError, TypeError, OverflowError)):
        stockcore.calendar_session_hours({"market": "KR", "revision": "fixture",
            "open_days": ["2026-01-02"], "range": ["2026-01-02", "2026-01-02"],
            "session_hours": {"2026-01-02": hours}}, "2026-01-02")


def test_resample_binding_accepts_the_dated_anchor_and_excludes_standard_open() -> None:
    def stamp(h: int, m: int) -> int:
        return int(datetime(2026, 1, 2, h, m, tzinfo=KST).timestamp()) * 10**9
    rows = [{"ts_ns": stamp(h, m), "open": 100, "high": 100, "low": 100,
             "close": 100, "volume": v} for h, m, v in [(9, 59, 999), (10, 0, 10), (10, 15, 20)]]
    result = stockcore.resample(rows, 0, "M1", "M15", "REGULAR_ONLY", "KR", True, False,
        10 * NS_PER_HOUR, 9 * NS_PER_HOUR, "LEFT", "START", 0, session_hours=dated_hours_fixture())
    assert result["excluded_by_policy"] == 1
    assert len(result["bars"]) == 1
    assert result["bars"][0]["ts_ns"] == stamp(10, 0)
    assert result["bars"][0]["volume"] == 10


def test_us_holiday_tables_hand_fixture() -> None:
    """손계산 경계 2026: 1/1 목(관측), Good Friday = Easter(4/5) - 2 = 4/3, 추수감사절 = 11월 4째 목 = 11/26."""
    holidays = stockcore.us_market_holidays(2026)
    assert "2026-01-01" in holidays
    assert "2026-04-03" in holidays
    assert "2026-11-26" in holidays
    # Black Friday = 추수감사절 다음날. 7/3 은 금요일이라 조기폐장 아님(7/4 토요일 관측 대상).
    assert stockcore.us_early_close_days(2026) == ["2026-11-27", "2026-12-24"]


def test_us_calendar_parity() -> None:
    for year in range(2018, 2031):
        assert stockcore.us_market_holidays(year) == sorted(
            d.isoformat() for d in py_us_holidays(year)
        )
        assert stockcore.us_early_close_days(year) == sorted(
            d.isoformat() for d in py_us_early(year)
        )

    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        start = date(2026, 1, 1) + timedelta(days=rnd.randint(0, 364))
        end = start + timedelta(days=rnd.randint(0, 120))
        assert stockcore.trading_days_between(
            US_CALENDAR, start.isoformat(), end.isoformat()
        ) == py_trading_days_between("US", start.isoformat(), end.isoformat())
        days = rnd.randint(1, 60)
        assert stockcore.add_trading_days(
            US_CALENDAR, start.isoformat(), days
        ) == py_add_trading_days("US", start.isoformat(), days)


def test_injected_day_set_keeps_unknown_out_of_closed() -> None:
    """주입 세션표의 범위 밖은 '휴장'이 아니라 미상 — 부분 집계 대신 `None` 이 나온다."""
    calendar = {
        "market": "KR",
        "revision": "xkrx-test",
        "open_days": ["2026-01-05", "2026-01-06", "2026-01-07"],
        "range": ["2026-01-05", "2026-01-07"],
    }
    assert stockcore.trading_days_between(calendar, "2026-01-05", "2026-01-07") == 2
    assert stockcore.trading_days_between(calendar, "2026-01-05", "2026-01-09") is None


def test_kr_session_phase_parity() -> None:
    rnd = random.Random(SEED)
    probes = [(8, 0), (8, 49), (8, 50), (9, 0), (15, 19), (15, 20), (15, 40), (20, 0), (23, 59)]
    probes += [(rnd.randint(0, 23), rnd.randint(0, 59)) for _ in range(N_RANDOM)]
    for hour, minute in probes:
        for is_trading_day in (True, False):
            now = datetime(2026, 1, 5, hour, minute, tzinfo=KST)
            assert stockcore.kr_session_phase(hour, minute, is_trading_day) == py_kr_phase(
                now, is_trading_day=is_trading_day
            ).value


def test_us_session_phase_parity() -> None:
    rnd = random.Random(SEED)
    probes = [(3, 59), (4, 0), (9, 29), (9, 30), (12, 59), (13, 0), (16, 0), (20, 0)]
    probes += [(rnd.randint(0, 23), rnd.randint(0, 59)) for _ in range(N_RANDOM)]
    for hour, minute in probes:
        for is_trading_day in (True, False):
            for early_close in (True, False):
                now = datetime(2026, 1, 5, hour, minute, tzinfo=ET)
                assert stockcore.us_session_phase(
                    hour, minute, is_trading_day, early_close
                ) == py_us_phase(
                    now, is_trading_day=is_trading_day, early_close=early_close
                ).value


# ── quant ───────────────────────────────────────────────────────────────────


def test_norm_ppf_hand_fixture_and_parity() -> None:
    assert abs(stockcore.norm_ppf(0.5)) <= ABS  # 중앙값 = 0
    assert math.isclose(stockcore.norm_ppf(0.975), 1.959963984540054, rel_tol=1e-9)

    rnd = random.Random(SEED)
    probes = [1e-9, 0.001, 0.05, 0.25, 0.5, 0.75, 0.95, 0.999, 1 - 1e-9]
    probes += [rnd.uniform(1e-6, 1 - 1e-6) for _ in range(N_RANDOM)]
    for p in probes:
        assert close_to(stockcore.norm_ppf(p), py_norm_ppf(p), rel=REL, abs_=ABS)

    for bad in (0.0, 1.0, -0.1, 1.1):
        with pytest.raises(ValueError):
            stockcore.norm_ppf(bad)


def test_tail_risk_parity() -> None:
    rnd = random.Random(SEED)
    computed = 0
    for _ in range(N_RANDOM):
        returns = [rnd.gauss(0.0005, 0.015) for _ in range(rnd.randint(5, 250))]
        computed += py_var(returns, 0.05, method="historical") is not None
        for alpha in (0.01, 0.05, 0.10):
            assert_opt_close(
                stockcore.value_at_risk(returns, alpha, "historical"),
                py_var(returns, alpha, method="historical"),
                label=f"VaR historical(alpha={alpha})",
            )
            assert_opt_close(
                stockcore.cvar(returns, alpha, "historical"),
                py_cvar(returns, alpha, method="historical"),
                label=f"CVaR historical(alpha={alpha})",
            )
            # parametric 은 norm_ppf 를 지나므로 절대오차 기준을 함께 쓴다.
            assert_opt_close(
                stockcore.value_at_risk(returns, alpha, "parametric"),
                py_var(returns, alpha, method="parametric"),
                label=f"VaR parametric(alpha={alpha})",
                abs_=ABS,
            )
            assert_opt_close(
                stockcore.cvar(returns, alpha, "parametric"),
                py_cvar(returns, alpha, method="parametric"),
                label=f"CVaR parametric(alpha={alpha})",
                abs_=ABS,
            )
    # 30 관측 미만은 양쪽 다 None 이라 비교가 공허해진다 — 실제로 추정된 건이 있어야 한다.
    assert computed >= N_RANDOM // 2


def test_max_drawdown_hand_fixture_and_parity() -> None:
    # 손계산: peak 110 → trough 90 = -18.18...%
    assert close_to(stockcore.max_drawdown([100.0, 110.0, 90.0, 95.0]), 20.0 / 110.0)
    assert stockcore.max_drawdown([]) == 0.0

    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        curve = []
        level = 100.0
        for _ in range(rnd.randint(1, 200)):
            level = max(1.0, level * (1.0 + rnd.gauss(0.0, 0.02)))
            curve.append(level)
        assert close_to(stockcore.max_drawdown(curve), py_max_drawdown(curve), abs_=ABS)


def test_slippage_parity() -> None:
    rnd = random.Random(SEED)
    model = DEFAULT_SIZE_AWARE_SLIPPAGE
    # 손계산: 0.5 * 200bps * sqrt(1e6/1e8) = 0.5 * 200 * 0.1 = 10 bps
    assert close_to(stockcore.square_root_impact_bps(1e6, 1e8, 200.0, 0.5), 10.0)
    for _ in range(N_RANDOM):
        notional = rnd.uniform(0.0, 5e8)
        adv = rnd.uniform(1e5, 1e10)
        sigma = rnd.uniform(0.0, 800.0)
        spread = rnd.uniform(0.0, 120.0)
        coefficient = rnd.uniform(0.0, 2.0)
        assert close_to(
            stockcore.square_root_impact_bps(notional, adv, sigma, coefficient),
            py_sqrt_impact(notional, adv, sigma, coefficient=coefficient),
        )
        for is_market_order in (True, False):
            assert close_to(
                stockcore.size_aware_slippage_bps(
                    notional, adv, sigma, spread, is_market_order
                ),
                py_size_slip(
                    notional=notional,
                    adv=adv,
                    sigma_daily_bps=sigma,
                    spread_bps=spread,
                    is_market_order=is_market_order,
                    model=model,
                ),
            )


def test_apply_stop_atr_floor_hand_fixture_and_parity() -> None:
    """손계산: entry 100.00, ATR 3.0, k 1.5 → floor = 100 - 4.5 = 95.5 < stop 99.00 → 넓힌다."""
    floor = stockcore.apply_stop_atr_floor((10_000, 2), (9_900, 2), 3.0, 1.5, "DOWN")
    assert floor == {
        "stop_stat": 95.5,
        "stop_price": (9_550, 2),
        "floored": True,
        "floor_distance": 4.5,
    }

    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        entry_raw = rnd.randint(1_000, 1_000_000)
        stop_raw = rnd.randint(1, entry_raw)
        atr = rnd.choice([None, 0.0, rnd.uniform(0.01, 50.0)])
        k = rnd.choice([0.0, rnd.uniform(0.1, 3.0)])
        got = stockcore.apply_stop_atr_floor((entry_raw, 2), (stop_raw, 2), atr, k, "DOWN")
        want = py_stop_floor(
            entry=entry_raw / 100, stop=stop_raw / 100, atr=atr, min_stop_atr=k
        )
        assert close_to(got["stop_stat"], want.stop, abs_=ABS)
        assert got["floored"] is want.widened
        assert close_to(got["floor_distance"], want.floor_distance, abs_=ABS)


def test_compute_mfe_mae_hand_fixture() -> None:
    """손계산: entry 100.00, 최고 108.00 → MFE 8%, 최저 97.00 → MAE -3%; risk 5.00 → 1.6R / -0.6R."""
    got = stockcore.compute_mfe_mae(10_000, [10_500, 10_800], [9_900, 9_700], 2, 9_500)
    assert got["mfe_pct"] == 8.0
    assert got["mae_pct"] == -3.0
    assert got["mfe_r"] == 1.6
    assert got["mae_r"] == -0.6
    assert got["mfe_bar"] == 1
    assert got["mae_bar"] == 1
    assert stockcore.compute_mfe_mae(10_000, [], [], 2, None) is None  # 전방 봉 0 → None


def test_compute_mfe_mae_parity() -> None:
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        entry = rnd.randint(1_000, 500_000)
        n = rnd.randint(1, 40)
        highs, lows = [], []
        for _ in range(n):
            mid = max(2, entry + rnd.randint(-entry // 3, entry // 3))
            lows.append(max(1, mid - rnd.randint(0, 500)))
            highs.append(mid + rnd.randint(0, 500))
        stop = rnd.choice([None, max(1, entry - rnd.randint(1, entry // 2))])
        got = stockcore.compute_mfe_mae(entry, highs, lows, 2, stop, -2.0, 10.0)
        want = py_mfe_mae(
            entry / 100,
            [h / 100 for h in highs],
            [x / 100 for x in lows],
            stop_price=None if stop is None else stop / 100,
            mae_r_floor=-2.0,
            mfe_r_cap=10.0,
        )
        assert (got is None) is (want is None)
        if want is None:
            continue
        assert close_to(got["mfe_pct"], want.mfe_pct, abs_=ABS)
        assert close_to(got["mae_pct"], want.mae_pct, abs_=ABS)
        assert_opt_close(got["mfe_r"], want.mfe_r, label="mfe_r", abs_=ABS)
        assert_opt_close(got["mae_r"], want.mae_r, label="mae_r", abs_=ABS)
        # Python 은 "극값이 진입가를 못 넘었다"를 -1 센티널로, Rust 는 None 으로 적는다.
        assert got["mfe_bar"] == (None if want.mfe_bar == -1 else want.mfe_bar)
        assert got["mae_bar"] == (None if want.mae_bar == -1 else want.mae_bar)


def test_compute_candidate_grade_parity() -> None:
    """Python 은 컷을 env 에서 읽고 Rust 는 인자로만 받는다 — 그 컷을 읽어 그대로 주입해 대조한다."""
    a_cut, b_cut = grade_cutoffs()
    playbook_cut = playbook_score_cut()
    screener = ["SCR_A", "SCR_B"]
    leaders = ["LEAD_A", "LEAD_B"]
    vocabulary = screener + leaders + ["OTHER"]

    rnd = random.Random(SEED)
    cases = [
        ([], [], None, False, None, [], None),  # 전 축 미측정 → C, axes_missing 4
        (["SCR_A"], ["t1", "t2", "t3"], 2, True, screener, leaders, 90.0),
    ]
    for _ in range(N_RANDOM):
        cases.append(
            (
                rnd.sample(vocabulary, rnd.randint(0, len(vocabulary))),
                ["t"] * rnd.randint(0, 5),
                rnd.choice([None, 0, 1, 2, 5]),
                rnd.choice([True, False]),
                rnd.choice([None, [], screener]),
                leaders,
                rnd.choice([None, float("nan"), 10.0, 50.0, 99.0]),
            )
        )
    for votes, types_, zones, measured, tags, leader_tags, score in cases:
        got = stockcore.compute_candidate_grade(
            votes, types_, zones, measured, tags, leader_tags, score, a_cut, b_cut, playbook_cut
        )
        want = py_grade(
            votes,
            types_,
            support_zone_count=zones,
            leadership_measured=measured,
            screener_tags=tags,
            leader_tags=leader_tags,
            playbook_score=score,
        )
        assert got["grade"] == want.grade
        assert got["axes_hit"] == list(want.axes_hit)
        assert got["axes_missing"] == list(want.axes_missing)
        assert got["basis"] == want.basis
        assert (
            got["measurement_contract"]["rule_version"]
            == want.measurement_contract.rule_version
        )


# ── regime ──────────────────────────────────────────────────────────────────


def assert_metrics_parity(got: dict, want: dict, *, label: str) -> None:
    assert set(got) == set(want), f"{label}: 지표 키 집합 불일치"
    for key, expected in want.items():
        if isinstance(expected, int) and not isinstance(expected, bool):
            assert got[key] == expected, f"{label}.{key}: {got[key]} != {expected}"
            continue
        assert_opt_close(got[key], expected, label=f"{label}.{key}", abs_=ABS)


def test_compute_trend_state_parity() -> None:
    """봉 수를 번갈아 준다 — 263 = 워밍업 부족(None), 300 = 실제 분류. 둘 다 대조해야 한다."""
    rnd = random.Random(SEED)
    computed = 0
    for i in range(N_RANDOM):
        py_bars, rs_bars = make_bars(rnd, 263 if i % 2 else 300)
        got = stockcore.compute_trend_state(rs_bars, 0)
        want = py_trend(py_bars)
        assert (got is None) is (want is None)
        if want is None:
            continue
        computed += 1
        state, metrics = want
        assert got["state"] == state
        assert_metrics_parity(got["metrics"], metrics.to_dict(), label="trend")
    # 전 건이 None 이면 아무것도 대조하지 않고 통과한다 — 그 거짓 위안을 여기서 막는다.
    assert computed >= N_RANDOM // 2


def test_compute_volatility_state_parity() -> None:
    rnd = random.Random(SEED)
    computed = 0
    for i in range(N_RANDOM):
        py_bars, rs_bars = make_bars(rnd, 60 if i % 2 else 300)
        for board in ("KOSPI", "KOSDAQ"):
            got = stockcore.compute_volatility_state(rs_bars, 0, board)
            want = py_vol(py_bars, board=board)
            assert (got is None) is (want is None), f"{board}: 한쪽만 None"
            if want is None:
                continue
            computed += 1
            state, metrics = want
            assert got["state"] == state
            assert_metrics_parity(got["metrics"], metrics.to_dict(), label=f"vol[{board}]")
    assert computed >= N_RANDOM


def test_compute_composite_regime_parity() -> None:
    for trend in (None, "bull", "sideways", "bear"):
        for vol in (None, "calm", "normal", "elevated", "panic"):
            assert stockcore.compute_composite_regime(trend, vol) == py_composite(trend, vol)
    assert stockcore.compute_composite_regime("bull", "calm") == "bull_calm"


# ── sector RS ───────────────────────────────────────────────────────────────


def test_compute_sector_rs_map_parity() -> None:
    rnd = random.Random(SEED)
    sectors = ["반도체", "2차전지", "바이오", "금융", "조선"]
    for _ in range(N_RANDOM):
        members = []
        for i in range(rnd.randint(0, 40)):
            members.append(
                {
                    "symbol": f"{i:06d}",
                    "sector": rnd.choice(sectors),
                    "market_cap_krw": rnd.choice(
                        [rnd.uniform(1e8, 1e13), 0.0, -1.0, float("nan")]
                    ),
                    "return_pct": rnd.choice([rnd.uniform(-20.0, 20.0), float("nan")]),
                }
            )
        got = stockcore.compute_sector_rs_map(members, None)
        want = py_sector_rs(
            [
                SectorMemberReturn(
                    symbol=m["symbol"],
                    sector=m["sector"],
                    market_cap_krw=m["market_cap_krw"],
                    return_pct=m["return_pct"],
                )
                for m in members
            ],
            SectorRsParams(),
        )
        # Rust 는 랭크 순 리스트, Python 은 삽입 순서가 곧 랭크인 dict — 순서까지 대조한다.
        assert [row["sector"] for row in got] == list(want)
        for row in got:
            signal = want[row["sector"]]
            assert row["rank"] == signal.rank
            assert row["n_sectors"] == signal.n_sectors
            assert row["member_count"] == signal.member_count
            assert row["is_leading"] is signal.is_leading
            assert row["is_lagging"] is signal.is_lagging
            assert close_to(row["cap_weighted_return_pct"], signal.cap_weighted_return_pct, abs_=ABS)
            assert close_to(row["market_return_pct"], signal.market_return_pct, abs_=ABS)
            assert close_to(row["rs_pct"], signal.rs_pct, abs_=ABS)


# ── bar integrity ───────────────────────────────────────────────────────────


def integrity_bars(sessions: list[date]) -> list[dict]:
    """세션 날짜 → KST 정오 봉. 현지 날짜가 곧 그 세션이라 Rust 가 같은 관측 집합을 본다."""
    rows = []
    for day in sessions:
        stamp = datetime(day.year, day.month, day.day, 12, 0, tzinfo=KST)
        rows.append(
            {
                "ts_ns": int(stamp.timestamp()) * 1_000_000_000,
                "open": 100,
                "high": 110,
                "low": 90,
                "close": 105,
                "volume": 1_000,
            }
        )
    return rows


def kr_calendar(sessions: list[date]) -> dict:
    return {
        "market": "KR",
        "revision": "xkrx-parity",
        "open_days": [d.isoformat() for d in sessions],
        "range": [sessions[0].isoformat(), sessions[-1].isoformat()],
    }


def assert_integrity_parity(got: dict, want, *, label: str) -> None:
    assert got["verdict"] == want.verdict.value, f"{label}: verdict"
    assert got["codes"] == list(want.codes), f"{label}: codes"
    assert got["observed_bars"] == want.observed_bars, f"{label}: observed_bars"
    assert got["expected_bars"] == want.expected_bars, f"{label}: expected_bars"
    assert got["gap_count"] == want.gap_count, f"{label}: gap_count"
    assert got["max_gap_bars"] == want.max_gap_bars, f"{label}: max_gap_bars"
    assert (got["missing_sample"] or []) == list(want.missing_sample), f"{label}: missing_sample"
    assert_opt_close(got["coverage"], want.coverage, label=f"{label}.coverage", abs_=ABS)


def test_daily_series_integrity_hand_fixture() -> None:
    """손계산: 5 영업일 중 가운데 1 결번 → GAPPED, coverage 4/5, 결번 표본 1건."""
    sessions = [date(2026, 1, 5) + timedelta(days=i) for i in range(5)]
    observed = [d for d in sessions if d != sessions[2]]
    got = stockcore.daily_series_integrity(
        integrity_bars(observed), 0, "KR", None, kr_calendar(sessions)
    )
    assert got["verdict"] == "GAPPED"
    assert got["codes"] == ["SESSION_BARS_MISSING"]
    assert got["expected_bars"] == 5
    assert got["observed_bars"] == 4
    assert got["gap_count"] == 1
    assert got["max_gap_bars"] == 1
    assert got["coverage"] == 0.8
    assert got["missing_sample"] == [sessions[2].strftime("%Y%m%d")]

    # 캘린더 부재 = 기대 봉 수 미상. 0 으로 채우지 않고 UNKNOWN 으로 남는다.
    blind = stockcore.daily_series_integrity(integrity_bars(observed), 0, "KR", None, None)
    assert blind["verdict"] == "UNKNOWN"
    assert blind["codes"] == ["EXPECTED_BARS_UNKNOWN"]
    assert blind["expected_bars"] is None


def test_daily_series_integrity_parity() -> None:
    rnd = random.Random(SEED)
    for _ in range(N_RANDOM):
        span = rnd.randint(2, 40)
        sessions = [date(2026, 1, 5) + timedelta(days=i) for i in range(span)]
        observed = [d for d in sessions if rnd.random() > 0.2] or sessions[:1]
        latest = rnd.choice([None, sessions[-1], observed[-1]])
        cutoff = rnd.choice([None, observed[-1], observed[0]])
        basis = rnd.choice([None, "adjusted", "raw", "unknown"])
        boundary = rnd.choice([True, False])
        age = rnd.choice([None, 10.0, 10_000.0])
        max_age = rnd.choice([None, 3_600.0])
        spec = {
            "latest_completed_session": None if latest is None else latest.isoformat(),
            "pit_cutoff_ns": (
                None
                if cutoff is None
                else int(
                    datetime(cutoff.year, cutoff.month, cutoff.day, 12, 0, tzinfo=KST).timestamp()
                )
                * 1_000_000_000
            ),
            "price_basis": basis,
            "price_basis_boundary": boundary,
            "age_seconds": age,
            "max_age_seconds": max_age,
        }
        for calendar, expected_sessions in ((kr_calendar(sessions), sessions), (None, None)):
            got = stockcore.daily_series_integrity(
                integrity_bars(observed), 0, "KR", spec, calendar
            )
            want = py_daily_integrity(
                observed,
                expected_sessions=expected_sessions,
                latest_completed_session=latest,
                pit_cutoff_session=cutoff,
                price_basis=basis,
                price_basis_boundary=boundary,
                age_seconds=age,
                max_age_seconds=max_age,
            )
            assert_integrity_parity(
                got, want, label=f"integrity(calendar={calendar is not None})"
            )
