"""flow/13 R3-S2 (D3) — TranchePlan shadow 사다리 + 2차 앞당김 (ShadowBook.consider_plan*).

눌림(S03d/S03s zone 유효) 후보의 1차/2차 사전 계획 사다리를 shadow 에 가동한다(주문 0·shadow 전용).
IMPL_SPEC 단계3 분기표 8행 + 불변식 property 3종(1R·가격 내림차순·수량 비증가)을 핀한다.
build_tranche_plan 위임(조립·불변식 기계 강제)·order_loop.py 무접촉.
"""
from __future__ import annotations

import itertools
import json
from datetime import UTC, datetime, timedelta

import pytest
from trade.infra.runtime.shadow_lifecycle import (
    LadderParams,
    ShadowBook,
    parse_tranche_split,
)
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.contracts.feed_models import PriceSnapshot
from trade.shared.quant.limit_reaper import ReapParams
from trade.shared.quant.risk_sizer import SizingParams

from ._shadow_keys import _has_pend, _has_plan, _has_pos, _plan, _pos

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-ab12"


def _cand(
    symbol: str = "005930",
    *,
    playbook: str = "INTRADAY_PULLBACK_RETEST",
    zone_lo: float | None = 72000.0,
    zone_hi: float | None = 75000.0,
    support: float | None = 72000.0,
    scenario_stop: float | None = 71000.0,
    risk_flags: tuple[str, ...] = (),
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(
            support=support, support_zone_lo=zone_lo, support_zone_hi=zone_hi, resistance=90000.0,
        ),
        activation_required=("level_respect",), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=75000.0, scenario_stop=scenario_stop, scenario_target=90000.0,
    )


def _snap(
    symbol: str = "005930", *, price: float = 75000.0, best_ask_qty: float | None = None,
) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price, best_ask_qty=best_ask_qty)


def _book(tmp_path, **kw) -> ShadowBook:
    """사다리 조립엔 nominal equity(=sizing_params 주입)가 필요하다. apply_slippage=False = 관측가 그대로.

    P0-4: 사다리 픽스처(zone 폭 큰 stop)는 손절폭 상한(DAY 3%)에 걸리므로 넓게 열어(0.49) 사다리
    조립·체결 로직만 검증한다(손절폭 게이트는 test_shadow_stop_width.py 별도).

    dynamic_placement_enabled=False: 이 파일은 고정 zone 좌표 사다리(placement=None·byte-identical) 조립·
    체결·reap·앞당김 로직을 핀한다 — 동적 배치는 test_shadow_ladder_placement.py 가 별도 커버. 여기서
    placement 를 켜면 leg 좌표가 종목별로 바뀌어 고정 좌표 어서션이 무의미해진다."""
    kw.setdefault("max_stop_pct_day", 0.49)
    kw.setdefault("max_stop_pct_swing", 0.49)
    kw.setdefault("dynamic_placement_enabled", False)
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, **kw
    )


def _events(tmp_path) -> list[dict]:
    from trade.learn.exit_attribution import trade_event_partition_paths
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return out


def _fill_both_legs(book: ShadowBook, *, leg1_price: float = 75000.0, leg2_price: float = 72000.0):
    """leg1(zone_hi)·leg2(zone_lo) 순차 풀백 체결까지 진행. plan 은 종료(positions 로 이관)."""
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=leg1_price), None, now=_NOW)   # leg1 fill
    book.consider_plan("005930", _snap(price=leg2_price), None, now=_NOW)   # leg2 fill


# ───────────────────── DK-18 S1② 체결가 진실성(계획가 vs 관측가 · US SB-4 seen_above 파리티)

def _entry_fills(tmp_path) -> list[dict]:
    return [e["payload"] for e in _events(tmp_path) if e["event_type"] == "FILL"]


def test_marketable_at_placement_leg1_fills_at_the_observed_price(tmp_path):
    """등록 시점부터 marketable(관측가 74,000 < leg1 계획가 75,000) 이면 관측가로 체결한다.

    재현(구 결함): 계획 등록 즉시 평가에서 ``price <= leg1.trigger_price`` 가 참이라 leg1 을 75,000 —
    **시장에 프린트된 적 없는 가격** — 으로 매수했다. 진입 즉시 1,000원/주 가공 손실 + 허구 평단/MFE.
    """
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=74_000.0), now=_NOW, atr=2000.0)
    pos = _pos(book, "005930").position
    assert pos.entry_price == 74_000.0                  # 관측가(구 거동은 75,000)
    assert pos.high_water_price == 74_000.0             # MFE 도 계획가로 시딩되지 않는다
    fill = _entry_fills(tmp_path)[0]
    assert fill["price_krw"] == 74_000.0
    assert fill["execution_condition"] == "MARKETABLE_LIMIT_AT_LAST"
    assert fill["observed_price_krw"] == 74_000.0
    assert fill["trigger_price_krw"] == 75_000.0        # 계획 좌표는 provenance 로 보존
    assert fill["gap_through"] is True                  # 관측가 < 계획가 = 관통 표식


def test_marketable_gap_through_fills_every_leg_at_the_observed_price(tmp_path):
    """등록 시점 관측가가 두 leg 계획가 아래면 하위 leg 연쇄 체결도 전부 관측가다(계획가 날조 0)."""
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=71_500.0), now=_NOW, atr=2000.0)
    pos = _pos(book, "005930").position
    assert pos.entry_price == 71_500.0                  # 두 leg 가중평균도 관측가 하나
    fills = _entry_fills(tmp_path)
    assert [f["price_krw"] for f in fills] == [71_500.0, 71_500.0]
    assert {f["execution_condition"] for f in fills} == {"MARKETABLE_LIMIT_AT_LAST"}


