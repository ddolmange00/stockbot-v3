"""F-1/F-2 신선도 — 보호 스톱 선평가 + 스냅샷 나이 게이트 (PLAN §6-1 · owner 지시 2026-07-17).

감사 결과(owner "실시간 감시 못 하고 있지 않나"): 공칭 5s 틱이 N>=2 에서 허구. 두 근본 결함:

  F-1 하드스톱 평가 前 blocking 지표 fetch — ``live_swing_low=`` 등이 ``ManageContext(...)``
      **생성자 인자**라 Python 인자 평가 규칙상 ``manage()`` 前에 전부 실행된다. TTL(90s) 미스면
      분봉 ~13콜 페이지네이션이 스톱 판정 앞에 동기 블로킹(콜당 최악 46.5s). 그런데 보호 스톱
      (position_manager.py 분기 3 ``price <= current_stop``)은 **price 하나만** 소비한다.
      → 분기 3 을 지표 fetch 前에 선평가한다. **결과 동등성**: 분기 1(state)·2(data_ok/finite)·3 은
      다른 ctx 축을 일절 읽지 않으므로 선평가 결과 == full-ctx 호출 결과.

  F-2 스냅샷 나이 상한 부재 — ``PriceSnapshot.ts_iso`` 는 생산되나 프로덕션 소비자 0 이었다.
      유일 staleness 축(``ledger.staleness``)은 "가격을 못 받은 틱 수"라 *조회는 성공했지만 3분
      묵은* 가격이 staleness=0(신선)으로 스톱을 통과했다.

**F-1 이 F-2 를 안전하게 만든다**(둘은 한 슬라이스): manage() 분기 순서가 2(data_ok) → 3(stop)
이라 F-2 만 넣으면 stale 일 때 스톱이 **안 나가는** 더 나쁜 상태가 된다. 스톱을 data_ok 게이트
앞으로 뺀 뒤에야 아래 비대칭이 성립한다:

  * stale + 스톱 아래 -> **청산**(fail-safe 방향 = 보호 행동). 체결은 시장가라 묵은 가격이
    체결가를 오염시키지 않는다(exit_price=current_stop 은 기록용, 제출은 market SELL).
  * stale + 스톱 위   -> **HOLD**(data_unreliable_hold). 묵은 가격으로 트레일 상향/불타기/TP 금지
    — 이쪽이 "가짜 낙관"으로 실손실을 만드는 방향.
"""
from __future__ import annotations

from collections import Counter
from dataclasses import replace
from datetime import UTC, datetime

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    StaleProtectionParams,
    _manage_position,
    build_order_runtime,
)
from stockbot.position.models import ManageParams, Position, PositionAction, PositionState
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.env_loader import Settings

PROD_URL = "https://openapi.koreainvestment.com:9443"
BOOT_ISO = "2026-05-29T05:00:00+00:00"
ACCT = "12345678"
SYM = "005930"
_EQ = 100_000_000.0

# 금요일 14:00 KST = 05:00 UTC (연속 세션).
NOW_DT = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
FRESH_TS = "2026-05-29T04:59:58+00:00"   # 2s 전
STALE_TS = "2026-05-29T04:55:00+00:00"   # 300s 전 (기본 상한 초과)

_STOP = 69000.0
_BELOW_STOP = 68500.0   # <= current_stop -> 분기 3 발동
_ABOVE_STOP = 71500.0   # 스톱 위 -> 축 소비 분기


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
            "PYRAMID_CONVICTION_GATED": "false",
        },
        "test",
    )


def _router(*, equity: float):
    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if "tokenP" in path:
            return httpx.Response(200, json={"access_token": "t" * 40, "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(200, json={
                "rt_cd": "0", "output1": [],
                "output2": [{"dnca_tot_amt": str(int(equity)), "tot_evlu_amt": str(int(equity))}],
            })
        if "order-cash" in path:
            return httpx.Response(200, json={
                "rt_cd": "0", "msg1": "ok",
                "output": {"ODNO": "0000000001", "ORD_TMD": "140000"},
            })
        return httpx.Response(200, json={"rt_cd": "0", "output": {}})

    return httpx.MockTransport(handler)


