"""KR 유동성 하한 재교정 — 산출·폴백·원장·소비자 동일값 계약(2026-09-06).

이 슬라이스가 지키려는 사실 3가지:

1. 하한은 **고정 절대값이 아니라 분포 분위**로 산출되고, 표본이 없거나 부족하면 고정 50억으로
   **정직 폴백**한다(조용한 완화 금지 — 완화 방향으로 폴백하면 red).
2. 원장을 쓰는 곳은 라이브 스캔 하나뿐이고, 유니버스 하한·발화 확인 게이트·데스크 해설 **세
   소비자가 같은 값**을 읽는다(이원화 금지).
3. 참여율 상한(RiskSizer)은 하한 완화의 짝이다 — 그 계약은 test_risk_sizer.py 소관.
"""
from __future__ import annotations

import json
import math
from pathlib import Path

import pytest

from stockbot.markets.kr.sources import krx_universe as universe
from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars
from stockbot.shared.paths import kr_liquidity_floor_path
from stockbot.shared.utils.env_loader import Settings
from tests.unit._kr_lake import seed_kr_d1, seed_reference

_NOW = "2026-09-06T00:00:00+00:00"
_BIG_CAP = 200_000_000_000.0  # 2000억 — 시총 게이트(1000억) 통과


def _samples(days: int, values: list[float], start_day: int = 1) -> list[tuple[str, list[float]]]:
    return [(f"202609{start_day + i:02d}", sorted(values)) for i in range(days)]


def _isolated(tmp_path: Path, **extra: str) -> Settings:
    values = {"DATA_STATE_DIR": str(tmp_path / "state")}
    values.update(extra)
    return Settings(values, "test")


def _write_cache_day(state_dir: Path, date: str, rows: dict[str, tuple[float, float]]) -> None:
    """한 세션: 봉 + 그 봉의 공식 체결대금(lake KR D1, ``turnover``) · 그날 KRX 공식 시총
    (``instrument_reference`` ``krx_openapi_daily``) — ``state_dir`` 형제 lake 에 커밋한다. NaN = 없음."""
    from stockbot.analysis import universe_inputs as ui

    lake = state_dir.parent / "lake"
    seed_kr_d1(
        lake / "canonical",
        {t: [[date, 100.0, 110.0, 90.0, 100.0, 1000, None if math.isnan(tv) else tv]]
         for t, (tv, _cap) in rows.items()},
        pit_ns=1_700_000_000_000_000_000,
    )
    refs = [
        ui.reference_row(symbol=t, market="KR", as_of_date=date, source_id=ui.SRC_KRX_DAILY,
                         values={"market_cap": cap}, ingested_at_ns=1_700_000_000_000_000_000)
        for t, (_tv, cap) in rows.items() if not math.isnan(cap)
    ]
    if refs:
        seed_reference(lake / "analysis", state_dir / "staging.sqlite", refs)


def _reader(state_dir: Path) -> KrLakeDailyBars:
    lake = state_dir.parent / "lake"
    return KrLakeDailyBars(lake / "canonical", analysis_root=lake / "analysis")


# ── ① 분위 산출 ────────────────────────────────────────────────────────────────────
def test_quantile_of_sorted_is_linear_interpolation_and_honest_on_empty():
    assert universe.quantile_of_sorted([10.0, 20.0, 30.0, 40.0, 50.0], 0.5) == 30.0
    assert universe.quantile_of_sorted([10.0, 20.0], 0.5) == 15.0
    assert math.isnan(universe.quantile_of_sorted([], 0.5))  # 0 으로 강등하지 않는다


def test_floor_is_the_median_of_daily_quantiles():
    # 세션마다 같은 분포 → 분위값도 매 세션 동일 → 중앙값이 그 값.
    values = [float(v) * 100_000_000 for v in range(1, 101)]  # 1억~100억
    floor = universe.compute_liquidity_floor(_samples(20, values), now_iso=_NOW, quantile=0.30)
    assert floor.basis == universe.FLOOR_BASIS_QUANTILE
    assert floor.value_krw == pytest.approx(universe.quantile_of_sorted(sorted(values), 0.30))
    assert floor.sample_days == 20
    assert floor.sample_first == "20260901" and floor.sample_last == "20260920"
    assert floor.cohort_symbols_median == 100.0


