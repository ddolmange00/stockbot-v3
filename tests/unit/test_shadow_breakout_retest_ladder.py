"""S0D M-5 — breakout 리테스트 2-leg 하방 사다리 (shadow-first).

breakout-family 후보가 X-2 chase-강등으로 QUEUE(리테스트 대기)에 들어가면, 단일 진입 대신
사전 확정 2-leg 사다리(leg1=돌파선 리테스트가·leg2=support_zone_hi·plan_stop=support_zone_lo
- bufferxATR = P0 구조 스톱)를 shadow 에 배치한다(E3 §2-3 계획된 눌림 사다리 프로토콜).
anti-martingale·1R 캡·단일 plan_stop 불변식은 기존 build_tranche_plan 이 기계 강제(무변경 재사용).

분기표(핀):
  breakout QUEUE(chase-강등) ∧ zone 유효 ∧ ATR ∧ 스위치 ON → 2-leg 리테스트 사다리
  breakout QUEUE ∧ zone 부재/degenerate/ATR 부재            → 사다리 X·단일 진입도 X(fail-open)
  breakout QUEUE ∧ BREAKOUT_LADDER_ENABLED=false            → 기존 거동 byte-동일(진입 0)
  눌림(_LADDER_PLAYBOOKS) 후보                              → 기존 눌림 사다리 무회귀
  비 breakout QUEUE / would_trigger=False                   → 무변경(진입 0)
"""
from __future__ import annotations

import json
import math
from datetime import UTC, datetime
from pathlib import Path

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import (
    EntryEvalRow,
    _run_shadow_step,
    build_observe_runtime,
    observe_once,
)
from stockbot.app.runtime.run_mode import RunMode
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.tranche_plan import TrancheTrigger
from stockbot.scenario.trade_plan import build_retest_ladder_plan
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.env_loader import Settings

from ._shadow_keys import _has_pend, _has_plan, _has_pos, _plan, _pos

_TS = "2026-06-29T01:00:00+00:00"
_NOW = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)  # 월요일 10:00 KST — KR 연속세션
_RUN_ID = "counterfactual-20260629010000-ab12"
_FIX = Path(__file__).resolve().parents[1] / "fixtures" / "kis"

# 리테스트 기하(픽스처): 돌파선 78000 > 지지 존 상단 75000 > 하단 72000, ATR 2000
#   plan_stop = 72000 - 0.4*2000 = 71200 (P0 구조 스톱·눌림 사다리와 동일 버퍼)
#   min-RR(leg1 기준) = (95000-78000)/(78000-71200) = 2.5 (RR 게이트는 shadow 진입 경로 소관)
_TRIGGER = 78000.0
_ZONE_HI = 75000.0
_ZONE_LO = 72000.0
_ATR = 2000.0
_PLAN_STOP = 71200.0


def _cand(
    symbol: str = "005930",
    *,
    playbook: str = "SWING_BREAKOUT",
    candidate_types: tuple[str, ...] = ("SWING_BREAKOUT",),
    zone_lo: float | None = _ZONE_LO,
    zone_hi: float | None = _ZONE_HI,
    risk_flags: tuple[str, ...] = (),
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=candidate_types,
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(
            support=zone_lo, support_zone_lo=zone_lo, support_zone_hi=zone_hi,
            orb_high=_TRIGGER, resistance=95000.0,
        ),
        activation_required=(), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=_TRIGGER, scenario_stop=71000.0, scenario_target=95000.0,
    )


def _snap(symbol: str = "005930", *, price: float = 79000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path, **kw) -> ShadowBook:
    """사다리 조립엔 nominal equity(=sizing_params 주입) 필요. 손절폭 상한은 넓게 열어(0.49)
    사다리 조립/라우팅 로직만 검증(P0-4 게이트 자체는 test_shadow_stop_width 계열이 커버).

    dynamic_placement_enabled=False: 이 파일은 고정 trigger/zone_hi 좌표 리테스트 사다리(placement=None·
    byte-identical) 라우팅·체결을 핀한다 — 동적 배치는 test_shadow_ladder_placement.py 가 별도 커버."""
    kw.setdefault("max_stop_pct_swing", 0.49)
    kw.setdefault("dynamic_placement_enabled", False)
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, **kw
    )