class _SpyIndicators:
    """지표 fetch 스파이 — F-1 의 계약(스톱 히트 틱엔 fetch 0)을 관측한다.

    실 KisIndicatorFeed 를 흉내내되 전부 None 반환(축 미조달 = ManageContext 의 None-계약).
    호출되었다는 사실 자체가 검증 대상이므로 카운터만 센다.
    """

    def __init__(self) -> None:
        self.calls: Counter[str] = Counter()

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        self.calls["rvol"] += 1
        return None

    def get_rsi(self, symbol: str) -> float | None:
        self.calls["rsi"] += 1
        return None

    def get_completed_bars(self, symbol: str):
        self.calls["completed_bars"] += 1
        return None

    def get_intraday_swing_low(self, symbol: str) -> float | None:
        self.calls["intraday_swing_low"] += 1
        return None


def _rt(tmp_path):
    http = httpx.Client(transport=_router(equity=_EQ))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=BOOT_ISO, nonce="ab12", http=http)
    # conviction 게이트 OFF = 축 소비 경로를 격리(게이트 자체는 test_s0d_m4 커버).
    rt = build_order_runtime(runtime, manage_params=ManageParams(pyramid_conviction_gated=False))
    spy = _SpyIndicators()
    # OrderRuntime = frozen dataclass -> replace 로 지표 피드만 스파이로 교체(regime 축은 격리).
    rt = replace(rt, indicators=spy, kospi_regime_feed=None)
    return runtime, rt, spy


def _position(*, current_stop: float = _STOP) -> Position:
    return Position(
        run_id="prod-20260529T0500Z-ab12", symbol=SYM, entry_price=70000.0,
        initial_stop=_STOP, per_share_risk=70000.0 - _STOP, qty_initial=100, qty_open=100,
        current_stop=current_stop, high_water_price=70500.0, state=PositionState.TP1_LOCKED,
    )


def _snap(price: float, ts_iso: str) -> PriceSnapshot:
    return PriceSnapshot(
        symbol=SYM, ts_iso=ts_iso, price=price, bid=price - 50.0, ask=price + 50.0,
        vwap=70200.0, day_high=70800.0, day_low=68900.0, volume=1_000_000.0,
    )


def _call(runtime, rt, pos, snap, **kw):
    """프로덕션 배치 재현: 나이 클럭은 **fetch 後**(=manage 시점)에 읽힌다.

    ⚠️ 이 헬퍼의 형상이 F-2 의 급소다. 초판은 틱 클럭(``now``)으로 나이를 재고 테스트가
    ``ts_iso`` 를 ``now`` 보다 **과거**로 손수 구성해 초록불을 냈는데, 프로덕션은 그 배치를
    만들 수 없다(``ts_iso`` 는 fetch 시각 = 틱 클럭 **이후**) → age 가 항상 음수 → 게이트 영원히
    inert. 테스트는 초록인데 프로덕션에선 no-op 이었다(safety-audit S1-2).
    → 여기서는 ``age_now_fn`` 으로 **ts_iso 보다 나중** 시각을 주입해 실제 fetch→manage 지연을 모델한다.
    """
    kw.setdefault("max_snapshot_age_sec", 120.0)
    kw.setdefault("age_now_fn", lambda: NOW_DT)
    return _manage_position(
        runtime, rt, {SYM: pos}, pos, snap,
        sell_qty_at_submit=100, has_working_sell=False, has_working_buy=False,
        now=NOW_DT, **kw,
    )


# ════════════════════ F-1 보호 스톱 선평가 ════════════════════


def test_f1_stop_hit_fetches_no_indicators(tmp_path):
    """F-1 핵심: 스톱 히트 틱은 지표를 **하나도** fetch 하지 않는다.

    실패 시(현행) = 분봉 ~13콜 페이지네이션이 손절 판정 앞에 blocking.
    """
    runtime, rt, spy = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_BELOW_STOP, FRESH_TS))

    assert row.action == PositionAction.FULL_EXIT.value
    assert row.reason == "stop_hit"
    assert spy.calls == Counter(), f"스톱 판정 前 지표 fetch 발생: {dict(spy.calls)}"


