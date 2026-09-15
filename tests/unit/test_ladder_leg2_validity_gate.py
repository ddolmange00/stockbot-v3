"""W1-C2: leg2 SetupValidityGate — pre-touch 무효화 reap(A안) + post-fill 사유 스탬프(B안).

order-path 최상(entry-side). lead 정책 판정(flow_V2/entry/plan.md §W1-C2, 2026-07-17 iter-19):
  * A안 = pre-touch(가격이 leg2 미터치 구간) 매 틱 ``evaluate_candidate_invalidation``(entry veto 와
    같은 SSOT) 재판정 → 확정 INVALIDATED 면 armed leg2 철회(reap "setup_invalidated"·leg1 무접촉).
  * B안 = 기존 post-fill plan_invalidated reap 로그에 무효화 fired 토큰 스탬프(기록만·fill 억제 0).
  * C안(pre-fill 게이트)은 2026-07-17 당시 기각됐으나 **STR-19 1단계(대표님 2026-09-15)로 채택**됐다
    — leg 발화는 그 시점 ``decide_scenario_verdict == YES`` 일 때만 한다. 상방 편향(crash-fill 손실
    trade 삭제) 우려는 "취소가 아니라 보류"로 완화된다: arm·계획이 남아 다음 틱에 다시 판정되므로
    편향이 삭제가 아니라 지연이 되고, 보류 사유가 deny 원장에 남아 사후에 그 편차를 셀 수 있다.

분기표(원칙 H — {pre-touch invalidated/uncertain/pass} x {터치 전/후} x {leg1 상태}):
  G1  leg1 filled·pre-touch·INVALIDATED 확정            → reap "setup_invalidated"·leg1 무접촉
  G2  leg1 filled·pre-touch·SKIPPED-only(uncertain)     → 통과(hold awaiting_leg2·트리거 유지)
  G3  leg1 filled·pre-touch·NOT_INVALIDATED             → 통과(hold)
  G4  leg1 filled·터치(gap-through 포함)·INVALIDATED 형상 → **보류**(hold ladder_leg_held_verdict_*
      — STR-19 1단계: 발화 시점 verdict==YES 조건. arm 유지·다음 틱 재판정)
  G5  leg1 resting(미체결)                               → hold "leg1_resting"(게이트 미적용·leg1 무접촉)
  G6  candidate 부재(스캔 드랍)/candidates 미배선        → 게이트 skip(fail-open·기존 거동)
  G7  breakout-family: trigger_ref=leg1(돌파 트리거)로 trigger_level_break 평가 / 눌림: honest-skip
  G8  early-advance 조건 성립 + INVALIDATED              → reap 이 조기체결보다 우선
  G9  durable 라운드트립(boot 재입양 형상) 후에도 게이트 유지
  B1  plan_invalidated reap 로그에 invalidation_fired 스탬프(shadow·reason 어휘 불변)
  S1~S4 shadow(consider_plan_key) 동형 — live 6b 와 공동 게이트·터치 보류·candidate None 무접촉
  A1  advance 단일호출 계약: order_tick/observe_once 틱당 entry_ledger.advance 정확 1회·최선행
  F2  복합키 후보 매핑(grok/codex S2): 같은 심볼 공존 setup 이 각자 자기 candidate 로만 판정 +
      strategy 불일치 = fail-open(live lookup miss·shadow _candidate_matches_setup)
"""
from __future__ import annotations

import logging
from datetime import UTC, datetime

import httpx

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import (
    ScenarioQueueReloader,
    build_observe_runtime,
    observe_once,
)
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    build_order_runtime,
    order_tick,
)
from stockbot.app.runtime.shadow_lifecycle import ShadowBook, setup_candidate_map
from stockbot.entry.conviction import ConvictionParams
from stockbot.position.keys import make_position_key
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import LadderTrigger, _ladder_trigger_from_dict
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.env_loader import Settings
from tests.unit import _live_keys as _lk

PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-06-26T01:00:00+00:00"
ACCT = "12345678"
SYM = "005930"
_FRI = datetime(2026, 6, 26, 5, 0, tzinfo=UTC)  # 금요일 14:00 KST — 연속세션
_TRADING_DATE = "2026-06-26"
_EQ = 20_000_000.0
_RUN_ID = "counterfactual-20260626010000-ab12"

# 좌표(기존 사다리 픽스처와 동일): leg1=75000 > leg2=72000 > plan_stop=71200. pre-touch 밴드=(72000,75000).
_LEG1, _LEG2, _PLAN_STOP = 75000.0, 72000.0, 71200.0

