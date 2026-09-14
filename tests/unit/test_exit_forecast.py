"""Tests for the multi-factor exit-forecast (trade/manage/exit_forecast.py).

핵심 검증(flow_V2/manage/plan.md §4): ①저거래 흔들기 생존(구조 강세가 dryup 을 덮음) ②dead-money
청산(구조·모멘텀·거래량 동반 약세) ③healthy add ④레짐 가산 bias 비대칭(bear=exit 민감↑) ⑤None
graceful degrade ⑥min_axes_for_action 단일-축 knife-edge 차단 ⑦부재 축 중립 ⑧파라미터 fail-loud.
"""
from __future__ import annotations

import dataclasses

import pytest

from stockbot.position.exit_forecast import (
    ExitForecastParams,
    ForecastLean,
    compute_exit_forecast,
)
from stockbot.position.models import ManageContext, Position, PositionState

_ENTRY = 70_000.0
_STOP0 = 69_000.0
_R = 1_000.0


def _pos(**over) -> Position:
    base = {
        "run_id": "run-fc-001", "symbol": "005930", "entry_price": _ENTRY,
        "initial_stop": _STOP0, "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY, "state": PositionState.INITIAL_RISK,
        "structure_lo": 69_200.0,
    }
    base.update(over)
    return Position(**base)


def _ctx(price: float, **over) -> ManageContext:
    base = {"last_price": price}
    base.update(over)
    return ManageContext(**base)


# ── ① 저거래 흔들기 생존 (핵심): 구조 강세 + dryup → HOLD (청산 아님) ─────────────────────
def test_shakeout_survives_low_volume_when_structure_intact():
    ctx = _ctx(
        70_500.0, vwap=70_200.0, day_high=70_800.0, day_low=70_000.0,
        rsi=55.0, rvol=0.3,  # 거래량 고갈(흔들기 signature)
    )
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.n_axes_present == 3
    assert fc.structure > 0.0        # price>vwap·structure_lo 위
    assert fc.volume < 0.0           # dryup nudge
    assert fc.lean is ForecastLean.HOLD  # 단일 축(거래량) 붕괴로 청산 안 함


# ── ② dead-money 청산: 구조·모멘텀·거래량 동반 약세 → EXIT ──────────────────────────────
def test_dead_money_exits_when_all_axes_bearish():
    ctx = _ctx(
        69_100.0, vwap=69_800.0, day_high=70_000.0, day_low=69_000.0,
        rsi=30.0, rvol=0.3,
    )
    fc = compute_exit_forecast(_pos(), ctx)  # structure_lo=69_200 → price 69_100 이탈
    assert fc.structure < 0.0
    assert fc.momentum < 0.0
    assert fc.lean is ForecastLean.EXIT


# ── ③ healthy add: 전 축 강세 → ADD ─────────────────────────────────────────────────────
def test_healthy_add_when_all_axes_strong():
    ctx = _ctx(
        71_000.0, vwap=70_300.0, day_high=71_200.0, day_low=70_000.0,
        rsi=75.0, rvol=2.5,  # surge
    )
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.structure > 0.0 and fc.momentum > 0.0 and fc.volume > 0.0
    assert fc.lean is ForecastLean.ADD


# ── ④ 레짐 가산 bias 비대칭: 같은 raw 가 sideways=HOLD·bear=EXIT ───────────────────────
_MID_BEARISH = {"vwap": 70_500.0, "day_high": 70_400.0, "day_low": 69_600.0, "rsi": 45.0, "rvol": 1.0}


def test_regime_bear_bias_tightens_exit():
    # price<vwap(-) · structure_lo 위(+) · 중간 range(0) -> 약한 음수 raw
    base = _ctx(70_050.0, **_MID_BEARISH)
    fc_side = compute_exit_forecast(_pos(), dataclasses.replace(base, regime_state="sideways"))
    fc_bear = compute_exit_forecast(_pos(), dataclasses.replace(base, regime_state="bear"))
    assert fc_side.regime_bias == 0.0
    assert fc_bear.regime_bias < 0.0
    assert fc_bear.score < fc_side.score           # bear 가 더 청산 방향
    assert fc_side.lean is ForecastLean.HOLD
    assert fc_bear.lean is ForecastLean.EXIT        # bear 가 청산 문턱을 넘김


