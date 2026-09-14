"""S0D live 배선 s1 — order_loop(live) time-stop bars_held 생산 + 재시작 내구 영속.

M-7(shadow)은 관측된 서로 다른 KR trading_date 집합(`seen_trading_dates`)으로 bars_held(=len-1,
진입일=bar 0)를 산출해 time_stop 을 발화한다. live 는 그 생산자가 없어 구조적으로 HOLD 였다(order_loop
주석: "live 는 bars_held 미배선"). 이 슬라이스는 live 의 priced manage 틱마다 그 날의 KR trading_date 를
LoopLedger.seen_trading_dates 에 add → bars_held 산출 → ManageContext 로 전달해 shadow 와 **판정 동형**으로
발화 가능하게 하고, seen dates 를 RuntimeState 로 additive 영속(재시작 내구·구 state 하위호환)한다.

parity 기준 = tests/unit/test_shadow_timestop_wiring.py (동일 봉 시퀀스·동일 fixture 의미론).
- 진입 72000·stop 70000·R 2000. dead money 유지 = price 71000 (∈ (70000,72000], high_water 정체 → MFE 0).
- stall_bars 5(ManageParams 기본)·min_mfe_r 0.5 → 진입일 뒤 5 distinct 세션 완료(6번째 관측일)에 발화.
"""
from __future__ import annotations

import dataclasses as _dc
import json
from datetime import UTC, datetime

import httpx

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    build_order_runtime,
    order_tick,
)
from stockbot.app.runtime.shadow_lifecycle import (
    DEFAULT_SHADOW_RISK_BUDGET_KRW,
    ShadowBook,
)
from stockbot.position.models import ManageParams, Position, PositionState
from stockbot.position.position_store import RuntimeState, RuntimeStateStore
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

# reuse the exit-test HTTP router + settings so we exercise the REAL order_tick path.
from tests.unit.test_order_loop_exit import (
    NOW,
    _balance_row,
    _router,
    _settings,
)

from ._shadow_keys import _pos

SYM = "005930"
_ENTRY = 72000.0
_STOP = 70000.0
_DEAD = 71000.0  # in (stop, entry] -> high_water stays at entry -> MFE 0 (dead money)

# shadow test's exact session sequence (all KR trading days, Mon-Fri).
_FIVE_SESSIONS = [(2026, 6, 26), (2026, 6, 29), (2026, 6, 30), (2026, 7, 1), (2026, 7, 2)]
_SIXTH_SESSION = (2026, 7, 3)
_FIVE_DATES = {"2026-06-26", "2026-06-29", "2026-06-30", "2026-07-01", "2026-07-02"}


# time_stop wiring(bars_held→stall→exit)을 격리하는 params. 신규 동적 관리 feature 2종이 이 wiring 을
# 간섭하기 때문(둘 다 의도된 소스 거동):
#   ① winner_conviction_modulated(P-DYN-1·bd0a596): forecast EXIT lean 시 eff stall_bars 를 5→4 로 동적
#      축소 → dead-money 가 6번째가 아닌 5번째 세션(bars_held=4)에 발화(조기).
#   ② rescenario_enabled(P-RS·d89e773): 첫 관리 틱에서 intraday_structure_raise(RESCENARIO)가 time_stop
#      을 선점(exit 아닌 RESCENARIO 반환) → 단일-틱 round-trip 테스트에서 time_stop 미발화.
# 이 두 테스트는 STATIC time_stop wiring(stall=5·정적 발화)을 검증하므로 두 feature 를 끈다(각 feature 의
# 동적 거동은 별도 테스트 소관). ⚠️ prod 기본은 둘 다 True.
_STATIC_TIMESTOP_PARAMS = ManageParams(
    winner_conviction_modulated=False, rescenario_enabled=False
)


def _kst_10am(y: int, m: int, d: int) -> datetime:
    """KST 10:00 = UTC 01:00 (mid continuous-session on a trading day)."""
    return datetime(y, m, d, 1, 0, 0, tzinfo=UTC)


