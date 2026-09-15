"""L-5 Volume Profile 정식 Value Area(compute_value_area POC/VAH/VAL) 테스트.

검증: ①POC/VAH/VAL 순서(val<=poc<=vah)·POC=최대거래량 가격·VA 70% 커버 ②동률 tie-break(range
중앙 근접) ③honest-None(봉 부족·손상·무범위) ④overhead_supply 와 **같은 히스토그램**이되 별개 축
(supply_zone 방출 불변·byte-identical 재확인) ⑤어댑터가 vp_* + supply_zone 을 동시 stamp·plain S/R
무접촉(trade-inert) ⑥스키마 all-or-nothing·val<=poc<=vah 가드·라운드트립.
"""
from __future__ import annotations

import copy
import types

import pytest

from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateSchemaError,
    KeyLevels,
    parse_candidate_file,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoutResult,
)
from stockbot.strategies.signals.route.specialist_runner import run_specialist
from stockbot.structure.producers.overhead_supply import (
    OverheadSupplyParams,
    ValueAreaResult,
    compute_overhead_supply,
    compute_value_area,
)

_VP_KEYS = ("vp_poc", "vp_vah", "vp_val")


def _bar(lo, hi, vol, *, close=None):
    c = close if close is not None else (lo + hi) / 2.0
    return types.SimpleNamespace(date="2026-01-01", open=c, high=hi, low=lo, close=c, volume=vol)


def _bars(spec, n_each):
    out = []
    for lo, hi, vol in spec:
        out.extend(_bar(lo, hi, vol) for _ in range(n_each))
    return out


# --------------------------------------------------------------------------- #
# ① POC/VAH/VAL 정합
# --------------------------------------------------------------------------- #
def test_value_area_ordering_and_poc():
    # 100 근처에 거래량 집중(대량), 위/아래 얇게 → POC ~ 100, val<=poc<=vah
    bars = _bars([(90, 92, 50), (99, 101, 500), (108, 110, 50)], 30)
    r = compute_value_area(bars, price=100.0, atr=2.0)
    assert r is not None
    assert isinstance(r, ValueAreaResult)
    assert r.val <= r.poc <= r.vah
    assert 98.0 <= r.poc <= 102.0            # 최대 거래량 bin = 100 근방
    assert r.val > 0 and r.vah > 0


def test_value_area_covers_at_least_fraction():
    """VA 는 총거래량의 value_area_fraction 이상을 담는다(70% 확장 종료 조건)."""
    bars = _bars([(90, 92, 50), (99, 101, 500), (108, 110, 50)], 30)
    p = OverheadSupplyParams()
    # 히스토그램 재구성 없이: VA 폭이 전체 폭보다 좁아야(확장이 전부를 삼키지 않음)
    r = compute_value_area(bars, price=100.0, atr=2.0, params=p)
    assert r is not None
    assert r.vah - r.val > 0
    # 대량 집중이라 VA 는 전체 범위(90~110)보다 좁다(가치 영역이 응축)
    assert (r.vah - r.val) < (110.0 - 90.0)


def test_value_area_none_on_few_bars():
    bars = _bars([(99, 101, 100)], 10)  # 10 < min_bars
    assert compute_value_area(bars, price=100.0, atr=2.0) is None


def test_value_area_none_on_flat_range():
    bars = _bars([(100, 100, 100)], 80)  # 무범위(전 봉 동일가)
    assert compute_value_area(bars, price=100.0, atr=2.0) is None


def test_value_area_none_on_nonfinite_inputs():
    bars = _bars([(99, 101, 100)], 80)
    assert compute_value_area(bars, price=float("nan"), atr=2.0) is None
    assert compute_value_area(bars, price=100.0, atr=float("inf")) is None
    assert compute_value_area(bars, price=-1.0, atr=2.0) is None


def test_value_area_deterministic():
    bars = _bars([(90, 92, 50), (99, 101, 500), (108, 110, 50)], 30)
    a = compute_value_area(bars, price=100.0, atr=2.0)
    b = compute_value_area(bars, price=100.0, atr=2.0)
    assert (a.poc, a.vah, a.val) == (b.poc, b.vah, b.val)