# F2: strategy_id = 등록 실값(resolve_strategy SSOT — 프로덕션 트리거 스탬프와 동일). 복합키 후보
# 매핑이 이 값으로 lookup 하므로 가짜 문자열이면 게이트가 조용히 fail-open 된다(픽스처 정합 필수).
_STRAT_PULLBACK = "S03s_pullback_swing"   # resolve_strategy("SWING_PULLBACK_BUY").strategy_id
_STRAT_BREAKOUT = "S04_swing_breakout"    # resolve_strategy("SWING_BREAKOUT").strategy_id


# --------------------------------- live 픽스처 (test_live_ladder_wiring 미러·자체 보유) ---------------


class _StubIndicators:
    def __init__(self, rvol: float | None = 2.0, atr: float | None = 2000.0) -> None:
        self._rvol, self._atr = rvol, atr

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        return self._rvol

    def get_atr(self, symbol: str) -> float | None:
        return self._atr

    def get_rsi(self, symbol: str) -> float | None:
        return None


def _settings(tmp_path) -> Settings:
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL,
            "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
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
            summary = (
                [{"tot_evlu_amt": str(int(equity)), "dnca_tot_amt": str(int(equity))}]
                if equity else []
            )
            return httpx.Response(
                200,
                json={"rt_cd": "0", "output1": list(holdings_box["rows"]), "output2": summary},
            )
        if "inquire-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output": {}})
            return httpx.Response(200, json=_price_body(price))
        if "inquire-asking-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output1": {}})
            return httpx.Response(
                200,
                json={"rt_cd": "0",
                      "output1": {"bidp1": str(int(price - 50)), "askp1": str(int(price + 50))}},
            )
        if "order-cash" in path:
            return httpx.Response(200, json=_ACK)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _ladder_manage_params():
    from stockbot.position.models import ManageParams
    return ManageParams(
        arm_r=0.9,
        structure_lo_raise_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        pyramid_max_adds=0,
    )


_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)


def _rt(tmp_path, *, rows=(), price=None, indicators=None, equity=_EQ):
    holdings_box = {"rows": list(rows)}
    price_box = {"price": price}
    http = httpx.Client(
        transport=_router(holdings_box=holdings_box, price_box=price_box, equity=equity)
    )
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(
        runtime, indicators=indicators or _StubIndicators(),
        conviction_params=_C1B_GRADE_A, manage_params=_ladder_manage_params(),
    )
    return runtime, rt


def _armed_trigger(**over) -> LadderTrigger:
    kw: dict = {
        "symbol": SYM, "leg1_price": _LEG1, "leg2_price": _LEG2, "leg2_qty": 21,
        "plan_stop": _PLAN_STOP, "strategy_id": _STRAT_PULLBACK, "support_level": _LEG2,
        "zone_hi": _LEG1, "zone_lo": _LEG2,
        "trading_date": _TRADING_DATE, "run_id": "r", "created_at_utc": NOW,
    }
    kw.update(over)
    return LadderTrigger(**kw)


def _armed_position() -> Position:
    return Position(
        run_id="r", symbol=SYM, entry_price=_LEG1, initial_stop=_PLAN_STOP,
        per_share_risk=_LEG1 - _PLAN_STOP, qty_initial=21, qty_open=21,
        current_stop=_PLAN_STOP, high_water_price=_LEG1, state=PositionState.INITIAL_RISK,
    )


def _cand(
    *, invalidation: tuple[str, ...] = (), support: float = _LEG2,
    types: tuple[str, ...] = ("SWING_PULLBACK",),
    playbooks: tuple[str, ...] = ("SWING_PULLBACK_BUY",),
    symbol: str = SYM,
) -> CandidateItem:
    """게이트 입력 후보. support 로 support_break 발동 기하를, types 로 breakout-family 를 제어."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=types,
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=playbooks,
        key_levels=KeyLevels(
            support=support, support_zone_lo=_LEG2, support_zone_hi=_LEG1, resistance=90000.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(),
        invalidation=invalidation,
        market_cap_krw=5.0e11,
        scenario_entry=_LEG1, scenario_stop=_LEG2 - 1000.0, scenario_target=90000.0,
    )


# support=74000 → threshold 74000*(1-0.5%)=73630. pre-touch price 73000 < 73630 → INVALIDATED 확정.
_INVAL_CAND: dict = {"invalidation": ("support_break_intraday",), "support": 74000.0}


def _tick(tmp_path, *, price, candidates, ledger, managed, indicators=None, rows=None):
    runtime, rt = _rt(
        tmp_path,
        rows=[_balance_row(SYM, 21, _LEG1)] if rows is None else rows,
        price=price, indicators=indicators,
    )
    return order_tick(
        runtime, rt, managed, candidates=candidates,
        account_equity=_EQ, now=_FRI, ledger=ledger,
    )


# ================================ live: pre-touch 게이트 (G1~G3·G6) ================================


def test_g1_pretouch_setup_invalidated_reaps_leg2_leg1_untouched(tmp_path):
    """G1: pre-touch(73000∈(72000,75000)) + support_break 확정 → reap setup_invalidated.
    leg1 position 무접촉(non-destructive: qty·stop 불변)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=73000.0, candidates=[_cand(**_INVAL_CAND)],
              ledger=ledger, managed=managed)
    row = r.ladder_submissions[SYM]
    assert row.action == "reap"
    assert row.reason == "setup_invalidated"
    assert row.submitted is False
    assert not _lk.has(ledger.ladder_triggers, SYM)  # 트리거 철회
    pos = _lk.get(managed, SYM)
    assert pos.qty_open == 21  # leg1 무접촉
    assert pos.current_stop == _PLAN_STOP  # 스탑 무접촉


