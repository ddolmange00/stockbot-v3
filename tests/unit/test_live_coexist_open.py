"""공존 live 슬라이스 B — 복수 setup 개방 (거동 변경·order-path 최상·shadow ③-b parity).

한 종목이 서로 다른 전략 setup 으로 별개 live 포지션을 갖는다(shadow ③-b 의 live 미러). 심볼당 in-flight
주문 1개 직렬화(working_order_symbols) = 귀속 결정론. 판정은 shadow ③-b 와 동형(parity가 요구).

증명(임무 의무):
  ⓐ 진입 복수 setup 순회 = eligible_setup_playbooks(PLAYBOOK_ORDER canonical·shared SSOT).
  ⓑ 직렬화: setup A 주문이 in-flight(open_buy)면 같은 틱 setup B 진입 대기(symbol working 게이트).
  ⓒ 공존: setup A 보유 + setup B 진입(다른 전략)·독립 관리·한쪽 스톱이 다른 쪽 무접촉.
  ⓓ dedup: 같은 (symbol, strategy) 재진입 거부·종목 cap.
  ⓔ SELL sidecar 복합키 귀속: 각 setup 청산이 정확한 setup 포지션만 줄임.
  ⓕ 뉴스 F-1: 공존 + 악재 → 한 틱에 두 setup 모두 청산(패스당 심볼 1회 폴 캐시).
  ⓖ EOD: STR-3(단타 폐기) 이후 마감 시각만으로 청산되는 setup 은 없다(두 setup 모두 무접촉).
  ⓗ 크래시 매트릭스: setup A 보유 + setup B in-flight 재시작 귀속·이중매수 0.
"""
from __future__ import annotations

from datetime import UTC, datetime

import httpx

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    PyramidAddIntent,
    StaleProtectionParams,
    _apply_exit_fills,
    _tick_entry,
    _tick_ladder,
    _tick_protect,
    _tick_pyramid_add,
    build_order_runtime,
    order_tick,
)
from stockbot.app.runtime.shadow_lifecycle import LadderParams
from stockbot.entry.conviction import ConvictionParams
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.markets.kr.signals.dart_disclosure import DisclosureAssessment
from stockbot.position.keys import make_position_key
from stockbot.position.models import Position, PositionState
from stockbot.position.news_invalidation import NewsInvalidationParams
from stockbot.position.position_store import (
    LadderTrigger,
    OpenBuyIntent,
    RuntimeState,
    build_rehydrate_plan,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.kis.order_records import Holding
from stockbot.shared.quant.limit_reaper import ReapParams
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"
SYM = "000660"
_EQUITY = 10_000_000.0
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)  # Fri 14:00 KST — continuous session
_FRI_EOD = datetime(2026, 5, 29, 6, 20, tzinfo=UTC)    # Fri 15:20 KST — after EOD cutoff (15:19)

# STR-3(2026-09-15): 단타 셋업 폐기 후 "한 심볼 두 setup 공존" 축은 스윙 7행 안에서 잡는다 —
# primary(PLAYBOOK_ORDER 앞) = SWING_BREAKOUT(S04) · 2차 = EVENT_CONTINUATION(S08). 둘 다
# BREAKOUT 아키타입이라 trigger_chain(resistance/prior_high)이 같아 픽스처 하나로 둘 다 발화한다.
_PRIMARY_PB = "SWING_BREAKOUT"
_SECOND_PB = "EVENT_CONTINUATION"
_PRIMARY_STRAT = "S04_swing_breakout"
_SECOND_STRAT = "S08_event_continuation"



# C1b conviction intent 게이트 직교화: 이 파일은 제출/사다리/shadow **역학**을 검증한다(등급 정책 아님)
# — 기본 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. A 컷을 1로 내려 전 후보
# A등급(게이트 무발동) 고정. 게이트 검증 = test_conviction_intent_gate.py + test_order_loop_entry.py.
_C1B_GRADE_A = ConvictionParams(grade_a_min=1, grade_b_min=0)

class _StubIndicators:
    def __init__(self, rvol: float | None = 2.0, atr: float | None = 1000.0) -> None:
        self._rvol, self._atr = rvol, atr

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        return self._rvol

    def get_atr(self, symbol: str) -> float | None:
        return self._atr

    def get_rsi(self, symbol: str) -> float | None:
        return None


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