def test_resting_touch_after_print_above_still_fills_at_the_plan_price(tmp_path):
    """위->아래 관통(등록가 76,000 -> 75,000 터치)은 진짜 resting touch → 계획가 체결 유지(무회귀)."""
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76_000.0), now=_NOW, atr=2000.0)
    assert not _has_pos(book, "005930")                 # 76,000 에선 미체결(계획가 위)
    book.consider_plan("005930", _snap(price=75_000.0), None, now=_NOW)
    assert _pos(book, "005930").position.entry_price == 75_000.0
    fill = _entry_fills(tmp_path)[0]
    assert fill["execution_condition"] == "LIMIT_TOUCH"


def test_resting_gap_through_keeps_plan_prices_for_both_legs(tmp_path):
    """등록 후 두 leg 위에서 프린트된 뒤 갭 관통하면 두 leg 다 계획가 체결(구 gap-through 규약 보존)."""
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76_000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=71_500.0), None, now=_NOW)
    fills = _entry_fills(tmp_path)
    assert [f["price_krw"] for f in fills] == [75_000.0, 72_000.0]
    assert {f["execution_condition"] for f in fills} == {"LIMIT_TOUCH"}


def test_seen_above_survives_restart(tmp_path):
    """관통 판정은 book 왕복 대상 — 재기동 후에도 계획가 체결 자격이 유지된다."""
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76_000.0), now=_NOW, atr=2000.0)
    key = book.plan_keys()[0]
    assert book.plans[key].seen_above_by_tranche == {1: True, 2: True}

    restored = _book(tmp_path)
    assert restored.plans[key].seen_above_by_tranche == {1: True, 2: True}
    restored.consider_plan("005930", _snap(price=75_000.0), None, now=_NOW + timedelta(seconds=1))
    assert _pos(restored, "005930").position.entry_price == 75_000.0


def test_legacy_book_without_seen_above_restores_conservatively(tmp_path):
    """구 book(키 부재)은 전 leg False 로 복원 — 관측되지 않은 관통을 가정해 계획가로 채우지 않는다."""
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76_000.0), now=_NOW, atr=2000.0)
    key = book.plan_keys()[0]

    raw = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
    for rec in raw["plans"].values():
        del rec["seen_above_by_tranche"]
    (tmp_path / "shadow_book.json").write_text(json.dumps(raw), encoding="utf-8")

    restored = _book(tmp_path)
    assert restored.plans[key].seen_above_by_tranche == {}
    restored.consider_plan("005930", _snap(price=74_000.0), None, now=_NOW + timedelta(seconds=1))
    assert _pos(restored, "005930").position.entry_price == 74_000.0


# ─────────────────────────────────────── 행 1: zone 유효 눌림 → 2-leg plan(단일 경로 비활성)
def test_row1_zone_valid_pullback_creates_two_leg_plan(tmp_path):
    book = _book(tmp_path)
    created = book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    assert created is True
    assert _has_plan(book, "005930") and not _has_pend(book, "005930")
    plan = _plan(book, "005930").plan
    assert len(plan.legs) == 2
    # leg1 = zone_hi(정렬), leg2 = zone_lo(정렬), plan_stop = zone_lo - 0.4*ATR
    assert plan.legs[0].trigger_price == 75000.0
    assert plan.legs[1].trigger_price == 72000.0
    assert plan.plan_stop == pytest.approx(72000.0 - 0.4 * 2000.0)


def test_ladder_leg_l1_partial_fill_survives_restart_and_preserves_remaining_heat(tmp_path):
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    key = book.plan_keys()[0]
    target = book.plans[key].plan.legs[0].qty
    assert target > 1

    book.consider_plan(
        "005930", _snap(price=75000.0, best_ask_qty=1.0), None, now=_NOW,
    )

    assert _pos(book, "005930").position.qty_open == 1
    assert book.plans[key].partial_filled_qty[1] == 1
    assert book.plans[key].plan.legs[0].status.value == "pending"
    expected_remaining_risk = (75000.0 - book.plans[key].plan.plan_stop) * (target - 1)
    assert book._open_risk_committed_krw() == pytest.approx(
        _pos(book, "005930").position.per_share_risk + expected_remaining_risk
        + book.plans[key].plan.legs[1].risk_krw(book.plans[key].plan.plan_stop)
    )

    restored = _book(tmp_path)
    assert restored.plans[key].partial_filled_qty[1] == 1
    restored.consider_plan(
        "005930", _snap(price=75000.0, best_ask_qty=float(target - 1)), None,
        now=_NOW + timedelta(seconds=1),
    )
    assert _pos(restored, "005930").position.qty_open == target
    assert restored.plans[key].plan.legs[0].status.value == "filled"
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert [e["payload"]["qty"] for e in fills[:2]] == [1, target - 1]
    assert len({e["event_id"] for e in fills[:2]}) == 2


def test_persist_degraded_holds_already_armed_ladder_leg1(tmp_path, monkeypatch):
    from trade.infra.runtime import shadow_lifecycle as sl

    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)

    def _disk_full(path, payload):
        raise OSError("full")

    monkeypatch.setattr(sl, "write_json", _disk_full)
    for _ in range(3):
        book._persist()
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)

    assert _has_plan(book, "005930")
    assert not _has_pos(book, "005930")