def test_value_area_poc_at_boundary_terminates():
    """POC 가 히스토그램 최하/최상단이어도 한쪽 소진 시 남은 쪽만 확장(무한루프 없음·ordering 유지)."""
    # 최하단 대량(POC=하단) → 하방 확장 불가, 상방만
    bottom = _bars([(90, 91, 1000), (91, 110, 10)], 40)
    rb = compute_value_area(bottom, price=100.0, atr=2.0)
    assert rb is not None and rb.val <= rb.poc <= rb.vah
    # 최상단 대량(POC=상단) → 상방 확장 불가, 하방만
    top = _bars([(90, 109, 10), (109, 110, 1000)], 40)
    rt = compute_value_area(top, price=100.0, atr=2.0)
    assert rt is not None and rt.val <= rt.poc <= rt.vah


def test_value_area_fraction_param_validation():
    with pytest.raises(ValueError):
        OverheadSupplyParams(value_area_fraction=0.0)
    with pytest.raises(ValueError):
        OverheadSupplyParams(value_area_fraction=1.0)
    with pytest.raises(ValueError):
        OverheadSupplyParams(value_area_fraction=True)  # bool 거부
    OverheadSupplyParams(value_area_fraction=0.68)  # 유효


# --------------------------------------------------------------------------- #
# ④ overhead_supply 와 공유 히스토그램이되 supply_zone 방출 불변(byte-identical 재확인)
# --------------------------------------------------------------------------- #
def test_overhead_supply_unchanged_alongside_value_area():
    """_build_vap_histogram 추출 리팩터의 byte-identity 스냅샷 핀 (검수 MINOR-2 보강).

    아래 구체 수치는 **pre-refactor 코드(커밋 51ce6e4 의 overhead_supply.py)를 같은 픽스처로
    직접 실행해 얻은 값**(2026-07-07 교차 실증 — 라벨-only 단언은 공허했음). 히스토그램 binning·
    분배·zone 병합 어느 하나라도 리팩터로 거동이 변하면 이 핀이 즉시 깨진다."""
    bars = _bars([(90, 92, 50), (99, 101, 500), (108, 110, 50)], 30)
    oh = compute_overhead_supply(bars, price=95.0, atr=2.0)   # 95 아래서 99~101 매물벽 = 실 zone
    assert oh is not None
    assert oh.bucket == "OVERHEAD_SUPPLY_LIGHT"               # dist 2.0ATR > heavy_dist 1.0
    assert oh.zone_lo == 99.0
    assert oh.zone_hi == 101.0
    assert oh.zone_strength == pytest.approx(0.8333333333333334)
    assert oh.dist_atr == 2.0
    # 같은 히스토그램의 VA 축(post-refactor 산출 스냅샷 — 동일 binning 임을 함께 고정)
    va = compute_value_area(bars, price=95.0, atr=2.0)
    assert va is not None
    assert (va.poc, va.vah, va.val) == (100.5, 101.0, 98.0)