def test_regime_bull_bias_gives_room():
    base = _ctx(70_050.0, **_MID_BEARISH)
    fc_bull = compute_exit_forecast(_pos(), dataclasses.replace(base, regime_state="bull"))
    assert fc_bull.regime_bias > 0.0
    fc_side = compute_exit_forecast(_pos(), dataclasses.replace(base, regime_state="sideways"))
    assert fc_bull.score > fc_side.score            # bull 이 더 홀드 방향


# ── ⑤ regime None graceful degrade: bias 0(레짐 무시하고 나머지로 작동) ───────────────
def test_regime_none_degrades_to_neutral():
    ctx = _ctx(70_500.0, vwap=70_200.0, day_high=70_800.0, day_low=70_000.0, rsi=55.0, rvol=1.0)
    fc = compute_exit_forecast(_pos(), ctx)  # regime_state 미지정 = None
    assert fc.regime_bias == 0.0
    assert fc.lean is ForecastLean.HOLD


# ── ⑥ min_axes_for_action: 단일 축만 있으면 강한 음수라도 HOLD(knife-edge 차단) ─────────
def test_single_axis_never_leans_even_when_bearish():
    # 구조 축만(강한 이탈), 모멘텀·거래량 부재
    ctx = _ctx(69_100.0, vwap=69_800.0)  # price<vwap·structure_lo 이탈 → 강한 음수 구조
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.n_axes_present == 1
    assert fc.score < 0.0
    assert fc.lean is ForecastLean.HOLD  # 2축 미만 → 청산 금지


def test_two_axes_can_lean():
    # 구조(강한 음수) + 모멘텀(음수) = 2축 → EXIT 허용
    ctx = _ctx(69_100.0, vwap=69_800.0, rsi=25.0)
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.n_axes_present == 2
    assert fc.lean is ForecastLean.EXIT


# ── ⑦ 부재 축 중립 / 전 축 부재 → HOLD ────────────────────────────────────────────────
def test_all_axes_absent_holds():
    fc = compute_exit_forecast(_pos(structure_lo=None), _ctx(70_500.0))
    assert fc.n_axes_present == 0
    assert fc.structure == 0.0 and fc.momentum == 0.0 and fc.volume == 0.0
    assert fc.raw_score == 0.0
    assert fc.lean is ForecastLean.HOLD


def test_non_finite_axis_inputs_treated_absent():
    ctx = _ctx(70_500.0, rsi=float("nan"), rvol=float("inf"), vwap=float("nan"))
    fc = compute_exit_forecast(_pos(structure_lo=None), ctx)
    assert fc.n_axes_present == 0
    assert fc.lean is ForecastLean.HOLD


# ── ⑧ 롱온리: 매우 약한 forecast = EXIT lean(short 로 뒤집지 않음)·score clamp ──────────
def test_long_only_extreme_bearish_clamps_and_exits():
    p = ExitForecastParams()
    ctx = _ctx(60_000.0, vwap=70_000.0, day_high=70_000.0, day_low=60_000.0, rsi=1.0, rvol=0.01)
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.score >= -p.score_clip        # clamp 하한
    assert fc.lean is ForecastLean.EXIT      # short 아님 — 청산 신호


# ── dryup soft 함 검증: dryup 단독은 healthy 구조를 못 이긴다 ─────────────────────────────
def test_dryup_is_soft_not_a_hard_reap():
    # 구조 매우 강함 + dryup → HOLD(구조가 dryup 을 덮음 = plan 흔들기 특수해)
    ctx = _ctx(71_500.0, vwap=70_500.0, day_high=71_600.0, day_low=70_000.0, rsi=60.0, rvol=0.2)
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.volume < 0.0
    assert fc.lean in (ForecastLean.HOLD, ForecastLean.ADD)  # 청산 아님


# ── attribution: raw_score = 가중합 ────────────────────────────────────────────────────
def test_raw_score_is_weighted_sum():
    p = ExitForecastParams()
    ctx = _ctx(70_500.0, vwap=70_200.0, day_high=70_800.0, day_low=70_000.0, rsi=55.0, rvol=0.3)
    fc = compute_exit_forecast(_pos(), ctx, p)
    expected = p.w_structure * fc.structure + p.w_momentum * fc.momentum + p.w_volume * fc.volume
    assert fc.raw_score == pytest.approx(expected)