def _ev(
    symbol: str = "005930",
    *,
    would_trigger: bool = False,
    invalidated: bool = False,
    breakout_retest_queue: bool = True,
    breakout_trigger: float | None = _TRIGGER,
    atr: float | None = _ATR,
) -> EntryEvalRow:
    return EntryEvalRow(
        symbol=symbol, activation_state="activated", activated=True, unmet=(),
        trigger_intent="queue", limit_price=_TRIGGER, gate_allowed=True,
        would_trigger=would_trigger, invalidated=invalidated,
        breakout_retest_queue=breakout_retest_queue, breakout_trigger=breakout_trigger,
        atr=atr,
    )


# ─────────────────────────────────────── A. 순수 빌더 (build_retest_ladder_plan)
def test_builder_geometry_legs_and_stop():
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=_TRIGGER,
        support_zone_hi=_ZONE_HI, support_zone_lo=_ZONE_LO, daily_atr=_ATR,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is not None
    assert [leg.trigger_price for leg in plan.legs] == [_TRIGGER, _ZONE_HI]
    assert plan.plan_stop == pytest.approx(_PLAN_STOP)
    # 두 leg 모두 resting PULLBACK_LIMIT(즉시진입 아님 — 리테스트 대기가 유일 진입로)
    assert all(leg.trigger is TrancheTrigger.PULLBACK_LIMIT for leg in plan.legs)
    # anti-martingale + 1R 캡(기존 TranchePlan 불변식 위임 — 여기서 property 재핀)
    qtys = [leg.qty for leg in plan.legs]
    assert qtys[0] >= qtys[1] >= 1
    assert plan.total_risk_krw() <= 100_000.0


@pytest.mark.parametrize(
    "trig,hi,lo",
    [
        (_ZONE_HI, _ZONE_HI, _ZONE_LO),      # 돌파선이 지지 상단과 같음(trig>hi 위반)
        (74000.0, _ZONE_HI, _ZONE_LO),        # 돌파선이 지지 존 안(trig<hi)
        (_TRIGGER, _ZONE_LO, _ZONE_HI),       # 존 역전(hi<lo)
        (_TRIGGER, _ZONE_HI, _ZONE_HI),       # 존 degenerate(hi==lo)
        (None, _ZONE_HI, _ZONE_LO),           # 돌파선 부재
        (_TRIGGER, None, _ZONE_LO),           # 지지 상단 부재
        (_TRIGGER, _ZONE_HI, None),           # 지지 하단(스톱 좌표) 부재
    ],
    ids=["trig_eq_hi", "trig_below_hi", "zone_inverted", "zone_equal",
         "no_trigger", "no_zone_hi", "no_zone_lo"],
)
def test_builder_degenerate_coords_none(trig, hi, lo):
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=trig,
        support_zone_hi=hi, support_zone_lo=lo, daily_atr=_ATR,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is None


def test_builder_no_atr_none():
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=_TRIGGER,
        support_zone_hi=_ZONE_HI, support_zone_lo=_ZONE_LO, daily_atr=None,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is None


def test_builder_tick_collapse_none():
    """돌파선과 지지 상단이 같은 KR tick 으로 정렬되면(내림차순 붕괴) 사다리 불성립 → None."""
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=75050.0,  # tick-down → 75000 == zone_hi
        support_zone_hi=_ZONE_HI, support_zone_lo=_ZONE_LO, daily_atr=_ATR,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is None