def test_one_frenzied_session_does_not_move_the_floor():
    """세션별 분위의 **중앙값**이라 하루의 거래대금 폭발이 하한을 끌어올리지 않는다."""
    calm = [float(v) * 100_000_000 for v in range(1, 101)]
    hot = [v * 20.0 for v in calm]
    mixed = [*_samples(19, calm), ("20260930", sorted(hot))]
    quiet = universe.compute_liquidity_floor(_samples(20, calm), now_iso=_NOW, quantile=0.30)
    noisy = universe.compute_liquidity_floor(mixed, now_iso=_NOW, quantile=0.30)
    assert noisy.value_krw == pytest.approx(quiet.value_krw)


# ── ② 폴백·클램프(조용한 완화 금지) ────────────────────────────────────────────────
def test_insufficient_sample_falls_back_to_the_fixed_floor_with_a_reason():
    floor = universe.compute_liquidity_floor(
        _samples(9, [1.0e9] * 50), now_iso=_NOW, skipped_days=4
    )
    assert floor.basis == universe.FLOOR_BASIS_FIXED_FALLBACK
    # 표본이 없다고 하한을 낮추면(= 완화 폴백) 이 단정이 red 가 된다.
    assert floor.value_krw == universe.KR_MIN_TURNOVER_KRW == 5_000_000_000
    assert math.isnan(floor.raw_quantile_krw)
    assert "표본 세션 9일" in floor.reason and "제외 4일" in floor.reason


def test_empty_sample_falls_back_and_keeps_provenance_empty_not_zero():
    floor = universe.compute_liquidity_floor([], now_iso=_NOW)
    assert floor.value_krw == universe.KR_MIN_TURNOVER_KRW
    assert floor.sample_days == 0 and floor.sample_first is None and floor.sample_last is None
    assert math.isnan(floor.cohort_symbols_median)  # 0 종목이 아니라 '표본 없음'


def test_quantile_above_the_fixed_floor_is_clamped_down_recalibration_only_widens():
    values = [1.0e10] * 100  # 전부 100억 → 분위값 100억 > 고정 50억
    floor = universe.compute_liquidity_floor(_samples(20, values), now_iso=_NOW)
    assert floor.basis == universe.FLOOR_BASIS_CLAMPED_HIGH
    assert floor.value_krw == universe.KR_MIN_TURNOVER_KRW
    assert floor.raw_quantile_krw == pytest.approx(1.0e10)  # 원값은 버리지 않는다


def test_quantile_below_the_executable_floor_is_clamped_up():
    values = [1.0e8] * 100  # 1억 — 체결가능 하한(10억) 아래
    floor = universe.compute_liquidity_floor(_samples(20, values), now_iso=_NOW)
    assert floor.basis == universe.FLOOR_BASIS_CLAMPED_LOW
    assert floor.value_krw == universe.KR_MEASUREMENT_MIN_TURNOVER_KRW == 1_000_000_000
    assert floor.raw_quantile_krw == pytest.approx(1.0e8)


# ── ③ 코호트·표본 수집(결손을 근사로 메우지 않는다) ────────────────────────────────
def test_eligible_turnovers_drops_missing_cells_and_sub_cap_names():
    cross = {
        "A": (5.0e9, _BIG_CAP),          # 통과
        "B": (math.nan, _BIG_CAP),       # 거래대금 결손 → 제외(0 으로 세지 않는다)
        "C": (7.0e9, 5.0e10),            # 시총 500억 < 1000억 → 코호트 밖
        "D": (3.0e9, math.nan),          # 시총 결손 → 제외
        "E": (0.0, _BIG_CAP),            # 거래대금 0(정지 등) → 제외
    }
    assert universe.eligible_turnovers(
        cross, min_market_cap=universe.KR_MIN_MARKET_CAP_KRW
    ) == [5.0e9]