def _balance_row(symbol: str, qty: int, avg: float = 72600.0) -> dict[str, str]:
    return {
        "pdno": symbol, "hldg_qty": str(qty), "pchs_avg_pric": str(int(avg)),
        "prpr": str(int(avg)), "ord_psbl_qty": str(qty),
    }


def _settings(tmp_path) -> Settings:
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


def _router(*, holdings_box, price=72600.0, live_equity=_EQUITY):
    balance_summary = [{"tot_evlu_amt": str(int(live_equity)), "dnca_tot_amt": str(int(live_equity))}]
    _odno = {"n": 117057}  # 주문마다 distinct ODNO (실 KIS 는 주문당 고유 ODNO — 정적 mock 은 sidecar 충돌)

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(
                200,
                json={"rt_cd": "0", "output1": list(holdings_box["rows"]), "output2": balance_summary},
            )
        if "inquire-price" in path:
            return httpx.Response(200, json=_price_body(price))
        if "inquire-asking-price" in path:
            return httpx.Response(
                200,
                json={"rt_cd": "0",
                      "output1": {"bidp1": str(int(price - 50)), "askp1": str(int(price + 50))}},
            )
        if "order-cash" in path:
            _odno["n"] += 1
            # F-2: 브로커 주문 콜 카운터(직렬화 = 심볼당·틱당 정확 N 주문 검증 축).
            holdings_box["order_calls"] = holdings_box.get("order_calls", 0) + 1
            return httpx.Response(200, json={
                "rt_cd": "0", "msg_cd": "APBK0013",
                "output": {"ODNO": f"{_odno['n']:010d}", "KRX_FWDG_ORD_ORGNO": "91252",
                           "ORD_TMD": "121052"},
            })
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _rt(tmp_path, *, holdings_box=None, price=72600.0, indicators=None, risk_params=None):
    box = holdings_box if holdings_box is not None else {"rows": []}
    http = httpx.Client(transport=_router(holdings_box=box, price=price))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(runtime, indicators=indicators or _StubIndicators(),
                             risk_params=risk_params, conviction_params=_C1B_GRADE_A)
    return runtime, rt, box


