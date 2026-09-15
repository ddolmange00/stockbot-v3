"""사다리(2-leg) + 동적 배치 LIVE 배선 테스트 — order-path 최상(entry-side).

shadow 는 2-leg 사다리(눌림·리테스트)+동적 배치+2차 앞당김+reap 를 완비했으나 live 는 미배선이었다.
이 슬라이스는 live order_loop 에 사다리를 shadow **판정 동형**으로 배선한다:
  * leg1 = 기존 resting LIMIT 진입 경로 재사용(단일 심볼 단일 working 주문 — 동시 복수 브로커 지정가 금지).
  * leg2 = 루프-관리 합성 트리거(브로커 미리걸기 금지·피라미딩 마커 기계 재사용) → 관측가 터치 시 MARKET
    BUY 제출 + shadow ``_rebuild_position_on_leg`` 동형 grow(가중평균 entry·plan_stop 고정·raise-only).

편차(정직 표기): leg2 체결가 = 관측가(shadow 는 계획가) — 단 관측가<=leg2_price 라 계획가보다 우호. §7 트랙.

분기표(leg 상태 x 이벤트):
  C1 leg1 resting(미체결)·leg2 미arm → hold(leg1 체결 대기)
  C2 leg1 filled(position)·leg2 armed·price<=leg2 → leg2 제출+grow(rebuild 수학·1R 보존)
  C3 leg1 filled·leg2 armed·price>leg2 → hold(대기)
  C4 무효화(volume_gone) → leg2 disarm(reap)·leg1 position 은 관리 지속
  C5 crash pre-grow → 마커 durable → boot 회복 grow / 차단
  C6 무사다리 후보(비대상) → 거동 byte-불변(단일 진입)
  C7 게이트(kill/session/working) → leg2 미제출
  C8 EOD day-order 만료 → boot 자동 해소
"""
from __future__ import annotations

import math
from dataclasses import replace
from datetime import UTC, datetime

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    _build_ladder_for_candidate,
    _committed_open_risk_krw,
    _finish_ladder_marker,
    _grow_ladder_position,
    boot_rehydrate_or_halt,
    build_order_runtime,
    order_tick,
)
from stockbot.app.runtime.shadow_lifecycle import LadderParams, ShadowBook
from stockbot.entry.conviction import ConvictionParams
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.position.keys import make_position_key
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import (
    LadderTrigger,
    OpenBuyIntent,
    PyramidAddMarker,
    RuntimeState,
)
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from tests.unit import _live_keys as _lk  # 복합키(symbol x strategy_id) resolver — slice A

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-06-26T01:00:00+00:00"
ACCT = "12345678"
SYM = "005930"

# 2026-06-26 Friday 14:00 KST = 05:00 UTC -> continuous session. Saturday -> outside session.
_FRI = datetime(2026, 6, 26, 5, 0, tzinfo=UTC)
_SAT = datetime(2026, 6, 27, 5, 0, tzinfo=UTC)  # 토요일(세션 차단 케이스 전용 시각)
_TRADING_DATE = "2026-06-26"

# equity 20M so that budget = 20M * 0.5% = 100000 == shadow nominal risk_budget (leg qty parity).
_EQ = 20_000_000.0
_RUN_ID = "counterfactual-20260626010000-ab12"


# --------------------------- test harness (real order_tick path) ---------------------------



# C1b conviction intent 게이트 직교화: 이 파일은 제출/사다리/shadow **역학**을 검증한다(등급 정책 아님)
# — 기본 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. A 컷을 최소 가능 점수(-1)까지 내려 전 후보
# A등급(게이트 무발동) 고정. 게이트 검증 = test_conviction_intent_gate.py + test_order_loop_entry.py.
_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)

class _StubIndicators:
    """rvol 2.0(>= 1.5 cold-start CONFIRMED) + atr 2000. rvol=None = no producer(reap fail-open 검증)."""

    def __init__(self, rvol: float | None = 2.0, atr: float | None = 2000.0) -> None:
        self._rvol, self._atr = rvol, atr

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        return self._rvol

    def get_atr(self, symbol: str) -> float | None:
        return self._atr

    def get_rsi(self, symbol: str) -> float | None:
        return None


def _settings(tmp_path) -> object:
    from stockbot.shared.utils.env_loader import Settings
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL, "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",  # S4 E2 LIVE-only
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
            "ENABLE_TRADING": "true",
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        },
        "test",
    )


def _balance_row(symbol: str, qty: int, avg: float) -> dict[str, str]:
    return {
        "pdno": symbol, "hldg_qty": str(qty),
        "pchs_avg_pric": str(int(avg)), "prpr": str(int(avg)), "ord_psbl_qty": str(qty),
    }


def _price_body(price: float) -> dict:
    return {
        "rt_cd": "0",
        "output": {
            "stck_prpr": str(int(price)),
            "wghn_avrg_stck_prc": str(int(price)),
            "stck_hgpr": str(int(price + 1000)),
            "stck_lwpr": str(int(price - 1000)),
            "acml_vol": "1000000",
            "vi_cls_code": "N", "ovtm_vi_cls_code": "N",
        },
    }


_ACK = {
    "rt_cd": "0", "msg_cd": "APBK0013",
    "output": {"ODNO": "0000117057", "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"},
}


def _router(*, holdings_box, price_box, equity=_EQ):
    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        price = price_box["price"]
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            summary = [{"tot_evlu_amt": str(int(equity)), "dnca_tot_amt": str(int(equity))}] if equity else []
            return httpx.Response(
                200, json={"rt_cd": "0", "output1": list(holdings_box["rows"]), "output2": summary},
            )
        if "inquire-daily-ccld" in path:
            odno = request.url.params.get("ODNO", "0000117057")
            second_rung = odno == "0000117058"
            base_qty, order_qty, base_avg = (
                (42, 10, 73500.0) if second_rung else (21, 21, 75000.0)
            )
            row = next((r for r in holdings_box["rows"] if r["pdno"] == SYM), None)
            held = int(row["hldg_qty"]) if row is not None else 0
            filled = max(0, min(order_qty, held - base_qty))
            avg_fill = 0.0
            if filled and row is not None:
                avg_fill = (float(row["pchs_avg_pric"]) * held - base_avg * base_qty) / filled
            return httpx.Response(200, json={"rt_cd": "0", "output1": [{
                "odno": odno, "ord_qty": str(order_qty), "tot_ccld_qty": str(filled),
                "rmn_qty": str(order_qty - filled), "avg_prvs": str(avg_fill), "cncl_yn": "N",
            }], "output2": {}})
        if "inquire-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output": {}})
            return httpx.Response(200, json=_price_body(price))
        if "inquire-asking-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output1": {}})
            return httpx.Response(
                200, json={"rt_cd": "0",
                           "output1": {"bidp1": str(int(price - 50)), "askp1": str(int(price + 50))}},
            )
        if "order-cash" in path:
            ack = dict(_ACK)
            ack["output"] = dict(_ACK["output"])
            ack["output"]["ODNO"] = "0000117058" if price <= 71500.0 else "0000117057"
            return httpx.Response(200, json=ack)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _ladder_manage_params():
    """사다리 e2e 격리: arm/structure_lo_raise 가 leg2·leg3 를 stop_ratchet 로 해체하지 않게.
    (M-U9 arm_r=0.35 · M-U8 structure raise 는 본 파일 단위 테스트 범위 밖.)"""
    from stockbot.position.models import ManageParams
    return ManageParams(
        arm_r=0.9,
        structure_lo_raise_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        pyramid_max_adds=0,
    )


def _rt(tmp_path, *, rows=(), price=None, indicators=None, equity=_EQ):
    holdings_box = {"rows": list(rows)}
    price_box = {"price": price}
    http = httpx.Client(transport=_router(holdings_box=holdings_box, price_box=price_box, equity=equity))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(
        runtime, indicators=indicators or _StubIndicators(),
        conviction_params=_C1B_GRADE_A, manage_params=_ladder_manage_params(),
    )
    return runtime, rt, holdings_box, price_box