def test_collect_samples_skips_official_less_days_and_counts_them(tmp_path: Path):
    state = tmp_path / "state"
    rows = {f"{i:06d}": (4.0e9 + i, _BIG_CAP) for i in range(600)}
    _write_cache_day(state, "20260901", rows)
    # 공식 거래대금이 없는 세션 — 근사로 대체하지 않고 건너뛴다(센다).
    _write_cache_day(state, "20260902", {t: (math.nan, cap) for t, (_tv, cap) in rows.items()})
    # 부분 결손(10 종목) — lake 판독기에게는 보드 단면이 아니라(행 수 < 기준의 절반) 세션 축에 아예
    # 오르지 않는다. JSON 원장 시절에는 세션으로 읽힌 뒤 횡단면 < 500 으로 건너뛰어졌다.
    _write_cache_day(state, "20260903", dict(list(rows.items())[:10]))

    samples, skipped = universe.collect_liquidity_samples(_reader(state), lookback_days=20)
    assert [d for d, _ in samples] == ["20260901"]
    assert skipped == 1


def test_official_cross_section_reads_nan_for_absent_cells(tmp_path: Path):
    state = tmp_path / "state"
    _write_cache_day(state, "20260901", {"000001": (1.0e9, _BIG_CAP), "000002": (math.nan, math.nan)})
    cache = _reader(state)
    cross = cache.official_cross_section("20260901")
    assert cross["000001"] == (1.0e9, _BIG_CAP)
    assert all(math.isnan(v) for v in cross["000002"])  # 결손은 NaN — 0 이나 재계산이 아니다
    assert cache.official_cross_section("20260902") == {}  # 그날 봉 없음 → 빈 맵(날조 없음)


# ── ④ 월별 재교정 판정 ─────────────────────────────────────────────────────────────
def _floor(sample_last: str, *, quantile: float = universe.KR_LIQUIDITY_FLOOR_QUANTILE):
    return universe.compute_liquidity_floor(
        [(sample_last, [2.0e9] * 100)] * 20, now_iso=_NOW, quantile=quantile
    )


def test_needs_refresh_only_when_a_new_month_of_sessions_exists():
    cfg = universe.LiquidityFloorConfig()
    floor = _floor("20260831")
    assert universe.liquidity_floor_needs_refresh(floor, cfg, "20260901") is True   # 새 달
    assert universe.liquidity_floor_needs_refresh(floor, cfg, "20260831") is False  # 같은 달
    assert universe.liquidity_floor_needs_refresh(floor, cfg, None) is False        # 표본 없음
    assert universe.liquidity_floor_needs_refresh(None, cfg, "20260831") is True    # 원장 부재


def test_needs_refresh_when_the_recipe_changed():
    floor = _floor("20260901")
    assert universe.liquidity_floor_needs_refresh(
        floor, universe.LiquidityFloorConfig(quantile=0.5), "20260901"
    ) is True
    assert universe.liquidity_floor_needs_refresh(
        floor, universe.LiquidityFloorConfig(lookback_days=60), "20260901"
    ) is True
    assert universe.liquidity_floor_needs_refresh(
        floor, universe.LiquidityFloorConfig(mode="fixed"), "20260901"
    ) is True


def test_fallback_ledger_is_reexamined_every_scan():
    """폴백으로 적힌 원장(sample_last=None)은 표본이 생겼는지 매번 다시 본다."""
    fallback = universe.compute_liquidity_floor([], now_iso=_NOW)
    assert universe.liquidity_floor_needs_refresh(
        fallback, universe.LiquidityFloorConfig(), None
    ) is True