def _coexist_candidate(symbol: str = SYM) -> CandidateItem:
    """두 setup 이 모두 IMMEDIATE 발화하는 후보: orb_high·resistance 모두 price(72600) 아래 + chase 밴드 內.
    scenario_target/stop 은 두 setup 의 chase R:R(X-2)·최소 R:R(T-3)를 통과하게 넉넉히."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(_PRIMARY_PB, _SECOND_PB),
        key_levels=KeyLevels(resistance=72200.0, support=70000.0, prior_high=72200.0,
                             catalyst_age_sec=60.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_entry=72200.0, scenario_stop=68000.0, scenario_target=90000.0,
    )


def _pos(symbol=SYM, *, strategy_id, qty_open=10, entry=72600.0, stop=71000.0) -> Position:
    return Position(
        run_id="paper-20260530T0600Z-ab12", symbol=symbol, entry_price=entry,
        initial_stop=stop, per_share_risk=entry - stop, qty_initial=qty_open, qty_open=qty_open,
        current_stop=stop, high_water_price=entry, state=PositionState.INITIAL_RISK,
        strategy_id=strategy_id,
    )


# ------------------------------------------------------------------ ⓐ 진입 순회(shared SSOT)
def test_eligible_setups_shared_enumeration_matches_observe():
    """공존 순회 축 = strategy_spec.eligible_setup_playbooks(shared SSOT). observe alias 와 동일 객체."""
    from stockbot.app.runtime.observe_loop import _eligible_setup_playbooks
    from stockbot.strategies.strategy_spec import eligible_setup_playbooks
    assert _eligible_setup_playbooks is eligible_setup_playbooks
    out = eligible_setup_playbooks(_coexist_candidate())
    assert out == [_PRIMARY_PB, _SECOND_PB]  # PLAYBOOK_ORDER canonical(SWING_BREAKOUT 앞)


# ------------------------------------------------------------------ ⓒ 공존 진입(다른 setup)
def test_second_setup_enters_when_first_already_held(tmp_path):
    """setup A(S04·primary) 보유(체결 완료·working 없음) + 후보 순회 → A 는 dedup skip·
    setup B(S08)는 공존 진입. 두 setup 별개 (symbol, strategy) 복합키 포지션."""
    runtime, rt, _ = _rt(tmp_path, holdings_box={"rows": [_balance_row(SYM, 10, 72600.0)]})
    managed = {make_position_key(SYM, _PRIMARY_STRAT): _pos(strategy_id=_PRIMARY_STRAT)}
    report = order_tick(
        runtime, rt, managed, candidates=[_coexist_candidate()],
        account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    # setup B(S08)가 공존 진입(1 실주문)·S04 는 이미 보유라 dedup skip.
    assert report.orders_submitted == 1
    assert SYM in report.submissions and report.submissions[SYM].submitted is True
    # 보유 중이던 S04 무접촉.
    assert managed[make_position_key(SYM, _PRIMARY_STRAT)].strategy_id == _PRIMARY_STRAT


def test_same_setup_reentry_blocked_coexist(tmp_path):
    """같은 (symbol, strategy) 재진입 거부 — 2차 setup(S08)이 이미 보유면 그 setup skip(primary 만 진입)."""
    runtime, rt, _ = _rt(tmp_path, holdings_box={"rows": [_balance_row(SYM, 10, 72600.0)]})
    managed = {make_position_key(SYM, _SECOND_STRAT): _pos(strategy_id=_SECOND_STRAT)}
    report = order_tick(
        runtime, rt, managed, candidates=[_coexist_candidate()],
        account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    # S08(2차) 이미 보유 → skip. S04(primary) 는 공존 진입(1 실주문).
    assert report.orders_submitted == 1
    sidecars = [sc for sc in rt.sidecar.all_sidecars() if sc.side is Side.BUY]
    assert len(sidecars) == 1
    assert sidecars[0].decision.strategy_id == _PRIMARY_STRAT


# ------------------------------------------------------------------ ⓑ 직렬화(심볼당 in-flight 1)
def test_serialization_only_one_order_per_symbol_per_tick(tmp_path):
    """공존 개방 첫 진입 틱(둘 다 미보유): 두 setup 모두 would_trigger 이나 직렬화(symbol working 게이트)로
    첫 setup(S04·primary)만 제출·두 번째(S08)는 심볼 in-flight 로 대기(다음 틱). orders_submitted==1."""
    runtime, rt, _ = _rt(tmp_path)
    ledger = LoopLedger()
    report = order_tick(
        runtime, rt, {}, candidates=[_coexist_candidate()],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert report.orders_submitted == 1  # 직렬화 — 심볼당 1주문
    # 제출된 실주문 = primary(S04_swing_breakout·PLAYBOOK_ORDER 앞).
    buys = [sc for sc in rt.sidecar.all_sidecars() if sc.side is Side.BUY]
    assert len(buys) == 1
    assert buys[0].decision.strategy_id == _PRIMARY_STRAT
    # open_buys 에도 S04 복합키만(S08 은 심볼 in-flight 직렬화로 대기).
    assert make_position_key(SYM, _PRIMARY_STRAT) in ledger.open_buys
    assert make_position_key(SYM, _SECOND_STRAT) not in ledger.open_buys


# ------------------------------------------------------------------ ⓖ EOD per-setup 격리
def test_no_session_forced_flat_after_str3(tmp_path):
    """STR-3(단타 폐기): 15:19 EOD 강제청산 경로가 삭제됐다 — 어떤 setup 도 마감 시각만으로 청산되지
    않는다. 당일 청산은 스윙 관리 3경우(무효화·목표·본절)뿐이다(`STRATEGY.md` §7-1)."""
    runtime, rt, _ = _rt(
        tmp_path, holdings_box={"rows": [_balance_row(SYM, 20, 72600.0)]},
    )
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    managed = {
        day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
        swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=10),
    }
    report = order_tick(
        runtime, rt, managed, candidates=[], account_equity=_EQUITY, now=_FRI_EOD,
    )
    assert report.exits_submitted == 0
    assert all(r.reason != "session_forced_flat" for r in report.exit_submissions.values())
    assert day_key in managed and swing_key in managed


# ------------------------------------------------------------------ ⓒ 독립 스톱(한쪽 무접촉)
def test_one_setup_stop_hit_leaves_other_untouched(tmp_path):
    """공존 두 setup 이 서로 다른 stop: day stop(72500) hit·swing stop(69000) 미hit. 관측가 72000 →
    day 만 합성스톱 FULL_EXIT SELL·swing 은 무접촉(복합키 per-position 독립 관리·shadow ③-b 미러)."""
    runtime, rt, _ = _rt(tmp_path, holdings_box={"rows": [_balance_row(SYM, 20, 72600.0)]})
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    managed = {
        day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10, entry=73000.0, stop=72500.0),
        swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=10, entry=73000.0, stop=69000.0),
    }
    ledger = LoopLedger()
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0)  # day stop hit·swing 안 hit
    result = _tick_protect(
        runtime, rt, managed=managed, external=frozenset(),
        held_qty={SYM: 20}, working_sell_symbols=frozenset(), working_buy_symbols=frozenset(),
        snapshots={SYM: snap}, ledger=ledger,
        stale_params=StaleProtectionParams(), alert=None, now=_FRI_MIDDAY,
    )
    # day setup 합성스톱 발화(SELL 1건)·swing 은 무접촉(여전히 managed·독립 stop).
    sell_orders = [r for r in rt.observe.osm.all_orders() if r.side is Side.SELL]
    assert len(sell_orders) == 1  # day 만 청산 SELL
    assert swing_key in managed   # swing 독립 생존
    assert result.exit_submissions[SYM].reason == "stop_hit"


# ------------------------------------------------------------------ ⓔ SELL sidecar 복합키 귀속
def test_exit_fill_attributes_to_sidecar_position_key(tmp_path):
    """_apply_exit_fills 가 sidecar.position_key 로 정확한 setup 포지션만 줄인다(1:1 resolver 아님)."""
    runtime, rt, _ = _rt(tmp_path, holdings_box={"rows": [_balance_row(SYM, 20, 72600.0)]})
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    managed = {
        day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
        swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=10),
    }
    ledger = LoopLedger()
    # swing setup 의 SELL 을 등록(sidecar.position_key = swing 복합키). FILLED 10주.
    order_id = "sell-swing-1"
    rt.observe.osm.register(
        order_id=order_id, run_id=runtime.run_id, symbol=SYM,
        side=Side.SELL, order_type=OrderType.MARKET, order_qty=10,
    )
    rt.observe.osm.submit(order_id)
    rt.observe.osm.acknowledge(order_id)
    rt.observe.osm.record_fill(order_id, fill_qty=10, fill_price=73000.0)
    rt.sidecar.register_intent(
        order_id=order_id, symbol=SYM, side=Side.SELL, qty_at_submit=20,
        created_at_utc="2026-05-29T06:00:00+00:00", decision=None,
        position_qty_at_submit=10, position_key=swing_key,
    )
    rows = _apply_exit_fills(rt, managed, ledger)
    assert any(r.closed for r in rows)  # swing setup 완전 청산
    assert swing_key not in managed     # swing 만 pop
    assert day_key in managed           # day 는 무접촉(정확 귀속)
    assert managed[day_key].qty_open == 10


# ------------------------------------------------------------------ ⓕ 뉴스 F-1(공존 두 setup 모두 청산)
class _BlockNewsMonitor:
    """공존 F-1 재현용 stateful interval-gate 미러: 심볼당 첫 check 만 block-grade assessment, 이후 None."""

    def __init__(self, block_symbol: str) -> None:
        self._block = block_symbol
        self._seen: set[str] = set()

    def check(self, symbol: str, now) -> DisclosureAssessment | None:
        if symbol != self._block or symbol in self._seen:
            return None  # interval-gate: 2번째 호출부터 None(F-1 기전)
        self._seen.add(symbol)
        # block-grade(상폐급) — evaluate_news_invalidation 이 block_entry True 를 즉시청산 판정.
        return DisclosureAssessment(
            block_entry=True, min_severity=-90, n_filings=1,
            worst=None, categories=["delisting"],
        )

    def prune(self, symbols) -> None:
        self._seen &= set(symbols)


def test_news_invalidation_flattens_both_coexisting_setups(tmp_path):
    """공존 + block-grade 악재 → 한 틱에 두 setup 모두 청산(패스당 심볼 1회 폴 캐시·red→green).
    캐시 없으면 interval-gate 로 2번째 setup 이 None 을 받아 청산 누락(F-1)."""
    runtime, rt, _ = _rt(tmp_path, holdings_box={"rows": [_balance_row(SYM, 20, 72600.0)]})
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    managed = {
        day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
        swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=10),
    }
    ledger = LoopLedger()
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72600.0)
    result = _tick_protect(
        runtime, rt, managed=managed, external=frozenset(),
        held_qty={SYM: 20}, working_sell_symbols=frozenset(), working_buy_symbols=frozenset(),
        snapshots={SYM: snap}, ledger=ledger,
        stale_params=StaleProtectionParams(),
        alert=None, now=_FRI_MIDDAY,
        news_monitor=_BlockNewsMonitor(SYM),
        news_invalidation_params=NewsInvalidationParams(),
    )
    # 두 setup 모두 news_invalidation 청산(공존 F-1 폐쇄) — 심볼당 1회 폴이 두 setup 동일 판정 소비.
    # exit_submissions·manage_evals 는 symbol-keyed 라 마지막 1건만 표면 → 실제 두 setup 청산은 OSM 의
    # SELL 주문 수(2)로 검증(F-1 red→green: 캐시 없으면 interval-gate 로 2번째 setup 이 None → SELL 1건).
    assert result.exit_submissions and result.exit_submissions[SYM].reason == "news_invalidation"
    sell_orders = [r for r in rt.observe.osm.all_orders() if r.side is Side.SELL]
    assert len(sell_orders) == 2  # day + swing 모두 청산 SELL 발화(F-1 폐쇄)


# ------------------------------------------------------------------ ⓗ 크래시 매트릭스(rehydrate)
def test_rehydrate_readopts_all_setups_when_balance_matches_sum(tmp_path):
    """setup A 보유 + setup B 보유(공존): balance == Σ(복합키 qty_open)면 전 setup re_adopt(정확 귀속)."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    holdings = (Holding(symbol=SYM, qty=25, avg_price=72600.0, current_price=72600.0),)  # 10 + 15 == balance
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert {p.strategy_id for p in plan.re_adopt} == {_SECOND_STRAT, _PRIMARY_STRAT}
    assert not plan.clamp_and_block and not plan.surplus_block