# ─────────────────────────────────────── B. ShadowBook.consider_breakout_retest_plan
def test_retest_plan_created_for_breakout_queue(tmp_path):
    book = _book(tmp_path)
    created = book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    )
    assert created is True
    plan = _plan(book, "005930").plan
    assert [leg.trigger_price for leg in plan.legs] == [_TRIGGER, _ZONE_HI]
    assert plan.plan_stop == pytest.approx(_PLAN_STOP)
    assert plan.total_risk_krw() <= book._risk_budget_krw  # 1R 캡
    # 앞당김 침투 판정 좌표 = 두 leg 원가(리테스트: hi=돌파선·lo=지지 상단)
    sp = _plan(book, "005930")
    assert sp.zone_hi == _TRIGGER and sp.zone_lo == _ZONE_HI
    # 계획 stop_basis = 구조(P0) — provenance 각인
    assert sp.provenance["stop_basis"] == "structure:SWING_BREAKOUT"
    assert sp.provenance["structure_lo"] == _ZONE_LO


def test_retest_plan_provenance_carries_the_liquidity_stamp(tmp_path):
    """L1-3: 계획 레코드에만 있던 상한 스탬프가 진입 provenance(→ 저널)까지 흐른다.

    사다리는 참여율 상한이 실제로 무는 대표 경로(여러 leg 합)라, 여기서 끊기면 세션 감사가
    "상한이 몇 번 물었나"를 사다리 진입에 대해 영영 셀 수 없다.
    """
    book = _book(tmp_path)
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
        avg_daily_turnover_krw=1.0e8,   # x1% = 100만 → 계획 총액 clip
        liquidity_meta={"avg_daily_turnover_krw": 1.0e8, "adv_basis": "official",
                        "adv_official_days": 20, "adv_proxy_days": 0},
    ) is True
    plan = _plan(book, "005930")
    liquidity = plan.provenance["entry_meta"]["liquidity"]
    assert liquidity["adv_basis"] == "official"
    assert liquidity["capped_by"] == plan.plan.capped_by == "participation"
    assert liquidity["participation_pct"] == plan.plan.participation_pct


def test_retest_plan_deactivates_single_paths(tmp_path):
    book = _book(tmp_path)
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    )
    # plan 있는 심볼은 단일 진입/무장 거부(종목당 1 경로 — 눌림 사다리와 동형)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is False
    assert book.consider_arm_limit(_cand(), _snap(), limit_price=_TRIGGER, now=_NOW) is False
    # 중복 사다리도 거부
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    ) is False


@pytest.mark.parametrize(
    "zone_lo,zone_hi",
    [(None, _ZONE_HI), (_ZONE_LO, None), (None, None)],
    ids=["no_lo", "no_hi", "no_zone"],
)
def test_retest_plan_zone_absent_fail_open(tmp_path, zone_lo, zone_hi):
    """leg2/스톱 좌표 부재 → 사다리 강제 금지(False·plans 미생성) — 기존 단일 QUEUE 거동 유지."""
    book = _book(tmp_path)
    created = book.consider_breakout_retest_plan(
        _cand(zone_lo=zone_lo, zone_hi=zone_hi), _snap(),
        now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    )
    assert created is False
    assert not _has_plan(book, "005930")


def test_retest_plan_switch_off_inert(tmp_path):
    book = _book(tmp_path, breakout_ladder_enabled=False)
    created = book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    )
    assert created is False
    assert not book.plans


def test_retest_plan_non_breakout_family_rejected(tmp_path):
    """X-A 파티션 defense-in-depth: 라우팅 플래그와 무관하게 비 breakout-family 후보는 거부."""
    book = _book(tmp_path)
    created = book.consider_breakout_retest_plan(
        _cand(candidate_types=("SWING_PULLBACK",)), _snap(),
        now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    )
    assert created is False


def test_retest_plan_disclosure_block_rejected(tmp_path):
    book = _book(tmp_path)
    created = book.consider_breakout_retest_plan(
        _cand(risk_flags=("disclosure_block",)), _snap(),
        now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    )
    assert created is False


def test_retest_plan_no_atr_fail_open(tmp_path):
    book = _book(tmp_path)
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=None,
    ) is False


def test_retest_plan_legacy_no_equity_inert(tmp_path):
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=False)  # sizer 미주입
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    ) is False