# ── ⑧ 파라미터 fail-loud ───────────────────────────────────────────────────────────────
def test_params_reject_exit_thr_ge_add_thr():
    with pytest.raises(ValueError, match="exit_thr"):
        ExitForecastParams(exit_thr=1.5, add_thr=1.2)


def test_params_reject_negative_weight():
    with pytest.raises(ValueError, match="w_structure"):
        ExitForecastParams(w_structure=-0.1)


# ── M-U6 thesis-invalidation → forecast 급감 ─────────────────────────────────────────
def test_anticipatory_streak_pulls_toward_exit():
    # 구조 중립 축 부재 → 평소 HOLD. streak=confirm 이면 thesis slam → EXIT.
    ctx = _ctx(
        70_000.0, anticipatory_below_streak=3, anticipatory_confirm_polls=3,
    )
    fc = compute_exit_forecast(_pos(structure_lo=None), ctx)
    assert fc.thesis_bias < 0.0
    assert fc.lean is ForecastLean.EXIT  # thesis unlocks action despite 0 axes


def test_anticipatory_partial_streak_is_progressive():
    ctx_half = _ctx(70_500.0, vwap=70_200.0, rsi=55.0, rvol=1.0,
                    anticipatory_below_streak=1, anticipatory_confirm_polls=3)
    ctx_full = _ctx(70_500.0, vwap=70_200.0, rsi=55.0, rvol=1.0,
                    anticipatory_below_streak=3, anticipatory_confirm_polls=3)
    fc_h = compute_exit_forecast(_pos(), ctx_half)
    fc_f = compute_exit_forecast(_pos(), ctx_full)
    assert fc_f.thesis_bias < fc_h.thesis_bias <= 0.0


def test_close_confirm_break_slams_exit():
    ctx = _ctx(70_500.0, close_confirm_break=True)
    fc = compute_exit_forecast(_pos(structure_lo=None), ctx)
    assert fc.thesis_bias <= -2.0
    assert fc.lean is ForecastLean.EXIT


def test_time_dead_money_bias_without_forcing_exit_alone():
    # bars_held near stall + mfe 0 → thesis time bias 음수. 축 약하면 EXIT 가능.
    ctx = _ctx(70_100.0, bars_held=5, vwap=70_500.0, rsi=40.0, rvol=0.4)
    fc = compute_exit_forecast(_pos(high_water_price=_ENTRY), ctx)
    assert fc.thesis_bias < 0.0


def test_no_thesis_inputs_zero_bias_byte_compat():
    ctx = _ctx(70_500.0, vwap=70_200.0, day_high=70_800.0, day_low=70_000.0, rsi=55.0, rvol=1.0)
    fc = compute_exit_forecast(_pos(), ctx)
    assert fc.thesis_bias == 0.0


def test_params_reject_bool_min_axes():
    with pytest.raises(ValueError, match="min_axes_for_action"):
        ExitForecastParams(min_axes_for_action=True)


def test_params_reject_zero_rsi_scale():
    with pytest.raises(ValueError, match="rsi_scale"):
        ExitForecastParams(rsi_scale=0.0)


# ── A2 DART 호재 catalyst → conviction(ADD 쪽) 가산 bias ──────────────────────────────
def test_catalyst_none_is_byte_inert():
    # positive_catalyst_severity 미배선(None) → catalyst_bias 0·eff/lean 무영향(전 회귀 계약).
    base = _ctx(70_500.0, vwap=70_200.0, day_high=70_800.0, day_low=70_000.0, rsi=55.0, rvol=1.0)
    fc_none = compute_exit_forecast(_pos(), base)
    fc_zero = compute_exit_forecast(_pos(), dataclasses.replace(base, positive_catalyst_severity=0.0))
    assert fc_none.catalyst_bias == 0.0
    assert fc_zero.catalyst_bias == 0.0  # ≤0 severity = 무기여
    assert fc_none.score == fc_zero.score