def test_rehydrate_multi_setup_deficit_goes_to_clamp(tmp_path):
    """공존 deficit(bq < Σ·intent 무관): clamp_and_block(심볼) — boot 이 순서 클램프 배분으로 durable
    setup 스톱을 보존 재입양·부족분만 절삭·심볼 차단(F-1 R4)."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    holdings = (Holding(symbol=SYM, qty=20, avg_price=72600.0, current_price=72600.0),)  # 20 < 25 (deficit)
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert plan.clamp_and_block == ((SYM, 20),)  # deficit → 클램프(배분은 boot)
    assert not plan.re_adopt and not plan.surplus_block


def test_rehydrate_multi_setup_surplus_readopts_durable_and_blocks_remainder(tmp_path):
    """공존 surplus(bq > Σ·unbuilt intent 없음): durable 전 setup 은 re_adopt(스톱 보존이 본질)·
    unexplained 잔여만 surplus_block(심볼 차단·naked 표면 — F-1 R3 n>=2)."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    holdings = (Holding(symbol=SYM, qty=30, avg_price=72600.0, current_price=72600.0),)  # 30 > 25 (+5 잔여)
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert {p.strategy_id for p in plan.re_adopt} == {_SECOND_STRAT, _PRIMARY_STRAT}  # 스톱 보존
    assert plan.surplus_block == ((SYM, 30),)  # 잔여 unexplained → 차단·naked 표면
    assert not plan.clamp_and_block