def test_f1_stop_hit_result_equals_full_context_path(tmp_path):
    """결과 동등성: 선평가 경로의 verdict == 축을 다 채운 full-ctx 경로의 verdict.

    분기 3 은 price 만 읽으므로 축 유무가 결과를 바꾸면 안 된다(선평가의 정당성 근거).
    """
    from stockbot.position.models import ManageContext

    pos = _position()
    runtime, rt, _ = _rt(tmp_path)
    fast, _ = _call(runtime, rt, pos, _snap(_BELOW_STOP, FRESH_TS))

    full = rt.position_manager.manage(
        pos,
        ManageContext(
            last_price=_BELOW_STOP, data_ok=True, rvol=2.0, rsi=55.0, regime_state="bull",
            vwap=70200.0, day_high=70800.0, day_low=68900.0, live_swing_low=69500.0,
        ),
    )
    assert fast.action == full.action.value
    assert fast.reason == full.reason
    assert fast.exit_qty == full.exit_qty
    assert fast.new_stop_loss == full.new_stop_loss


def test_f1_non_stop_tick_still_computes_axes(tmp_path):
    """회귀 가드: 스톱 위 틱은 축을 그대로 산출한다(트레일·불타기·TP 무력화 금지)."""
    runtime, rt, spy = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_ABOVE_STOP, FRESH_TS))

    assert row.action != PositionAction.FULL_EXIT.value
    assert spy.calls["rvol"] == 1
    assert spy.calls["rsi"] == 1
    assert spy.calls["intraday_swing_low"] == 1


# ════════════════════ F-2 스냅샷 나이 게이트 ════════════════════


def test_f2_stale_above_stop_holds(tmp_path):
    """stale + 스톱 위 -> data_unreliable_hold. 묵은 가격으로 트레일/불타기/TP 금지."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, exit_sub = _call(runtime, rt, pos, _snap(_ABOVE_STOP, STALE_TS))

    assert row.action == PositionAction.HOLD.value
    assert row.reason == "data_unreliable_hold"
    assert exit_sub is None


def test_f2_stale_below_stop_still_exits(tmp_path):
    """stale + 스톱 아래 -> **그래도 청산**(fail-safe 방향).

    묵은 가격이 스톱 아래면 지금은 더 낮을 가능성이 크다 — 데이터가 늙었다는 이유로 손절을
    보류하는 것이 strictly 더 나쁘다. 체결은 시장가라 묵은 가격이 체결가를 오염시키지 않는다.
    """
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_BELOW_STOP, STALE_TS))

    assert row.action == PositionAction.FULL_EXIT.value
    assert row.reason == "stop_hit"


def test_f2_fresh_above_stop_acts_normally(tmp_path):
    """신선 + 스톱 위 -> 기존 거동(HOLD 아닌 관리 액션)."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_ABOVE_STOP, FRESH_TS))
    assert row.reason != "data_unreliable_hold"


def test_f2_eval_row_records_snapshot_age(tmp_path):
    """계측: 나이를 ManageEvalRow 에 기록한다(지금까지 관측 불가능했던 축)."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_ABOVE_STOP, STALE_TS))

    assert row.snapshot_age_sec == pytest.approx(300.0, abs=1.0)
    assert row.to_dict()["snapshot_age_sec"] == pytest.approx(300.0, abs=1.0)


def test_f2_age_threshold_is_tunable(tmp_path):
    """상한은 StaleProtectionParams 노브(기본은 관대 — 실측 pass 4.5~16s 대비 여유)."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    # 상한을 600s 로 넓히면 300s 스냅샷은 신선 취급 -> HOLD 아님.
    row, _ = _call(
        runtime, rt, pos, _snap(_ABOVE_STOP, STALE_TS), max_snapshot_age_sec=600.0,
    )
    assert row.reason != "data_unreliable_hold"