def test_catalyst_raises_eff_toward_add_only():
    # 호재 severity>0 → catalyst_bias>0 → eff 상승(같은 축 상태에서 catalyst 있는 쪽이 더 ADD 방향).
    base = _ctx(70_800.0, vwap=70_200.0, day_high=71_000.0, day_low=70_000.0, rsi=60.0, rvol=1.5)
    fc_plain = compute_exit_forecast(_pos(), base)
    fc_cat = compute_exit_forecast(_pos(), dataclasses.replace(base, positive_catalyst_severity=30.0))
    assert fc_cat.catalyst_bias > 0.0
    assert fc_cat.score > fc_plain.score  # 호재가 eff 를 올림(ADD 쪽으로만)


def test_catalyst_cannot_bypass_min_axes():
    # 축 1개(구조만)뿐인데 강한 호재 → 여전히 HOLD(호재 단독 ADD 불가·min_axes 우회 금지 red line).
    p = ExitForecastParams()
    ctx = _ctx(71_500.0, vwap=70_000.0, positive_catalyst_severity=30.0)  # 구조 축만
    fc = compute_exit_forecast(_pos(), ctx, p)
    assert fc.n_axes_present == 1
    assert fc.catalyst_bias > 0.0
    assert fc.lean is ForecastLean.HOLD  # 2축 미만 → 호재로도 ADD 안 열림


def test_catalyst_never_creates_exit():
    # 전 축 강한 약세라 EXIT 인 상태에 호재를 얹어도 EXIT→HOLD 로 완화될 수는 있으나(eff↑) 절대
    # 새 EXIT 를 만들지 않는다(≥0 클램프라 eff 를 내리지 못함). 여기선 호재가 EXIT 를 만들지 않음을 핀.
    base = _ctx(69_100.0, vwap=69_800.0, day_high=70_000.0, day_low=69_000.0, rsi=30.0, rvol=0.3)
    fc_plain = compute_exit_forecast(_pos(), base)
    fc_cat = compute_exit_forecast(_pos(), dataclasses.replace(base, positive_catalyst_severity=30.0))
    assert fc_cat.catalyst_bias > 0.0
    assert fc_cat.score >= fc_plain.score  # catalyst 는 eff 를 올리기만(청산 방향 기여 0)


def test_catalyst_bias_capped():
    # 큰 severity 라도 catalyst_bias 는 cap(기본 0.4) 이하로 클램프.
    p = ExitForecastParams()
    ctx = _ctx(70_800.0, vwap=70_200.0, day_high=71_000.0, day_low=70_000.0, rsi=60.0, rvol=1.5,
               positive_catalyst_severity=1_000.0)  # 정규화 상한 초과
    fc = compute_exit_forecast(_pos(), ctx, p)
    assert fc.catalyst_bias == pytest.approx(p.catalyst_cap)


def test_catalyst_bias_normalized_scales_with_severity():
    # severity 클수록 catalyst_bias 크다(정규화 단조성). 자사주+30 > 무상증자+10.
    base = _ctx(70_800.0, vwap=70_200.0, day_high=71_000.0, day_low=70_000.0, rsi=60.0, rvol=1.5)
    fc_small = compute_exit_forecast(_pos(), dataclasses.replace(base, positive_catalyst_severity=10.0))
    fc_big = compute_exit_forecast(_pos(), dataclasses.replace(base, positive_catalyst_severity=30.0))
    assert 0.0 < fc_small.catalyst_bias < fc_big.catalyst_bias


def test_catalyst_non_finite_treated_absent():
    base = _ctx(70_800.0, vwap=70_200.0, day_high=71_000.0, day_low=70_000.0, rsi=60.0, rvol=1.5)
    fc = compute_exit_forecast(
        _pos(), dataclasses.replace(base, positive_catalyst_severity=float("nan"))
    )
    assert fc.catalyst_bias == 0.0


def test_params_reject_negative_w_catalyst():
    with pytest.raises(ValueError, match="w_catalyst"):
        ExitForecastParams(w_catalyst=-0.1)


def test_params_reject_zero_catalyst_scale():
    with pytest.raises(ValueError, match="catalyst_severity_scale"):
        ExitForecastParams(catalyst_severity_scale=0.0)


# ════════════ 슬라이스 A: sector_bias 축 (상황인지 컨텍스트) ════════════