def test_persist_degraded_holds_unfilled_ladder_add_leg(tmp_path, monkeypatch):
    from trade.infra.runtime import shadow_lifecycle as sl

    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    qty_before = _pos(book, "005930").position.qty_open

    def _disk_full(path, payload):
        raise OSError("full")

    monkeypatch.setattr(sl, "write_json", _disk_full)
    for _ in range(3):
        book._persist()
    book.consider_plan("005930", _snap(price=72000.0), None, now=_NOW)

    assert _has_plan(book, "005930")
    assert _pos(book, "005930").position.qty_open == qty_before


def test_ladder_leg1_entry_snapshot_stamps_market_regime(tmp_path):
    """W5-L1b: 사다리 계획 시점 regime_state 동결(prov) → leg1 체결 ENTRY_SNAPSHOT 의
    feature_snapshot["market_regime"](cohort regime 축 — 체결 tick 아닌 계획/결정 tick 값)."""
    book = _book(tmp_path)
    created = book.consider_plan_entry(
        _cand(), _snap(price=76000.0), now=_NOW, atr=2000.0, regime_state="sideways"
    )
    assert created is True
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["market_regime"] == "sideways"


def test_row1_plan_deactivates_single_pending_path(tmp_path):
    """plan 있는 심볼은 consider_entry/consider_arm_limit 가 거부(종목당 1 경로)."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    # 같은 심볼로 단일 진입/무장 시도 → 거부(plan 존재)
    from trade.entry.entry_decider import TriggerIntent
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is False
    assert book.consider_arm_limit(
        _cand(), _snap(), limit_price=75000.0, now=_NOW
    ) is False
    _ = TriggerIntent  # imported for parity with the loop wiring


# ── F1(safety-audit 2026-07-14·S-U2 latent coupling): PULLBACK_LIMIT ARM 의 structure_lo 동결 가드
#    (consider_entry:1072/order_loop:3471 미러). S-U2 로 intraday_swing_low(눌림 anchor 위 가능)가
#    unguarded structure_lo 로 새면 체결 첫 폴부터 anticipatory breach 오청산(structure_lo>entry).
def test_su2_f1_arm_structure_lo_dropped_when_not_below_anchor(tmp_path):
    book = _book(tmp_path)
    armed = book.consider_arm_limit(
        _cand(), _snap(), limit_price=72000.0, now=_NOW, atr=2000.0, structure_stop=73000.0,
    )
    assert armed is True
    pend = next(iter(book.pending_limits.values()))
    assert pend.provenance["structure_lo"] is None   # 73000 >= anchor(72000) → 미운반


def test_su2_f1_arm_structure_lo_kept_when_below_anchor(tmp_path):
    book = _book(tmp_path)
    armed = book.consider_arm_limit(
        _cand(), _snap(), limit_price=72000.0, now=_NOW, atr=2000.0, structure_stop=71500.0,
    )
    assert armed is True
    pend = next(iter(book.pending_limits.values()))
    assert pend.provenance["structure_lo"] == 71500.0   # < anchor → 운반(band 기준)


# ─────────────────────────────────────── 행 2: zone 부재/degenerate → 단일 경로 불변(핀)
@pytest.mark.parametrize(
    "zone_lo,zone_hi",
    [(None, 75000.0), (72000.0, None), (75000.0, 72000.0), (73000.0, 73000.0)],
    ids=["no_lo", "no_hi", "inverted", "degenerate_equal"],
)
def test_row2_zone_absent_or_degenerate_no_plan(tmp_path, zone_lo, zone_hi):
    book = _book(tmp_path)
    created = book.consider_plan_entry(
        _cand(zone_lo=zone_lo, zone_hi=zone_hi), _snap(price=76000.0), now=_NOW, atr=2000.0,
    )
    assert created is False
    assert not _has_plan(book, "005930")


def test_row2_non_pullback_playbook_no_plan(tmp_path):
    book = _book(tmp_path)
    created = book.consider_plan_entry(
        _cand(playbook="INTRADAY_ORB"), _snap(price=76000.0), now=_NOW, atr=2000.0,
    )
    assert created is False


def test_row2_no_atr_no_plan(tmp_path):
    book = _book(tmp_path)
    assert book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=None) is False


def test_row2_disclosure_block_no_plan(tmp_path):
    book = _book(tmp_path)
    created = book.consider_plan_entry(
        _cand(risk_flags=("disclosure_block",)), _snap(price=76000.0), now=_NOW, atr=2000.0,
    )
    assert created is False


def test_row2_legacy_no_equity_no_plan(tmp_path):
    """sizer 미주입(legacy·nominal equity 부재) book 은 사다리 inert(honest·False)."""
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=False)  # no sizing_params
    assert book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0) is False


# ─────────────────────────────────────── 행 3: leg1 만 체결 후 TP1 → leg2 소멸(INITIAL_RISK 이탈)
def test_row3_tp1_after_leg1_reaps_leg2(tmp_path):
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill @75000
    pos = _pos(book, "005930").position
    # TP1 target = entry + tp1_r*R. 큰 상승 → manage 가 TP1(state != INITIAL_RISK)
    tp1_price = pos.entry_price + 5.0 * pos.per_share_risk
    book.consider_manage("005930", _snap(price=tp1_price), now=_NOW)
    assert _pos(book, "005930").position.state.value != "INITIAL_RISK"
    # plan tick: state 이탈 → 미체결 leg2 reap(plan dict 소멸)
    book.consider_plan("005930", _snap(price=tp1_price), None, now=_NOW)
    assert not _has_plan(book, "005930")
    assert _has_pos(book, "005930")  # 포지션(leg1)은 계속 관리


def test_volume_gone_after_leg1_reaps_leg2(tmp_path):
    # M-U7: rvol 건조 단독으로는 structure 살아있으면 유지. gate OFF 또는 EXIT lean 일 때 reap.
    # 여기선 forecast_gated=False → 구거동(rvol 단독 reap) 회귀 고정.
    book = _book(tmp_path, reap_params=ReapParams(rvol_floor=1.0, forecast_gated=False))
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill @75000
    assert _pos(book, "005930").position.state.value == "initial_risk"
    mid_price = _plan(book, "005930").plan.legs[-1].trigger_price + 500.0
    book.consider_plan("005930", _snap(price=mid_price), 0.5, now=_NOW)
    assert not _has_plan(book, "005930")          # 미체결 leg2 취소
    assert _has_pos(book, "005930")          # leg1 포지션은 계속 관리


def test_volume_dry_but_structure_alive_keeps_leg2(tmp_path):
    # M-U7: rvol 건조 + structure 위 홀드 → HOLD multi-axis → leg2 유지(흔들기 생존).
    book = _book(tmp_path, reap_params=ReapParams(rvol_floor=1.0, forecast_gated=True))
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    mid_price = _plan(book, "005930").plan.legs[-1].trigger_price + 500.0
    book.consider_plan("005930", _snap(price=mid_price), 0.5, now=_NOW)
    assert _has_plan(book, "005930")
    assert _has_pos(book, "005930")


def test_volume_present_after_leg1_no_reap(tmp_path):
    # rvol >= floor → reap 안 함(사다리 유지·leg2 대기).
    book = _book(tmp_path, reap_params=ReapParams(rvol_floor=1.0))
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill
    mid_price = _plan(book, "005930").plan.legs[-1].trigger_price + 500.0
    book.consider_plan("005930", _snap(price=mid_price), 2.5, now=_NOW)  # rvol 정상
    assert _has_plan(book, "005930")              # 사다리 유지


# ─────────────────────────────────── 행 4: gap-through ≤ plan_stop → resting leg 체결 후 stop-out(fill-through)
# R3-S3 검수 정정: leg 는 각 지정가 resting BUY LIMIT 이므로 price 가 plan_stop 아래로 관통하려면 반드시 leg
# 지정가를 먼저 통과 = 이미 체결됐다. invalidation reap 을 체결보다 선행하면 이 gap-through 손실 trade 를
# cohort 에서 삭제(expectancy 상방 편향) → 체결 평가 후 잔여 미체결 leg 에만 reap 적용(consider_pending 규약).
def test_row4_gapdown_after_leg1_fills_leg2_then_stops_position(tmp_path):
    """leg1 체결 후 gap-down ≤ plan_stop → leg2 도 지정가 체결(fill-through) → 다음 manage 패스가 stop-out.
    leg2 를 '취소'하지 않는다(live 라면 resting BUY LIMIT@leg2 가 관통 시 반드시 체결됐을 손실 trade)."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill @75000
    q1 = _pos(book, "005930").position.qty_open
    plan_stop = _plan(book, "005930").plan.plan_stop
    gap = plan_stop - 100.0
    # gap-through: leg2(72000)를 관통 → leg2 지정가 체결(fill-through)·position rebuild·plan 종료.
    book.consider_plan("005930", _snap(price=gap), None, now=_NOW)
    assert not _has_plan(book, "005930")          # 두 leg 모두 체결 완료 → 사다리 종료
    pos = _pos(book, "005930").position
    assert pos.qty_open > q1                    # leg2 도 체결됨(reap 이 아니라 fill)
    # 다음 manage 패스가 stop-out → 손실이 cohort 에 기록(삭제 아님).
    book.consider_manage("005930", _snap(price=gap), now=_NOW)
    assert not _has_pos(book, "005930")
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1
    # 1R property: 총손실(양 leg 체결 → stop-out) ≤ 계획 리스크(1R budget).
    total_loss = pos.qty_open * (pos.entry_price - plan_stop)
    assert total_loss <= book._risk_budget_krw + 1e-6