def _rt(tmp_path, *, price: float, manage_params: ManageParams | None = None):
    holdings_box = {"rows": [_balance_row(SYM, 10)]}
    price_box = {"price": price}
    http = httpx.Client(
        transport=_router(holdings_box=holdings_box, price_box=price_box)
    )
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    return runtime, build_order_runtime(runtime, manage_params=manage_params)


def _position() -> Position:
    return Position(
        run_id="paper-20260530T0600Z-ab12", symbol=SYM, entry_price=_ENTRY,
        initial_stop=_STOP, per_share_risk=_ENTRY - _STOP, qty_initial=10, qty_open=10,
        current_stop=_STOP, high_water_price=_ENTRY, state=PositionState.INITIAL_RISK,
    )


def _cand() -> CandidateItem:
    return CandidateItem(
        symbol=SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=_ENTRY, support=_STOP, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=_ENTRY, scenario_stop=_STOP, scenario_target=80000.0,
    )


# --------------------------- parity: live bars_held == shadow bars_held ---------------------------


def test_live_seen_dates_match_shadow_over_identical_sequence(tmp_path):
    """live LoopLedger.seen_trading_dates == shadow ShadowPosition.seen_trading_dates over the SAME
    priced-tick sequence (same judgment source -> same bars_held). Real logic on both sides."""
    # --- shadow book over the 5 sessions ---
    shadow = ShadowBook(
        tmp_path / "shadow", run_id="counterfactual-20260626010000-ts01",
        risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW,
    )
    shadow.consider_entry(
        _cand(), PriceSnapshot(symbol=SYM, ts_iso=NOW, price=_ENTRY),
        would_trigger=True, now=_kst_10am(2026, 6, 26),
    )
    for y, m, d in _FIVE_SESSIONS:
        shadow.consider_manage(
            SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=_DEAD), now=_kst_10am(y, m, d)
        )
    # F2 재키잉(③-a) 이후 book 키 = symbol|strategy_id 복합키 — 공유 헬퍼로 유일 키 해석.
    shadow_seen = _pos(shadow, SYM).seen_trading_dates

    # --- live loop over the SAME 5 sessions ---
    runtime, rt = _rt(tmp_path / "live", price=_DEAD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    for y, m, d in _FIVE_SESSIONS:
        order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(y, m, d))
        assert SYM in managed, f"still held at {y}-{m}-{d} (bars_held < stall)"

    assert ledger.seen_trading_dates[SYM] == shadow_seen == _FIVE_DATES


def test_live_intraday_ticks_same_session_do_not_advance(tmp_path):
    """Many ticks on the SAME KR trading date -> one seen date -> bars_held 0 (held). Mirrors shadow."""
    runtime, rt = _rt(tmp_path, price=_DEAD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    now = _kst_10am(2026, 6, 26)
    for _ in range(20):
        order_tick(runtime, rt, managed, ledger=ledger, now=now)
    assert SYM in managed
    assert ledger.seen_trading_dates[SYM] == {"2026-06-26"}


# --------------------------- firing: live time_stop exit proposal generated ---------------------------


def test_live_time_stop_fires_full_exit_on_sixth_session(tmp_path):
    """bars_held reaches stall (5) on the 6th distinct session -> M-7 decider returns time_stop
    FULL_EXIT -> the EXISTING exit path submits ONE market SELL (no new order code)."""
    runtime, rt = _rt(tmp_path, price=_DEAD, manage_params=_STATIC_TIMESTOP_PARAMS)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    for y, m, d in _FIVE_SESSIONS:
        rep = order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(y, m, d))
        assert rep.exits_submitted == 0, f"no exit before stall at {y}-{m}-{d}"

    rep = order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(*_SIXTH_SESSION))
    assert rep.exits_submitted == 1
    sub = rep.exit_submissions[SYM]
    assert sub.submitted is True and sub.action == "full_exit"
    assert rep.manage_evals[SYM].reason == "time_stop"