class TestSectorBias:
    def _pos(self):
        from stockbot.position.models import Position, PositionState
        return Position(
            run_id="r", symbol="005930", entry_price=100.0, initial_stop=90.0,
            per_share_risk=10.0, qty_initial=10, qty_open=10, current_stop=90.0,
            high_water_price=110.0, state=PositionState.RUNNER)

    def _ctx(self, **kw):
        from stockbot.position.models import ManageContext
        base = {"last_price": 105.0, "data_ok": True, "rvol": 1.5, "rsi": 55.0,
                "vwap": 104.0, "day_high": 106.0, "day_low": 103.0}
        base.update(kw)
        return ManageContext(**base)

    def test_strong_sector_adds_positive_bias(self):
        from stockbot.position.exit_forecast import ExitForecastParams, compute_exit_forecast
        p = ExitForecastParams(w_sector=0.3, sector_cap=0.3)
        neutral = compute_exit_forecast(self._pos(), self._ctx(sector_strength=None), p)
        strong = compute_exit_forecast(self._pos(), self._ctx(sector_strength=1.0), p)
        assert strong.sector_bias == 0.3 and neutral.sector_bias == 0.0
        assert strong.score == pytest.approx(neutral.score + 0.3, abs=1e-9)

    def test_weak_sector_adds_negative_bias(self):
        from stockbot.position.exit_forecast import ExitForecastParams, compute_exit_forecast
        p = ExitForecastParams(w_sector=0.3, sector_cap=0.3)
        weak = compute_exit_forecast(self._pos(), self._ctx(sector_strength=-1.0), p)
        assert weak.sector_bias == -0.3

    def test_sector_cap_clamps(self):
        from stockbot.position.exit_forecast import ExitForecastParams, compute_exit_forecast
        p = ExitForecastParams(w_sector=1.0, sector_cap=0.3)  # w>cap
        assert compute_exit_forecast(self._pos(), self._ctx(sector_strength=1.0), p).sector_bias == 0.3

    def test_none_is_byte_inert(self):
        """sector_strength None = regime None 동형(무기여·byte-identical)."""
        from stockbot.position.exit_forecast import compute_exit_forecast
        a = compute_exit_forecast(self._pos(), self._ctx())  # 필드 미주입 = None
        b = compute_exit_forecast(self._pos(), self._ctx(sector_strength=None))
        assert a.sector_bias == 0.0 and a.lean == b.lean and a.score == b.score

    def test_sector_alone_cannot_flip_lean_below_min_axes(self):
        """단일 축 + 강섹터 = action_ok 미충족이면 HOLD(min_axes 우회 금지·knife-edge 차단)."""
        from stockbot.position.exit_forecast import (
            ExitForecastParams,
            ForecastLean,
            compute_exit_forecast,
        )
        p = ExitForecastParams(w_sector=0.3, sector_cap=0.3, add_thr=0.2)  # 낮은 문턱
        # 축 1개만(momentum·rsi) — structure/volume 결측 유도: vwap/day 제거
        from stockbot.position.models import ManageContext
        ctx = ManageContext(last_price=105.0, data_ok=True, rsi=55.0, sector_strength=1.0)
        fc = compute_exit_forecast(self._pos(), ctx, p)
        # 강섹터 bias 가 eff 를 add_thr 위로 올려도 n_axes<2 면 HOLD
        assert fc.n_axes_present < 2 and fc.lean == ForecastLean.HOLD

    def test_sector_is_margin_tiebreaker_when_axes_present(self):
        """owner 요구(feedback-context-situational): 애매한 경계에서만 tiebreaker. 다축(n>=2)이
        이미 충족된 상태에서 eff 가 add_thr 바로 아래일 때 강섹터가 ADD 로 tip / 중립섹터는 HOLD.
        min_axes 우회가 아님(축은 이미 존재) — 순수 margin 이동."""
        from stockbot.position.exit_forecast import (
            ExitForecastParams,
            ForecastLean,
            compute_exit_forecast,
        )
        base = compute_exit_forecast(
            self._pos(), self._ctx(sector_strength=None),
            ExitForecastParams(w_sector=0.3, sector_cap=0.3),
        )
        assert base.n_axes_present >= 2  # 경계 조건: 축은 이미 충족(우회 아님)
        # add_thr 를 중립 score 바로 위(+0.15)로 → 중립(=base.score)=미달, 강섹터(+0.3)=초과
        p = ExitForecastParams(w_sector=0.3, sector_cap=0.3, add_thr=base.score + 0.15)
        neutral = compute_exit_forecast(self._pos(), self._ctx(sector_strength=None), p)
        strong = compute_exit_forecast(self._pos(), self._ctx(sector_strength=1.0), p)
        assert neutral.lean is not ForecastLean.ADD
        assert strong.lean is ForecastLean.ADD

    def test_normalize_sector_strength(self):
        from stockbot.market_data.sector_rs import SectorRsSignal, normalize_sector_strength

        def sig(rank, n):
            return SectorRsSignal(sector="s", cap_weighted_return_pct=0.0,
                                  market_return_pct=0.0, rs_pct=0.0, rank=rank, n_sectors=n,
                                  member_count=5, is_leading=False, is_lagging=False)
        assert normalize_sector_strength(sig(1, 28)) == 1.0       # 최강
        assert normalize_sector_strength(sig(28, 28)) == -1.0     # 최약
        assert normalize_sector_strength(sig(14, 27)) == pytest.approx(0.0, abs=0.05)  # 중앙 근방
        assert normalize_sector_strength(None) is None
        assert normalize_sector_strength(sig(1, 1)) is None       # 비교 불가
        # safety-audit finding A 봉합: n < min_sectors_for_rank(3) = None — is_leading rankable
        # 자격과 동일 하한(2섹터 유니버스에서 "비-leading" 이 풀 ±1 강도 받는 불일치 차단).
        assert normalize_sector_strength(sig(1, 2)) is None
        assert normalize_sector_strength(sig(2, 2)) is None
        assert normalize_sector_strength(sig(1, 3)) == 1.0        # 하한 경계(n=3)는 유효