def test_row4_gapdown_before_leg1_fills_both_legs_then_stops(tmp_path):
    """leg1 미체결 상태에서 price 가 plan_stop 아래로 관통 → leg1·leg2 각 지정가 체결(fill-through) → 포지션
    존재 → 다음 manage 패스가 stop-out. reap 으로 손실 trade 를 삭제하지 않는다(fill-before-invalidation)."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    plan = _plan(book, "005930").plan
    leg1_px, leg2_px = plan.legs[0].trigger_price, plan.legs[1].trigger_price
    plan_stop = plan.plan_stop
    # 갭다운 관통(price <= plan_stop < leg2 < leg1) → 한 패스에서 leg1·leg2 모두 지정가 체결.
    book.consider_plan("005930", _snap(price=plan_stop - 100.0), None, now=_NOW)
    assert not _has_plan(book, "005930")           # 두 leg 체결 완료 → 사다리 종료
    assert _has_pos(book, "005930")           # 포지션 존재(reap 아님)
    pos = _pos(book, "005930").position
    # 가중 진입가는 leg1·leg2 지정가 사이(둘 다 체결됐다는 증거).
    assert leg2_px <= pos.entry_price <= leg1_px
    # 다음 manage 패스가 stop-out → 손실 저널링.
    book.consider_manage("005930", _snap(price=plan_stop - 100.0), now=_NOW)
    assert not _has_pos(book, "005930")
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1
    # 1R property: 갭 관통 → 양 leg 체결 → stop-out 총손실 ≤ 계획 리스크.
    total_loss = pos.qty_open * (pos.entry_price - plan_stop)
    assert total_loss <= book._risk_budget_krw + 1e-6


# ─────────────────────────────────────── 행 5: 앞당김 조건 충족 → p 체결·qty 재계산·불변식 유지
def test_row5_early_pull_fills_leg2_at_observed_price(tmp_path):
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill
    q1 = _pos(book, "005930").position.qty_open
    q2_planned = _plan(book, "005930").plan.legs[-1].qty
    # 50% 침투(mid=73500 이하) → 2연속 상승 → rvol>=1.5. p=73400 ∈ (72000,75000).
    book.consider_plan("005930", _snap(price=73000.0), 1.6, now=_NOW)  # penetrate mid
    book.consider_plan("005930", _snap(price=73200.0), 1.6, now=_NOW)  # up1
    book.consider_plan("005930", _snap(price=73400.0), 1.6, now=_NOW)  # up2 -> EARLY
    assert not _has_plan(book, "005930")  # leg2 조기 체결 완료 → plan 종료
    pos = _pos(book, "005930").position
    q_early = pos.qty_open - q1
    assert 1 <= q_early <= q2_planned  # 수량 비증가(앞당김 qty <= 계획 qty2)
    # LEG_EARLY 메타(early=True) FILL 이벤트 존재
    early_fills = [
        e for e in _events(tmp_path)
        if e["event_type"] == "FILL" and e["payload"].get("early") is True
    ]
    assert len(early_fills) == 1


def test_row5_early_pull_blocked_without_two_up(tmp_path):
    """2연속 상승 미충족(하락 중)이면 앞당김 발화 안 함."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    book.consider_plan("005930", _snap(price=73400.0), 1.6, now=_NOW)  # 침투·단발
    book.consider_plan("005930", _snap(price=73300.0), 1.6, now=_NOW)  # 하락 → two_up False
    assert _has_plan(book, "005930")  # leg2 여전히 pending(앞당김 미발화)
    assert _plan(book, "005930").plan.legs[-1].status.value == "pending"