def test_g2_pretouch_uncertain_skipped_passes(tmp_path):
    """G2: rvol_collapse 토큰 + 생산자 없음(raw None) = SKIPPED(uncertain) → 발동 없음(hold·유지)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(
        tmp_path, price=73000.0, candidates=[_cand(invalidation=("rvol_collapse",))],
        ledger=ledger, managed=managed, indicators=_StubIndicators(rvol=None),
    )
    assert r.ladder_submissions[SYM].action == "hold"
    assert r.ladder_submissions[SYM].reason == "awaiting_leg2"
    assert _lk.has(ledger.ladder_triggers, SYM)


def test_g3_pretouch_not_invalidated_passes(tmp_path):
    """G3: support=72000 → threshold 71640 < 73000 = NOT_INVALIDATED → 통과(hold·유지)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(
        tmp_path, price=73000.0,
        candidates=[_cand(invalidation=("support_break_intraday",), support=_LEG2)],
        ledger=ledger, managed=managed,
    )
    assert r.ladder_submissions[SYM].action == "hold"
    assert _lk.has(ledger.ladder_triggers, SYM)


def test_g6a_candidate_missing_gate_skips(tmp_path):
    """G6: 후보가 이번 스캔에서 드랍(candidates 에 없음) → 게이트 skip(fail-open·hold)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=73000.0, candidates=[], ledger=ledger, managed=managed)
    assert r.ladder_submissions[SYM].action == "hold"
    assert _lk.has(ledger.ladder_triggers, SYM)


def test_g6b_unwired_direct_call_byte_identical(tmp_path):
    """G6: _tick_ladder 직접 호출(candidates_by_symbol 미전달=None) = 기존 거동 byte-identical."""
    from stockbot.app.runtime.order_loop import _tick_ladder
    from stockbot.app.runtime.shadow_lifecycle import LadderParams
    from stockbot.shared.quant.limit_reaper import ReapParams
    runtime, rt = _rt(tmp_path, rows=[_balance_row(SYM, 21, _LEG1)], price=73000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=73000.0)
    subs = _tick_ladder(
        runtime, rt, managed=managed, holdings=(), external=frozenset(), blocked=frozenset(),
        snapshots={SYM: snap}, ledger=ledger, kill_switch_active=False, session_open=True,
        daily_loss_breached_flag=False, account_equity=_EQ,
        working_order_symbols=frozenset(), ladder_params=LadderParams(),
        reap_params=ReapParams(), trading_date=_TRADING_DATE,
    )
    assert subs[SYM].action == "hold"
    assert _lk.has(ledger.ladder_triggers, SYM)


# ============================ live: 발화 시점 verdict 게이트 (G4 — STR-19 1단계) =================


def test_g4a_touch_is_held_when_the_verdict_is_not_yes(tmp_path):
    """STR-19 1단계(대표님 2026-09-15): leg 발화는 **그 시점 판정이 YES 일 때만**.

    터치(72000<=leg2)했지만 무효화 어휘가 발화한 형상(72000<73630 = support_break_intraday) →
    verdict DISCARD → **보류**(취소 아님 — arm 유지·다음 틱 재판정). 논지가 깨진 뒤 계획대로
    물타는 것이 사다리가 무너지는 전형이다.

    구 규약(G4 C안 기각)은 "체결을 막으면 crash-fill 손실 trade 가 cohort 에서 삭제돼 상방 편향"
    이라 터치 체결에 무개입이었다. 보류는 그 leg 를 장부에서 지우지 않으므로 편향이 삭제가 아니라
    **지연**이 되고, 보류 사유가 deny 원장에 남아 사후에 그 편차를 셀 수 있다."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=72000.0, candidates=[_cand(**_INVAL_CAND)],
              ledger=ledger, managed=managed)
    row = r.ladder_submissions[SYM]
    assert row.action == "hold"
    assert row.reason == "ladder_leg_held_verdict_DISCARD"
    assert row.submitted is False
    assert SYM not in ledger.ladder_leg2_markers        # 주문이 나가지 않았다
    assert _lk.has(ledger.ladder_triggers, SYM)         # 보류이지 취소가 아니다