def _ladder_candidate(
    symbol: str = SYM, *, zone_lo: float = 72000.0, zone_hi: float = 75000.0,
    risk_flags: tuple[str, ...] = (),
) -> CandidateItem:
    """SWING_PULLBACK_BUY 눌림 사다리 대상: zone 유효 → 2-leg 사다리(leg1=zone_hi·leg2=zone_lo).
    price 가 pullback band(zone_hi<=price<=zone_hi*1.01)에 있으면 would_trigger(PULLBACK_LIMIT)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=zone_lo, support_zone_lo=zone_lo, support_zone_hi=zone_hi, resistance=90000.0,
        ),
        activation_required=("rvol_confirm",), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=zone_hi, scenario_stop=zone_lo - 1000.0, scenario_target=90000.0,
    )


def _wide_stop_rp():
    """P0-4 손절폭 상한을 넓게(사다리 zone 폭이 3% 초과라 기본 DAY 상한에 걸림 — 조립 로직 격리)."""
    from stockbot.risk.risk_engine import RiskParams
    return RiskParams( max_stop_pct_swing=0.49)


def _rt_wide(tmp_path, *, rows=(), price=None, indicators=None, equity=_EQ):
    holdings_box = {"rows": list(rows)}
    price_box = {"price": price}
    http = httpx.Client(transport=_router(holdings_box=holdings_box, price_box=price_box, equity=equity))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(
        runtime, indicators=indicators or _StubIndicators(), risk_params=_wide_stop_rp(),
        conviction_params=_C1B_GRADE_A, manage_params=_ladder_manage_params(),
    )
    return runtime, rt, holdings_box, price_box


# ============================ grow parity (vs shadow _rebuild_position_on_leg) ============================


def test_grow_ladder_mirrors_shadow_rebuild_math():
    """live ``_grow_ladder_position`` == shadow ``_rebuild_position_on_leg`` 수학. leg1 21@75000/plan_stop
    71200 + leg2 21@72000 -> qty42·weighted_entry 73500·psr 2300·stop 71200(고정)·총-1R = 42*2300=96600."""
    p = Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=71200.0, high_water_price=75000.0,
        state=PositionState.INITIAL_RISK,
    )
    g = _grow_ladder_position(p, 21, 72000.0, 71200.0)
    assert g is not None
    assert g.qty_open == 42 and g.qty_initial == 42
    assert g.entry_price == pytest.approx(73500.0)
    assert g.per_share_risk == pytest.approx(2300.0)
    assert g.initial_stop == pytest.approx(71200.0)
    assert g.current_stop == pytest.approx(71200.0)  # plan_stop 고정(raise-only·INITIAL_RISK 라 == plan_stop)
    assert g.qty_open * g.per_share_risk == pytest.approx(96600.0)  # 총-1R 계획 보존


def test_grow_ladder_never_lowers_stop_raise_only():
    """raise-only: current_stop 이 plan_stop 위면 그대로 유지(하향 0)."""
    p = Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=72500.0, high_water_price=76000.0,
        state=PositionState.INITIAL_RISK,
    )
    g = _grow_ladder_position(p, 21, 72000.0, 71200.0)
    assert g is not None
    assert g.current_stop == pytest.approx(72500.0)  # max(72500, 71200) = 72500 (하향 안 함)


def test_grow_ladder_returns_none_on_contract_violation():
    """plan_stop >= weighted_entry(psr<=0) → honest None(포지션 무변경)."""
    p = Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=71200.0, high_water_price=75000.0,
        state=PositionState.INITIAL_RISK,
    )
    assert _grow_ladder_position(p, 21, 72000.0, 80000.0) is None  # plan_stop 위 = psr<0
    assert _grow_ladder_position(p, 0, 72000.0, 71200.0) is None   # qty<1
    assert _grow_ladder_position(p, 21, -1.0, 71200.0) is None     # price<=0


# ============================ build/placement parity (vs shadow build_ladder_plan) ============================


def _shadow_book(tmp_path, *, dynamic=False):
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, max_stop_pct_swing=0.49, dynamic_placement_enabled=dynamic,
    )


def _shadow_plan_legs(book, cand, *, atr, adv=None):
    from datetime import datetime as _dt
    now = _dt(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    created = book.consider_plan_entry(
        cand, PriceSnapshot(symbol=cand.symbol, ts_iso=NOW, price=76000.0), now=now, atr=atr,
        avg_daily_turnover_krw=adv,
    )
    if not created:
        return None
    key = book._plan_key_for_symbol(cand.symbol)
    return book.plans[key].plan


class _AdvBar:
    """완료 일봉 최소 계약(close·volume) — ``average_daily_turnover`` 가 읽는 두 필드."""

    def __init__(self, close: float, volume: float) -> None:
        self.close, self.volume = close, volume


class _RtStub:
    def __init__(self, atr=2000.0, adv=None):
        self._atr = atr
        # 참여율 상한 분모용 완료 일봉(close x volume 평균 = adv). None = seam 없음 → NaN(구 동작).
        self._bars = () if adv is None else tuple(_AdvBar(1_000.0, adv / 1_000.0) for _ in range(20))

    class _S:
        params = SizingParams()

    sizer = _S()

    class _R:  # C3: _build_ladder_for_candidate 가 allocator budget pct 를 읽는다(6% 기본 미러).
        class params:
            portfolio_heat_limit_pct = 6.0

    risk_engine = _R()

    class _I:
        def __init__(self, atr, bars):
            self._atr, self._bars = atr, bars

        def get_atr(self, s):
            return self._atr

        def get_completed_bars(self, s):
            # 실 feed 와 같은 seam(ATR 과 한 baseline) — 빈 튜플이면 표본 부족 → ADV NaN.
            return self._bars

    @property
    def indicators(self):
        return self._I(self._atr, self._bars)

    class _Obs:
        # L1-2: 공식 거래대금 조회 seam(미배선 = None → 분모는 종가x거래량 근사·구 동작).
        official_turnover_lookup = None

    observe = _Obs()


def test_ladder_build_leg_coords_match_shadow_fixed(tmp_path):
    """placement OFF: live ``_build_ladder_for_candidate`` leg 좌표·qty·plan_stop == shadow build_ladder_plan
    (같은 후보·ATR·env). leg1(75000,21)·leg2(72000,21)·plan_stop 71200."""
    cand = _ladder_candidate()
    shadow_plan = _shadow_plan_legs(_shadow_book(tmp_path, dynamic=False), cand, atr=2000.0)
    assert shadow_plan is not None
    build = _build_ladder_for_candidate(
        _RtStub(atr=2000.0), cand, primary_pb="SWING_PULLBACK_BUY", breakout_retest_queue=False,
        breakout_trigger=None, atr=2000.0, account_equity=_EQ, trading_date=_TRADING_DATE,
        run_id="r1", ladder_params=LadderParams(), dynamic_placement_enabled=False,
    )
    assert build is not None
    # alpha C2: leg1 Position 의 M-2 Chandelier 앵커 = 진입 시점 daily ATR(shadow leg1 _open prov["daily_atr"] 동형)
    assert build.daily_atr == 2000.0
    # leg1 coords/qty
    assert build.entry_price == pytest.approx(shadow_plan.legs[0].trigger_price)
    assert build.leg1_sizing.qty == shadow_plan.legs[0].qty
    assert build.leg1_sizing.stop_loss == pytest.approx(shadow_plan.plan_stop)
    # leg2 coords/qty (trigger)
    assert build.trigger.leg2_price == pytest.approx(shadow_plan.legs[-1].trigger_price)
    assert build.trigger.leg2_qty == shadow_plan.legs[-1].qty
    assert build.trigger.plan_stop == pytest.approx(shadow_plan.plan_stop)


def test_ladder_build_dynamic_placement_leg_coords_match_shadow(tmp_path):
    """placement ON: live leg 좌표 == shadow(동적 배치·같은 후보·env). placement 를 켜면 leg 좌표가 구조/ATR
    조건부로 바뀌지만 live·shadow 가 같은 place_dynamic_ladder 를 쓰므로 좌표 동일."""
    cand = _ladder_candidate()
    shadow_plan = _shadow_plan_legs(_shadow_book(tmp_path, dynamic=True), cand, atr=2000.0)
    assert shadow_plan is not None
    build = _build_ladder_for_candidate(
        _RtStub(atr=2000.0), cand, primary_pb="SWING_PULLBACK_BUY", breakout_retest_queue=False,
        breakout_trigger=None, atr=2000.0, account_equity=_EQ, trading_date=_TRADING_DATE,
        run_id="r1", ladder_params=LadderParams(), dynamic_placement_enabled=True,
    )
    assert build is not None
    assert build.entry_price == pytest.approx(shadow_plan.legs[0].trigger_price)
    assert build.trigger.leg2_price == pytest.approx(shadow_plan.legs[-1].trigger_price)
    assert build.trigger.plan_stop == pytest.approx(shadow_plan.plan_stop)
    assert build.leg1_sizing.qty == shadow_plan.legs[0].qty
    assert build.trigger.leg2_qty == shadow_plan.legs[-1].qty


def test_ladder_build_none_when_zone_absent():
    """zone 좌표 부재 → None(단일 경로 폴백)."""
    cand = CandidateItem(
        symbol=SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=72000.0, resistance=90000.0),  # no support_zone_*
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11, scenario_entry=75000.0, scenario_stop=71000.0, scenario_target=90000.0,
    )
    build = _build_ladder_for_candidate(
        _RtStub(atr=2000.0), cand, primary_pb="SWING_PULLBACK_BUY", breakout_retest_queue=False,
        breakout_trigger=None, atr=2000.0, account_equity=_EQ, trading_date=_TRADING_DATE,
        run_id="r1", ladder_params=LadderParams(), dynamic_placement_enabled=False,
    )
    assert build is None


# ============================ E2E through order_tick (leg1 -> fill -> leg2 touch -> grow) ============================


def test_e2e_leg1_limit_submit_then_fill_arms_leg2(tmp_path):
    """C1->C2 상단: 눌림 사다리 대상 → leg1 resting LIMIT 제출(단일 working 주문) + leg2 durable arm.
    price 75500(zone_hi 75000 pullback band[75000, 75750] 내) → would_trigger PULLBACK_LIMIT."""
    runtime, rt, _box, _price_box = _rt_wide(tmp_path, price=75500.0)
    ledger = LoopLedger()
    managed: dict[str, Position] = {}
    r1 = order_tick(runtime, rt, managed, candidates=[_ladder_candidate()],
                    account_equity=_EQ, now=_FRI, ledger=ledger, dynamic_placement_enabled=False)
    sub = r1.submissions.get(SYM)
    assert sub is not None and sub.submitted is True
    assert sub.action == "ENTER_LIMIT_PULLBACK"
    order = rt.observe.osm.get(sub.osm_order_id)
    assert order.order_type is OrderType.LIMIT
    assert order.limit_price == 75000.0  # leg1 = zone_hi(정렬·placement off)
    # leg2 armed durably
    assert _lk.has(ledger.ladder_triggers, SYM)
    trig = _lk.get(ledger.ladder_triggers, SYM)
    assert trig.leg1_price == 75000.0 and trig.leg2_price == 72000.0
    assert trig.leg2_qty == 21 and trig.plan_stop == pytest.approx(71200.0)
    # leg1 open_buy intent carries the plan_stop (no naked)
    assert _lk.get(ledger.open_buys, SYM).stop_loss == pytest.approx(71200.0)
    # alpha C2 (shadow-live 파리티): leg1 EntryDecision(sidecar) stamps atr_at_entry(진입 시점 daily ATR) +
    # target_at_entry(candidate scenario_target) → leg1 체결 시 build_position 이 Position 으로 운반.
    leg1_decision = rt.sidecar.get(sub.osm_order_id).decision
    assert leg1_decision.action.value == "ENTER_LIMIT_PULLBACK"
    assert leg1_decision.atr_at_entry == 2000.0            # _StubIndicators default atr
    assert leg1_decision.target_at_entry == 90_000.0       # _ladder_candidate scenario_target


def test_e2e_full_ladder_leg1_fill_leg2_touch_grow_parity(tmp_path):
    """C2 완전 E2E: leg1 LIMIT 제출 → 체결(balance) → position(plan_stop) → price leg2 터치 → leg2 제출·grow.
    최종 qty/stop/1R == shadow 동일 시나리오 산출과 **수치 대조**(parity — shadow 실함수 구동 비교)."""
    runtime, rt, box, price_box = _rt_wide(tmp_path, price=75500.0)
    ledger = LoopLedger()
    managed: dict[str, Position] = {}
    # tick1: leg1 LIMIT 제출 + leg2 arm (placement off = 고정 zone 좌표 = shadow 고정 시나리오 대조)
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()],
               account_equity=_EQ, now=_FRI, ledger=ledger, dynamic_placement_enabled=False)
    leg1_qty = _lk.get(ledger.ladder_triggers, SYM).leg2_qty  # split 50/50 → leg1==leg2 qty
    # tick2: leg1 체결(balance 21@75000) → position 생성(plan_stop)·leg2 arm 유지
    box["rows"] = [_balance_row(SYM, leg1_qty, avg=75000.0)]
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()],
               account_equity=_EQ, now=_FRI, ledger=ledger, dynamic_placement_enabled=False)
    assert _lk.has(managed, SYM)
    p1 = _lk.get(managed, SYM)
    assert p1.qty_open == 21 and p1.state is PositionState.INITIAL_RISK
    # plan_stop 이상·leg2 미만(structure_lo_raise 허용 — raise-only·leg2 미해체)
    assert p1.current_stop >= 71200.0 - 1e-6
    assert p1.current_stop < 72000.0
    assert _lk.has(ledger.ladder_triggers, SYM)  # leg2 still armed
    # tick3: price drops to leg2 (72000) → leg2 MARKET BUY ACK, but no fill-derived grow yet.
    price_box["price"] = 72000.0
    r3 = order_tick(runtime, rt, managed, candidates=[_ladder_candidate()],
                    account_equity=_EQ, now=_FRI, ledger=ledger, dynamic_placement_enabled=False)
    row = r3.ladder_submissions[SYM]
    assert row.submitted is True and row.action == "leg2_fill" and row.qty == 21
    assert r3.ladder_legs_submitted == 1
    assert _lk.get(managed, SYM).qty_open == 21
    assert SYM in ledger.ladder_leg2_markers
    assert _lk.has(ledger.ladder_triggers, SYM)

    # tick4: broker balance proves 21 added shares and aggregate average 73,500 → now grow.
    box["rows"] = [_balance_row(SYM, 42, avg=73500.0)]
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()],
               account_equity=_EQ, now=_FRI, ledger=ledger, dynamic_placement_enabled=False)
    grown = _lk.get(managed, SYM)
    # leg2 fills at OBSERVED price (72000 == leg2 plan price here) → parity numbers exact.
    assert grown.qty_open == 42
    assert grown.entry_price == pytest.approx(73500.0)
    assert grown.per_share_risk == pytest.approx(2300.0)
    assert grown.current_stop >= 71200.0 - 1e-6  # raise-only 보존
    assert grown.qty_open * grown.per_share_risk == pytest.approx(96600.0)  # 총-1R 계획 보존
    # leg2 arm 해소(2-leg 사다리 종료)
    assert not _lk.has(ledger.ladder_triggers, SYM)
    assert SYM not in ledger.ladder_leg2_markers
    # ── shadow 동일 시나리오 대조 ────────────────────────────────────────────────
    sbook = _shadow_book(tmp_path / "shadow", dynamic=False)
    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    cand = _ladder_candidate()
    sbook.consider_plan_entry(cand, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=76000.0), now=now, atr=2000.0)
    sbook.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=75000.0), None, now=now)  # leg1
    sbook.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0), None, now=now)  # leg2
    skey = sbook._pos_key_for_symbol(SYM)
    sp = sbook.positions[skey].position
    assert grown.qty_open == sp.qty_open
    assert grown.entry_price == pytest.approx(sp.entry_price)
    assert grown.per_share_risk == pytest.approx(sp.per_share_risk)
    # stop: live 는 structure_lo_raise 가능, shadow 이 경로 manage 미실행 → plan_stop 유지.
    # raise-only 하한(shadow plan_stop) 이상이면 정합.
    assert grown.current_stop >= sp.current_stop - 1e-6


def test_e2e_leg2_holds_until_price_touches(tmp_path):
    """C3: leg1 filled·leg2 armed 이나 price>leg2 → leg2 hold(미제출·대기)."""
    runtime, rt, box, price_box = _rt_wide(tmp_path, price=75500.0)
    ledger = LoopLedger()
    managed: dict[str, Position] = {}
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()], account_equity=_EQ, now=_FRI,
               ledger=ledger, dynamic_placement_enabled=False)
    box["rows"] = [_balance_row(SYM, 21, avg=75000.0)]
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()], account_equity=_EQ, now=_FRI,
               ledger=ledger, dynamic_placement_enabled=False)
    price_box["price"] = 74000.0  # between leg2(72000) and leg1(75000) — not yet touched
    r3 = order_tick(runtime, rt, managed, candidates=[_ladder_candidate()], account_equity=_EQ, now=_FRI,
                    ledger=ledger, dynamic_placement_enabled=False)
    assert r3.ladder_submissions[SYM].submitted is False
    assert r3.ladder_submissions[SYM].action == "hold"
    assert _lk.has(ledger.ladder_triggers, SYM)  # still armed
    assert _lk.get(managed, SYM).qty_open == 21    # not grown


# ============================ reap (C4) ============================


def test_leg2_reaped_when_volume_gone(tmp_path):
    """C4/M-U7: volume_gone 구거동(forecast_gated=False) → leg2 disarm. leg1 관리 지속."""
    from stockbot.shared.quant.limit_reaper import ReapParams

    runtime, rt, box, price_box = _rt_wide(
        tmp_path, price=75500.0, indicators=_StubIndicators(rvol=2.0, atr=2000.0),
    )
    ledger = LoopLedger()
    managed: dict[str, Position] = {}
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()], account_equity=_EQ, now=_FRI,
               ledger=ledger, dynamic_placement_enabled=False,
               reap_params=ReapParams(forecast_gated=False))
    box["rows"] = [_balance_row(SYM, 21, avg=75000.0)]
    order_tick(runtime, rt, managed, candidates=[_ladder_candidate()], account_equity=_EQ, now=_FRI,
               ledger=ledger, dynamic_placement_enabled=False,
               reap_params=ReapParams(forecast_gated=False))
    assert _lk.has(ledger.ladder_triggers, SYM)
    rt2 = build_order_runtime(
        runtime, indicators=_StubIndicators(rvol=0.3, atr=2000.0), risk_params=_wide_stop_rp(),
        conviction_params=_C1B_GRADE_A, manage_params=_ladder_manage_params(),
    )
    price_box["price"] = 74000.0
    r3 = order_tick(runtime, rt2, managed, candidates=[_ladder_candidate()], account_equity=_EQ, now=_FRI,
                    ledger=ledger, dynamic_placement_enabled=False,
                    reap_params=ReapParams(forecast_gated=False))
    assert r3.ladder_submissions[SYM].action == "reap"
    assert r3.ladder_submissions[SYM].reason == "volume_gone"
    assert not _lk.has(ledger.ladder_triggers, SYM)  # disarmed
    assert _lk.has(managed, SYM) and _lk.get(managed, SYM).qty_open == 21  # leg1 position kept


def test_leg2_gross_not_double_counted_with_partial_leg1_open_buy(tmp_path):
    """v3-safety S2 회귀(slice A): _tick_ladder 의 base_gross 가 **복합키 open_buys 를 symbol-view 로
    변환**해 compute_gross_exposure 에 넘겨야 한다(나머지 5개 호출부와 동일 SSOT). 복합키 그대로
    넘기면 held bare("005930")와 open_buy 복합키("005930|...")가 별개 버킷 → 심볼당 MAX-dedup 실패
    → gross 이중계상 → leg2 부당 차단(over-count 회귀).

    재현 형상 = leg1 resting LIMIT 부분체결: held 135주(@72,000 시가 = 9.72M) + leg1 잔여 open_buy
    130주(commit 75,000 = 9.75M) 복합키 잔존. 정상(MAX) = (9.75M + leg2 1.512M)/20M = 56.3% < 100%
    → leg2 체결. 이중계상 = (9.72M + 9.75M + 1.512M)/20M = 104.9% > 100% → gross_cap 차단(red)."""
    runtime, rt, _box, _price_box = _rt_wide(
        tmp_path, price=72000.0, rows=[_balance_row(SYM, 135, avg=75000.0)],
    )
    ledger = LoopLedger()
    strat = "s0d_swing_pullback"  # _armed_trigger 와 동일 전략 라벨
    # leg1 부분체결분 = managed 포지션(보유 135주와 일치 — naked 아님). 복합키(프로덕션 형상).
    # entry 72,600(관측가 72,000 근접): unrealized -81,000 = -0.4% → daily gate(-2%) 무접촉
    # (gross 게이트만 격리 — held bucket 은 snap 가격 기준이라 entry 무관 135*72,000 = 9.72M).
    pos = Position(
        run_id="r", symbol=SYM, entry_price=72600.0, initial_stop=71200.0, per_share_risk=1400.0,
        qty_initial=135, qty_open=135, current_stop=71200.0, high_water_price=72600.0,
        state=PositionState.INITIAL_RISK, strategy_id=strat,
    )
    managed = {make_position_key(SYM, strat): pos}
    # leg1 잔여분 = 아직 resting 인 open-BUY intent(복합키·commit 75,000 x 130주 = 9.75M).
    ledger.open_buys[make_position_key(SYM, strat)] = OpenBuyIntent(
        order_id="paper-x:005930:leg1", symbol=SYM, qty=130, stop_loss=71200.0,
        run_id="r", created_at_utc=NOW, broker_order_no="0000117057",
        commit_price=75000.0, strategy_id=strat,
    )
    ledger.ladder_triggers[make_position_key(SYM, strat)] = _armed_trigger()
    r = order_tick(runtime, rt, managed, candidates=[], account_equity=_EQ, now=_FRI,
                   ledger=ledger, dynamic_placement_enabled=False)
    sub = r.ladder_submissions[SYM]
    # 이중계상이면 여기서 submitted=False·reason="gross_cap:104.9%>100.0%" (red).
    assert sub.submitted is True, f"leg2 blocked: {sub.reason}"
    assert sub.action == "leg2_fill"
    assert _lk.get(managed, SYM).qty_open == 135  # ACK-only; balance confirmation owns grow
    assert SYM in ledger.ladder_leg2_markers


def test_ladder_unfilled_rungs_are_committed_in_portfolio_heat():
    """Managed leg1 plus durable leg2/leg3 commitments all consume heat before submission."""
    trig = replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=10)
    ledger = LoopLedger(ladder_triggers={SYM: trig})
    managed = {SYM: _armed_position()}
    expected = 21 * 3800.0 + 21 * (72000.0 - 71200.0) + 10 * (71500.0 - 71200.0)
    assert _committed_open_risk_krw(managed, ledger) == pytest.approx(expected)


def test_same_symbol_marker_reduces_only_its_exact_strategy_ladder_heat():
    trig_a = replace(_armed_trigger(), strategy_id="setup-a")
    trig_b = replace(_armed_trigger(), strategy_id="setup-b")
    pos_a = replace(_armed_position(), strategy_id="setup-a", qty_initial=25, qty_open=25)
    pos_b = replace(_armed_position(), strategy_id="setup-b")
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1,
        orig_qty_open=21, orig_entry_price=75000.0, strategy_id="setup-a",
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
    )
    ledger = LoopLedger(
        ladder_triggers={
            make_position_key(SYM, "setup-a"): trig_a,
            make_position_key(SYM, "setup-b"): trig_b,
        },
        ladder_leg2_markers={SYM: marker},
    )
    managed = {
        make_position_key(SYM, "setup-a"): pos_a,
        make_position_key(SYM, "setup-b"): pos_b,
    }

    expected_positions = 25 * 3800.0 + 21 * 3800.0
    expected_pending = (21 - 4) * 800.0 + 21 * 800.0
    assert _committed_open_risk_krw(managed, ledger) == pytest.approx(
        expected_positions + expected_pending
    )


def test_finish_strategy_owned_ladder_never_falls_back_to_other_setup():
    trig_b = replace(_armed_trigger(), strategy_id="setup-b")
    key_b = make_position_key(SYM, "setup-b")
    marker_a = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1,
        orig_qty_open=21, orig_entry_price=75000.0, strategy_id="setup-a",
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
    )
    ledger = LoopLedger(ladder_triggers={key_b: trig_b})

    _finish_ladder_marker(ledger, marker_a)

    assert ledger.ladder_triggers == {key_b: trig_b}


def test_leg2_rechecks_committed_heat_before_submit(tmp_path):
    """A touched rung is denied when current managed + planned ladder heat reaches the cap."""
    runtime, rt, _box, _price_box = _rt(
        tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0
    )
    class _DenySink:
        def __init__(self):
            self.records = []

        def record(self, record):
            self.records.append(record)

    deny = _DenySink()
    rt = replace(
        rt,
        risk_engine=RiskEngine(RiskParams(portfolio_heat_limit_pct=0.48)),
        deny_ledger=deny,
    )
    ledger = LoopLedger(ladder_triggers={SYM: _armed_trigger()})
    managed = {SYM: _armed_position()}
    report = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)
    row = report.ladder_submissions[SYM]
    assert row.submitted is False
    assert row.reason.startswith("portfolio_heat:")
    assert SYM not in ledger.ladder_leg2_markers
    assert len(deny.records) == 1
    assert deny.records[0].hard_block == "PORTFOLIO_HEAT"


def test_leg2_reaped_when_position_exits(tmp_path):
    """C4b: leg1 position 이 전량청산(pop)되면 leg2 disarm(reap ①)."""
    runtime, rt, _box, _price_box = _rt_wide(tmp_path, price=74000.0)
    ledger = LoopLedger()
    # arm a ladder trigger directly (position already gone / never present)
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed: dict[str, Position] = {}
    r = order_tick(runtime, rt, managed, candidates=[], account_equity=_EQ, now=_FRI, ledger=ledger)
    assert r.ladder_submissions[SYM].action == "reap"
    assert r.ladder_submissions[SYM].reason == "leg1_position_gone"
    assert not _lk.has(ledger.ladder_triggers, SYM)


def test_leg2_reaped_when_state_advances(tmp_path):
    """C4c: position state 가 INITIAL_RISK 이탈(TP1) → leg2 disarm(reap ②)."""
    runtime, rt, _box, _price_box = _rt_wide(tmp_path, price=74000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=75000.0, high_water_price=78000.0,
        state=PositionState.TP1_LOCKED,
    )}
    r = order_tick(runtime, rt, managed, candidates=[], account_equity=_EQ, now=_FRI, ledger=ledger)
    assert r.ladder_submissions[SYM].reason == "state_advanced_tp"
    assert not _lk.has(ledger.ladder_triggers, SYM)


# ============================ gates (C7) ============================


def _armed_trigger() -> LadderTrigger:
    return LadderTrigger(
        symbol=SYM, leg1_price=75000.0, leg2_price=72000.0, leg2_qty=21, plan_stop=71200.0,
        strategy_id="s0d_swing_pullback", support_level=72000.0, zone_hi=75000.0, zone_lo=72000.0,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
    )


def _armed_position() -> Position:
    return Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=71200.0, high_water_price=75000.0,
        state=PositionState.INITIAL_RISK, strategy_id="s0d_swing_pullback",
    )


def test_leg2_blocked_by_kill_switch(tmp_path):
    """C7: kill_switch active + price 터치 → leg2 신규 노출 0.

    STR-15(§8 "kill 발동 시 미체결 BUY 전량 취소")부터 kill 틱은 armed leg 를 **회수**한다
    (``_cancel_resting_buys_on_halt`` 3번 갈래 — 브로커에 없는 로컬 계획이라 취소가 아니라 disarm).
    그래서 사다리 페이즈는 볼 트리거가 없어 제출행 자체를 만들지 않는다: 구 계약("arm 은 남고
    게이트가 no_submit")과 결과 의미는 같다 — 어느 쪽이든 신규 노출 0 이고 보유는 무접촉이다."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = order_tick(runtime, rt, managed, account_equity=_EQ, kill_switch_active=True, now=_FRI, ledger=ledger)
    assert r.ladder_submissions == {}            # 제출 시도 자체가 없다
    assert r.orders_submitted == 0
    assert _lk.get(managed, SYM).qty_open == 21  # not grown — 보유·스톱 무접촉
    assert ledger.ladder_triggers == {}          # STR-15 회수(disarm)


def test_leg2_blocked_when_session_closed(tmp_path):
    """C7: 휴장(토요일) + price 터치 → leg2 미제출."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = order_tick(runtime, rt, managed, account_equity=_EQ, now=_SAT, ledger=ledger)
    assert r.ladder_submissions[SYM].action == "no_submit"
    assert r.ladder_submissions[SYM].reason == "session_closed"


def test_leg2_blocked_by_working_order(tmp_path):
    """C7: 그 심볼에 working 주문(보호 SELL 등) 존재 → leg2 미제출(공존 금지)."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    # register a working SELL on the symbol (protective exit in-flight) with its sidecar
    rt.observe.osm.register(order_id="sell-1", run_id=runtime.run_id, symbol=SYM, side=Side.SELL,
                            order_type=OrderType.MARKET, order_qty=10, limit_price=None)
    rt.observe.osm.submit("sell-1")
    rt.observe.osm.acknowledge("sell-1")
    rt.sidecar.register_intent(order_id="sell-1", symbol=SYM, side=Side.SELL,
                               qty_at_submit=21, created_at_utc=NOW, decision=None,
                               position_qty_at_submit=21)
    r = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)
    assert r.ladder_submissions[SYM].action == "no_submit"
    assert r.ladder_submissions[SYM].reason == "working_order_on_symbol"
    assert _lk.get(managed, SYM).qty_open == 21