def test_row5_early_pull_blocked_low_rvol(tmp_path):
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    book.consider_plan("005930", _snap(price=73000.0), 1.0, now=_NOW)  # rvol < 1.5
    book.consider_plan("005930", _snap(price=73200.0), 1.0, now=_NOW)
    book.consider_plan("005930", _snap(price=73400.0), 1.0, now=_NOW)
    assert _has_plan(book, "005930")  # rvol 게이트 미충족 → 앞당김 무산


# ─────────────────────────────────────── 행 6: 앞당김 후 잔여리스크<1주 → skip·pending 유지
def test_row6_early_pull_below_one_share_skips(tmp_path):
    """앞당김 시 잔여 R 예산으로 1주도 못 사면 skip(leg2 pending 유지). budget=7000 → 2-leg(q1=1·q2=1)·
    앞당김가(73400)에서 잔여리스크(800) / psr_early(2200) = 0주 → skip."""
    book = _book(tmp_path, risk_budget_krw=7000.0)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    assert _has_plan(book, "005930")
    assert len(_plan(book, "005930").plan.legs) == 2  # leg2 가 drop 되지 않았음(2-leg)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill (q1=1)
    book.consider_plan("005930", _snap(price=73000.0), 1.6, now=_NOW)
    book.consider_plan("005930", _snap(price=73200.0), 1.6, now=_NOW)
    book.consider_plan("005930", _snap(price=73400.0), 1.6, now=_NOW)  # 앞당김 시도 → qty_early<1 skip
    # leg2 는 여전히 pending(앞당김 무산·계획가 대기)
    assert _has_plan(book, "005930")
    assert _plan(book, "005930").plan.legs[-1].status.value == "pending"


# ─────────────────────────────────────── 행 7: 재시작 → plan/leg 상태 D7 왕복
def test_row7_plan_state_survives_restart(tmp_path):
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill
    tid = _plan(book, "005930").trade_id
    plan_stop = _plan(book, "005930").plan.plan_stop
    # 새 book(같은 log_dir) = 재시작. plan·leg 상태·trade_id·zone 복원.
    book2 = _book(tmp_path)
    assert _has_plan(book2, "005930")
    sp2 = _plan(book2, "005930")
    assert sp2.trade_id == tid
    assert sp2.plan.plan_stop == plan_stop
    assert sp2.plan.legs[0].status.value == "filled"   # leg1 filled 보존
    assert sp2.plan.legs[1].status.value == "pending"  # leg2 pending 보존
    assert sp2.zone_hi == 75000.0 and sp2.zone_lo == 72000.0
    # 복원 후 leg2 풀백 체결 이어짐(왕복 무결)
    book2.consider_plan("005930", _snap(price=72000.0), None, now=_NOW)
    assert not _has_plan(book2, "005930")


def test_row7_stale_reap_after_horizon(tmp_path):
    """미체결 leg 가 stale horizon(어제 무장) 넘으면 reap(reap ④)."""
    book = _book(tmp_path, limit_timeout_sec=60.0)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    later = _NOW + timedelta(seconds=120.0)  # timeout 초과
    book.consider_plan("005930", _snap(price=76000.0), None, now=later)  # 체결 안 되고 stale
    assert not _has_plan(book, "005930")


# ─────────────────────────────────────── 행 8 + property: 총손실 ≤ 1R (모든 체결 조합)
def _all_fill_combinations():
    """(leg1 filled?, leg2 mode) 전 조합 그리드. leg2 mode ∈ {none, planned, early}."""
    return itertools.product([True], ["none", "planned", "early"])