# ── 슬라이스 C: 뉴스 velocity → catalyst 채널 합류(OR=max·≥0 only·plan §5-C) ────────────
class TestVelocityCatalyst:
    def _base(self, **kw):
        b = _ctx(70_800.0, vwap=70_200.0, day_high=71_000.0, day_low=70_000.0,
                 rsi=60.0, rvol=1.5)
        return dataclasses.replace(b, **kw)

    def test_fresh_surge_contributes_as_weakest_dart_tier(self):
        # surge + fresh age = severity 10 prior — DART 무상증자(+10)와 동일 bias.
        fc_vel = compute_exit_forecast(
            _pos(), self._base(news_velocity_surge=True, news_catalyst_age_sec=600.0))
        fc_dart10 = compute_exit_forecast(
            _pos(), self._base(positive_catalyst_severity=10.0))
        assert fc_vel.catalyst_bias > 0.0
        assert fc_vel.catalyst_bias == pytest.approx(fc_dart10.catalyst_bias)

    def test_stale_age_is_inert(self):
        p = ExitForecastParams()
        fc = compute_exit_forecast(
            _pos(), self._base(news_velocity_surge=True,
                               news_catalyst_age_sec=p.velocity_catalyst_max_age_sec + 1.0))
        assert fc.catalyst_bias == 0.0

    def test_age_none_unverifiable_is_inert(self):
        # 나이 미상 = 신선도 검증 불가 = 무기여(CatalystConfirm NA 동형 보수측).
        fc = compute_exit_forecast(
            _pos(), self._base(news_velocity_surge=True, news_catalyst_age_sec=None))
        assert fc.catalyst_bias == 0.0

    def test_no_surge_age_alone_is_inert(self):
        fc = compute_exit_forecast(
            _pos(), self._base(news_velocity_surge=False, news_catalyst_age_sec=600.0))
        assert fc.catalyst_bias == 0.0

    def test_join_is_max_not_sum(self):
        # DART 30 + velocity 10 → max=30(가산 아님·이중계상 방지): DART 단독과 bias 동일.
        both = compute_exit_forecast(
            _pos(), self._base(positive_catalyst_severity=30.0,
                               news_velocity_surge=True, news_catalyst_age_sec=600.0))
        dart_only = compute_exit_forecast(
            _pos(), self._base(positive_catalyst_severity=30.0))
        assert both.catalyst_bias == pytest.approx(dart_only.catalyst_bias)
        # 약한 DART(5) + velocity(10) → velocity 가 이김(max).
        weak_dart = compute_exit_forecast(
            _pos(), self._base(positive_catalyst_severity=5.0,
                               news_velocity_surge=True, news_catalyst_age_sec=600.0))
        vel_only = compute_exit_forecast(
            _pos(), self._base(news_velocity_surge=True, news_catalyst_age_sec=600.0))
        assert weak_dart.catalyst_bias == pytest.approx(vel_only.catalyst_bias)

    def test_severity_zero_disables_channel(self):
        p = ExitForecastParams(velocity_catalyst_severity=0.0)
        fc = compute_exit_forecast(
            _pos(), self._base(news_velocity_surge=True, news_catalyst_age_sec=600.0), p)
        assert fc.catalyst_bias == 0.0

    def test_velocity_cannot_bypass_min_axes(self):
        # 축 1개 + fresh surge → 여전히 HOLD(catalyst 채널 계약 승계 — min_axes 우회 금지).
        ctx = _ctx(71_500.0, vwap=70_000.0,
                   news_velocity_surge=True, news_catalyst_age_sec=600.0)
        fc = compute_exit_forecast(_pos(), ctx)
        assert fc.n_axes_present == 1 and fc.catalyst_bias > 0.0
        assert fc.lean is ForecastLean.HOLD

    def test_max_age_prior_matches_activation_ssot(self):
        # 드리프트 가드: 관리측 신선도 상한 prior == activation CatalystConfirm 상한 prior(이원화 방지).
        from stockbot.entry.activation.conditions import ActivationParams
        from stockbot.position.models import ManageParams
        assert (ExitForecastParams().velocity_catalyst_max_age_sec
                == ManageParams().velocity_catalyst_max_age_sec
                == ActivationParams().catalyst_max_age_sec)

    def test_params_reject_bad_velocity_knobs(self):
        with pytest.raises(ValueError, match="velocity_catalyst_severity"):
            ExitForecastParams(velocity_catalyst_severity=-1.0)
        with pytest.raises(ValueError, match="velocity_catalyst_max_age_sec"):
            ExitForecastParams(velocity_catalyst_max_age_sec=0.0)