def test_f2_gate_defaults_on_with_ssot_prior():
    """차단 기본 on(120.0 prior) — S2-1 에스컬레이션(`_note_snapshot_age`)이 서면서 활성.

    (구 테스트는 "라우팅이 서면 뒤집는다"고 예고했고 이것이 그 뒤집기다.) 값의 SSOT =
    feed_models.DEFAULT_MAX_SNAPSHOT_AGE_SEC — order/observe 가 순환 import 라 공통 기저가 소유.
    """
    from stockbot.shared.contracts.feed_models import DEFAULT_MAX_SNAPSHOT_AGE_SEC

    assert StaleProtectionParams().max_snapshot_age_sec == DEFAULT_MAX_SNAPSHOT_AGE_SEC == 120.0


def test_f2_production_default_gates_and_records_age(tmp_path):
    """기본 배선(120.0)에서 300s 스냅샷은 게이트되고 나이도 기록된다."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(
        runtime, rt, pos, _snap(_ABOVE_STOP, STALE_TS),
        max_snapshot_age_sec=StaleProtectionParams().max_snapshot_age_sec,
    )
    assert row.snapshot_age_sec == pytest.approx(300.0, abs=1.0)
    assert row.reason == "data_unreliable_hold"


def test_f2_age_clock_is_read_after_fetch_not_at_tick_start(tmp_path):
    """S1-2 회귀 가드: 나이는 **양수**여야 한다(fetch→manage 지연).

    틱 클럭으로 재면 ts_iso(=fetch 시각) > now(=틱 시작) 이라 age 가 항상 음수가 되고 상한 비교가
    영원히 False 다. 여기서는 age_now_fn 미주입 = 실 벽시계 → ts_iso 가 과거이므로 양수가 나와야 한다.
    """
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _manage_position(
        runtime, rt, {SYM: pos}, pos, _snap(_ABOVE_STOP, "2020-01-01T00:00:00+00:00"),
        sell_qty_at_submit=100, has_working_sell=False, has_working_buy=False,
        now=NOW_DT,  # 틱 클럭은 2026 — 이걸로 재면 age 는 음수가 된다
    )
    assert row.snapshot_age_sec is not None
    assert row.snapshot_age_sec > 0, "나이가 음수 = 클럭 기준점이 fetch 前 (게이트 무력화)"


def test_f2_unparseable_ts_does_not_block_stop(tmp_path):
    """ts_iso 파싱 불가 -> 나이 미상. 스톱은 여전히 발동해야 한다(fail-safe)."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_BELOW_STOP, "not-a-timestamp"))
    assert row.action == PositionAction.FULL_EXIT.value
    assert row.snapshot_age_sec is None


def test_f2_unparseable_ts_does_not_freeze_management(tmp_path):
    """나이 미상 -> 게이트 **미발동**(fail-open). 나이를 모른다는 이유로 관리를 멈추지 않는다."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_ABOVE_STOP, "not-a-timestamp"))
    assert row.reason != "data_unreliable_hold"


def test_f2_legacy_caller_without_threshold_is_inert(tmp_path):
    """구 호출부(상한 미주입) -> 게이트 off = 구 거동 보존. 나이는 그래도 기록한다."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _call(runtime, rt, pos, _snap(_ABOVE_STOP, STALE_TS), max_snapshot_age_sec=None)
    assert row.reason != "data_unreliable_hold"
    assert row.snapshot_age_sec == pytest.approx(300.0, abs=1.0)