@pytest.mark.parametrize("leg1_filled,leg2_mode", list(_all_fill_combinations()))
@pytest.mark.parametrize("budget", [30_000.0, 100_000.0, 500_000.0])
@pytest.mark.parametrize("atr", [1000.0, 2000.0, 4000.0])
def test_property_total_loss_at_stop_within_one_r(tmp_path, leg1_filled, leg2_mode, budget, atr):
    """property ①: 어떤 체결 조합에서도 Σqtyx(entry-plan_stop) ≤ 계획 리스크(1R budget). 사다리의
    핵심 안전 불변식(build_tranche_plan + rebuild 가 함께 강제)."""
    book = _book(tmp_path, risk_budget_krw=budget)
    if not book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=atr):
        pytest.skip("budget/atr 조합으로 사다리 미조립(자금 부족·honest)")
    plan_stop = _plan(book, "005930").plan.plan_stop
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill
    if not _has_pos(book, "005930"):
        pytest.skip("leg1 미체결(자금)")
    if leg2_mode == "planned":
        book.consider_plan("005930", _snap(price=72000.0), None, now=_NOW)
    elif leg2_mode == "early":
        book.consider_plan("005930", _snap(price=73000.0), 1.6, now=_NOW)
        book.consider_plan("005930", _snap(price=73200.0), 1.6, now=_NOW)
        book.consider_plan("005930", _snap(price=73400.0), 1.6, now=_NOW)
    pos = book.positions.get("005930")
    if pos is None:
        return
    p = pos.position
    total_loss = p.qty_open * (p.entry_price - plan_stop)
    assert total_loss <= budget + 1e-6, f"total loss {total_loss} > 1R {budget}"


