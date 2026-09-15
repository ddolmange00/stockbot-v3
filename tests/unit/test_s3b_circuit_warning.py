"""S3-b 서킷·안전 — `STRATEGY.md` §8 "차단 vs 경고" 계약 테스트.

STR-5  누적 DD = 차단이 아니라 **경고 + 사이징 0.5× + 회고 의제 원장**
STR-5  일손실 = 당일 신규 진입 정지(유지) + kill auto-trip 의 **다음 거래일 개장 자동 해제**
STR-15 kill/일손실 발동 시 미체결 BUY 전량 취소 + 취소 확인 전 상태 전이 금지
STR-15 시세 stale 5/15/30분 단계 보호
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.risk.kill_switch import KillSwitch, read_active, release_at_market_open
from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.review_agenda import (
    REVIEW_AGENDA_KINDS,
    ReviewAgendaLedger,
    ReviewAgendaRecord,
)
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.risk.stale_guard import (
    STALE_ALERT_MINUTES,
    STALE_ENTRY_FREEZE_MINUTES,
    STALE_WARN_MINUTES,
    StaleStage,
    stale_stage,
)
from stockbot.shared.contracts.operator_control import kill_active_from_state
from stockbot.shared.quant.risk_sizer import SizeMultInputs, final_size_multiplier

ENGINE = RiskEngine()


def _portfolio(**kw) -> PortfolioState:
    base = {
        "kill_switch_active": False,
        "daily_pnl_pct": 0.0,
        "open_symbols": frozenset(),
        "account_equity": 10_000_000.0,
        "data_quality_status": "OK",
    }
    base.update(kw)
    return PortfolioState(**base)


def _ctx(**kw) -> RiskContext:
    base = {
        "symbol": "005930",
        "proposed_price": 70_000.0,
        "proposed_stop_loss": 68_000.0,
        "proposed_qty": 10,
        "current_spread_pct": 0.1,
        "volume_ratio": 1.5,
        "candidate_risk_flags": (),
        "rsi_14": None,
        "is_mtf_aligned": True,
        "sector_score": 70.0,
    }
    base.update(kw)
    return RiskContext(**base)


# ── STR-5 ① 누적 DD 경고화 ────────────────────────────────────────────────────────


def test_cumulative_drawdown_is_not_an_entry_block_axis_at_all():
    """DD 는 RiskEngine 의 **입력에서 사라졌다** — "12% 를 넣었는데 통과"가 아니라 넣을 자리가 없다.

    구 도크스트링은 "DD 12%" 라고 썼지만 ``_portfolio()`` 에는 DD 필드가 존재하지 않아 표현
    불가능한 시나리오를 주장했다(거짓위안). 실제 검증 대상은 **축의 부재** 셋이다."""
    result = ENGINE.evaluate(_ctx(), _portfolio())
    assert result.allowed is True
    assert result.hard_block is None
    # 어휘 자체가 사라졌다 — 차단 코드로 되살아나면 이 단언이 깨진다.
    assert not hasattr(HardBlockCode, "CUMULATIVE_DRAWDOWN_LIMIT_REACHED")
    assert "cumulative_drawdown_pct" not in PortfolioState.__dataclass_fields__
    # ADD·사다리 leg 게이트에서도 DD 축이 사라졌다(비대칭 차단 재도입 방지 — safety-audit S2-③).
    import inspect

    from stockbot.app.runtime.order_loop import _submit_ladder_leg2, _tick_pyramid_add

    for fn in (_tick_pyramid_add, _submit_ladder_leg2):
        assert "cumulative_drawdown" not in inspect.getsource(fn), fn.__name__


def test_cumulative_drawdown_downsizes_instead_of_blocking():
    """차단 대신 사이징 0.5×(`final_size_multiplier` dd 축) — STRATEGY §8."""
    _mult, breakdown = final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=12.0))
    assert breakdown["drawdown_mult"] == 0.5


def test_portfolio_state_has_no_drawdown_axis():
    """DD 는 더 이상 RiskEngine 입력이 아니다(사이징·경고 축으로 이동)."""
    with pytest.raises(TypeError):
        PortfolioState(
            kill_switch_active=False,
            daily_pnl_pct=0.0,
            open_symbols=frozenset(),
            account_equity=1.0,
            data_quality_status="OK",
            cumulative_drawdown_pct=12.0,
        )


def test_review_agenda_ledger_records_one_episode_per_breach(tmp_path: Path):
    """경고는 회고 의제 원장에 **에피소드 1회**만 쌓인다(연속 틱 dedup)."""
    ledger = ReviewAgendaLedger(tmp_path)
    rec = ReviewAgendaRecord(
        kind="cumulative_drawdown", source="order", value_pct=12.0, limit_pct=8.0,
        trading_date="2026-09-15", detail="drawdown 12.00% >= 8.00%",
    )
    assert ledger.record_once(rec) is True
    assert ledger.record_once(rec) is False          # 같은 에피소드 = 중복 기록 없음
    ledger.clear("cumulative_drawdown")              # 해소
    assert ledger.record_once(rec) is True           # 재발 = 새 에피소드

    rows = [
        json.loads(line)
        for p in sorted(tmp_path.glob("review_agenda-*.jsonl"))
        for line in p.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(rows) == 2
    assert rows[0]["kind"] == "cumulative_drawdown"
    assert rows[0]["schema_version"] == "review_agenda.v1"
    assert rows[0]["source"] == "order"
    # §8 자본보존 2종 + §7-2 실적 당일 재평가(STR-10, 캘린더 사건). 이 밖은 fail-loud.
    assert set(REVIEW_AGENDA_KINDS) == {
        "cumulative_drawdown", "daily_loss", "earnings_review",
    }


def test_review_agenda_rejects_unknown_kind():
    with pytest.raises(ValueError, match="kind"):
        ReviewAgendaRecord(
            kind="whatever", source="order", value_pct=1.0, limit_pct=2.0,
            trading_date="2026-09-15",
        )


# ── STR-5 ② 일손실 = 당일 차단 + 다음 거래일 자동 해제 ────────────────────────────


def test_daily_loss_still_hard_blocks():
    result = ENGINE.evaluate(_ctx(), _portfolio(daily_pnl_pct=-2.5))
    assert result.hard_block == HardBlockCode.DAILY_LOSS_LIMIT_REACHED


def test_release_stamp_is_the_next_session_open_not_midnight(tmp_path: Path):
    """자동 해제 스탬프 = 다음 거래일 **개장 시각**(UTC). KR 09:00 KST · US 09:30 ET.

    구 계약(KR 달력일)은 00:00 KST = 전날 11:00 ET 라, 같은 kill 파일을 교차 판독하는 US 레인이
    **미국 정규장 한가운데**에서 진입 동결이 풀렸다(safety-audit S3-6)."""
    assert release_at_market_open("KR", "2026-09-16") == "2026-09-16T00:00:00+00:00"
    assert release_at_market_open("US", "2026-09-16") == "2026-09-16T13:30:00+00:00"
    assert release_at_market_open("KR", "not-a-date") is None   # 날짜 미상 = 스탬프 없음(무기한)


def test_auto_tripped_kill_releases_at_the_next_session_open(tmp_path: Path):
    """``auto_release_at`` 시각이 지나면 kill 은 inactive — 그 전 창은 ACTIVE 유지."""
    path = tmp_path / "kill_switch.json"
    release_at = release_at_market_open("KR", "2026-09-16")
    KillSwitch(path).activate("auto:daily_loss_breach(-2.5%)", auto_release_at=release_at)

    payload = json.loads(path.read_text(encoding="utf-8"))
    assert payload["active"] is True and payload["auto_release_at"] == release_at

    # 월요일 트립 → 화요일 00:00 KST(= 월요일 15:00 UTC)는 **아직** 정지: US 정규장 도중 해제 금지.
    mon_us_session = datetime(2026, 9, 15, 15, 0, tzinfo=UTC)
    assert KillSwitch(path, now=mon_us_session).is_active() is True
    assert KillSwitch(path, now=datetime(2026, 9, 15, 23, 59, tzinfo=UTC)).is_active() is True
    assert KillSwitch(path, now=datetime(2026, 9, 16, 0, 0, tzinfo=UTC)).is_active() is False
    assert read_active(path, now=datetime(2026, 9, 16, 0, 0, tzinfo=UTC)) is False


def test_manual_kill_never_auto_releases(tmp_path: Path):
    path = tmp_path / "kill_switch.json"
    KillSwitch(path).activate("manual: owner")
    assert "auto_release_at" not in json.loads(path.read_text(encoding="utf-8"))
    assert KillSwitch(path, now=datetime(2031, 1, 1, tzinfo=UTC)).is_active() is True


def test_malformed_auto_release_fails_safe_active(tmp_path: Path):
    path = tmp_path / "kill_switch.json"
    path.write_text(
        json.dumps({"active": True, "auto_release_at": "not-a-date"}), encoding="utf-8"
    )
    assert KillSwitch(path, now=datetime(2031, 1, 1, tzinfo=UTC)).is_active() is True


def test_dashboard_badge_follows_the_same_auto_release_verdict(tmp_path: Path):
    """표면(데스크 kill 배지)이 자동 해제를 **모르면** 이미 풀린 kill 을 영구히 ACTIVE 로 말한다
    (safety-audit S2-1). 판정식 SSOT = ``shared.contracts.operator_control``."""
    payload = {"active": True, "auto_release_at": release_at_market_open("KR", "2026-09-16")}
    before = datetime(2026, 9, 15, 15, 0, tzinfo=UTC)
    after = datetime(2026, 9, 16, 0, 0, tzinfo=UTC)
    assert kill_active_from_state(payload, file_exists=True, now=before) is True
    assert kill_active_from_state(payload, file_exists=True, now=after) is False
    # fail-safe 방향은 코어와 동일 — 손상 상태는 '동결'.
    assert kill_active_from_state({"active": "true"}, file_exists=True, now=after) is True
    assert kill_active_from_state(None, file_exists=False, now=after) is False


class _EnvStub:
    """``get_float`` 만 쓰는 Settings 스텁 — **주입한 키만** 값을 주고 나머지는 default 다."""

    def __init__(self, values: dict[str, float]) -> None:
        self._values = values
        self.asked: list[str] = []

    def get_float(self, key: str, default: float) -> float:
        self.asked.append(key)
        return self._values.get(key, default)


def test_us_live_limits_follow_risk_params_ssot():
    """LIVE-10: US 실주문 러너의 일손실/DD 임계 = KR 과 **같은 env 키**(단일 장부 = 한도 하나).

    구 테스트는 모든 키에 default 를 돌려주는 스텁을 써서 ``us_live_risk_limits() == RiskParams()``
    라는 **항등식**만 확인했다(거짓위안) — US 전용 env 가 실제로 무시되는지, 공용 키가 실제로
    읽히는지 둘 다 증명하지 못했다. 여기서는 비기본값을 주입해 전파를 본다."""
    from stockbot.app.us_order_runner import us_live_risk_limits

    # ① 공용 키에 **비기본값**을 주면 그대로 전파된다(fraction 환산 포함).
    env = _EnvStub({"DAILY_LOSS_LIMIT_PCT": 3.5, "CUMULATIVE_DRAWDOWN_LIMIT_PCT": 11.0})
    daily, dd = us_live_risk_limits(env)
    assert daily == pytest.approx(0.035)
    assert dd == pytest.approx(0.11)
    assert "DAILY_LOSS_LIMIT_PCT" in env.asked          # KR 과 같은 키를 실제로 읽었다
    assert not any(k.startswith("US_LIVE_") for k in env.asked)

    # ② 폐기된 US 전용 키는 **무시**된다(구 US 3%/10% 이원화 복귀 차단).
    legacy = _EnvStub({"US_LIVE_DAILY_LOSS_PCT": 3.0, "US_LIVE_MAX_DD_PCT": 10.0})
    p = RiskParams()
    assert us_live_risk_limits(legacy) == (
        pytest.approx(p.daily_loss_limit_pct / 100.0),
        pytest.approx(p.cumulative_drawdown_limit_pct / 100.0),
    )


# ── STR-15 시세 stale 단계 보호 ───────────────────────────────────────────────────


def test_stale_stage_thresholds_match_strategy():
    assert (STALE_WARN_MINUTES, STALE_ENTRY_FREEZE_MINUTES, STALE_ALERT_MINUTES) == (5, 15, 30)
    assert stale_stage(0.0) is StaleStage.FRESH
    assert stale_stage(4.9) is StaleStage.FRESH
    assert stale_stage(5.0) is StaleStage.WARN
    assert stale_stage(14.9) is StaleStage.WARN
    assert stale_stage(15.0) is StaleStage.ENTRY_FROZEN
    assert stale_stage(20.0) is StaleStage.ENTRY_FROZEN
    assert stale_stage(30.0) is StaleStage.OPERATOR_ALERT


def test_stale_stage_blocks_entry_and_add_but_never_exit():
    frozen = stale_stage(20.0)
    assert frozen.blocks_entry is True      # 신규 진입 정지
    assert frozen.blocks_pyramiding is True  # 피라미딩 정지
    assert frozen.blocks_exit is False       # 보호 청산은 절대 막지 않는다
    assert stale_stage(35.0).needs_operator is True
    assert stale_stage(5.0).blocks_entry is False   # 경고 단계는 차단이 아니다
    assert stale_stage(5.0).warns is True


def test_stale_stage_unknown_age_fails_safe_entry_frozen():
    """관측 나이 미상(None/비유한) = 진입 동결(부재를 '신선'으로 강등 금지)."""
    assert stale_stage(None) is StaleStage.ENTRY_FROZEN
    assert stale_stage(float("nan")) is StaleStage.ENTRY_FROZEN


# ── STR-5 DD = 단일 규칙(차단 0 · 경계 하나) ────────────────────────────────────────


def test_drawdown_sizing_cut_uses_the_same_boundary_as_the_warning():
    """safety-audit S3-2: 경고·회고 의제는 ``dd >= 8.0``, 사이징 감쇠는 ``dd > 8.0`` 이었다 —
    정확히 8.00% 에서 텔레그램 경고와 원장 기록은 나는데 크기는 1.0× 였다. §8 은 한 숫자다."""
    from stockbot.risk.portfolio_gates import cumulative_drawdown_breached

    p = RiskParams()
    at_limit = p.cumulative_drawdown_limit_pct                      # 정확히 8.00%
    assert cumulative_drawdown_breached(at_limit, p.cumulative_drawdown_limit_pct) is True
    neutral_mult, _ = final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=0.0))
    at_mult, at_breakdown = final_size_multiplier(
        SizeMultInputs(cumulative_drawdown_pct=at_limit)
    )
    assert at_mult < neutral_mult                                    # 경계에서 이미 감쇠
    assert at_breakdown["drawdown_mult"] < 1.0


def test_scale_in_gates_have_no_drawdown_axis():
    """누적 DD 로 ADD/사다리 leg 만 막던 비대칭 제거(safety-audit S2-③).

    신규 진입은 DD 로 막지 않는데 ADD/leg 만 막으면 "가진 계획을 완성하지 않고 새 이름으로 회전"을
    유도한다. 두 게이트 함수에서 DD 축(파라미터) 자체를 없애 재도입이 red 로 드러나게 한다."""
    import inspect

    from stockbot.app.runtime.order_loop import _submit_ladder_leg2, _tick_pyramid_add

    for fn in (_tick_pyramid_add, _submit_ladder_leg2):
        params = inspect.signature(fn).parameters
        assert "dd_breached" not in params, fn.__name__
        assert "daily_loss_breached_flag" in params, fn.__name__   # 일손실 축은 남아 있다
        src = inspect.getsource(fn)
        assert "cumulative_drawdown" not in src, fn.__name__


# ── STR-15 kill/일손실 시 미체결 BUY 전량 취소 + 취소 확인 전 상태 전이 금지 ─────────────


class _StubOrderClient:
    """``BrokerOrderClient.cancel`` 만 흉내내는 최소 스텁 — 이 테스트의 관심은 취소 요청 여부다."""

    def __init__(self, *, fail: bool = False) -> None:
        self.cancels: list[tuple[str, str]] = []
        self._fail = fail

    def cancel(self, broker_order_no: str, org_no: str):
        if self._fail:
            from stockbot.shared.kis.client import KisApiError

            raise KisApiError("cancel rejected by broker")
        self.cancels.append((broker_order_no, org_no))


class _StubSidecars:
    """``rt.sidecar.get`` 만 쓰는 helper 계약 — ODNO/org_no 부착 여부만 재현한다."""

    def __init__(self) -> None:
        self._by_id: dict[str, object] = {}

    def attach(self, order_id: str, odno: str | None, org_no: str | None) -> None:
        self._by_id[order_id] = type(
            "_SC", (), {"broker_order_no": odno, "org_no": org_no}
        )()

    def get(self, order_id: str):
        return self._by_id.get(order_id)


def _halt_rt(client: _StubOrderClient, sidecars: _StubSidecars):
    from stockbot.execution.order_state_machine import OrderStateMachine

    osm = OrderStateMachine()
    observe = type("_Obs", (), {"osm": osm})()
    return type("_Rt", (), {"observe": observe, "sidecar": sidecars, "order_client": client})(), osm


def _working(osm, sidecars, order_id: str, symbol: str, side, *, acked: bool = True):
    from stockbot.execution.order_state_machine import OrderType

    osm.register(
        order_id=order_id, run_id="r", symbol=symbol, side=side,
        order_type=OrderType.LIMIT, order_qty=10, limit_price=70_000.0,
    )
    osm.submit(order_id)
    if acked:
        osm.acknowledge(order_id)
        sidecars.attach(order_id, f"odno-{order_id}", "01")


def test_halt_cancels_every_resting_buy_and_leaves_sells_alone():
    from stockbot.app.runtime.order_loop import (
        LoopLedger,
        _cancel_resting_buys_on_halt,
    )
    from stockbot.execution.brokers.shadow_broker import Side
    from stockbot.execution.order_state_machine import OrderState

    client, sidecars = _StubOrderClient(), _StubSidecars()
    rt, osm = _halt_rt(client, sidecars)
    _working(osm, sidecars, "b1", "005930", Side.BUY)
    _working(osm, sidecars, "b2", "000660", Side.BUY)
    _working(osm, sidecars, "s1", "005930", Side.SELL)   # 보호 청산 — 무접촉이어야 한다
    ledger = LoopLedger()
    ledger.ladder_triggers["005930|S03"] = type("_T", (), {"symbol": "005930"})()

    alerts: list[str] = []
    _cancel_resting_buys_on_halt(
        rt, ledger, halt_reason="kill_switch_active", alert=alerts.append
    )

    assert sorted(client.cancels) == [("odno-b1", "01"), ("odno-b2", "01")]  # BUY 만
    assert osm.get("b1").state is OrderState.PENDING_CANCEL
    assert osm.get("b2").state is OrderState.PENDING_CANCEL
    assert osm.get("s1").state is OrderState.ACKNOWLEDGED                   # SELL 그대로
    assert ledger.ladder_triggers == {}                                     # 사다리 arm 회수
    assert len(alerts) == 1 and "kill_switch_active" in alerts[0]

    # 취소 확인 전 상태 전이 금지: PENDING_CANCEL 은 **non-terminal** 이라 그 심볼의
    # working-order 게이트가 살아 있고, 확정은 reconcile 의 ODNO 조회만 할 수 있다.
    assert osm.get("b1").is_terminal is False


def test_halt_cancel_is_idempotent_across_ticks():
    from stockbot.app.runtime.order_loop import LoopLedger, _cancel_resting_buys_on_halt
    from stockbot.execution.brokers.shadow_broker import Side

    client, sidecars = _StubOrderClient(), _StubSidecars()
    rt, osm = _halt_rt(client, sidecars)
    _working(osm, sidecars, "b1", "005930", Side.BUY)
    ledger = LoopLedger()

    for _ in range(3):
        _cancel_resting_buys_on_halt(rt, ledger, halt_reason="kill_switch_active", alert=None)
    assert client.cancels == [("odno-b1", "01")]  # 중복 취소 요청 없음


def test_halt_cancel_failure_pins_order_unknown_and_blocks_new_entries():
    """취소가 실패하면 성공으로 강등하지 않고 UNKNOWN 으로 고정 — 그 심볼 신규 진입이 막힌다."""
    from stockbot.app.runtime.order_loop import LoopLedger, _cancel_resting_buys_on_halt
    from stockbot.execution.brokers.shadow_broker import Side
    from stockbot.execution.order_state_machine import OrderState

    client, sidecars = _StubOrderClient(fail=True), _StubSidecars()
    rt, osm = _halt_rt(client, sidecars)
    _working(osm, sidecars, "b1", "005930", Side.BUY)

    _cancel_resting_buys_on_halt(
        rt, LoopLedger(), halt_reason="daily_loss_breached", alert=None
    )
    assert osm.get("b1").state is OrderState.UNKNOWN
    assert osm.symbols_blocking_new_orders() == frozenset({"005930"})


def _marker(symbol: str, *, odno: str | None = "odno-add", org_no: str | None = "01"):
    from stockbot.position.position_store import PyramidAddMarker

    return PyramidAddMarker(
        symbol=symbol, add_qty=3, price=70_000.0, expected_pyramid_count=1,
        orig_qty_open=10, trading_date="2026-09-15", run_id="r",
        created_at_utc="2026-09-15T01:00:00+00:00",
        broker_order_no=odno, org_no=org_no,
    )


def test_halt_cancels_scale_in_buys_outside_the_osm():
    """safety-audit S2-3: 피라미딩 ADD·사다리 leg2 BUY 는 **OSM 에 없다**(마커로만 추적).

    구 코드는 OSM 만 순회해 이 주문들이 halt 에 취소도 UNKNOWN 고정도 되지 않았다 — 상한가 잠김·
    VI 종목의 MARKET BUY 는 호가에 남아, 잠김이 풀리면 빨간 버튼 **이후에** 노출이 늘어난다
    (`STRATEGY.md` §8 "미체결 BUY 전량 취소"가 이 갈래에서만 비어 있었다)."""
    from stockbot.app.runtime.order_loop import LoopLedger, _cancel_resting_buys_on_halt

    client, sidecars = _StubOrderClient(), _StubSidecars()
    rt, _osm = _halt_rt(client, sidecars)
    ledger = LoopLedger()
    ledger.pyramid_add_markers["005930"] = _marker("005930", odno="odno-pyr")
    ledger.ladder_leg2_markers["000660"] = _marker("000660", odno="odno-leg2")

    alerts: list[str] = []
    _cancel_resting_buys_on_halt(
        rt, ledger, halt_reason="kill_switch_active", alert=alerts.append
    )

    assert sorted(client.cancels) == [("odno-leg2", "01"), ("odno-pyr", "01")]
    assert ledger.pyramid_add_markers["005930"].cancel_requested is True
    assert ledger.ladder_leg2_markers["000660"].cancel_requested is True
    assert len(alerts) == 1
    # 멱등: 다음 틱에 다시 불려도 재요청하지 않는다(중복 취소 금지).
    _cancel_resting_buys_on_halt(rt, ledger, halt_reason="kill_switch_active", alert=None)
    assert len(client.cancels) == 2


def test_halt_scale_in_cancel_failure_keeps_the_marker():
    """취소 실패는 성공으로 강등하지 않는다 — 마커를 지우면 그 주문이 장부에서 증발한다."""
    from stockbot.app.runtime.order_loop import LoopLedger, _cancel_resting_buys_on_halt

    client, sidecars = _StubOrderClient(fail=True), _StubSidecars()
    rt, _osm = _halt_rt(client, sidecars)
    ledger = LoopLedger()
    ledger.pyramid_add_markers["005930"] = _marker("005930")

    alerts: list[str] = []
    _cancel_resting_buys_on_halt(
        rt, ledger, halt_reason="daily_loss_breached", alert=alerts.append
    )
    assert ledger.pyramid_add_markers["005930"].cancel_requested is False   # 마커 유지
    assert "005930" in alerts[0]


def test_halt_cancel_survives_a_non_kis_exception():
    """포획 범위는 Exception 전체 — 좁은 (KisApiError, KisAuthError) 로는 ``OrderGateError``·
    transport 계열이 빠져나가 그 틱의 나머지 취소와 보호 청산이 통째로 죽는다."""
    from stockbot.app.runtime.order_loop import LoopLedger, _cancel_resting_buys_on_halt
    from stockbot.execution.brokers.shadow_broker import Side
    from stockbot.execution.order_state_machine import OrderState

    class _Boom(_StubOrderClient):
        def cancel(self, broker_order_no: str, org_no: str):
            raise RuntimeError("order gate closed")

    client, sidecars = _Boom(), _StubSidecars()
    rt, osm = _halt_rt(client, sidecars)
    _working(osm, sidecars, "b1", "005930", Side.BUY)
    _working(osm, sidecars, "b2", "000660", Side.BUY)

    _cancel_resting_buys_on_halt(
        rt, LoopLedger(), halt_reason="kill_switch_active", alert=None
    )
    # 두 건 모두 UNKNOWN 으로 고정된다(첫 건의 예외가 두 번째를 건너뛰지 않는다).
    assert osm.get("b1").state is OrderState.UNKNOWN
    assert osm.get("b2").state is OrderState.UNKNOWN


def test_halt_cancel_without_broker_ids_pins_unknown():
    """ACK 前 제출(브로커 id 부재) — 취소를 말할 수단이 없으니 운명 미확정으로 고정한다."""
    from stockbot.app.runtime.order_loop import LoopLedger, _cancel_resting_buys_on_halt
    from stockbot.execution.brokers.shadow_broker import Side
    from stockbot.execution.order_state_machine import OrderState

    client, sidecars = _StubOrderClient(), _StubSidecars()
    rt, osm = _halt_rt(client, sidecars)
    _working(osm, sidecars, "b1", "005930", Side.BUY, acked=False)  # sidecar 미부착

    _cancel_resting_buys_on_halt(
        rt, LoopLedger(), halt_reason="kill_switch_active", alert=None
    )
    assert client.cancels == []
    assert osm.get("b1").state is OrderState.UNKNOWN