def test_retest_plan_legs_fill_on_pullback(tmp_path):
    """리테스트 사다리 체결 수명주기(기존 consider_plan 재사용): 돌파선 풀백 → leg1 체결(78000),
    지지 존 풀백 → leg2 체결(75000·qty 성장). 관리/스톱은 기존 positions 경로."""
    book = _book(tmp_path)
    book.consider_breakout_retest_plan(_cand(), _snap(price=79000.0), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR)
    assert not _has_pos(book, "005930")  # 79000 > leg1 — 아직 resting
    # DK-18 S1② 후속: 계획을 만든 스냅샷(79,000)은 주문이 놓이기 **전**의 프린트라 resting 근거가
    # 아니다. 등록 이후 leg1 위 관측이 한 번 있어야 그 지정가가 실제로 시장에 대기했음이 확정된다.
    book.consider_plan("005930", _snap(price=78500.0), None, now=_NOW)
    book.consider_plan("005930", _snap(price=77900.0), None, now=_NOW)  # 돌파선 리테스트
    assert _has_pos(book, "005930")
    pos1 = _pos(book, "005930").position
    assert pos1.entry_price == pytest.approx(_TRIGGER)  # canonical resting 체결가 = leg1
    qty1 = pos1.qty_open
    book.consider_plan("005930", _snap(price=74900.0), None, now=_NOW)  # 지지 존 풀백
    pos2 = _pos(book, "005930").position
    assert pos2.qty_open > qty1  # leg2 체결로 성장(계획 내 — 계획 외 추가는 구조 불가)
    assert not _has_plan(book, "005930")  # 전 leg 체결 → 사다리 종료(관리는 positions)


# ─────────────────────────────────────── C. observe 라우팅 (_run_shadow_step)
def test_step_breakout_retest_queue_creates_ladder_not_single(tmp_path):
    """chase-강등 QUEUE(would_trigger=False)가 사다리 경로로 라우팅 — 단일 진입/단일 resting 은 없다."""
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"005930": _ev()}, {"005930": _snap()}, _NOW)
    assert _has_plan(book, "005930")
    assert not _has_pos(book, "005930")
    assert not _has_pend(book, "005930")


def test_step_breakout_retest_invalidated_vetoed(tmp_path):
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"005930": _ev(invalidated=True)}, {"005930": _snap()}, _NOW)
    assert not book.plans and not book.positions and not book.pending_limits


def test_step_breakout_retest_zone_absent_no_single_fallback(tmp_path):
    """사다리 불가(zone 부재)여도 chase-강등 후보를 관측가에 단일 진입시키지 않는다(X-2 취지)."""
    book = _book(tmp_path)
    _run_shadow_step(
        book, [_cand(zone_lo=None, zone_hi=None)], {"005930": _ev()}, {"005930": _snap()}, _NOW,
    )
    assert not book.plans and not book.positions and not book.pending_limits


def test_step_plain_queue_still_no_entry(tmp_path):
    """비 리테스트 QUEUE(would_trigger=False·flag=False)는 기존대로 아무것도 안 함(회귀 핀)."""
    book = _book(tmp_path)
    _run_shadow_step(
        book, [_cand()], {"005930": _ev(breakout_retest_queue=False)}, {"005930": _snap()}, _NOW,
    )
    assert not book.plans and not book.positions and not book.pending_limits


def test_step_switch_off_byte_identical_no_entry(tmp_path):
    """BREAKOUT_LADDER_ENABLED=false → chase-강등 QUEUE 는 M-5 이전과 동일(진입 0·plans 0)."""
    book = _book(tmp_path, breakout_ladder_enabled=False)
    _run_shadow_step(book, [_cand()], {"005930": _ev()}, {"005930": _snap()}, _NOW)
    assert not book.plans and not book.positions and not book.pending_limits