def test_g4a_prime_touch_fills_when_the_thesis_is_intact(tmp_path):
    """대조군(공허 방지): 같은 터치라도 무효화 어휘가 없으면 **체결한다**."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=72000.0, candidates=[_cand()],
              ledger=ledger, managed=managed)
    row = r.ladder_submissions[SYM]
    assert row.action == "leg2_fill"
    assert row.submitted is True
    assert _lk.get(managed, SYM).qty_open == 21  # ACK is not fill; balance confirmation owns grow
    assert SYM in ledger.ladder_leg2_markers
    assert _lk.has(ledger.ladder_triggers, SYM)  # pending fill, never reaped by invalidation


def test_g4b_gap_through_is_held_when_the_verdict_is_not_yes(tmp_path):
    """gap-through(71000<=plan_stop 71200 관통) + 무효화 형상 → 페이즈 내부에서도 **보류**.

    페이즈 직접 호출로 격리한다: e2e 는 protect SELL(stop_hit)이 같은 틱 선행해 F-2 직렬화로
    no_submit 되는 기존 거동이라(G4b' 가 그 불변을 검증) 페이즈-내 판정을 여기서 본다."""
    from stockbot.app.runtime.order_loop import _tick_ladder
    from stockbot.app.runtime.shadow_lifecycle import LadderParams
    from stockbot.shared.quant.limit_reaper import ReapParams
    runtime, rt = _rt(tmp_path, rows=[_balance_row(SYM, 21, _LEG1)], price=71000.0)
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=71000.0)
    subs = _tick_ladder(
        runtime, rt, managed=managed, holdings=(), external=frozenset(), blocked=frozenset(),
        snapshots={SYM: snap}, ledger=ledger, kill_switch_active=False, session_open=True,
        daily_loss_breached_flag=False, account_equity=_EQ,
        working_order_symbols=frozenset(), ladder_params=LadderParams(),
        # forecast_gated=False: M-U7 EXIT-lean hold(별개 기존 게이트)를 격리 — verdict 축만 검증.
        reap_params=ReapParams(forecast_gated=False), trading_date=_TRADING_DATE,
        candidates_by_key={
            make_position_key(SYM, _STRAT_PULLBACK): _cand(**_INVAL_CAND)
        },
    )
    assert subs[SYM].action == "hold"
    assert subs[SYM].reason == "ladder_leg_held_verdict_DISCARD"
    assert _lk.has(ledger.ladder_triggers, SYM)         # arm 유지


