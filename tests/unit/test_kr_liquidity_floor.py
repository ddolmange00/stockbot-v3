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
from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache
from stockbot.shared.paths import kr_liquidity_floor_path, market_ohlcv_cache_dir
from stockbot.shared.utils.env_loader import Settings

_NOW = "2026-09-06T00:00:00+00:00"
_BIG_CAP = 200_000_000_000.0  # 2000억 — 시총 게이트(1000억) 통과


def _samples(days: int, values: list[float], start_day: int = 1) -> list[tuple[str, list[float]]]:
    return [(f"202609{start_day + i:02d}", sorted(values)) for i in range(days)]


def _isolated(tmp_path: Path, **extra: str) -> Settings:
    values = {"DATA_STATE_DIR": str(tmp_path / "state")}
    values.update(extra)
    return Settings(values, "test")


def _write_cache_day(cache_dir: Path, date: str, rows: dict[str, tuple[float, float]]) -> None:
    """v2 envelope per-date 파일 1개(bars + official)."""
    cache_dir.mkdir(parents=True, exist_ok=True)
    payload = {
        "version": 2,
        "source": "KRX_OPENAPI",
        "price_basis": "raw",
        "symbol_count": len(rows),
        "turnover_source": "krx_official_acc_trdval",
        "bars": {t: [100.0, 110.0, 90.0, 100.0, 1000.0] for t in rows},
        "official": {t: [turnover, cap] for t, (turnover, cap) in rows.items()},
    }
    (cache_dir / f"KR_{date}.json").write_text(json.dumps(payload), encoding="utf-8")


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
    cache_dir = market_ohlcv_cache_dir(tmp_path)
    rows = {f"{i:06d}": (4.0e9 + i, _BIG_CAP) for i in range(600)}
    _write_cache_day(cache_dir, "20260901", rows)
    # 공식 거래대금이 없는 세션(구 v1 잔존·스윕 날짜) — 근사로 대체하지 않고 건너뛴다.
    _write_cache_day(cache_dir, "20260902", {t: (math.nan, cap) for t, (_tv, cap) in rows.items()})
    # 부분 결손(횡단면 < 500) — 하한을 그 조각으로 산출하면 오염이다.
    _write_cache_day(cache_dir, "20260903", dict(list(rows.items())[:10]))
    cache = MarketOhlcvCache(cache_dir, ("KR",), prefix="KR")

    samples, skipped = universe.collect_liquidity_samples(cache, lookback_days=20)
    assert [d for d, _ in samples] == ["20260901"]
    assert skipped == 2


def test_official_cross_section_reads_nan_for_absent_cells(tmp_path: Path):
    cache_dir = market_ohlcv_cache_dir(tmp_path)
    _write_cache_day(cache_dir, "20260901", {"000001": (1.0e9, _BIG_CAP)})
    cache = MarketOhlcvCache(cache_dir, ("KR",), prefix="KR")
    assert cache.official_cross_section("20260901") == {"000001": (1.0e9, _BIG_CAP)}
    assert cache.official_cross_section("20260902") == {}  # 미캐시 → 빈 맵(날조 없음)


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
    cache_dir = market_ohlcv_cache_dir(tmp_path / "state")
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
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


# ── ⑦ 소비자 3곳 동일값 계약(이원화 금지) ──────────────────────────────────────────
def test_three_consumers_apply_one_and_the_same_floor(tmp_path: Path, monkeypatch):
    from stockbot.analysis import desk_methodology
    from stockbot.app.runtime.observe_loop import load_entry_confirm_params
    from stockbot.app.scan.scan_orchestration import _load_universe_params
    from stockbot.shared import paths as paths_mod

    state_dir = tmp_path / "state"
    settings = _isolated(tmp_path)
    cache_dir = market_ohlcv_cache_dir(state_dir)
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    produced = universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    assert produced.basis == universe.FLOOR_BASIS_QUANTILE
    assert produced.value_krw != universe.KR_MIN_TURNOVER_KRW  # 고정값과 구별되는 값이어야 유효한 검증

    # ① 스캔 유니버스 하한  ② 발화 확인 게이트(X-1 장중 거래대금)
    assert _load_universe_params(settings).min_turnover == produced.value_krw
    assert load_entry_confirm_params(settings).turnover_min == produced.value_krw

    # ③ 데스크 방법론 해설(계층 기본 state 루트를 읽는다)
    monkeypatch.setattr(paths_mod, "DATA_STATE_DIR", str(state_dir))
    desk_methodology.reset_cache()
    try:
        block = desk_methodology.build_desk_methodology()["kr_scan"]["universe"]
        assert block["min_turnover_krw"] == produced.value_krw
        assert block["liquidity_floor"]["basis"] == produced.basis
        assert block["fixed_min_turnover_krw"] == universe.KR_MIN_TURNOVER_KRW
    finally:
        desk_methodology.reset_cache()