# ============================ crash window (C5) ============================


def _persist_closure(rt, managed, ledger, boot):
    def _persist() -> None:
        rt.position_store.save(RuntimeState(
            positions=dict(managed), declared_external=boot.declared_external,
            ladder_triggers=dict(ledger.ladder_triggers),
            ladder_leg2_markers=dict(ledger.ladder_leg2_markers),
        ))
    return _persist


def test_pre_grow_crash_marker_blocks_second_leg2(tmp_path):
    """C5: leg2 broker ack 후 in-memory grow 前 크래시 → durable 마커 → 재부팅 재발화 차단(이중 매수 0).

    수정 前 재현: 마커 없으면 tick2 가 leg2 를 다시 제출한다. 마커 pending 게이트로 no_submit(멱등)."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    # persist_state closure (marker durable before broker call)
    from stockbot.app.runtime.order_loop import BootResult
    from stockbot.position.position_store import RehydratePlan
    boot = BootResult(managed={}, blocked_symbols=frozenset(), quarantined=frozenset(),
                      dropped=frozenset(), plan=RehydratePlan(
                          re_adopt=(), clamp_and_block=(), surplus_block=(), drop=(),
                          halt_unattributable=(), quarantine_external=()))
    persist = _persist_closure(rt, managed, ledger, boot)
    # tick1: broker ACK only; marker remains until balance proves fill.
    r1 = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger, persist_state=persist)
    assert r1.ladder_submissions[SYM].submitted is True
    assert _lk.get(managed, SYM).qty_open == 21
    assert SYM in ledger.ladder_leg2_markers


def test_marker_pending_blocks_re_fire(tmp_path):
    """C5b: 마커가 pending 인 상태(직전 leg2 운명 미확정)에서 price 재터치 → no_submit(멱등 차단)."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    # simulate an unresolved in-flight leg2 marker (submit_error 후 잔존 = never assumed flat)
    ledger.ladder_leg2_markers[SYM] = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
    )
    managed = {SYM: _armed_position()}
    r = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)
    assert r.ladder_submissions[SYM].action == "no_submit"
    assert r.ladder_submissions[SYM].reason == "leg2_marker_pending"
    assert _lk.get(managed, SYM).qty_open == 21  # not grown (idempotent block)