def test_step_pullback_ladder_unaffected_by_switch_off(tmp_path):
    """M-5 스위치는 breakout 리테스트 전용 — 기존 눌림 사다리는 off 여도 무회귀."""
    book = _book(tmp_path, breakout_ladder_enabled=False)
    pull = CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=_ZONE_LO, support_zone_lo=_ZONE_LO, support_zone_hi=_ZONE_HI,
            resistance=95000.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(), market_cap_krw=5.0e11,
        scenario_entry=_ZONE_HI, scenario_stop=71000.0, scenario_target=95000.0,
    )
    ev = EntryEvalRow(
        symbol="000660", activation_state="activated", activated=True, unmet=(),
        trigger_intent="pullback_limit", limit_price=_ZONE_HI, gate_allowed=True,
        would_trigger=True, atr=_ATR,
    )
    _run_shadow_step(book, [pull], {"000660": ev}, {"000660": _snap("000660", price=75500.0)}, _NOW)
    assert _has_plan(book, "000660")  # 눌림 사다리 생성(무회귀)
    assert [leg.trigger_price for leg in _plan(book, "000660").plan.legs] == [_ZONE_HI, _ZONE_LO]


# ─────────────────────────────────────── D. _dry_run_entry 플래그 산출 (observe_once E2E)
_BOOK_PAYLOAD = {"rt_cd": "0", "output1": {"bidp1": "75900", "askp1": "76000"}}
# 76000 > 트리거(72000) x 1.03 x 1.005 ≈ 74578(wait_trip) → watcher QUEUE(% chase 초과·리테스트 대기)
_PRICE_CHASE = {"rt_cd": "0", "output": {"stck_prpr": "76000", "wghn_avrg_stck_prc": "74000",
                "stck_hgpr": "76500", "stck_lwpr": "71500", "acml_vol": "1000000"}}


def _settings(tmp_path):
    return Settings({
        "KIS_ENV": "paper", "KIS_BASE_URL": "https://openapivts.koreainvestment.com:29443",
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": "12345678", "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "state"), "DATA_LEDGER_DIR": str(tmp_path / "logs"),
    }, "test")


def _runtime(tmp_path):
    bal = json.loads((_FIX / "inquire_balance_with_holding.json").read_text(encoding="utf-8"))

    def handler(req: httpx.Request) -> httpx.Response:
        p = req.url.path
        if p == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in p:
            return httpx.Response(200, json=bal)
        if "inquire-price" in p:
            return httpx.Response(200, json=_PRICE_CHASE)
        if "inquire-asking-price" in p:
            return httpx.Response(200, json=_BOOK_PAYLOAD)
        return httpx.Response(404, json={"rt_cd": "1"})

    http = httpx.Client(transport=httpx.MockTransport(handler))
    rt = build_live_runtime(
        _settings(tmp_path), now_iso="2026-05-29T06:00:00+00:00", nonce="ab12",
        http=http, mode=RunMode.COUNTERFACTUAL,
    )
    return rt, http


def _e2e_cand(playbook: str, *, trigger_level: float | None = 72000.0) -> CandidateItem:
    return CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        # 돌파 트리거 = S04 trigger_chain 2순위(prior_high). resistance 는 그 셋업의 stop_source 라
        # 비워 둔다(값이 있으면 트리거·스톱 기하가 둘 다 그 레벨로 옮겨간다).
        key_levels=KeyLevels(prior_high=trigger_level, support=72000.0),
        activation_required=(), risk_flags=(), engine_votes=(), market_cap_krw=5.0e11,
    )


def test_dry_run_flags_breakout_chase_queue(tmp_path):
    """가격이 % chase band 를 넘은 breakout 후보: watcher QUEUE → breakout_retest_queue=True +
    breakout_trigger=돌파선. would_trigger 는 False(QUEUE ∉ triggering — 즉시진입 없음)."""
    rt, http = _runtime(tmp_path)
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_e2e_cand("SWING_BREAKOUT")], now=_NOW)
    row = report.entry_evals["000660"]
    assert row.trigger_intent == "queue"
    assert row.would_trigger is False
    assert row.breakout_retest_queue is True
    assert row.breakout_trigger == 72000.0
    assert row.to_dict()["breakout_retest_queue"] is True  # 텔레메트리 왕복