def test_operator_env_override_still_wins_over_the_recalibrated_default(tmp_path: Path):
    from stockbot.app.runtime.observe_loop import load_entry_confirm_params
    from stockbot.app.scan.scan_orchestration import _load_universe_params

    settings = _isolated(
        tmp_path, KR_MIN_TURNOVER_KRW="3000000000", ENTRY_CONFIRM_TURNOVER_MIN="4000000000"
    )
    cache_dir = market_ohlcv_cache_dir(tmp_path / "state")
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    assert _load_universe_params(settings).min_turnover == 3_000_000_000.0
    assert load_entry_confirm_params(settings).turnover_min == 4_000_000_000.0


# ── ⑧ L1-1 잣대 공존 창: 재교정 직후 같은 프로세스가 새 값을 본다 ────────────────────
def _floor_cache_reset() -> None:
    universe.reset_liquidity_floor_cache()


def _observe_runtime_with(params) -> object:
    """``current_entry_confirm_params`` 가 읽는 최소 런타임 스텁(필드 1개만 본다)."""

    class _Obs:
        entry_confirm_params = params

    return _Obs()


def test_entry_confirm_floor_follows_a_mid_process_recalibration(tmp_path: Path):
    """부팅 1회 로드로 굳으면 월 경계에서 유니버스(새 값)와 발화 게이트(옛 값)가 갈린다.

    뮤테이션 잠금: ``current_entry_confirm_params`` 가 원장을 다시 읽지 않고 부팅값을 그대로
    돌려주면 이 단언이 red 다(구 동작 = 옛 하한 유지).
    """
    from stockbot.app.runtime.observe_loop import (
        current_entry_confirm_params,
        load_entry_confirm_params,
    )

    _floor_cache_reset()
    settings = _isolated(tmp_path)
    cache_dir = market_ohlcv_cache_dir(tmp_path / "state")
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    first = universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    booted = load_entry_confirm_params(settings)
    assert booted.turnover_min == first.value_krw
    assert current_entry_confirm_params(_observe_runtime_with(booted)).turnover_min == (
        first.value_krw
    )

    # 다음 달 세션이 들어와 하한이 재산출된다(다른 값이어야 검증이 유효).
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202609{day:02d}",
            {f"{i:06d}": (2.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    second = universe.refresh_kr_liquidity_floor(settings, now_iso="2026-10-01T00:00:00+00:00")
    assert second.value_krw != first.value_krw

    live = current_entry_confirm_params(_observe_runtime_with(booted))
    assert live.turnover_min == second.value_krw
    # 부팅 인스턴스 자체는 불변(순수 dataclass — 사본만 갈아끼운다).
    assert booted.turnover_min == first.value_krw


def test_operator_pinned_threshold_is_not_overwritten_by_the_ledger(tmp_path: Path):
    from stockbot.app.runtime.observe_loop import (
        current_entry_confirm_params,
        load_entry_confirm_params,
    )

    _floor_cache_reset()
    settings = _isolated(tmp_path, ENTRY_CONFIRM_TURNOVER_MIN="4000000000")
    cache_dir = market_ohlcv_cache_dir(tmp_path / "state")
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    produced = universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    booted = load_entry_confirm_params(settings)
    live = current_entry_confirm_params(_observe_runtime_with(booted))
    assert live.turnover_min == 4_000_000_000.0 != produced.value_krw
    # env 로 고정하지 않은 bypass 임계는 원장을 따라가되, 즉시 추격 문턱은 고정 유니버스 하한(50억)
    # 아래로 내려가지 않는다(safety S2-1) — 여기 원장값 49억 < 50억 이므로 50억×2.
    assert live.retest_bypass_turnover_krw == max(produced.value_krw, 5_000_000_000.0) * 2.0
    assert live.retest_bypass_turnover_krw == 10_000_000_000.0


def test_missing_ledger_falls_back_to_the_fixed_floor_not_a_stale_value(tmp_path: Path):
    from stockbot.app.runtime.observe_loop import current_entry_confirm_params
    from stockbot.entry.watch.entry_confirm import EntryConfirmParams

    _floor_cache_reset()
    booted = EntryConfirmParams(
        turnover_min=2_800_000_000.0,
        retest_bypass_turnover_krw=5_600_000_000.0,
        liquidity_floor_state_dir=str(tmp_path / "state"),
        liquidity_floor_derived=frozenset({"turnover_min", "retest_bypass_turnover_krw"}),
    )
    live = current_entry_confirm_params(_observe_runtime_with(booted))
    assert live.turnover_min == universe.KR_MIN_TURNOVER_KRW      # 조용한 완화 없음
    assert live.retest_bypass_turnover_krw == universe.KR_MIN_TURNOVER_KRW * 2.0


# ── ⑨ L1-5 리테스트 bypass = 적용 하한의 배수(고정 100억 폐기) ───────────────────────
def test_retest_bypass_turnover_is_derived_from_the_applied_floor(tmp_path: Path):
    from stockbot.app.runtime.observe_loop import load_entry_confirm_params
    from stockbot.entry.watch.entry_confirm import RETEST_BYPASS_TURNOVER_MULT

    _floor_cache_reset()
    settings = _isolated(tmp_path)
    cache_dir = market_ohlcv_cache_dir(tmp_path / "state")
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    produced = universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    params = load_entry_confirm_params(settings)
    assert params.retest_bypass_turnover_krw == (
        produced.value_krw * RETEST_BYPASS_TURNOVER_MULT
    )
    # 고정 100억이 남아 있으면 red(재교정값의 2배와 다르다).
    assert params.retest_bypass_turnover_krw != 10_000_000_000.0


# ── ⑩ L1-4 정책 계보: 적용 임계가 지문에 편입된다 ─────────────────────────────────
def test_applied_liquidity_policy_splits_the_config_fingerprint(tmp_path: Path):
    from stockbot.shared.utils.policy_lineage import public_config_hash

    _floor_cache_reset()
    settings = _isolated(tmp_path)
    cache_dir = market_ohlcv_cache_dir(tmp_path / "state")
    for day in range(1, 21):
        _write_cache_day(
            cache_dir, f"202608{day:02d}",
            {f"{i:06d}": (1.0e9 + i * 1.0e7, _BIG_CAP) for i in range(600)},
        )
    universe.refresh_kr_liquidity_floor(settings, now_iso=_NOW)
    applied = universe.applied_liquidity_policy(settings)
    assert applied["liquidity_floor_basis"] == universe.FLOOR_BASIS_QUANTILE
    assert applied["max_participation_pct"] == 1.0

    env_only = public_config_hash(settings)
    with_policy = public_config_hash(settings, applied)
    assert env_only != with_policy  # 원장값이 지문에 실제로 들어간다

    # 하한만 달라져도 코호트가 갈린다(같은 env·다른 잣대 = 다른 코호트).
    shifted = dict(applied)
    shifted["liquidity_floor_krw"] = float(applied["liquidity_floor_krw"]) + 1.0
    assert public_config_hash(settings, shifted) != with_policy
    # 참여율 상한도 같은 축.
    tighter = dict(applied)
    tighter["max_participation_pct"] = 0.5
    assert public_config_hash(settings, tighter) != with_policy