def test_boot_recovers_crash_window_leg2_fill(tmp_path):
    """C5c: 크래시-윈도우 leg2 전량 체결(잔고==orig+add) + durable 마커 → boot 회복 grow(rebuild 수학·재입양)."""
    _runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 42, 73500.0)], price=72000.0)
    pos = _armed_position()  # orig qty 21
    trig = _armed_trigger()
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
        strategy_id=trig.strategy_id, broker_order_no="0000117057", org_no="91252",
    )
    rt.position_store.save(RuntimeState(
        positions={SYM: pos}, declared_external=frozenset(),
        ladder_triggers={SYM: trig}, ladder_leg2_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(
        rt, holdings=(replace(_holding(SYM, 42), avg_price=73500.0),), now=_FRI
    )
    assert SYM in boot.ladder_recovered
    grown = _lk.get(boot.managed, SYM)
    assert grown.qty_open == 42
    assert grown.entry_price == pytest.approx(73500.0)  # weighted avg (75000*21+72000*21)/42
    assert grown.current_stop == pytest.approx(71200.0)  # plan_stop fixed
    assert not _lk.has(boot.ladder_triggers, SYM)  # trigger resolved (2-leg complete)
    assert SYM not in boot.ladder_leg2_markers


def test_boot_recovers_partial_ladder_fill_and_keeps_remaining_marker(tmp_path):
    """A partial leg2 balance delta is folded into the protected Position and remains pending."""
    avg = (75000.0 * 21 + 72000.0 * 10) / 31
    _runtime, rt, _box, _price_box = _rt(
        tmp_path, rows=[_balance_row(SYM, 31, avg)], price=72000.0
    )
    pos = _armed_position()
    trig = _armed_trigger()
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
        strategy_id=trig.strategy_id, broker_order_no="0000117057", org_no="91252",
    )
    rt.position_store.save(RuntimeState(
        positions={SYM: pos}, declared_external=frozenset(),
        ladder_triggers={SYM: trig}, ladder_leg2_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(
        rt, holdings=(replace(_holding(SYM, 31), avg_price=avg),), now=_FRI
    )
    assert _lk.get(boot.managed, SYM).qty_open == 31
    assert SYM in boot.ladder_leg2_markers
    assert _lk.has(boot.ladder_triggers, SYM)
    assert SYM not in boot.ladder_recovered  # reserved for completed-rung recovery


def test_boot_keeps_same_day_unfilled_leg2_marker(tmp_path):
    """C5d: leg2 미체결(잔고==orig) + same-day 마커 → 마커 유지(재발화 차단)·트리거 유지(leg1 position 재입양)."""
    pos = _armed_position()
    trig = _armed_trigger()
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
    )
    _runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)])
    rt.position_store.save(RuntimeState(
        positions={SYM: pos}, declared_external=frozenset(),
        ladder_triggers={SYM: trig}, ladder_leg2_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_holding(SYM, 21),), now=_FRI)
    assert SYM in boot.ladder_leg2_markers  # same-day marker kept (block)
    assert _lk.has(boot.ladder_triggers, SYM)      # leg2 still armed (leg1 re-adopted INITIAL_RISK)
    assert SYM not in boot.ladder_recovered