def _swing_intent(qty: int = 15, *, stop: float = 68000.0) -> OpenBuyIntent:
    return OpenBuyIntent(
        order_id="buy-swing-1", symbol=SYM, qty=qty, stop_loss=stop,
        run_id="r", created_at_utc="2026-05-29T06:00:00+00:00",
        commit_price=72200.0, strategy_id=_PRIMARY_STRAT,
    )


def test_rehydrate_recovers_second_setup_buy_fill(tmp_path):
    """F-1 크래시-윈도우(검수 probe): A(10) durable + B BUY 체결 후 빌드 前 크래시(open_buy durable) →
    bq=25 > Σ10 이나 잔여(15)=B intent 의 체결분 → **A re_adopt(스톱 재무장 필수) + B recover_buy_fill**.
    구버그: 심볼 전체 surplus_block → A 합성스톱 미재무장 + B recover 미도달."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10)},
        declared_external=frozenset(),
        open_buys={swing_key: _swing_intent(15)},
    )
    holdings = (Holding(symbol=SYM, qty=25, avg_price=72200.0, current_price=72200.0),)
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert [p.strategy_id for p in plan.re_adopt] == [_SECOND_STRAT]  # A 정확 re_adopt(스톱 보존)
    assert plan.recover_buy_fill == (SYM,)                          # B = 크래시-윈도우 체결 회복
    assert not plan.surplus_block and not plan.clamp_and_block      # 차단 0(전량 귀속)


def _save_state_and_boot(rt, state: RuntimeState, holdings: tuple[Holding, ...]):
    from stockbot.app.runtime.order_loop import boot_rehydrate_or_halt
    rt.position_store.save(state)
    return boot_rehydrate_or_halt(rt, holdings=holdings)


def test_boot_recovers_second_setup_and_rearms_first_stop(tmp_path):
    """F-1 boot E2E(검수 probe 재현): A(10·stop 71000) durable + B intent(15·stop 68000) 체결 후 크래시 →
    boot managed = A(스톱 그대로 재무장) + B(잔여 15주·intent 스톱으로 회복)·차단 0·이중매수 벡터 0."""
    _runtime, rt, _ = _rt(tmp_path)
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10)},  # entry 72600·stop 71000
        declared_external=frozenset(),
        open_buys={swing_key: _swing_intent(15)},
    )
    # 잔고 25 = A(10)@72600 + B(15)@72200 체결 → broker 혼합 평단 = (726000+1083000)/25 = 72360.
    boot = _save_state_and_boot(
        rt, state, (Holding(symbol=SYM, qty=25, avg_price=72360.0, current_price=72360.0),)
    )
    assert day_key in boot.managed and swing_key in boot.managed
    a = boot.managed[day_key]
    assert a.qty_open == 10 and a.current_stop == 71000.0  # A 합성스톱 그대로 재무장(F-1 핵심)
    b = boot.managed[swing_key]
    assert b.qty_open == 15 and b.current_stop == 68000.0  # B = intent 스톱으로 회복
    # B 의 entry = 심볼 혼합 평단에서 A 기여 제거한 유도 체결가( (25*72360-10*72600)/15 = 72200 ).
    assert abs(b.entry_price - 72200.0) < 1e-6
    assert SYM not in boot.blocked_symbols  # 전량 귀속 — 차단 0
    # B intent 는 소비(포지션화) — 이중매수 벡터 0(open_buys 잔존하면 재제출 여지).
    assert swing_key not in boot.open_buys


def test_boot_partial_second_setup_fill_recovers_remainder(tmp_path):
    """F-1 부분체결 재시작: B intent(15) 중 8주만 크래시-윈도우 체결(bq=18) → A re_adopt + B 잔여 8주만
    회복(intent qty 15 아님 — phantom 7주 과관리 차단)."""
    _runtime, rt, _ = _rt(tmp_path)
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10)},
        declared_external=frozenset(),
        open_buys={swing_key: _swing_intent(15)},
    )
    # 잔고 18 = A(10)@72600 + B(8)@72200 → 혼합 평단 = (726000+577600)/18 ≈ 72422.222...
    boot = _save_state_and_boot(
        rt, state, (Holding(symbol=SYM, qty=18, avg_price=1303600.0 / 18, current_price=72200.0),)
    )
    assert boot.managed[day_key].qty_open == 10
    b = boot.managed[swing_key]
    assert b.qty_open == 8  # 잔여만(부분체결 정확 회복)
    assert abs(b.entry_price - 72200.0) < 1e-6  # 유도 체결가


def test_boot_multi_setup_deficit_clamp_allocation(tmp_path):
    """F-1 R4 boot: A(10)+B(15) durable·bq=20(deficit 5) → 순서 클램프 배분(A=10·B=10) 재입양 —
    보유 전량 스톱 보존 + 부족분만 절삭·심볼 차단(fail-safe)."""
    _runtime, rt, _ = _rt(tmp_path)
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    boot = _save_state_and_boot(
        rt, state, (Holding(symbol=SYM, qty=20, avg_price=72600.0, current_price=72600.0),)
    )
    assert boot.managed[day_key].qty_open == 10       # 저장 순 1번째 = 전량 보존
    assert boot.managed[swing_key].qty_open == 10     # 2번째 = 잔여 10 으로 클램프
    assert boot.managed[day_key].current_stop == 71000.0  # 스톱 보존(전 setup)
    assert boot.managed[swing_key].current_stop == 71000.0
    assert SYM in boot.blocked_symbols                # deficit → 심볼 차단(신규 진입 금지)


# ------------------------------------------------------------------ F-2 크로스-페이즈 직렬화
def _coexist_candidate_low(symbol: str = SYM) -> CandidateItem:
    """price 72000 틱용 후보(orb_high/resistance 를 관측가 아래로) — 두 setup IMMEDIATE·chase R:R 통과."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(_PRIMARY_PB, _SECOND_PB),
        key_levels=KeyLevels(orb_high=71500.0, orb_low=70500.0, resistance=71800.0,
                             support=70000.0, prior_high=71800.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_entry=71800.0, scenario_stop=68000.0, scenario_target=90000.0,
    )