def test_g4b_prime_e2e_gap_through_not_reaped_by_gate(tmp_path):
    """G4': e2e gap-through — protect SELL 이 선행(stop_hit)하고 leg2 는 working-order 직렬화로
    no_submit(기존 거동). 게이트가 이를 reap 으로 바꾸지 않음(트리거 유지·다음 틱 재평가).

    ⚠️ verdict 게이트가 **직렬화 게이트보다 앞**이라 이 형상의 사유는 ``ladder_leg_held_verdict_*``
    다 — 두 게이트 모두 "보류·arm 유지"라 결과 의미는 같고 사유만 더 이른 축을 가리킨다."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=71000.0, candidates=[_cand(**_INVAL_CAND)],
              ledger=ledger, managed=managed)
    row = r.ladder_submissions[SYM]
    assert row.action == "hold"
    assert row.reason == "ladder_leg_held_verdict_DISCARD"
    assert _lk.has(ledger.ladder_triggers, SYM)


def test_g4c_hold_is_recorded_in_the_deny_ledger(tmp_path):
    """차단하지 않는 축과 달리 이 보류는 **주문을 안 낸 사건**이다 — 원장에 남아야 사후에
    "몇 번, 왜 보류했나"를 로그 없이 센다."""
    import json
    from pathlib import Path as _Path

    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    runtime, rt = _rt(tmp_path, rows=[_balance_row(SYM, 21, _LEG1)], price=72000.0)
    order_tick(
        runtime, rt, managed, candidates=[_cand(**_INVAL_CAND)], account_equity=_EQ,
        now=_FRI, ledger=ledger,
    )
    rows = []
    for path in sorted(_Path(runtime.partition.log_dir).glob("entry_deny-*.jsonl")):
        rows += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line]
    held = [r for r in rows if r["reason"].startswith("ladder_leg_held_verdict_")]
    assert held and held[0]["features"]["ladder_rung"] == "leg2"
    assert held[0]["features"]["verdict"] == "DISCARD"
    assert held[0]["features"]["invalidation_fired"]


# ================================ live: leg1 상태 축 (G5) =========================================


def test_g5_leg1_resting_gate_not_applied(tmp_path):
    """G5: leg1 미체결(open_buys resting) → hold leg1_resting — 게이트 미적용(leg1 무접촉 계약)."""
    from stockbot.position.position_store import OpenBuyIntent
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    ledger.open_buys[SYM] = OpenBuyIntent(
        order_id="b1", symbol=SYM, qty=21, stop_loss=_PLAN_STOP,
        run_id="r", created_at_utc=NOW,
    )
    managed: dict[str, Position] = {}
    r = _tick(tmp_path, price=73000.0, candidates=[_cand(**_INVAL_CAND)],
              ledger=ledger, managed=managed, rows=[])  # leg1 미체결 = 보유 없음
    assert r.ladder_submissions[SYM].action == "hold"
    assert r.ladder_submissions[SYM].reason == "leg1_resting"
    assert _lk.has(ledger.ladder_triggers, SYM)  # 트리거 유지(철회 없음)


# ================================ live: trigger_ref 배선 (G7) =====================================


def test_g7a_breakout_family_trigger_ref_is_leg1(tmp_path):
    """G7: breakout-family 후보 → trigger_ref=leg1(돌파 트리거). 73000 < 75000*0.995=74625 →
    trigger_level_break INVALIDATED → reap(돌파 실패 = lead 지목 실효 축)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger(strategy_id=_STRAT_BREAKOUT)
    managed = {SYM: _armed_position()}
    cand = _cand(
        invalidation=("trigger_level_break_intraday",),
        types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",),
    )
    r = _tick(tmp_path, price=73000.0, candidates=[cand], ledger=ledger, managed=managed)
    assert r.ladder_submissions[SYM].action == "reap"
    assert r.ladder_submissions[SYM].reason == "setup_invalidated"


def test_g7b_pullback_family_trigger_token_honest_skip(tmp_path):
    """G7: 눌림 후보의 trigger_level_break 토큰 = trigger_ref None → honest-skip(발동 없음·hold)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _armed_trigger()
    managed = {SYM: _armed_position()}
    cand = _cand(invalidation=("trigger_level_break_intraday",))  # SWING_PULLBACK(비-breakout)
    r = _tick(tmp_path, price=73000.0, candidates=[cand], ledger=ledger, managed=managed)
    assert r.ladder_submissions[SYM].action == "hold"
    assert _lk.has(ledger.ladder_triggers, SYM)


# ================================ live: early 우선순위·durable (G8·G9) =============================


def _early_ready_trigger(**over) -> LadderTrigger:
    """앞당김 조건 사전 충족 시드: 50% 침투(min 72100<=73500)·직전 상승·이번 틱 73000>72900=2연속."""
    return _armed_trigger(
        early_min_price=72100.0, early_prev_price=72900.0, early_prev_up=True, **over,
    )


def test_g8a_early_advance_fires_without_invalidation(tmp_path):
    """G8 대조군: invalidation 없으면 같은 시드에서 early(leg2_early)가 실제 발화 — G8b 비공허 증명."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _early_ready_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=73000.0, candidates=[_cand()], ledger=ledger, managed=managed)
    assert r.ladder_submissions[SYM].action == "leg2_early"
    assert r.ladder_submissions[SYM].submitted is True