def test_property_prices_descending_and_qty_non_increasing(tmp_path):
    """property ②·③: leg 가격 내림차순(leg1 > leg2 > plan_stop)·수량 비증가(qty1 >= qty2 >= qty_early)."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    plan = _plan(book, "005930").plan
    # ② 가격 내림차순 + plan_stop 이 모든 leg 아래(build_tranche_plan __post_init__ 이 이미 강제·재확인)
    prices = [leg.trigger_price for leg in plan.legs]
    assert prices == sorted(prices, reverse=True)
    assert plan.plan_stop < prices[-1]
    # ③ 계획 수량 비증가
    qtys = [leg.qty for leg in plan.legs]
    assert all(a >= b for a, b in itertools.pairwise(qtys))
    q1, q2_planned = qtys[0], qtys[1]
    # 앞당김 qty_early 도 비증가(<= q2_planned) — 행5 에서 확인했으나 여기서도 핀.
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    q1_filled = _pos(book, "005930").position.qty_open
    assert q1_filled == q1
    book.consider_plan("005930", _snap(price=73000.0), 1.6, now=_NOW)
    book.consider_plan("005930", _snap(price=73200.0), 1.6, now=_NOW)
    book.consider_plan("005930", _snap(price=73400.0), 1.6, now=_NOW)
    if _has_pos(book, "005930"):
        q_early = _pos(book, "005930").position.qty_open - q1
        assert q_early <= q2_planned


# ─────────────────────────────────────── ENTRY_SNAPSHOT / trade_id 계약
def test_entry_snapshot_target_qty_is_plan_total(tmp_path):
    """ENTRY_SNAPSHOT 은 leg1 체결 시 1회(target_qty = 계획 총량). strategy_id 1급 스탬프 유지."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    plan = _plan(book, "005930").plan
    total_planned = plan.total_qty()
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 fill → SNAPSHOT
    snaps = [e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"]
    assert len(snaps) == 1
    p = snaps[0]["payload"]
    assert p["target_qty"] == total_planned          # 계획 총량(leg1 qty 아님)
    assert p["strategy_id"] == "S03d_pullback_day"    # R1 1급 스탬프(INTRADAY_PULLBACK_RETEST)


def test_leg2_fill_same_trade_id(tmp_path):
    """leg2 체결 FILL 은 leg1 과 같은 trade_id(같은 trade 누적)."""
    book = _book(tmp_path)
    _fill_both_legs(book)
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    tids = {e["trade_id"] for e in fills}
    assert len(tids) == 1  # 모든 leg fill 이 동일 trade_id


def test_leg2_rebuild_weighted_entry_and_raise_only_stop(tmp_path):
    """leg2 체결 → Position rebuild: 가중평균 entry·per_share_risk 재산·initial_stop=plan_stop 불변."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    q1 = _pos(book, "005930").position.qty_open
    book.consider_plan("005930", _snap(price=72000.0), None, now=_NOW)
    pos = _pos(book, "005930").position
    plan_stop = 72000.0 - 0.4 * 2000.0
    q2 = pos.qty_open - q1
    expected_entry = (75000.0 * q1 + 72000.0 * q2) / (q1 + q2)
    assert pos.entry_price == pytest.approx(expected_entry)
    assert pos.initial_stop == pytest.approx(plan_stop)
    assert pos.per_share_risk == pytest.approx(expected_entry - plan_stop)
    assert pos.current_stop >= pos.initial_stop  # raise-only


def test_partial_ladder_close_uses_realized_fill_r_and_preserves_plan_r(tmp_path):
    """leg1만 체결된 승자에서 계획 blended R 인플레를 막고 두 분모를 명시적으로 보존한다."""
    from trade.shared.contracts.trade_journal import RMultipleBasis

    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    plan = _plan(book, "005930").plan
    plan_r = plan.total_risk_krw() / plan.total_qty()
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1만 체결
    realized_r = _pos(book, "005930").position.per_share_risk
    assert realized_r != pytest.approx(plan_r)

    assert book.consider_operator_exit(
        "005930",
        now=_NOW + timedelta(minutes=1),
        snapshot=PriceSnapshot(
            symbol="005930", ts_iso=_TS, price=80000.0, best_bid_qty=1_000_000.0,
        ),
        reason_note="u7-i regression",
    ) == 1
    payload = next(
        e["payload"] for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"
    )
    net = payload["pnl"]["realized_net_pnl_krw"]
    qty = payload["closed_qty"]
    assert payload["risk_per_share"] == pytest.approx(realized_r)
    assert payload["planned_risk_per_share"] == pytest.approx(plan_r)
    assert payload["r_multiple_basis"] == RMultipleBasis.REALIZED_ENTRY_MINUS_INITIAL_STOP
    assert payload["pnl"]["realized_r_multiple"] == pytest.approx(net / (realized_r * qty))
    assert payload["pnl"]["realized_r_multiple"] != pytest.approx(net / (plan_r * qty))


# ─────────────────────────────────────── env 파서
def test_parse_tranche_split_default_and_valid():
    # 기본 = 50/50(유일 직접 실증 — QuantifiedStrategies averaging-down). 60/40 은 env A/B 후보.
    assert parse_tranche_split(None) == (50.0, 50.0)
    assert parse_tranche_split("") == (50.0, 50.0)
    assert parse_tranche_split("70,30") == (70.0, 30.0)
    assert parse_tranche_split("60,40") == (60.0, 40.0)  # env 오버라이드로 60/40 복원 가능


@pytest.mark.parametrize("bad", ["60", "60,40,20", "a,b"])
def test_parse_tranche_split_rejects_bad(bad):
    with pytest.raises(ValueError):
        parse_tranche_split(bad)


def test_ladder_params_rejects_martingale_weights():
    with pytest.raises(ValueError):
        LadderParams(weights=(40.0, 60.0))  # 증가(마틴게일) 거부


# ═══════════════ R4-a-3 (R3-f1): _run_shadow_step 배선 순서 — plans 를 manage 前 처리 ═══════════════
# 기존 행4 테스트(test_row4_*)는 consider_plan→manage 를 직접 호출해 순서를 스스로 고정한다. 실배선
# (_run_shadow_step)이 plans 를 manage 前에 돌리는지는 별개 — 아래는 실경로를 핀한다(현 배선 역순이면 실패).
_SESSION_NOW = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)  # 월요일 10:00 KST(연속세션·plan 체결 허용)


def test_r4a3_wiring_fills_leg2_then_stops_same_pass(tmp_path):
    """leg1 체결 후 한 틱 full gap-through 를 _run_shadow_step 으로 흘리면 (plans-before-manage 순서 덕에)
    leg2 가 먼저 지정가 체결(FILL 저널)되고 gap-through 진입 포지션의 stop-out 이 **같은 패스**에서 기록된다
    — q1+q2 를 담은 단일 TRADE_CLOSED·총손실 ≤1R. 역순(manage 먼저)이면 leg2 fill 前 stop-out·plan reap →
    leg2 몫 손실 과소 → 이 테스트가 실패한다."""
    from trade.infra.runtime.observe_loop import _run_shadow_step

    book = _book(tmp_path)
    # 사다리 생성 + leg1 체결(직전 패스). leg2 는 pending·plan 진행 중.
    assert book.consider_plan_entry(
        _cand(), _snap(price=76000.0), now=_SESSION_NOW, atr=2000.0
    ) is True
    book.consider_plan("005930", _snap(price=75000.0), None, now=_SESSION_NOW)  # leg1 fill @75000
    q1 = _pos(book, "005930").position.qty_open
    assert _has_plan(book, "005930")  # leg2 아직 미체결(사다리 진행 중)
    plan_stop = _plan(book, "005930").plan.plan_stop
    gap = plan_stop - 100.0  # leg2(72000)·plan_stop 동시 관통 = full gap-through

    # 단일 _run_shadow_step 패스: 후보 없음(진입 경로 무관·plans 루프가 book.plans 를 직접 순회).
    _run_shadow_step(
        book, [], {}, {"005930": _snap(price=gap)}, _SESSION_NOW,
    )

    # 배선 순서 증거: 한 패스에서 leg2 체결 + stop-out 모두 발생.
    assert not _has_plan(book, "005930")       # 두 leg 체결 → 사다리 종료(reap 아님)
    assert not _has_pos(book, "005930")   # 같은 패스 stop-out(manage 가 plans 뒤에 실행됨)
    evs = _events(tmp_path)
    # FILL(side=LONG) = leg1 진입 + leg2 진입 + 청산 = 3건. leg2 미저널(과소손실 결함)이면 2건(leg1+청산)
    #   → 실패. ENTRY_SNAPSHOT 은 leg1(신규 포지션)에서 1회.
    fills = [e for e in evs if e["event_type"] == "FILL" and e["payload"].get("side") == "LONG"]
    assert len(fills) == 3                  # leg1 진입 + leg2 진입 + 청산 (leg2 저널 실증)
    snaps = [e for e in evs if e["event_type"] == "ENTRY_SNAPSHOT"]
    assert len(snaps) == 1                  # 사다리 = 단일 trade(leg2 는 추가 FILL·별도 진입 아님)
    closed = [e for e in evs if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1                 # 단일 청산(q1+q2 누적)
    total_qty = int(closed[0]["payload"]["closed_qty"])
    assert total_qty > q1  # 총청산 = leg1+leg2 전량 > leg1 만
    # 1R property(row4 규약): 계획 stop 기준 총손실 ≤ 사다리 앵커 R 예산. 실제 gap 체결가는 stop 을 살짝
    # 관통(overshoot)할 수 있으므로 손실 경계는 stop 기준으로 잰다(진입 VWAP - plan_stop, row4 동형).
    entry_fills = fills[:2]  # leg1·leg2 진입 FILL(청산 FILL 제외)
    entry_vwap = (
        sum(int(e["payload"]["qty"]) * float(e["payload"]["price_krw"]) for e in entry_fills)
        / sum(int(e["payload"]["qty"]) for e in entry_fills)
    )
    total_loss_at_stop = total_qty * (entry_vwap - plan_stop)
    assert total_loss_at_stop <= book._risk_budget_krw + 1e-6


def test_r4a3_manage_not_starved_by_plan_reorder(tmp_path):
    """안전 논거 ②(manage 기아 없음): plans 를 manage 前으로 옮겨도 plan 없는 일반 보유 포지션의 manage
    (stop-out)는 같은 패스에서 정상 실행된다 — 재배선이 protect 경로를 굶기지 않는다."""
    from trade.infra.runtime.observe_loop import _run_shadow_step

    book = _book(tmp_path)
    # plan 이 아닌 단일 진입(consider_entry) 포지션 1건. atr 주입 = ATR sizer stop(sizing_params 경로).
    from trade.entry.entry_decider import TriggerIntent
    assert book.consider_entry(
        _cand(playbook="INTRADAY_ORB"), _snap(price=75000.0), would_trigger=True,
        now=_SESSION_NOW, intent=TriggerIntent.IMMEDIATE, atr=2000.0,
    ) is True
    assert _has_pos(book, "005930") and not _has_plan(book, "005930")
    stop = _pos(book, "005930").position.current_stop

    # stop 밑으로 한 틱: plans 루프는 no-op(plan 없음), manage 가 같은 패스에서 stop-out.
    _run_shadow_step(
        book, [], {}, {"005930": _snap(price=stop - 100.0)}, _SESSION_NOW,
    )
    assert not _has_pos(book, "005930")  # manage 가 굶지 않고 stop-out 수행
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1


def test_r4a3_tp1_and_leg2_cannot_both_fire(tmp_path):
    """안전 논거 ①(TP1↔leg2 동시 발화 불가): 관측가는 entry 위(TP1)·아래(leg2) 동시 불가. leg1 체결 후
    가격이 위로(TP1 영역) 가면 plan 은 leg2 를 reap(체결 아님) — 재배선이 이 상호배타를 깨지 않는다."""
    from trade.infra.runtime.observe_loop import _run_shadow_step

    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_SESSION_NOW, atr=2000.0)
    leg2_trigger = _plan(book, "005930").plan.legs[-1].trigger_price  # = 72000
    book.consider_plan("005930", _snap(price=75000.0), None, now=_SESSION_NOW)  # leg1 fill @75000
    assert _has_plan(book, "005930")

    # 가격이 위로(entry 초과·TP1 영역) → manage 가 TP1/HOLD·stop raise; plan tick 은 leg2(resting BUY
    # LIMIT@72000)를 체결하지 않는다(price>leg2). leg2 는 오직 price<=72000 일 때만 체결 = entry 아래.
    # 관측가는 위(TP1)·아래(leg2) 동시 불가 = 상호배타. 재배선(plans-before-manage)이 이를 깨지 않음을 실증.
    _run_shadow_step(
        book, [], {}, {"005930": _snap(price=79000.0)}, _SESSION_NOW,
    )
    # leg2 체결 FILL(price==leg2_trigger)이 저널에 존재하면 안 된다(TP1 방향에선 leg2 미체결·불변식).
    leg2_fills = [
        e for e in _events(tmp_path)
        if e["event_type"] == "FILL" and e["payload"].get("side") == "LONG"
        and float(e["payload"]["price_krw"]) == pytest.approx(leg2_trigger)
    ]
    assert leg2_fills == []  # leg2 진입 FILL 없음(TP1↔leg2 동시 발화 불가)


# ---------------------------------------------- 조작 레이어 B+: 운영자 pause = 신규 노출 동결
def test_entry_paused_holds_ladder_fills_and_resumes(tmp_path):
    """pause 중 = 사다리 NEW activity(leg 체결) 보류·계획 유지. 재개 = 다음 패스 정상 체결."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.set_entry_paused(True)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 가격 터치
    assert _has_plan(book, "005930")            # 계획 유지(소멸 아님)
    assert not _has_pos(book, "005930")         # 체결 보류(신규 노출 0)
    book.set_entry_paused(False)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)
    assert _has_pos(book, "005930")             # 재개 후 정상 체결


def test_entry_paused_does_not_block_stop_exit(tmp_path):
    """불변식: pause 는 EXIT 를 절대 막지 않는다 — 보유 중 스톱 히트는 pause 여부와 무관하게 청산."""
    book = _book(tmp_path)
    book.consider_plan_entry(_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0)
    book.consider_plan("005930", _snap(price=75000.0), None, now=_NOW)  # leg1 체결(보유)
    assert _has_pos(book, "005930")
    stop = _pos(book, "005930").position.current_stop
    book.set_entry_paused(True)
    book.consider_manage("005930", _snap(price=stop - 500.0), now=_NOW)  # 스톱 관통
    assert not _has_pos(book, "005930")          # pause 중에도 청산 정상
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1