def test_boot_expires_past_day_unfilled_leg2_marker(tmp_path):
    """C8: 지난 거래일 마커 + 잔고 미성장 → KR day-order 만료 자동 해소(마커 제거·재발화 허용)."""
    pos = _armed_position()
    trig = _armed_trigger()
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date="2026-06-24", run_id="r", created_at_utc=NOW,  # 지난 거래일
    )
    _runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)])
    rt.position_store.save(RuntimeState(
        positions={SYM: pos}, declared_external=frozenset(),
        ladder_triggers={SYM: trig}, ladder_leg2_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_holding(SYM, 21),), now=_FRI)
    assert SYM not in boot.ladder_leg2_markers  # expired (day-order) → auto-cleared


def test_boot_disarms_trigger_when_leg1_gone(tmp_path):
    """boot: leg1 position 이 청산/미보유 → leg2 트리거 disarm(진입 근거 소멸)."""
    trig = _armed_trigger()
    _runtime, rt, _box, _price_box = _rt(tmp_path, rows=[])
    rt.position_store.save(RuntimeState(
        positions={}, declared_external=frozenset(), ladder_triggers={SYM: trig},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(), now=_FRI)
    assert not _lk.has(boot.ladder_triggers, SYM)  # disarmed (no leg1 position)


# ============================ no-ladder candidate: behaviour unchanged (C6) ============================


def test_non_ladder_candidate_single_entry_unchanged(tmp_path):
    """C6: 비사다리 후보(SWING_BREAKOUT IMMEDIATE)는 사다리 라우팅 미발화 → 단일 MARKET BUY(거동 불변)·
    ladder_triggers 무생성·ladder_submissions 빈값."""
    breakout_cand = CandidateItem(
        symbol=SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        # 트리거 = S04 trigger_chain 2순위(prior_high). resistance 는 그 셋업의 stop_source 라
        # 비워 둔다(값이 있으면 사이저가 구조 스톱으로 전환된다).
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
    )
    runtime, rt, _box, _price_box = _rt_wide(tmp_path, price=72600.0)
    ledger = LoopLedger()
    r = order_tick(
        runtime, rt, {}, candidates=[breakout_cand], account_equity=_EQ, now=_FRI, ledger=ledger,
    )
    sub = r.submissions.get(SYM)
    assert sub is not None and sub.submitted is True
    assert sub.action == "ENTER_NOW"  # single market entry (not a ladder)
    assert not _lk.has(ledger.ladder_triggers, SYM)  # no ladder armed
    assert r.ladder_submissions == {}       # ladder phase inert
    assert r.ladder_legs_submitted == 0


def test_zoneless_pullback_falls_back_to_single_entry(tmp_path):
    """C6b: SWING_PULLBACK_BUY 이나 zone 좌표 없음 → 사다리 미생성 → 단일 진입 폴백(byte-불변)."""
    zoneless = CandidateItem(
        symbol=SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=72000.0, resistance=80000.0),  # no support_zone_*
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
    )
    runtime, rt, _box, _price_box = _rt_wide(tmp_path, price=72360.0)  # in pullback band [72000, 72720]
    ledger = LoopLedger()
    r = order_tick(runtime, rt, {}, candidates=[zoneless], account_equity=_EQ, now=_FRI, ledger=ledger)
    sub = r.submissions.get(SYM)
    assert sub is not None and sub.submitted is True
    assert sub.action == "ENTER_LIMIT_PULLBACK"  # single resting LIMIT (not a ladder)
    assert not _lk.has(ledger.ladder_triggers, SYM)