# ── ⑤ env 설정(오타는 fail-loud) ───────────────────────────────────────────────────
def test_config_defaults_and_env_override():
    cfg = universe.load_liquidity_floor_config(Settings({}, "test"))
    assert cfg.mode == universe.KR_LIQUIDITY_FLOOR_MODE_QUANTILE
    assert cfg.quantile == universe.KR_LIQUIDITY_FLOOR_QUANTILE
    assert cfg.lookback_days == universe.KR_LIQUIDITY_LOOKBACK_DAYS
    cfg2 = universe.load_liquidity_floor_config(
        Settings({"KR_LIQUIDITY_FLOOR_MODE": "FIXED", "KR_LIQUIDITY_FLOOR_QUANTILE": "0.5",
                  "KR_LIQUIDITY_LOOKBACK_DAYS": "40"}, "test")
    )
    assert cfg2.mode == "fixed" and cfg2.quantile == 0.5 and cfg2.lookback_days == 40


@pytest.mark.parametrize("env,match", [
    ({"KR_LIQUIDITY_FLOOR_MODE": "auto"}, "quantile"),
    ({"KR_LIQUIDITY_FLOOR_QUANTILE": "0"}, "in .0, 1."),
    ({"KR_LIQUIDITY_FLOOR_QUANTILE": "1"}, "in .0, 1."),
    ({"KR_LIQUIDITY_FLOOR_QUANTILE": "nan"}, "in .0, 1."),
    ({"KR_LIQUIDITY_LOOKBACK_DAYS": "0"}, ">= 1"),
])
def test_config_rejects_typos_loudly(env, match):
    with pytest.raises(ValueError, match=match):
        universe.load_liquidity_floor_config(Settings(env, "test"))


# ── ⑥ 원장 왕복 · 판독 전용 소비자 ─────────────────────────────────────────────────
def test_refresh_writes_the_ledger_and_load_reads_the_same_value(tmp_path: Path):
    settings = _isolated(tmp_path)
    for day in range(1, 21):
        _write_cache_day(
            tmp_path / "state", f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    produced = universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    assert produced.basis == universe.FLOOR_BASIS_QUANTILE
    assert produced.sample_days == 20

    path = kr_liquidity_floor_path(tmp_path / "state")
    assert path.exists()
    assert json.loads(path.read_text(encoding="utf-8"))["schema"] == universe.LIQUIDITY_FLOOR_SCHEMA
    loaded = universe.load_kr_liquidity_floor(settings)
    assert loaded.value_krw == produced.value_krw
    assert loaded.basis == produced.basis


def test_consumers_read_the_ledger_and_never_write_it(tmp_path: Path, monkeypatch):
    """소비자 경로는 원장을 만들지 않는다 — 대시보드·테스트가 거래 임계를 흔들면 안 된다."""
    settings = _isolated(tmp_path)
    floor = universe.load_kr_liquidity_floor(settings)
    assert floor.basis == universe.FLOOR_BASIS_LEDGER_ABSENT
    assert floor.value_krw == universe.KR_MIN_TURNOVER_KRW
    assert not kr_liquidity_floor_path(tmp_path / "state").exists()


def test_fixed_mode_skips_the_ledger_entirely(tmp_path: Path):
    settings = _isolated(tmp_path, KR_LIQUIDITY_FLOOR_MODE="fixed")
    floor = universe.load_kr_liquidity_floor(settings)
    assert floor.basis == universe.FLOOR_BASIS_FIXED_MODE
    assert floor.value_krw == universe.KR_MIN_TURNOVER_KRW


def test_corrupt_ledger_is_not_silently_treated_as_a_value(tmp_path: Path):
    settings = _isolated(tmp_path)
    path = kr_liquidity_floor_path(tmp_path / "state")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    floor = universe.load_kr_liquidity_floor(settings)
    assert floor.basis == universe.FLOOR_BASIS_LEDGER_ABSENT
    assert floor.value_krw == universe.KR_MIN_TURNOVER_KRW
    # 스키마가 다른 파일도 값으로 인정하지 않는다.
    path.write_text(json.dumps({"schema": "other.v9", "value_krw": 1.0}), encoding="utf-8")
    assert universe.load_kr_liquidity_floor(settings).value_krw == universe.KR_MIN_TURNOVER_KRW