def test_f2_legacy_caller_without_now_still_measures_age(tmp_path):
    """구 호출부(now 미주입)여도 나이는 벽시계로 측정된다 — 나이는 틱 클럭과 무관(S1-2)."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()
    row, _ = _manage_position(
        runtime, rt, {SYM: pos}, pos, _snap(_ABOVE_STOP, STALE_TS),
        sell_qty_at_submit=100, has_working_sell=False, has_working_buy=False,
    )
    assert row.snapshot_age_sec is not None


# ════════════════════ 프로덕션 배선 (게이트가 실제로 켜지나) ════════════════════


def test_tick_protect_wires_threshold_from_stale_params():
    """_tick_protect -> _manage_position 로 now·max_snapshot_age_sec 가 실제로 흐르는가.

    게이트 로직이 맞아도 프로덕션이 안 넘기면 죽은 코드다(F-3 MAX_POSITIONS 회귀와 동일 실패모드:
    "구현했는데 아무도 안 부름"). 소스 배선을 정적으로 고정한다.
    """
    import inspect

    from stockbot.app.runtime import order_loop as ol

    src = inspect.getsource(ol._tick_protect)
    assert "max_snapshot_age_sec=stale_params.max_snapshot_age_sec" in src
    assert "now=now" in src


# ════════════════════ shadow 파리티 (F-7: 규칙이 갈리면 prior 가 live 를 예측 못 한다) ════════════════════

_SH_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_SH_FRESH = "2026-06-26T00:59:58+00:00"   # 2s 전
_SH_STALE = "2026-06-26T00:55:00+00:00"   # 300s 전
_SH_SYM = "005930"
_SH_PB = "SWING_BREAKOUT"
_SH_STRAT = "S04_swing_breakout"
_SH_STOP = 70000.0


def _sh_snap(price: float, ts_iso: str) -> PriceSnapshot:
    return PriceSnapshot(symbol=_SH_SYM, ts_iso=ts_iso, price=price)


def _sh_book(tmp_path, *, max_snapshot_age_sec: float | None = 120.0):
    """진입가 72000 · scenario_stop 70000 인 반사실 포지션 1건.

    나이 정책은 이제 **book 생성자**가 소유(consider_manage_key per-call 파라미터 제거 = 켜는 지점
    단일화·재검수 item5). age_now_fn 주입 = 벽시계 결정론(_SH_NOW 로 고정).
    """
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook, make_position_key
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )

    book = ShadowBook(
        tmp_path, run_id="counterfactual-20260626010000-ab12",
        max_snapshot_age_sec=max_snapshot_age_sec, age_now_fn=lambda: _SH_NOW,
    )
    cand = CandidateItem(
        symbol=_SH_SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(_SH_PB,),
        # STR-3: 돌파 트리거는 S04 trigger_chain 2순위(prior_high). ``resistance`` 는 그 셋업의
        # stop_source 라 값이 있으면 사이저가 구조 스톱으로 전환돼 스톱 기하가 갈린다.
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11, style=None,
        scenario_entry=72000.0, scenario_stop=_SH_STOP, scenario_target=80000.0,
    )
    assert book.consider_entry(
        cand, _sh_snap(72000.0, _SH_FRESH), would_trigger=True, now=_SH_NOW,
        setup_playbook=_SH_PB,
    ) is True
    return book, make_position_key(_SH_SYM, _SH_STRAT)


def test_shadow_stale_below_stop_still_exits(tmp_path):
    """shadow 도 live 와 동일: stale + 스톱 아래 -> 청산(fail-safe)."""
    book, key = _sh_book(tmp_path)
    book.consider_manage_key(key, _sh_snap(69000.0, _SH_STALE), now=_SH_NOW)
    assert key not in book.positions, "stale 이라는 이유로 손절이 보류됐다(가장 나쁜 실패모드)"


def test_shadow_stale_above_stop_does_not_trail(tmp_path):
    """shadow 도 live 와 동일: stale + 스톱 위 -> data_unreliable_hold.

    분기 2 는 new_high 를 갱신하지 않으므로(분기 3+ 는 max(high, price)) high_water 가 관측축이다.
    """
    book, key = _sh_book(tmp_path)
    book.consider_manage_key(key, _sh_snap(78000.0, _SH_STALE), now=_SH_NOW)
    assert book.positions[key].position.high_water_price < 78000.0


def test_shadow_fresh_above_stop_still_trails(tmp_path):
    """회귀 가드: 신선하면 기존대로 high_water 갱신(게이트가 정상 관리를 죽이지 않는다)."""
    book, key = _sh_book(tmp_path)
    book.consider_manage_key(key, _sh_snap(78000.0, _SH_FRESH), now=_SH_NOW)
    assert book.positions[key].position.high_water_price >= 78000.0


def test_shadow_unwired_book_gate_off(tmp_path):
    """미배선 book(상한 None) -> 게이트 off = 구 거동 보존."""
    book, key = _sh_book(tmp_path, max_snapshot_age_sec=None)
    book.consider_manage_key(key, _sh_snap(78000.0, _SH_STALE), now=_SH_NOW)
    assert book.positions[key].position.high_water_price >= 78000.0


def test_shadow_and_live_share_one_threshold_ssot():
    """F-7: 두 모드의 나이 게이트가 **같은 SSOT** 에서 나온다.

    live 기본값 = DEFAULT_MAX_SNAPSHOT_AGE_SEC(공통 기저 상수·순환 import 회피), shadow 는 observe
    main 이 SAME env(STALE_PROTECTION_MAX_AGE_SEC)를 같은 상수 폴백으로 로드해 ShadowBook 에 주입.
    한쪽만 켜지거나 값이 갈리면 shadow prior 가 live 를 예측하지 못한다(재검수 item5 드리프트).
    """
    import inspect

    from stockbot.app.runtime import observe_loop as obs
    from stockbot.app.runtime import order_loop as ol
    from stockbot.shared.contracts.feed_models import DEFAULT_MAX_SNAPSHOT_AGE_SEC

    assert StaleProtectionParams().max_snapshot_age_sec == DEFAULT_MAX_SNAPSHOT_AGE_SEC
    # 양 루프가 같은 env 키 + 같은 폴백 상수를 읽는다(SAME-env 패턴 = MAX_POSITIONS 동형).
    obs_src = inspect.getsource(obs)
    ol_src = inspect.getsource(ol)
    assert obs_src.count('"STALE_PROTECTION_MAX_AGE_SEC"') == 1
    assert ol_src.count('"STALE_PROTECTION_MAX_AGE_SEC"') == 1
    assert "DEFAULT_MAX_SNAPSHOT_AGE_SEC" in obs_src


# ════════════════════ S2-1 나이-stale DATA_STALE 에스컬레이션 (무음 동결 방지) ════════════════════


def _ledger():
    from stockbot.app.runtime.order_loop import LoopLedger

    return LoopLedger()


def _note(ledger, age, alerts, *, at, max_age=120.0, alert_sec=180.0):
    from datetime import timedelta

    from stockbot.app.runtime.order_loop import StaleProtectionParams, _note_snapshot_age

    _note_snapshot_age(
        ledger, SYM, age,
        StaleProtectionParams(stale_alert_sec=alert_sec, max_snapshot_age_sec=max_age),
        now=NOW_DT + timedelta(seconds=at),
        alert=alerts.append,
    )


def test_s21_sustained_age_stale_escalates_once():
    """나이-stale 이 stale_alert_sec 지속 -> CRITICAL 1회(에피소드당) — 무음 동결 금지. F-6: 초 축."""
    led, alerts = _ledger(), []
    for at in (0, 60, 120, 185, 250):  # 185s 시점에 임계(180s) 돌파·이후 dedup
        _note(led, 300.0, alerts, at=at)
    assert len(alerts) == 1, "1회/에피소드 dedup 이 깨졌다(스팸) 또는 0회(무음)"
    assert "DATA STALE" in alerts[0]


def test_s21_transient_stale_below_threshold_is_silent():
    """임계 미만의 일시 stale 은 경보 없음(오탐 소음 방지) — 관측 횟수 무관·경과 초 기준."""
    led, alerts = _ledger(), []
    for at in (0, 50, 100, 170):  # 4회 관측이지만 170s < 180s
        _note(led, 300.0, alerts, at=at)
    assert alerts == []


def test_s21_fresh_observation_rearms():
    """fresh 관측 -> 에피소드 종료 + 경보 재무장(다음 에피소드에서 다시 1회 발화)."""
    led, alerts = _ledger(), []
    for at in (0, 100, 185):
        _note(led, 300.0, alerts, at=at)          # 에피소드 1 -> 경보 1
    _note(led, 5.0, alerts, at=200)               # fresh -> 재무장
    assert SYM not in led.age_stale_since
    assert SYM not in led.alerted_stale
    for at in (210, 300, 395):
        _note(led, 300.0, alerts, at=at)          # 에피소드 2 -> 경보 1 더
    assert len(alerts) == 2


def test_s21_unknown_age_is_fresh():
    """나이 미상(None) = 게이트 fail-open 과 정합 — stale 로 세지 않는다."""
    led, alerts = _ledger(), []
    for at in (0, 100, 200, 300):
        _note(led, None, alerts, at=at)
    assert alerts == [] and SYM not in led.age_stale_since


def test_s21_gate_off_never_escalates():
    """상한 None(게이트 off) -> 에피소드·경보 전무(구 거동 byte-보존)."""
    led, alerts = _ledger(), []
    for at in (0, 100, 200, 300):
        _note(led, 9999.0, alerts, at=at, max_age=None)
    assert alerts == [] and SYM not in led.age_stale_since


def test_s21_wired_after_manage_in_tick_protect():
    """프로덕션 배선: _tick_protect priced 분기가 manage 직후 헬퍼를 호출하고, 구 무조건-discard 는 제거."""
    import inspect

    from stockbot.app.runtime import order_loop as ol

    src = inspect.getsource(ol._tick_protect)
    assert "_note_snapshot_age(" in src
    # 구 코드의 무조건 재무장(priced 즉시 discard)이 남아 있으면 에피소드 dedup 이 매틱 풀린다.
    assert 'ledger.alerted_stale.discard(symbol)  # feed recovered' not in src


# ════════════ F-6(PLAN §6-1): stale 임계 = 틱 카운트 → 경과 초 (위험 노출을 벽시계로 bound) ════════════
#
# 구 StaleProtectionParams(ticks=3, data_stale_ticks=12)는 "2~5s 틱" 전제 — 실측 틱은 16s~수 분이라
# 선제 flatten 이 ~50s~수 분, 알림이 ~3.3분+ 으로 출렁였다. 무가격 위험 노출(가격이 스톱을 뚫는데
# 못 보는 시간)은 벽시계에 비례하므로 판정 축을 초로 교체한다:
#   unpriced_grace_sec(60.0 prior = 구 의도 "연속 3회 관측 기회 상실" x 장중 실측 pass p50 16s ≈ 48s
#   → margin 라운드) · stale_alert_sec(180.0 = heartbeat 임계 정렬 — 3분 데이터 신뢰불가 = 운영자 개입급).


def test_f6_params_are_seconds_based():
    """구 틱 파라미터는 제거되고(전면 교체·dead 금지) 초 파라미터가 선다."""
    p = StaleProtectionParams()
    assert p.unpriced_grace_sec == 60.0
    assert p.stale_alert_sec == 180.0
    assert not hasattr(p, "ticks")
    assert not hasattr(p, "data_stale_ticks")


@pytest.mark.parametrize("bad", [{"unpriced_grace_sec": 0.0}, {"unpriced_grace_sec": -1.0},
                                 {"stale_alert_sec": float("nan")}])
def test_f6_params_fail_loud(bad):
    with pytest.raises(ValueError):
        StaleProtectionParams(**bad)


def test_f6_age_stale_escalation_is_time_based():
    """S2-1 알림도 초 축: stale 지속 stale_alert_sec 도달 -> 1회 경보 (관측 횟수 무관)."""
    from datetime import timedelta

    from stockbot.app.runtime.order_loop import LoopLedger, _note_snapshot_age

    led, alerts = LoopLedger(), []
    t0 = NOW_DT
    p = StaleProtectionParams(stale_alert_sec=180.0, max_snapshot_age_sec=120.0)
    # 2회 관측·170초 경과 — 미도달(구 축이면 12틱을 세느라 시간과 무관했다)
    _note_snapshot_age(led, SYM, 300.0, p, now=t0, alert=alerts.append)
    _note_snapshot_age(led, SYM, 300.0, p, now=t0 + timedelta(seconds=170), alert=alerts.append)
    assert alerts == []
    # 3회째·185초 경과 — 도달
    _note_snapshot_age(led, SYM, 300.0, p, now=t0 + timedelta(seconds=185), alert=alerts.append)
    assert len(alerts) == 1
    # fresh -> 재무장
    _note_snapshot_age(led, SYM, 5.0, p, now=t0 + timedelta(seconds=200), alert=alerts.append)
    assert SYM not in led.age_stale_since and SYM not in led.alerted_stale


def test_f6_prune_backstop_covers_episode_timestamps(tmp_path):
    """검수 latent 잠금: 구조적 prune 백스톱이 blind_since/age_stale_since 도 커버한다.

    blind_since 는 flatten 을 게이팅하므로, 어떤 removal 경로가 pop 정리를 잊어도 재진입 심볼이
    stale 에피소드 시각을 상속해 60s 유예 없이 보호 SELL 이 오발하면 안 된다.
    """
    import inspect

    from stockbot.app.runtime import order_loop as ol

    src = inspect.getsource(ol._tick_protect)
    assert "ledger.blind_since if s not in managed_symbols_post" in src
    assert "ledger.age_stale_since if s not in managed_symbols_post" in src


# ════════════ F-7: shadow-live 파리티 — cadence·신선도 규칙 단일 소스 ════════════
#
# 규칙이 두 모드에서 갈리면 shadow 성과가 live 를 예측하지 못한다(prior 보정 입력 오염 = 진행형
# 손해로 판정된 항목). 이 테스트들은 "같은 env 키·같은 기본값"을 소스 레벨에서 잠근다.
# (잔여·스코프 아웃: shadow 즉시체결 vs live deferred-fill 1틱 — 체결 모델링 재설계 = 별도 슬라이스.)


def test_f7_candidate_budget_shares_one_env_and_default():
    """후보 폴 예산: 공통 키(CANDIDATE_SNAPSHOTS_PER_TICK) 우선 + 기본 8 통일(구 order 12)."""
    import inspect

    from stockbot.app.runtime import observe_loop as obs
    from stockbot.app.runtime import order_loop as ol

    obs_src = inspect.getsource(obs)
    ol_src = inspect.getsource(ol)
    assert obs_src.count('settings.get("CANDIDATE_SNAPSHOTS_PER_TICK")') == 1
    assert ol_src.count('settings.get("CANDIDATE_SNAPSHOTS_PER_TICK")') == 1
    assert '"12"' not in ol_src.split('CANDIDATE_SNAPSHOTS_PER_TICK')[2][:200], (
        "order 기본이 12 로 남아 있으면 shadow(8) 대비 live 틱이 구조적으로 길다"
    )


def test_f7_loop_interval_defaults_match():
    """--interval 기본값 동일(2.0) — cadence 파라미터의 모드별 델타 소거."""
    import inspect

    from stockbot.app.runtime import observe_loop as obs
    from stockbot.app.runtime import order_loop as ol

    assert '"--interval", type=float, default=2.0' in inspect.getsource(obs)
    assert '"--interval", type=float, default=2.0' in inspect.getsource(ol)


def test_f7_shadow_grace_wired_from_same_env():
    """shadow unpriced flatten 유예 = live 와 SAME env(STALE_PROTECTION_GRACE_SEC)·기본 60s."""
    import inspect

    from stockbot.app.runtime import observe_loop as obs
    from stockbot.app.runtime.order_loop import StaleProtectionParams
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    assert 'unpriced_grace_sec=settings.get_float("STALE_PROTECTION_GRACE_SEC", 60.0)' in (
        inspect.getsource(obs)
    )
    # 기본값 자체도 양쪽 동일(단일 상수는 아님 — env 가 단일 소스, 기본은 미러)
    sig = inspect.signature(ShadowBook.__init__)
    assert sig.parameters["unpriced_grace_sec"].default == 60.0
    assert StaleProtectionParams().unpriced_grace_sec == 60.0


def test_f7_shadow_book_rejects_bad_grace(tmp_path):
    import pytest as _pytest

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    with _pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12", unpriced_grace_sec=0.0)