def test_cross_phase_serialization_exactly_one_order(tmp_path):
    """F-2(검수 시나리오): 같은 틱 동시 자격 — pyramid ADD(setup A) + ladder leg2(setup C) + entry(setup B,
    같은 심볼) → 틱-공유 ordered_symbols 로 **정확 1 브로커 주문**(pyramid ADD 만·leg2/entry 는
    working_order_on_symbol 보류). 구판(entry-로컬 집합)은 pyramid/leg2 제출을 entry 가 못 봐 2번째 BUY."""
    runtime, rt, box = _rt(
        tmp_path, holdings_box={"rows": [_balance_row(SYM, 42, 73500.0)]}, price=72000.0,
    )
    _pyr_key = make_position_key(SYM, _PRIMARY_STRAT)
    _lad_strat = "s0d_swing_pullback"
    _lad_key = make_position_key(SYM, _lad_strat)
    managed = {
        _pyr_key: Position(
            run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0,
            per_share_risk=3800.0, qty_initial=21, qty_open=21, current_stop=71200.0,
            high_water_price=75000.0, state=PositionState.INITIAL_RISK, strategy_id=_PRIMARY_STRAT,
        ),
        _lad_key: Position(
            run_id="r", symbol=SYM, entry_price=75000.0, initial_stop=71200.0,
            per_share_risk=3800.0, qty_initial=21, qty_open=21, current_stop=71200.0,
            high_water_price=75000.0, state=PositionState.INITIAL_RISK, strategy_id=_lad_strat,
        ),
    }
    ledger = LoopLedger()
    ledger.ladder_triggers[_lad_key] = LadderTrigger(
        symbol=SYM, leg1_price=75000.0, leg2_price=72000.0, leg2_qty=21, plan_stop=71200.0,
        strategy_id=_lad_strat, support_level=72000.0, zone_hi=75000.0, zone_lo=72000.0,
        trading_date="2026-05-29", run_id="r", created_at_utc=NOW,
    )
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0)
    snapshots = {SYM: snap}
    holdings = (Holding(symbol=SYM, qty=42, avg_price=73500.0, current_price=72000.0),)
    ordered: set[str] = set()  # order_tick 이 만드는 틱-공유 집합(페이즈 순서 그대로 직렬 호출)
    # ① pyramid ADD(setup A=S04) — 제출 성공·ordered 에 SYM 기록.
    pyr = _tick_pyramid_add(
        runtime, rt,
        pyramid_adds={SYM: PyramidAddIntent(symbol=SYM, add_qty=5, price=72000.0,
                                            strategy_id=_PRIMARY_STRAT)},
        managed=managed, holdings=holdings, external=frozenset(), blocked=frozenset(),
        snapshots=snapshots, ledger=ledger, kill_switch_active=False, session_open=True,
        daily_loss_breached_flag=False, dd_breached=False, account_equity=_EQUITY,
        working_order_symbols=frozenset(), trading_date="2026-05-29",
        persist_state=None, alert=None, ordered_symbols=ordered,
    )
    assert pyr[SYM].submitted is True
    assert SYM in ordered  # F-2: 기록됨
    # ② ladder leg2(setup C) — price(72000) <= leg2(72000) 터치이나 ordered 게이트로 보류.
    lad = _tick_ladder(
        runtime, rt,
        managed=managed, holdings=holdings, external=frozenset(), blocked=frozenset(),
        snapshots=snapshots, ledger=ledger, kill_switch_active=False, session_open=True,
        daily_loss_breached_flag=False, dd_breached=False, account_equity=_EQUITY,
        working_order_symbols=frozenset(), ladder_params=LadderParams(),
        reap_params=ReapParams(), trading_date="2026-05-29",
        persist_state=None, alert=None, ordered_symbols=ordered,
    )
    assert lad[SYM].submitted is False
    assert lad[SYM].reason == "working_order_on_symbol"  # same-tick 직렬화 보류
    assert _lad_key in ledger.ladder_triggers  # 트리거 유지(다음 틱 재평가)
    # ③ entry(setup B=S01·같은 심볼) — ordered 게이트로 skip(제출 0).
    entry = _tick_entry(
        runtime, rt,
        candidate_symbols=[SYM], candidates=[_coexist_candidate_low()],
        kill_switch_active=False, blocked=frozenset(), external=frozenset(),
        expired_symbols=frozenset(), snapshots=snapshots, scheduler=None, now_mono=None,
        session_open=True, trading_disarmed=False, managed=managed,
        working_order_symbols=frozenset(), holdings=holdings, ledger=ledger,
        account_equity=_EQUITY, mtm_daily_pnl_pct=0.0, data_quality_status="OK",
        trading_date="2026-05-29", cumulative_drawdown_pct=0.0,
        cumulative_drawdown_measurable=True, equity_stale=False,
        alert=None, ordered_symbols=ordered,
    )
    assert not any(r.submitted for r in entry.submissions.values())  # entry BUY 0
    assert not ledger.open_buys                                       # 진입 intent 0
    # 총 브로커 주문 = 정확 1(pyramid ADD 만) — 심볼당·틱당 in-flight 1 불변식.
    assert box.get("order_calls", 0) == 1