def test_live_no_fire_when_position_moved(tmp_path):
    """Same 6-session horizon but the position MOVED past the dead-money MFE threshold: the MFE gate,
    not the calendar, decides -> HELD (no time_stop). Guards against calendar-only flushing.

    fixture chosen so ONLY the time-stop's MFE gate is exercised (no other exit preempts):
      high_water 73500 -> MFE (73500-72000)/2000 = 0.75R >= 0.5 -> making_progress HOLD;
      < 74000 = entry+arm_r*R so M-3 giveback never arms; price 73000 is < TP1 (74000), > stop -> no
      profit-take / stop. TRAIL may raise the stop (not an exit). bars_held still climbs to 5."""
    runtime, rt = _rt(tmp_path, price=73000.0)
    ledger = LoopLedger()
    moved = _dc.replace(_position(), high_water_price=73500.0)
    managed = {SYM: moved}
    for y, m, d in [*_FIVE_SESSIONS, _SIXTH_SESSION]:
        rep = order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(y, m, d))
        assert rep.exits_submitted == 0, f"no exit for a mover at {y}-{m}-{d}"
    assert SYM in managed  # never time-stopped a mover
    assert len(ledger.seen_trading_dates[SYM]) - 1 == 5  # bars_held reached the horizon, still held


# --------------------------- restart: durable persist/restore + backward-compat ---------------------------


def test_seen_dates_durable_round_trip(tmp_path):
    """Durable round-trip through the RuntimeStateStore (the exact persist the live loop performs each
    tick at order_loop's rt.position_store.save): a per-symbol seen-session set survives save/load,
    and a ledger seeded from the restored state fires the time-stop on the continuation session."""
    store = RuntimeStateStore(tmp_path / "state")
    store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        seen_trading_dates={SYM: set(_FIVE_DATES)},
    ))
    reloaded = store.load()
    assert reloaded.seen_trading_dates == {SYM: set(_FIVE_DATES)}

    # a fresh ledger seeded from the restored state (as run_order_loop does at boot) carries the seen
    # dates forward -> the 6th session pushes bars_held to the stall horizon and fires the time-stop.
    runtime, rt = _rt(tmp_path, price=_DEAD, manage_params=_STATIC_TIMESTOP_PARAMS)
    ledger = LoopLedger(
        seen_trading_dates={s: set(d) for s, d in reloaded.seen_trading_dates.items()}
    )
    managed = {SYM: _position()}
    rep = order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(*_SIXTH_SESSION))
    assert rep.exits_submitted == 1
    assert rep.manage_evals[SYM].reason == "time_stop"


def test_run_order_loop_persists_and_reboots_seen_dates(tmp_path):
    """End-to-end restart: run_order_loop persists seen_trading_dates to the store each tick, and a
    second boot from that store restores it into the loop's ledger (the seed wiring at run_order_loop)."""
    from stockbot.app.runtime.order_loop import (
        boot_rehydrate_or_halt,
        run_order_loop,
    )
    from stockbot.shared.kis.order_records import Holding

    runtime, rt = _rt(tmp_path, price=_DEAD)
    # seed the durable store with an open position (as a prior session would have) so boot manages it.
    store = RuntimeStateStore(runtime.partition.state_dir)
    store.save(RuntimeState(positions={SYM: _position()}, declared_external=frozenset()))

    holding = Holding(symbol=SYM, qty=10, avg_price=_ENTRY, current_price=_ENTRY)
    boot = boot_rehydrate_or_halt(rt, holdings=(holding,))
    assert SYM in boot.managed
    # one tick on a KR trading day -> the loop stamps the seen date and persists it.
    run_order_loop(
        runtime, rt, boot, max_ticks=1, interval_sec=0.0,
        now_fn=lambda: _kst_10am(2026, 6, 26),
    )
    persisted = store.load()
    assert persisted.seen_trading_dates.get(SYM) == {"2026-06-26"}

    # a SECOND boot from the same store restores the seen date (bars_held survives the restart).
    boot2 = boot_rehydrate_or_halt(rt, holdings=(holding,))
    assert boot2.seen_trading_dates.get(SYM) == {"2026-06-26"}