def test_g8b_invalidation_reap_beats_early_advance(tmp_path):
    """G8: 같은 앞당김 시드 + INVALIDATED → reap 이 조기체결보다 우선(죽은 셋업 조기체결 차단)."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _early_ready_trigger()
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=73000.0, candidates=[_cand(**_INVAL_CAND)],
              ledger=ledger, managed=managed)
    assert r.ladder_submissions[SYM].action == "reap"
    assert r.ladder_submissions[SYM].reason == "setup_invalidated"
    assert _lk.get(managed, SYM).qty_open == 21  # 조기체결 없음


def test_g9_gate_holds_after_durable_roundtrip(tmp_path):
    """G9: 트리거 durable 라운드트립(to_dict→from_dict = boot 재입양 파서) 후에도 게이트 동작."""
    ledger = LoopLedger()
    ledger.ladder_triggers[SYM] = _ladder_trigger_from_dict(_armed_trigger().to_dict())
    managed = {SYM: _armed_position()}
    r = _tick(tmp_path, price=73000.0, candidates=[_cand(**_INVAL_CAND)],
              ledger=ledger, managed=managed)
    assert r.ladder_submissions[SYM].action == "reap"
    assert r.ladder_submissions[SYM].reason == "setup_invalidated"


# ================================ shadow: consider_plan_key 동형 (S1~S4·B1) ========================


def _shadow_book(tmp_path) -> ShadowBook:
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, max_stop_pct_swing=0.49, dynamic_placement_enabled=False,
    )


def _snap(price: float) -> PriceSnapshot:
    return PriceSnapshot(symbol=SYM, ts_iso=NOW, price=price)


def _book_with_leg1_filled(tmp_path):
    """사다리 생성(76000·미체결) → leg1 체결(75000). 반환 = (book, plan_key, leg1 체결 후 qty)."""
    book = _shadow_book(tmp_path)
    created = book.consider_plan_entry(_cand(), _snap(76000.0), now=_FRI, atr=2000.0)
    assert created is True
    key = book._plan_key_for_symbol(SYM)
    book.consider_plan_key(key, _snap(_LEG1), 2.0, now=_FRI, candidate=_cand())
    assert key in book.positions  # leg1 filled
    assert book.plans[key].plan.pending_legs()  # leg2 pending
    return book, key, book.positions[key].position.qty_open


def test_s1_shadow_pretouch_invalidated_cancels_pending_leg1_kept(tmp_path):
    """S1: pre-touch(73000 > leg2 72000) + 확정 INVALIDATED → 미체결 leg 철회·leg1 포지션 유지."""
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(73000.0), 2.0, now=_FRI, candidate=_cand(**_INVAL_CAND))
    assert key not in book.plans  # 미체결 leg 철회
    assert key in book.positions  # leg1 관리 지속(무접촉)
    assert book.positions[key].position.qty_open == q1


def test_s2_shadow_touch_is_held_when_the_verdict_is_not_yes(tmp_path):
    """S2(STR-19 1단계): 터치(72000) + invalidated 형상 → **보류**(체결 안 함·철회도 아님).

    live ``_tick_ladder`` 5 의 verdict 게이트와 같은 계약이다 — 계획·미체결 leg 는 남고 다음
    패스가 다시 판정한다(보류이지 취소가 아니다)."""
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(_LEG2), 2.0, now=_FRI, candidate=_cand(**_INVAL_CAND))
    assert key in book.positions
    assert book.positions[key].position.qty_open == q1   # grow 없음 = 미체결
    assert key in book.plans and book.plans[key].plan.pending_legs()   # 계획 유지(보류)


def test_s2_prime_shadow_touch_fills_when_the_thesis_is_intact(tmp_path):
    """대조군(공허 방지): 같은 터치라도 논지가 살아 있으면 체결한다."""
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(_LEG2), 2.0, now=_FRI, candidate=_cand())
    assert book.positions[key].position.qty_open > q1  # grow = 체결


def test_s3_shadow_candidate_none_gate_inert(tmp_path):
    """S3: candidate None(구 호출부/스캔 드랍) → 게이트 무접촉(pending 유지 = 기존 거동)."""
    book, key, _ = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(73000.0), 2.0, now=_FRI)
    assert key in book.plans  # 유지


def test_s4_shadow_pretouch_pass_not_invalidated(tmp_path):
    """S4: NOT_INVALIDATED(support=72000·threshold 71640<73000) → 통과(pending 유지)."""
    book, key, _ = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(
        key, _snap(73000.0), 2.0, now=_FRI,
        candidate=_cand(invalidation=("support_break_intraday",), support=_LEG2),
    )
    assert key in book.plans


def test_b1_shadow_plan_invalidated_reap_stamps_fired_tokens(tmp_path, monkeypatch, caplog):
    """B1: EXIT-lean 보류로 fill 억제된 채 price<=plan_stop → 기존 plan_invalidated reap 이
    invalidation fired 토큰을 로그에 스탬프(reason 어휘·reap 거동 불변·기록만)."""
    import stockbot.app.runtime.shadow_lifecycle as sl
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    # 강제 EXIT-lean(체결 보류) — 게이트 대상 분기(step 7)를 결정론적으로 도달시킨다(상태 검증은 실 store).
    monkeypatch.setattr(sl, "should_allow_ladder_leg_add", lambda **kw: False)
    with caplog.at_level(logging.INFO, logger=sl.log.name):
        book.consider_plan_key(
            key, _snap(71000.0), 2.0, now=_FRI, candidate=_cand(**_INVAL_CAND),
        )
    assert key not in book.plans  # 기존 reap 거동 불변
    assert key in book.positions  # leg1 유지
    assert book.positions[key].position.qty_open == q1
    recs = [
        rec for rec in caplog.records
        if rec.message == "shadow_plan_reaped"
        and getattr(rec, "trigger", None) == "plan_invalidated"
    ]
    assert recs, "plan_invalidated reap 로그 부재"
    assert "support_break_intraday" in getattr(recs[-1], "invalidation_fired", [])


# ================================ F2: 복합키 후보 매핑 (grok/codex S2) =============================


def _tick_ladder_direct(tmp_path, *, price, ledger, managed, candidates_by_key, fire_gate=None):
    from stockbot.app.runtime.order_loop import _tick_ladder
    from stockbot.app.runtime.shadow_lifecycle import LadderParams
    from stockbot.shared.quant.limit_reaper import ReapParams
    runtime, rt = _rt(tmp_path, rows=[_balance_row(SYM, 42, _LEG1)], price=price)
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=price)
    return _tick_ladder(
        runtime, rt, managed=managed, holdings=(), external=frozenset(), blocked=frozenset(),
        snapshots={SYM: snap}, ledger=ledger, kill_switch_active=False, session_open=True,
        daily_loss_breached_flag=False, account_equity=_EQ,
        working_order_symbols=frozenset(), ladder_params=LadderParams(),
        reap_params=ReapParams(), trading_date=_TRADING_DATE,
        candidates_by_key=candidates_by_key, fire_gate=fire_gate,
    )


def test_f2a_coexisting_setups_judged_by_own_candidate_only(tmp_path):
    """F2: 같은 심볼 공존 setup 2개(pullback·breakout) — 각자 **자기 candidate 로만** 판정.
    breakout 후보만 발동 기하(trigger_level_break) → breakout setup 만 reap, pullback setup 유지.
    (구 symbol first-wins 매핑이면 pullback 후보가 breakout setup 에 오주입 → breakout 미reap.)"""
    key_p = make_position_key(SYM, _STRAT_PULLBACK)
    key_b = make_position_key(SYM, _STRAT_BREAKOUT)
    ledger = LoopLedger()
    ledger.ladder_triggers[key_p] = _armed_trigger()
    ledger.ladder_triggers[key_b] = _armed_trigger(strategy_id=_STRAT_BREAKOUT)
    managed = {key_p: _armed_position(), key_b: _armed_position()}
    cand_p = _cand()  # 무효화 토큰 없음(생존)
    cand_b = _cand(
        invalidation=("trigger_level_break_intraday",),
        types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",),
    )  # 73000 < 75000*0.995 → 발동
    subs = _tick_ladder_direct(
        tmp_path, price=73000.0, ledger=ledger, managed=managed,
        candidates_by_key=setup_candidate_map([cand_p, cand_b]),
    )
    assert key_p in ledger.ladder_triggers      # pullback setup: 자기 후보(생존)로 판정 → 유지
    assert key_b not in ledger.ladder_triggers  # breakout setup: 자기 후보(발동)로 판정 → 철회
    # submissions 는 symbol-keyed(마지막 순회 = key_b 행): breakout reap 이 기록됨.
    assert subs[SYM].action == "reap"
    assert subs[SYM].reason == "setup_invalidated"


def test_f2b_strategy_mismatch_fail_open_live(tmp_path):
    """F2: 트리거 strategy 와 일치하는 후보가 맵에 없으면(발동 기하 후보가 있어도) fail-open(hold)."""
    key_b = make_position_key(SYM, _STRAT_BREAKOUT)
    ledger = LoopLedger()
    ledger.ladder_triggers[key_b] = _armed_trigger(strategy_id=_STRAT_BREAKOUT)
    managed = {key_b: _armed_position()}
    subs = _tick_ladder_direct(
        tmp_path, price=73000.0, ledger=ledger, managed=managed,
        # 발동 기하(support_break)지만 pullback setup 후보 — breakout 트리거 키와 불일치.
        candidates_by_key=setup_candidate_map([_cand(**_INVAL_CAND)]),
    )
    assert subs[SYM].action == "hold"
    assert key_b in ledger.ladder_triggers  # fail-open(무reap)


def test_f2c_shadow_mismatched_candidate_fail_open(tmp_path):
    """F2(shadow 방어심층): plan setup(S03s)과 불일치하는 breakout 후보(발동 기하)를 직접 주입해도
    _candidate_matches_setup 이 걸러 fail-open(pending 유지)."""
    book, key, _ = _book_with_leg1_filled(tmp_path)  # plan strategy = S03s_pullback_swing
    mismatched = _cand(
        invalidation=("support_break_intraday",), support=74000.0,
        types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",),
    )
    book.consider_plan_key(key, _snap(73000.0), 2.0, now=_FRI, candidate=mismatched)
    assert key in book.plans  # 오주입 차단 → 게이트 미발동(기존 거동)


# ================================ A1: advance 단일호출 계약 =======================================


class _SpyReloader(ScenarioQueueReloader):
    """entry_ledger 계약 스파이 — advance/state_for 호출 이벤트 기록(실 구현 위임·거동 불변)."""

    def __init__(self, *a, **kw) -> None:
        super().__init__(*a, **kw)
        self.events: list[str] = []

    def advance(self, *a, **kw) -> None:
        self.events.append("advance")
        return super().advance(*a, **kw)

    def state_for(self, symbol: str, playbook: str | None):
        self.events.append("state_for")
        return super().state_for(symbol, playbook)


def _spy_reloader(tmp_path) -> _SpyReloader:
    return _SpyReloader(Settings({"DATA_STATE_DIR": str(tmp_path / "q")}, "test"))


def test_a1_order_tick_calls_advance_exactly_once_and_first(tmp_path):
    """A1: order_tick 틱당 entry_ledger.advance 정확 1회 + 큐 상호작용 최선행(SA-2 advance→평가)."""
    runtime, rt = _rt(tmp_path, rows=[], price=73000.0)
    spy = _spy_reloader(tmp_path)
    ledger = LoopLedger()
    order_tick(
        runtime, rt, {}, candidates=[_cand()], account_equity=_EQ, now=_FRI,
        ledger=ledger, entry_ledger=spy,
    )
    assert spy.events.count("advance") == 1
    assert spy.events[0] == "advance"  # 어떤 state_for 조회보다 advance 가 선행
    order_tick(
        runtime, rt, {}, candidates=[_cand()], account_equity=_EQ, now=_FRI,
        ledger=ledger, entry_ledger=spy,
    )
    assert spy.events.count("advance") == 2  # 틱당 정확 1회(누적 2)


def test_a1_observe_once_calls_advance_exactly_once_and_first(tmp_path):
    """A1(observe 파리티): observe_once 패스당 advance 정확 1회 + 최선행."""
    holdings_box = {"rows": []}
    price_box = {"price": 73000.0}
    http = httpx.Client(
        transport=_router(holdings_box=holdings_box, price_box=price_box, equity=_EQ)
    )
    live = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    obs = build_observe_runtime(live, conviction_params=_C1B_GRADE_A)
    spy = _spy_reloader(tmp_path)
    observe_once(live, obs, candidates=[_cand()], entry_ledger=spy, now=_FRI)
    assert spy.events.count("advance") == 1
    assert spy.events[0] == "advance"


# ================================ SH-8.19b: leg2 큐 방벽(fail-CLOSED) ==============================


def test_leg2_fire_gate_blocks_refire_but_none_gate_is_byte_identical(tmp_path):
    """SH-8.19b: leg2 발주 게이트에 fire_gate(큐 idempotency)를 배선 — order_loop 의
    ladder_leg2_markers(fail-OPEN)에 더한 **두 번째 방벽(fail-CLOSED)**.

    · fire_gate=None → 기존 거동 byte-identical(leg2 정상 체결·마커 기록).
    · fire_gate 가 False(이미-fired/원장오류) → leg2 no_submit(reason=leg2_refire_blocked)·**마커 미기록**
      (broker 콜 前 차단 = 이중매수 원천 봉쇄). 마커 유실돼도 큐가 막는 fail-CLOSED 증명."""
    # 공통 발동 셋업(g4a 동형): armed 트리거 + armed 포지션 + price 72000(leg2 도달·무효화 없음).
    def _run(fire_gate):
        ledger = LoopLedger()
        ledger.ladder_triggers[SYM] = _armed_trigger()
        managed = {SYM: _armed_position()}
        subs = _tick_ladder_direct(
            tmp_path, price=72000.0, ledger=ledger, managed=managed,
            candidates_by_key=setup_candidate_map([_cand()]), fire_gate=fire_gate,
        )
        return subs[SYM], ledger

    # ① None gate = 기존 거동(체결·마커 기록).
    row_none, led_none = _run(None)
    assert row_none.submitted is True and row_none.action == "leg2_fill"
    assert SYM in led_none.ladder_leg2_markers

    # ② 게이트가 막으면(False) = broker 콜 前 no_submit·마커 미기록.
    row_block, led_block = _run(lambda sym, pb, leg: False)
    assert row_block.submitted is False
    assert row_block.reason == "leg2_refire_blocked"
    assert SYM not in led_block.ladder_leg2_markers   # 마커조차 안 남음(순수 read-before-order 차단)

    # ③ 게이트가 통과시키면(True·최초 fire) = 정상 체결(레코드 있어도 first-fire 는 진행).
    row_ok, _ = _run(lambda sym, pb, leg: True)
    assert row_ok.submitted is True and row_ok.action == "leg2_fill"