def test_dry_run_pullback_queue_not_flagged(tmp_path):
    """PULLBACK archetype 의 QUEUE(chase 존 대기)는 리테스트 사다리 대상이 아니다 — breakout
    candidate_types 를 겸해도 archetype 게이트가 오라우팅을 차단(latent coupling 핀)."""
    rt, http = _runtime(tmp_path)
    with http:
        obs = build_observe_runtime(rt)
        # PULLBACK anchor=support 72000: band 72720 < price 76000 <= chase_high(x1.03) 74160 는
        # 아님 → price 76000 은 chase_high 초과라 WATCH. anchor 를 75000 으로 올려 QUEUE 유도.
        cand = CandidateItem(
            symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=("SWING_PULLBACK_BUY",),
            key_levels=KeyLevels(support=75000.0, resistance=80000.0),
            activation_required=(), risk_flags=(), engine_votes=(), market_cap_krw=5.0e11,
        )
        report = observe_once(rt, obs, candidates=[cand], now=_NOW)
    row = report.entry_evals["000660"]
    # 75000 x 1.01 = 75750 < 76000 <= 75000 x 1.03 = 77250 → PULLBACK QUEUE
    assert row.trigger_intent == "queue"
    assert row.breakout_retest_queue is False
    assert row.breakout_trigger is None


# ─────────────────────────────── 참여율 상한(2026-09-07): 리테스트 사다리도 같은 clip
# 감사(S2): 참여율 clip 이 단일 진입에만 걸려 두 사다리 경로가 우회했다. 눌림만 고치면 반쪽이다.


def test_retest_plan_participation_cap_scales_legs_and_stamps(tmp_path):
    """저유동(ADV 1억) → 총 notional 이 1%(=100만) 아래로 비례 축소되고 사유가 계획에 남는다."""
    free_book, capped_book = _book(tmp_path / "free"), _book(tmp_path / "capped")
    assert free_book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    ) is True
    assert capped_book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
        avg_daily_turnover_krw=100_000_000.0,
    ) is True
    free, capped = _plan(free_book, "005930").plan, _plan(capped_book, "005930").plan
    assert len(capped.legs) == len(free.legs)              # leg 을 지우지 않았다(모양 보존)
    assert capped.legs[0].qty < free.legs[0].qty
    assert capped.total_notional_krw() <= 1_000_000.0 + 1e-9
    assert free.total_notional_krw() > 1_000_000.0
    assert capped.capped_by == "participation"
    assert capped.participation_pct == pytest.approx(
        capped.total_notional_krw() / 100_000_000.0 * 100.0
    )
    # 좌표(계획가·plan_stop)는 불변 — 상한은 수량만 줄인다.
    assert [leg.trigger_price for leg in capped.legs] == [_TRIGGER, _ZONE_HI]
    assert capped.plan_stop == pytest.approx(_PLAN_STOP)


def test_retest_plan_without_adv_is_unchanged_and_says_so(tmp_path):
    """ADV 미가용(NaN·None)은 상한 통과가 아니라 '적용 못 함' — 수량 불변 + NaN 스탬프."""
    base_book = _book(tmp_path / "base")
    assert base_book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
    ) is True
    base = _plan(base_book, "005930").plan
    for idx, absent in enumerate((None, float("nan"), 0.0)):
        book = _book(tmp_path / f"absent{idx}")
        assert book.consider_breakout_retest_plan(
            _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
            avg_daily_turnover_krw=absent,
        ) is True
        plan = _plan(book, "005930").plan
        assert [leg.qty for leg in plan.legs] == [leg.qty for leg in base.legs]
        assert plan.capped_by is None
        assert math.isnan(plan.participation_pct)


def test_retest_plan_participation_below_one_share_is_no_plan(tmp_path):
    """1%ADV 가 2-leg 1주씩도 못 대면 tail 을 버리지 않고 계획 자체를 만들지 않는다(단일 진입도 없음)."""
    book = _book(tmp_path)
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=_TRIGGER, atr=_ATR,
        avg_daily_turnover_krw=10_000_000.0,  # 1% = 10만원 < 78,000 + 75,000
    ) is False
    assert not _has_plan(book, "005930")