def test_legacy_state_without_seen_dates_loads_and_reaccumulates(tmp_path):
    """Backward-compat: a v3 state file written BEFORE this slice (no 'seen_trading_dates' key) loads
    to an empty map (honest disposition) and the live loop re-accumulates from the first priced tick —
    it does NOT crash and does NOT phantom-fire. Mirrors shadow's empty-set restore of an old book."""
    store = RuntimeStateStore(tmp_path / "state")
    # write a legacy-shaped state (RuntimeState with the field absent = old writer) then strip the key.
    legacy = RuntimeState(positions={}, declared_external=frozenset())
    store.save(legacy)

    raw = json.loads(store.path.read_text(encoding="utf-8"))
    raw.pop("seen_trading_dates", None)  # simulate a pre-slice writer
    store.path.write_text(json.dumps(raw))

    restored = store.load()
    assert restored.seen_trading_dates == {}  # empty -> re-accumulate, no crash

    # fresh ledger (no seed) -> first priced tick is bar 0, no phantom time_stop.
    runtime, rt = _rt(tmp_path, price=_DEAD)
    ledger = LoopLedger()  # empty seen map (legacy restore)
    managed = {SYM: _position()}
    rep = order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(2026, 6, 26))
    assert rep.exits_submitted == 0
    assert ledger.seen_trading_dates[SYM] == {"2026-06-26"}


def test_seen_dates_pruned_on_exit(tmp_path):
    """When a symbol leaves managed, its seen-date entry is pruned (a re-entry must not inherit a stale
    session streak). Mirrors the anticipatory/staleness prune backstop."""
    runtime, rt = _rt(tmp_path, price=_DEAD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(2026, 6, 26))
    assert SYM in ledger.seen_trading_dates
    # drop the position from managed (as a full-exit pop would) -> next tick prunes the seen entry.
    managed.pop(SYM)
    order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(2026, 6, 29))
    assert SYM not in ledger.seen_trading_dates


def test_live_offsession_ticks_add_no_phantom_sessions(tmp_path):
    """SH-10(자정 오청산 수리): 장외 틱(주말·자정 롤오버)은 seen_trading_dates 에 유령 거래일을
    가산하지 않는다 — 실사고(달력 자정마다 +1봉 → TIME_STOP 조기 발화)의 live 측 회귀."""
    from zoneinfo import ZoneInfo

    runtime, rt = _rt(tmp_path, price=_DEAD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    # 금요일 실세션 1틱 = 정상 가산.
    order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(2026, 6, 26))
    assert ledger.seen_trading_dates[SYM] == {"2026-06-26"}
    # 토 00:01 · 일 12:00 · 월 00:01(자정 롤오버) KST — 전부 가산 0 이어야 한다.
    for y, m, d, hh, mm in [(2026, 6, 27, 0, 1), (2026, 6, 28, 12, 0), (2026, 6, 29, 0, 1)]:
        t = datetime(y, m, d, hh, mm, tzinfo=ZoneInfo("Asia/Seoul")).astimezone(UTC)
        order_tick(runtime, rt, managed, ledger=ledger, now=t)
    assert ledger.seen_trading_dates[SYM] == {"2026-06-26"}  # 유령 거래일 0
    # 월요일 실세션 틱은 정상 가산(게이트 = 지연이지 비활성화가 아님).
    order_tick(runtime, rt, managed, ledger=ledger, now=_kst_10am(2026, 6, 29))
    assert ledger.seen_trading_dates[SYM] == {"2026-06-26", "2026-06-29"}