def test_protect_sell_blocks_same_tick_entry(tmp_path):
    """F-2 E2E(order_tick): setup A 스톱 발화(SELL 제출) + 같은 틱 setup B 후보 would_trigger →
    entry BUY 보류(protect SELL 이 틱-공유 집합에 기록 → entry 확인). SELL 1·BUY 0."""
    runtime, rt, box = _rt(
        tmp_path, holdings_box={"rows": [_balance_row(SYM, 10, 73000.0)]}, price=72000.0,
    )
    # setup A(S04) 보유 — stop 72500 > price 72000 → 이번 틱 합성스톱 FULL_EXIT.
    managed = {
        make_position_key(SYM, _PRIMARY_STRAT): _pos(
            strategy_id=_PRIMARY_STRAT, qty_open=10, entry=73000.0, stop=72500.0,
        ),
    }
    report = order_tick(
        runtime, rt, managed, candidates=[_coexist_candidate_low()],
        account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert report.exits_submitted == 1                 # A 청산 SELL
    assert report.orders_submitted == 0                # B 진입 BUY 보류(직렬화)
    assert box.get("order_calls", 0) == 1              # 브로커 주문 = SELL 1건뿐
    assert report.entry_evals[SYM].would_trigger is True  # 평가는 정상(보류이지 거부 아님)


# ------------------------------------------------------------------ F-3 deferred escalation 보존
def test_coexist_deferred_escalation_survives_row_overwrite(tmp_path, caplog):
    """F-3: 공존 두 setup 모두 스톱 발화 + 심볼 working BUY(예: C3 부분체결 잔량) → 둘 다
    defer_working_buy. escalation 소스 = 루프 내 **직접 수집 집합**(심볼-키 exit_submissions last-writer
    와 독립) → exit_deferred_ticks 카운터·CRITICAL 이 정확히 발화(공존 행 상호 덮음과 무관)."""
    import logging as _logging
    runtime, rt, _ = _rt(
        tmp_path, holdings_box={"rows": [_balance_row(SYM, 20, 73000.0)]}, price=72000.0,
    )
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    managed = {
        day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10, entry=73000.0, stop=72500.0),
        swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=10, entry=73000.0, stop=72500.0),
    }
    ledger = LoopLedger()
    snap = PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0)
    with caplog.at_level(_logging.CRITICAL, logger="stockbot.app.runtime.order_loop"):
        result = _tick_protect(
            runtime, rt, managed=managed, external=frozenset(),
            held_qty={SYM: 20}, working_sell_symbols=frozenset(),
            working_buy_symbols=frozenset({SYM}),  # 심볼 BUY working → 방어 청산 DEFER
            snapshots={SYM: snap}, ledger=ledger,
            stale_params=StaleProtectionParams(), alert=None, now=_FRI_MIDDAY,
        )
    assert result.exit_submissions[SYM].action == "defer_working_buy"
    assert ledger.exit_deferred_ticks.get(SYM) == 1  # escalation 카운터 정확 1(직접 집합 소스)
    assert any(r.message == "protective_exit_deferred" for r in caplog.records)  # CRITICAL 발화