# ============== v3-safety MAJOR fix: arm_breakeven x leg2 whipsaw (stop_ratchet disarm) ==============


def test_stop_ratchet_disarms_leg2_no_unprotected_q2(tmp_path):
    """v3-safety MAJOR 재현(검수 손추적 그대로): leg1 75000·plan_stop 71200·leg2 72000. BE 래칫
    (current_stop=75000·state 는 INITIAL_RISK 유지) 후 하락 틱 72000 — 수정 前엔 protect 가 Q1 SELL 을
    제출한 **같은 틱**에 ladder 페이즈가 leg2 체결·grow(Q1+Q2 = Q2 1틱 미보호; working gate 는 틱 시작
    스냅샷이라 못 막음). 수정 후: current_stop >= leg2_price → leg2 **disarm**(stop_ratchet_above_leg2 —
    래칫으로 사다리 전제 소멸)·Q1만 raised stop 청산·Q2 노출 0."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=75000.0,  # arm_breakeven 래칫(state INITIAL_RISK 유지)
        high_water_price=78000.0, state=PositionState.INITIAL_RISK,
    )}
    r = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)
    # Q1 보호청산은 정상 발화(래칫 스톱 75000 >= 관측 72000 → FULL_EXIT SELL)
    assert r.exits_submitted == 1
    # leg2 는 체결이 아니라 disarm — Q2 미보호 노출 0(수정 前 red: leg2 fill·qty 42)
    row = r.ladder_submissions[SYM]
    assert row.submitted is False and row.action == "reap"
    assert row.reason == "stop_ratchet_above_leg2"
    assert not _lk.has(ledger.ladder_triggers, SYM)
    assert _lk.get(managed, SYM).qty_open == 21  # never grew to 42
    assert r.ladder_legs_submitted == 0
    assert SYM not in ledger.ladder_leg2_markers  # leg2 BUY 흔적 0


def test_stop_ratchet_boundary_equal_disarms(tmp_path):
    """경계: current_stop == leg2_price 도 disarm(체결 즉시 스톱 터치 형상). price 는 leg2 위(터치 前)라
    체결·청산 어느 쪽도 없는 순수 래칫-disarm 틱."""
    runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 21, 75000.0)], price=73000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=72000.0,  # == leg2_price(경계)
        high_water_price=77000.0, state=PositionState.INITIAL_RISK,
    )}
    r = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)
    assert r.ladder_submissions[SYM].action == "reap"
    assert r.ladder_submissions[SYM].reason == "stop_ratchet_above_leg2"
    assert not _lk.has(ledger.ladder_triggers, SYM)
    assert _lk.get(managed, SYM).qty_open == 21


def test_shadow_stop_ratchet_cancels_pending_leg(tmp_path):
    """shadow 동일 게이트(공동 disarm = 발산 폐쇄): leg1 체결 후 BE 래칫 → 하락 틱에서 pending leg2
    **취소**(무의미 fill 0). 수정 前 red: leg2 가 72000 에 체결돼 qty 42(즉시 스톱아웃 예정 매수)."""
    book = _shadow_book(tmp_path, dynamic=False)
    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    book.consider_plan_entry(
        _ladder_candidate(), PriceSnapshot(symbol=SYM, ts_iso=NOW, price=76000.0), now=now, atr=2000.0,
    )
    book.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=75000.0), None, now=now)  # leg1 fill
    pkey = book._pos_key_for_symbol(SYM)
    assert pkey is not None and book.positions[pkey].position.qty_open == 21
    # BE 래칫 시드(arm_breakeven 동형 — state INITIAL_RISK 유지·stop 만 상향·shadow 자체 replace 패턴)
    sp = book.positions[pkey]
    sp.position = replace(sp.position, current_stop=75000.0, high_water_price=78000.0)
    book.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0), None, now=now)
    assert book._plan_key_for_symbol(SYM) is None        # pending leg 취소(사다리 소멸)
    assert book.positions[pkey].position.qty_open == 21  # 무의미 leg2 fill 0


def test_parity_stop_ratchet_same_final_state(tmp_path):
    """ⓒ parity: 같은 시퀀스(BE 래칫 → 하락 72000 → 청산 완결) 양측 최종 상태 일치 — 포지션 소멸(Q1
    청산)·잔여 사다리 0·leg2 fill 0. live 는 deferred SELL(다음 틱 잔고 0 반영)·shadow 는 즉시 체결."""
    # ── live ─────────────────────────────────────────────────────────────────
    runtime, rt, box, _price_box = _rt(
        tmp_path / "live", rows=[_balance_row(SYM, 21, 75000.0)], price=72000.0,
    )
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: Position(
        run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0, per_share_risk=3800.0,
        qty_initial=21, qty_open=21, current_stop=75000.0, high_water_price=78000.0,
        state=PositionState.INITIAL_RISK,
    )}
    r1 = order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)  # SELL 제출 + disarm
    assert r1.ladder_legs_submitted == 0  # leg2 fill 0(무의미 매수 없음 — 수정 前 red: 1)
    box["rows"] = []  # SELL 체결 → 다음 폴 잔고 0
    order_tick(runtime, rt, managed, account_equity=_EQ, now=_FRI, ledger=ledger)  # exit 적용
    assert not _lk.has(managed, SYM)                      # 포지션 소멸(Q1 전량 청산)
    assert not _lk.has(ledger.ladder_triggers, SYM)       # 잔여 사다리 0
    assert SYM not in ledger.ladder_leg2_markers   # 잔여 leg2 주문 흔적 0
    # ── shadow(같은 시퀀스) ───────────────────────────────────────────────────
    book = _shadow_book(tmp_path / "shadow", dynamic=False)
    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    book.consider_plan_entry(
        _ladder_candidate(), PriceSnapshot(symbol=SYM, ts_iso=NOW, price=76000.0), now=now, atr=2000.0,
    )
    book.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=75000.0), None, now=now)
    pkey = book._pos_key_for_symbol(SYM)
    sp = book.positions[pkey]
    sp.position = replace(sp.position, current_stop=75000.0, high_water_price=78000.0)
    book.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0), None, now=now)   # disarm
    book.consider_manage(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0), now=now)       # 청산
    assert book._pos_key_for_symbol(SYM) is None   # 포지션 소멸
    assert book._plan_key_for_symbol(SYM) is None  # 잔여 사다리 0


# --------------------------- helpers ---------------------------


def _holding(symbol: str, qty: int):
    from stockbot.shared.kis.order_records import Holding
    return Holding(symbol=symbol, qty=qty, avg_price=75000.0, current_price=75000.0)


# ============================ C4a: 3-leg (leg3 rearm · owner 승인 2026-07-12) ============================
# 픽스처(shadow test_shadow_ladder_placement 3-leg 와 동일 좌표): anchor 75000·ATR 500·구조 3개 =
# ma 74800(leg1)·support 74600(leg2)·weekly 74300(leg3). plan_stop = 74300-0.4*500 = 74100.


def _ladder3_candidate(symbol: str = SYM) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=74600.0, support_zone_lo=74600.0, support_zone_hi=75000.0,
            ma_support=74800.0, weekly_support=74300.0, resistance=90000.0,
        ),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=75000.0, scenario_stop=74000.0, scenario_target=90000.0,
    )


def test_ladder_trigger_leg3_roundtrip_and_backcompat():
    """LadderTrigger leg3 필드: to_dict→from_dict 왕복 보존 + 구파일(leg3 키 부재) = None 하위호환."""
    from stockbot.position.position_store import _ladder_trigger_from_dict

    trig = replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=10)
    back = _ladder_trigger_from_dict(trig.to_dict())
    assert back == trig
    legacy = {k: v for k, v in trig.to_dict().items() if not k.startswith("leg3")}
    old = _ladder_trigger_from_dict(legacy)
    assert old.leg3_price is None and old.leg3_qty is None  # 구파일 = 2-leg 그대로


def test_ladder_trigger_leg3_invariants_fail_loud():
    """leg3 불변식: ①leg2>leg3>plan_stop ②both-or-neither ③anti-martingale(leg3_qty<=leg2_qty)."""
    from stockbot.position.position_store import StateStoreError

    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=72500.0, leg3_qty=10)   # leg3 >= leg2
    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=71000.0, leg3_qty=10)   # leg3 <= plan_stop
    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=None)  # both-or-neither
    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=22)   # qty 비증가 위반(leg2=21)


def test_ladder_build_three_leg_parity_with_shadow(tmp_path):
    """3-leg 후보: live _build_ladder_for_candidate == shadow build 좌표·qty·stop 파리티 +
    trigger 에 leg2=중간 rung(legs[1])·leg3=최심 rung(legs[2]) 정확 적재(legs[-1] 언팩 회귀 방지)."""
    cand = _ladder3_candidate()
    shadow_plan = _shadow_plan_legs(_shadow_book(tmp_path, dynamic=True), cand, atr=500.0)
    assert len(shadow_plan.legs) == 3  # 픽스처 자체 검증
    build = _build_ladder_for_candidate(
        _RtStub(atr=500.0), cand, primary_pb="SWING_PULLBACK_BUY", breakout_retest_queue=False,
        breakout_trigger=None, atr=500.0, account_equity=_EQ, trading_date=_TRADING_DATE,
        run_id="r1", ladder_params=LadderParams(), dynamic_placement_enabled=True,
    )
    assert build is not None
    assert build.entry_price == pytest.approx(shadow_plan.legs[0].trigger_price)
    assert build.leg1_sizing.qty == shadow_plan.legs[0].qty
    assert build.trigger.leg2_price == pytest.approx(shadow_plan.legs[1].trigger_price)
    assert build.trigger.leg2_qty == shadow_plan.legs[1].qty
    assert build.trigger.leg3_price == pytest.approx(shadow_plan.legs[2].trigger_price)
    assert build.trigger.leg3_qty == shadow_plan.legs[2].qty
    assert build.trigger.plan_stop == pytest.approx(shadow_plan.plan_stop)


def test_e2e_leg3_rearm_after_leg2_grow_then_final_fill(tmp_path):
    """rearm e2e: leg3 보유 트리거 → leg2 터치·grow 후 트리거가 **rearm**(leg3 승격·disarm 아님) →
    다음 틱 leg3 터치 → grow → 트리거 해소(사다리 종료). 앞당김 추적 상태 승계 확인."""
    from stockbot.shared.quant.limit_reaper import ReapParams

    runtime, rt, box, price_box = _rt_wide(
        tmp_path, rows=[_balance_row(SYM, 21, avg=75000.0)], price=72000.0,
    )
    ledger = LoopLedger()
    trig = replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=10)
    ledger.ladder_triggers[make_position_key(SYM, trig.strategy_id)] = trig
    managed = {SYM: _armed_position()}
    # M-U7 leg2 forecast 게이트 우회: 이 e2e 는 leg3 rearm 사다리 역학(승격·마커 해소·grow 수학)을
    # 격리 검증한다. 언더워터 rung 터치 시 forecast 가 EXIT lean → 게이트가 leg2 add 를 정당하게 보류
    # (forecast_exit_block_leg2)하나, 그 게이트 자체는 test_leg2_forecast_* 소관이다. 기존 reap 테스트
    # (test_leg2_reaped_when_volume_gone)와 동형으로 forecast_gated=False 로 통과시킨다.
    _reap = ReapParams(forecast_gated=False)
    # tick1: price 72000 = leg2 터치 → MARKET BUY ACK; no grow/rearm before balance truth.
    r1 = order_tick(runtime, rt, managed, candidates=[], account_equity=_EQ, now=_FRI, ledger=ledger,
                    reap_params=_reap)
    assert r1.ladder_submissions[SYM].submitted is True
    assert r1.ladder_submissions[SYM].action == "leg2_fill"
    assert _lk.get(managed, SYM).qty_open == 21
    assert SYM in ledger.ladder_leg2_markers
    # tick2: balance 42 confirms leg2; SYNC grows/rearms, then price 71500 submits promoted leg3.
    box["rows"] = [_balance_row(SYM, 42, avg=73500.0)]
    price_box["price"] = 71500.0
    r2 = order_tick(runtime, rt, managed, candidates=[], account_equity=_EQ, now=_FRI, ledger=ledger,
                    reap_params=_reap)
    assert r2.ladder_submissions[SYM].submitted is True
    assert _lk.get(managed, SYM).qty_open == 42
    t2 = _lk.get(ledger.ladder_triggers, SYM)
    assert t2.leg1_price == pytest.approx(72000.0)   # 직전 rung = 앞당김 band 상단
    assert t2.leg2_price == pytest.approx(71500.0)   # leg3 승격
    assert t2.leg2_qty == 10
    assert t2.leg3_price is None and t2.leg3_qty is None  # 소거(다음 rung 1개만)
    assert SYM in ledger.ladder_leg2_markers  # promoted leg3 now awaits fill truth
    # tick3: balance 52 confirms promoted rung; grow and final trigger retirement.
    box["rows"] = [_balance_row(SYM, 52, avg=(73500.0 * 42 + 71500.0 * 10) / 52)]
    order_tick(runtime, rt, managed, candidates=[], account_equity=_EQ, now=_FRI, ledger=ledger,
               reap_params=_reap)
    grown = _lk.get(managed, SYM)
    assert grown.qty_open == 52
    assert grown.current_stop >= 71200.0  # plan_stop floor; same-tick manage may raise, never lower
    assert not _lk.has(ledger.ladder_triggers, SYM)  # 마지막 rung → 사다리 종료


def test_boot_crash_window_rearms_leg3_instead_of_dropping(tmp_path):
    """감사 S3 해소: 크래시-윈도우 leg2 회복 grow 시 **leg3 보유** 트리거는 boot 가 rearm(leg3 승격)해
    살린다 — 구거동(무조건 해소)이면 leg3 침묵 소실(라이브 rearm 미영속 크래시 = under-exposure 갭)."""
    _runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 42, 73500.0)], price=72000.0)
    pos = _armed_position()  # orig qty 21
    trig = replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=10)
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
        strategy_id=trig.strategy_id, broker_order_no="0000117057", org_no="91252",
    )
    rt.position_store.save(RuntimeState(
        positions={SYM: pos}, declared_external=frozenset(),
        ladder_triggers={SYM: trig}, ladder_leg2_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_holding(SYM, 42),), now=_FRI)
    assert SYM in boot.ladder_recovered
    assert _lk.get(boot.managed, SYM).qty_open == 42  # 회복 grow 그대로
    t = _lk.get(boot.ladder_triggers, SYM)            # 해소 아님 — rearm 생존
    assert t.leg1_price == pytest.approx(72000.0)     # 직전 rung(구 leg2) = band 상단
    assert t.leg2_price == pytest.approx(71500.0)     # leg3 승격
    assert t.leg2_qty == 10
    assert t.leg3_price is None and t.leg3_qty is None
    assert SYM not in boot.ladder_leg2_markers        # 마커는 종전대로 해소


def test_boot_crash_window_two_leg_trigger_still_resolved_pin(tmp_path):
    """파리티 pin: leg3 없는(2-leg) 트리거는 회복 grow 후 종전대로 해소(구거동 byte-동형) —
    기존 test_boot_recovers_crash_window_leg2_fill 과 동일 형상 재확인(S3 수정의 무영향 증명)."""
    _runtime, rt, _box, _price_box = _rt(tmp_path, rows=[_balance_row(SYM, 42, 73500.0)], price=72000.0)
    trig = _armed_trigger()
    marker = PyramidAddMarker(
        symbol=SYM, add_qty=21, price=72000.0, expected_pyramid_count=1, orig_qty_open=21,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
        strategy_id=trig.strategy_id, broker_order_no="0000117057", org_no="91252",
    )
    rt.position_store.save(RuntimeState(
        positions={SYM: _armed_position()}, declared_external=frozenset(),
        ladder_triggers={SYM: trig}, ladder_leg2_markers={SYM: marker},
    ))
    boot = boot_rehydrate_or_halt(rt, holdings=(_holding(SYM, 42),), now=_FRI)
    assert SYM in boot.ladder_recovered
    assert not _lk.has(boot.ladder_triggers, SYM)  # 2-leg = 트리거 해소(구거동)


# ============================ 참여율 상한(2026-09-07) — 사다리 order/shadow 배선 ============================
# 감사(S2): 참여율 clip 이 단일 진입 사이징에만 걸려 사다리(눌림/리테스트) 경로가 상한을 우회했다.
# 사다리 총 notional 은 정의상 단일 진입보다 크므로 우회 폭도 그만큼 컸다.

_ADV_TIGHT = 100_000_000.0   # 1% = 100만원 → 21주 사다리(총 308.7만) 를 6주로 축소
_ADV_LOOSE = 1_000_000_000.0  # 1% = 1천만원 > 308.7만 → 상한 미발동


def _ladder_build(*, adv, cand=None):
    return _build_ladder_for_candidate(
        _RtStub(atr=2000.0, adv=adv), cand or _ladder_candidate(),
        primary_pb="SWING_PULLBACK_BUY", breakout_retest_queue=False, breakout_trigger=None,
        atr=2000.0, account_equity=_EQ, trading_date=_TRADING_DATE, run_id="r1",
        ladder_params=LadderParams(), dynamic_placement_enabled=False,
    )


def test_order_ladder_participation_cap_shrinks_both_legs_and_keeps_the_ratio():
    """order 사다리: 저유동 종목이면 leg1·leg2 가 **같은 비율로** 줄고 총 notional 이 1%ADV 아래로."""
    free = _ladder_build(adv=None)
    capped = _ladder_build(adv=_ADV_TIGHT)
    assert free is not None and capped is not None
    assert (free.leg1_sizing.qty, free.trigger.leg2_qty) == (21, 21)
    assert (capped.leg1_sizing.qty, capped.trigger.leg2_qty) == (6, 6)  # 50/50 비율 보존
    total = capped.leg1_sizing.qty * capped.entry_price + (
        capped.trigger.leg2_qty * capped.trigger.leg2_price
    )
    assert total <= _ADV_TIGHT * 0.01 + 1e-9
    # 좌표(계획가·plan_stop)는 수량 clip 과 무관하게 불변 — 상한은 기하를 건드리지 않는다.
    assert capped.entry_price == free.entry_price
    assert capped.trigger.leg2_price == free.trigger.leg2_price
    assert capped.leg1_sizing.stop_loss == free.leg1_sizing.stop_loss


def test_order_ladder_participation_cap_is_stamped_on_leg1_sizing():
    """왜 줄었는지·얼마나 얹혔는지가 leg1 사이징에 남는다(단일 진입 사이저와 같은 어휘)."""
    capped = _ladder_build(adv=_ADV_TIGHT)
    assert capped is not None
    assert capped.leg1_sizing.capped_by == "participation"
    assert capped.leg1_sizing.participation_pct == pytest.approx(0.882)  # 882,000 / 1억


def test_order_ladder_without_adv_seam_is_byte_identical_and_says_so():
    """완료봉 seam 이 없으면(ADV NaN) 수량은 구 동작 그대로 + participation_pct=NaN(조용한 강등 금지)."""
    free = _ladder_build(adv=None)
    loose = _ladder_build(adv=_ADV_LOOSE)
    assert free is not None and loose is not None
    assert free.leg1_sizing.qty == loose.leg1_sizing.qty == 21
    assert free.leg1_sizing.capped_by is None
    assert math.isnan(free.leg1_sizing.participation_pct)
    assert loose.leg1_sizing.participation_pct == pytest.approx(0.3087)  # 상한 미발동·측정은 기록


def test_order_ladder_participation_below_one_share_is_no_ladder(tmp_path):
    """1%ADV 가 2-leg 을 못 대면 leg 을 버려 모양을 바꾸지 않고 사다리 자체를 만들지 않는다."""
    assert _ladder_build(adv=10_000_000.0) is None  # 1% = 10만원 < leg1 1주(75,000)+leg2 1주(72,000)
    # shadow 도 동형 — 계획 미생성(False) 이라 호출부가 단일 경로로 폴백한다.
    book = _shadow_book(tmp_path, dynamic=False)
    assert _shadow_plan_legs(book, _ladder_candidate(), atr=2000.0, adv=10_000_000.0) is None


def test_ladder_participation_cap_order_shadow_qty_parity(tmp_path):
    """같은 입력·같은 ADV 면 order 사다리와 shadow 사다리 수량이 같다(cohort R 분모 일치)."""
    cand = _ladder_candidate()
    shadow_plan = _shadow_plan_legs(
        _shadow_book(tmp_path, dynamic=False), cand, atr=2000.0, adv=_ADV_TIGHT,
    )
    build = _ladder_build(adv=_ADV_TIGHT, cand=cand)
    assert shadow_plan is not None and build is not None
    assert build.leg1_sizing.qty == shadow_plan.legs[0].qty
    assert build.trigger.leg2_qty == shadow_plan.legs[-1].qty
    assert shadow_plan.capped_by == "participation"
    assert build.leg1_sizing.participation_pct == pytest.approx(shadow_plan.participation_pct)