# ── D-1: LLM 해석 severity → catalyst 채널 합류(OR=max·prior 5 열위·현행 manage 계약) ──
class TestInterpretationCatalyst:
    def _base(self, **kw):
        b = _ctx(70_800.0, vwap=70_200.0, day_high=71_000.0, day_low=70_000.0,
                 rsi=60.0, rvol=1.5)
        return dataclasses.replace(b, **kw)

    def test_full_severity_equals_max_units(self):
        # severity 1.0 x max 5 = DART severity 5 와 동일 bias(같은 축·정규화 공유).
        fc = compute_exit_forecast(_pos(), self._base(interpretation_catalyst_severity=1.0))
        fc_dart5 = compute_exit_forecast(_pos(), self._base(positive_catalyst_severity=5.0))
        assert fc.catalyst_bias > 0.0
        assert fc.catalyst_bias == pytest.approx(fc_dart5.catalyst_bias)

    def test_join_is_max_dart_wins(self):
        # DART 30 + 해석 1.0(=5) → max=30(가산 아님·천장 불변).
        both = compute_exit_forecast(_pos(), self._base(
            positive_catalyst_severity=30.0, interpretation_catalyst_severity=1.0))
        dart = compute_exit_forecast(_pos(), self._base(positive_catalyst_severity=30.0))
        assert both.catalyst_bias == pytest.approx(dart.catalyst_bias)

    def test_out_of_range_and_zero_inert(self):
        for v in (0.0, -0.5, 1.5, float("nan")):
            fc = compute_exit_forecast(_pos(), self._base(interpretation_catalyst_severity=v))
            assert fc.catalyst_bias == 0.0

    def test_channel_off(self):
        p = ExitForecastParams(interpretation_catalyst_max=0.0)
        fc = compute_exit_forecast(_pos(), self._base(interpretation_catalyst_severity=1.0), p)
        assert fc.catalyst_bias == 0.0

    def test_cannot_bypass_min_axes(self):
        ctx = _ctx(71_500.0, vwap=70_000.0, interpretation_catalyst_severity=1.0)
        fc = compute_exit_forecast(_pos(), ctx)
        assert fc.n_axes_present == 1 and fc.lean is ForecastLean.HOLD