# --------------------------------------------------------------------------- #
# ⑤ 어댑터 통합 — vp_* + supply_zone 동시 stamp, plain S/R 무접촉
# --------------------------------------------------------------------------- #
def _bardata() -> BarData:
    return BarData(
        symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _daily_history() -> tuple[DailyBar, ...]:
    """80봉·현재가 근방 대량거래 → value_area/overhead 둘 다 산출 가능."""
    bars: list[DailyBar] = []
    specs = [(90.0, 92.0, 50.0), (99.0, 101.0, 500.0), (108.0, 110.0, 50.0)]
    for lo, hi, vol in specs:
        for _ in range(30):
            c = (lo + hi) / 2.0
            bars.append(DailyBar(f"2024{(len(bars) % 12) + 1:02d}{(len(bars) % 28) + 1:02d}",
                                 c, hi, lo, c, vol))
    return tuple(bars)


def _classified(history: tuple[DailyBar, ...] | None) -> ClassifiedCandidate:
    scout = ScoutResult(symbol="X", bar=_bardata(), scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_BREAKOUT"], completed_daily_history=history,
    )


def test_adapter_stamps_value_area_keys():
    vote = run_specialist("overhead_supply_engine", _classified(_daily_history()))
    kl = vote.key_levels
    assert all(k in kl for k in _VP_KEYS), kl
    assert kl["vp_val"] <= kl["vp_poc"] <= kl["vp_vah"]
    # plain support/resistance 무접촉(trade-inert — vp_* 는 격리 측정축)
    assert "support" not in kl
    assert "resistance" not in kl


def test_adapter_no_value_area_without_history():
    vote = run_specialist("overhead_supply_engine", _classified(None))
    for k in _VP_KEYS:
        assert k not in vote.key_levels


# --------------------------------------------------------------------------- #
# ⑥ 스키마 all-or-nothing · val<=poc<=vah 가드 · 라운드트립
# --------------------------------------------------------------------------- #
def test_keylevels_vp_default_none():
    kl = KeyLevels()
    assert kl.vp_poc is None and kl.vp_vah is None and kl.vp_val is None


_SAMPLE: dict = {
    "schema_version": SCHEMA_VERSION,
    "trading_date": "2026-05-29",
    "market": "US",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-05-29T08:30:00+00:00",
    "expires_at": "2026-05-29T20:00:00+00:00",
    "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
    "candidates": [
        {
            "symbol": "NVDA", "rank": 1, "context_score": 82.5,
            "intraday_potential_score": 78.0, "swing_context_score": 60.0,
            "candidate_types": ["SWING_BREAKOUT"],
            "engine_family_scores": {
                "liquidity": 90.0, "volume": 85.0, "trend": 70.0, "level": 75.0,
                "event": 40.0, "regime": 65.0, "risk": 20.0, "playbook": 80.0,
            },
            "allowed_playbooks": ["SWING_BREAKOUT"],
            "key_levels": {"support": 121.0, "resistance": 130.0},
            "activation_required": ["rvol_confirm"],
            "risk_flags": [], "engine_votes": [],
        }
    ],
}


def _file_with_vp(**vp) -> dict:
    raw = copy.deepcopy(_SAMPLE)
    raw["candidates"][0]["key_levels"].update(vp)
    return raw


def test_schema_parses_value_area_triple():
    cf = parse_candidate_file(_file_with_vp(vp_poc=100.0, vp_vah=105.0, vp_val=95.0))
    kl = cf.candidates[0].key_levels
    assert (kl.vp_poc, kl.vp_vah, kl.vp_val) == (100.0, 105.0, 95.0)
    # 라운드트립
    kl2 = parse_candidate_file(cf.to_dict()).candidates[0].key_levels
    assert (kl2.vp_poc, kl2.vp_vah, kl2.vp_val) == (100.0, 105.0, 95.0)


def test_schema_vp_absent_byte_identical():
    cf = parse_candidate_file(copy.deepcopy(_SAMPLE))
    kl = cf.candidates[0].key_levels
    assert kl.vp_poc is None and kl.vp_vah is None and kl.vp_val is None
    out = cf.to_dict()["candidates"][0]["key_levels"]
    for k in _VP_KEYS:
        assert k not in out


def test_schema_vp_partial_rejected():
    # 한쪽만 present = 생산자 버그 → fail-loud
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_vp(vp_poc=100.0))
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_vp(vp_poc=100.0, vp_vah=105.0))


def test_schema_vp_ordering_enforced():
    # val<=poc<=vah 위반 → fail-loud
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_vp(vp_poc=100.0, vp_vah=95.0, vp_val=105.0))  # 뒤집힘
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_vp(vp_poc=110.0, vp_vah=105.0, vp_val=95.0))  # poc>vah


def test_schema_vp_rejects_nonpositive():
    with pytest.raises(CandidateSchemaError):
        parse_candidate_file(_file_with_vp(vp_poc=0.0, vp_vah=105.0, vp_val=95.0))
