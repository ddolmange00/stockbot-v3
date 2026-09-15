"""Tests for S5 entry submission (Phase 5D-2b-3, S5).

S4b STUBBED entry submission (computed would_trigger, submitted nothing). S5 wires the real
path: a would_trigger candidate runs activation -> watcher -> sizing -> risk -> decide and, on
an ENTER verdict, submits ONE market BUY. The KIS fill lands LATER via reconcile and becomes a
managed Position (deferred-fill).

SHADOW DEFAULT (2026-06-15): paper TRADES BY DEFAULT — build_order_runtime auto-wires the live
KisIndicatorFeed when env==paper, so the submission path is reachable on live data (no flag). These
tests INJECT a stub IndicatorFeed (rvol 2.0 >= the 1.5 cold-start CONFIRMED bar, atr 1000) for
determinism. A NullIndicatorFeed (rvol/atr -> 0) is the structural-0 opt-out (--no-live-indicators).
"""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

import httpx

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import _dry_run_entry
from stockbot.app.runtime.order_loop import (
    LoopLedger,
    _build_position_on_fill,
    _evaluate_and_submit_entry,
    _submit_market_sell,
    _synthesize_fill,
    build_order_runtime,
    order_tick,
)
from stockbot.entry.conviction import ConvictionParams
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.execution.order_state_machine import OrderState
from stockbot.market_data.feed.replay_feed import NullIndicatorFeed
from stockbot.position.keys import make_position_key
from stockbot.position.models import Position, PositionState
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.utils.atomic_json import read_jsonl
from stockbot.shared.utils.env_loader import Settings
from tests.unit import _live_keys as _lk  # 복합키(symbol x strategy_id) resolver — slice A

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"
TARGET = "000660"
_EQUITY = 10_000_000.0

# 2026-05-29 is a Friday; 14:00 KST = 05:00 UTC -> inside the continuous session.
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)

# A clean KIS order-cash ack (ODNO + KRX_FWDG_ORD_ORGNO present) and a rejection (rt_cd != 0).
_ACK = {
    "rt_cd": "0", "msg_cd": "APBK0013",
    "output": {"ODNO": "0000117057", "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"},
}
_REJECT = {"rt_cd": "1", "msg_cd": "40610000", "msg1": "주문이 거부되었습니다"}


class _StubIndicators:
    """Inject live rvol/atr. NullIndicatorFeed (-> 0) keeps the submission path dead; a real
    rvol 2.0 (>= 1.5 cold-start high -> CONFIRMED -> rvol_confirm PASS) activates and a real atr
    makes sizing sizable, so the ENTER path becomes reachable."""

    def __init__(self, rvol: float | None = 2.0, atr: float | None = 1000.0) -> None:
        self._rvol, self._atr = rvol, atr

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        return self._rvol

    def get_atr(self, symbol: str) -> float | None:
        return self._atr

    def get_rsi(self, symbol: str) -> float | None:
        return None


def _price_body(price: float, vwap: float | None = None, *, vi_code: str = "N",
                acml_vol: str = "1000000") -> dict:
    return {
        "rt_cd": "0",
        "output": {
            "stck_prpr": str(int(price)),
            "wghn_avrg_stck_prc": str(int(vwap if vwap is not None else price)),
            "stck_hgpr": str(int(price + 1000)),
            "stck_lwpr": str(int(price - 1000)),
            "acml_vol": acml_vol,
            "vi_cls_code": vi_code,          # S0D X-3: 'N'=정상, 그 외=VI 발동
            "ovtm_vi_cls_code": "N",
        },
    }


def _balance_row(symbol: str, qty: int, avg: float = 72600.0) -> dict[str, str]:
    return {
        "pdno": symbol,
        "hldg_qty": str(qty),
        "pchs_avg_pric": str(int(avg)),
        "prpr": str(int(avg)),
        "ord_psbl_qty": str(qty),
    }


def _settings(tmp_path, *, enable_trading: str = "true") -> Settings:
    # S4 E2: the order runtime is LIVE-only (prod + ENABLE_TRADING + CONFIRM_LIVE_TRADING).
    # Prod-armed fake: MockTransport intercepts every call so no real network is touched.
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL,
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
            "ENABLE_TRADING": enable_trading,
            "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        },
        "test",
    )


def _router(*, holdings_box, price=None, order_response=None, vwap=None,
            live_equity: float | None = _EQUITY, vi_code: str = "N",
            acml_vol: str = "1000000") -> httpx.MockTransport:
    """holdings_box is a mutable {"rows": [...]} so a simulated fill can appear on the NEXT
    balance poll (deferred-fill). order_response overrides the order-cash body (default ack).

    ``live_equity`` -> output2 ``tot_evlu_amt`` (총평가금액). A REAL paper account ALWAYS returns
    this, so the default mirrors a healthy account (no equity-stale block). ``None`` returns an
    EMPTY output2 = a balance-summary sourcing failure (live_equity=None) — the C8 condition the
    equity-stale alert + EQUITY_SOURCE_STALE entry block fire on (tests that exercise that path)."""
    balance_summary = (
        []
        if live_equity is None
        else [{"tot_evlu_amt": str(int(live_equity)), "dnca_tot_amt": str(int(live_equity))}]
    )

    order_seq = {"n": 0}  # C3: order-cash 호출마다 유일 ODNO(아래 주석)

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
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output": {}})
            return httpx.Response(
                200, json=_price_body(price, vwap, vi_code=vi_code, acml_vol=acml_vol)
            )
        if "inquire-asking-price" in path:
            if price is None:
                return httpx.Response(200, json={"rt_cd": "0", "output1": {}})
            return httpx.Response(
                200,
                json={"rt_cd": "0",
                      "output1": {"bidp1": str(int(price - 50)), "askp1": str(int(price + 50))}},
            )
        if "order-cash" in path:
            if order_response is not None:
                return httpx.Response(200, json=order_response)
            # C3(2026-07-12): allocator 축소 진입으로 같은 틱 복수 주문이 가능 → ODNO 증분(첫 주문은
            # 기존 0000117057 그대로 — 단일 주문 테스트 하위호환). 정적 ODNO 재사용은 sidecar 가
            # 정당하게 거부(ODNO 재부착 방지 계약)하므로 픽스처가 실브로커처럼 유일 번호를 내야 한다.
            n = order_seq["n"]
            order_seq["n"] += 1
            return httpx.Response(200, json={
                "rt_cd": "0", "msg_cd": "APBK0013",
                "output": {"ODNO": f"{117057 + n:010d}",
                           "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"},
            })
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _rt(tmp_path, *, holdings_box=None, price=72600.0, indicators=None, order_response=None,
        vwap=None, live_equity: float | None = _EQUITY, risk_params=None,
        vi_code: str = "N", acml_vol: str = "1000000", conviction_params=None,
        interpretation_path=None, surface_snapshot_path=None):
    box = holdings_box if holdings_box is not None else {"rows": []}
    http = httpx.Client(
        transport=_router(holdings_box=box, price=price, order_response=order_response, vwap=vwap,
                          live_equity=live_equity, vi_code=vi_code, acml_vol=acml_vol)
    )
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    # C1b conviction intent 게이트와 직교화: 이 파일의 테스트는 시장가/지정가 제출 **역학**을 검증한다
    # (등급 정책 아님) — 기본 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등돼 제출 자체가
    # 사라진다. A 컷을 최소 가능 점수(-1)까지 내려 전 후보 A등급(게이트 무발동) 고정. 게이트 자체의 분기표/통합 검증 =
    # test_conviction_intent_gate.py. (env 키가 아니라 직접 주입 — 테스트는 runner 진입점의
    # load_conviction_params 를 우회해 build_order_runtime 을 직접 호출하므로.)
    rt = build_order_runtime(
        runtime, indicators=indicators or _StubIndicators(), risk_params=risk_params,
        conviction_params=conviction_params or ConvictionParams(grade_a_min=-1, grade_b_min=-2),
        interpretation_path=interpretation_path, surface_snapshot_path=surface_snapshot_path,
    )
    return runtime, rt, box


def test_order_runtime_threads_env_resolved_paths(tmp_path):
    """O-1(2026-07-19): main 이 env-resolved 로 만든 해석/표면스냅샷 경로가 build_order_runtime 파라미터
    → OrderRuntime 필드로 **그대로** 실리는지(스레딩 가드 — 파라미터 드롭/이름변경/자가유도 덮어쓰기 회귀
    시 red). main 자체가 리터럴 재해석으로 회귀하는 시나리오는 test_paths 의 심볼 is-가드 + PLAN §6-2
    O-1 잔여(supervised 관통 테스트)로 커버 — 여기서는 팩토리 스레딩 계약만 잠근다."""
    interp = tmp_path / "state" / "interpretation_brief.json"
    snap = tmp_path / "observe_override" / "surface_snapshot.json"
    _, rt, _ = _rt(tmp_path, interpretation_path=interp, surface_snapshot_path=snap)
    assert rt.interpretation_path == interp
    assert rt.surface_snapshot_path == snap


def _candidate(
    symbol: str = TARGET, *, trigger_level: float = 72000.0, loose_ladder: bool = False,
) -> CandidateItem:
    """SWING_BREAKOUT candidate: 돌파 트리거 레벨(``prior_high`` = S04 trigger_chain 2순위)이 라이브
    가격(72600) 아래면 watcher 가 IMMEDIATE 로 발화한다. rvol_confirm 이 유일한 activation 게이트.

    ``resistance`` 는 **비운다**: S04 의 ``stop_source`` 가 resistance 라 값이 있으면 사이저가 구조
    스톱으로 전환돼(stop_basis=structure) ATR-tier 축 테스트의 관측 대상이 가려진다. 트리거는
    체인 2순위(prior_high)로 잡아 스톱 기하를 ATR 로 고정한다."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(
            prior_high=trigger_level,
            support=(71800.0 if loose_ladder else 70000.0),
            prior_low=(71200.0 if loose_ladder else None),
        ),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _position(symbol=TARGET, qty=10, *, entry=72600.0, stop=71000.0) -> Position:
    return Position(
        run_id="paper-20260530T0600Z-ab12", symbol=symbol, entry_price=entry,
        initial_stop=stop, per_share_risk=entry - stop, qty_initial=qty, qty_open=qty,
        current_stop=stop, high_water_price=entry, state=PositionState.INITIAL_RISK,
    )


# --------------------------- structural-0 invariant (live feed) ---------------------------


def test_null_indicator_feed_submits_no_order(tmp_path):
    """The live default (NullIndicatorFeed -> rvol/atr 0): activation never activates, so
    would_trigger is False and nothing is submitted — the structural-0 guarantee."""
    runtime, rt, _ = _rt(tmp_path, indicators=NullIndicatorFeed())
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.entry_evals[TARGET].activated is False
    assert report.entry_evals[TARGET].would_trigger is False
    assert report.orders_submitted == 0
    assert TARGET not in report.submissions


# --------------------- SHADOW DEFAULT: paper trades by default, regime is NOT a gate ----------


class _StubRegimeFeed:
    def __init__(self, regime):
        self._r = regime

    def get_regime(self):
        return self._r


def test_live_default_builds_live_indicator_feed(tmp_path):
    """S4 E2: a LIVE (prod) order runtime with NO injected feed/factory auto-wires the LIVE
    KisIndicatorFeed (rvol/atr live -> activation can fire -> live entries have real data) AND the
    paired KOSPI regime LABEL feed. The structural-0 NullIndicatorFeed is the opt-out
    (--no-live-indicators)."""
    from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed
    http = httpx.Client(transport=_router(holdings_box={"rows": []}, price=72600.0))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(runtime)  # no indicators, no factory -> live prod default
    assert isinstance(rt.indicators, KisIndicatorFeed)
    assert rt.kospi_regime_feed is not None  # regime LABEL feed paired with the live indicators


def test_no_live_indicators_forces_null_feed(tmp_path):
    """opt-OUT: an explicit NullIndicatorFeed factory (what --no-live-indicators passes) wins over
    the paper default, restoring a structural-0 entry path for tests/debug."""
    http = httpx.Client(transport=_router(holdings_box={"rows": []}, price=72600.0))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(runtime, indicators_factory=lambda c: NullIndicatorFeed())
    assert isinstance(rt.indicators, NullIndicatorFeed)


def test_build_order_runtime_pairs_regime_with_indicators_factory(tmp_path):
    """An explicit live-indicators factory still auto-creates the paired KOSPI regime LABEL feed."""
    http = httpx.Client(transport=_router(holdings_box={"rows": []}, price=72600.0))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(runtime, indicators_factory=lambda c: _StubIndicators())
    assert rt.kospi_regime_feed is not None


def test_injected_indicators_leave_regime_none(tmp_path):
    """An explicitly INJECTED indicator instance (tests) is not a freshly-built live feed, so no
    regime LABEL feed is auto-created — no surprise KIS index calls in a stub test."""
    _runtime, rt, _ = _rt(tmp_path)  # indicators injected directly
    assert rt.kospi_regime_feed is None


def test_entry_fires_in_bear_regime(tmp_path):
    """Regime is NOT a gate (2026-06-15 섀도우 기본거래 전환): a valid candidate activates AND
    would_trigger even in a BEAR market — the down-market regime is recorded as a cohort label,
    never blocks the entry. This is the behaviour the user demanded: 하락장이라고 안 막는다."""
    from stockbot.markets.kr.market_context.kospi_regime import KospiRegime
    bear = KospiRegime(price=7000.0, ma20=8000.0, return_20d_pct=-12.0)  # below MA, negative return
    http = httpx.Client(transport=_router(holdings_box={"rows": []}, price=72600.0))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(
        runtime, indicators=_StubIndicators(), kospi_regime_feed=_StubRegimeFeed(bear),
        # C1b 게이트 직교화(_rt 와 동일 사유): 레짐 무게이트 검증용 — A등급 고정.
        conviction_params=ConvictionParams(grade_a_min=-1, grade_b_min=-2),
    )
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.entry_evals[TARGET].activated is True       # regime did not block activation
    assert report.entry_evals[TARGET].would_trigger is True   # entry fires in a down market


# --------------------------- entry submission (stub indicators) ---------------------------


def test_c1b_b_grade_immediate_demoted_no_market_buy(tmp_path):
    """C1b(owner 승인 2026-07-12) 통합 양성: **기본** ConvictionParams(a_min=3)에서 이 픽스처 후보는
    score<3(B등급) — 동일 입력이 A등급 강제 시 시장가 BUY 를 내는데(아래 test_stub_indicator_...),
    기본 등급에선 IMMEDIATE 가 QUEUE 로 강등돼 **시장가 제출 0**. eval row 에 강등 provenance 스탬프.
    지정가/사다리 경로(리테스트 leg)는 허용 — 금지는 시장가 추격뿐이므로 MARKET 부재만 단정한다."""
    from stockbot.entry.conviction import ConvictionParams as _CP

    runtime, rt, _ = _rt(tmp_path, conviction_params=_CP())  # 기본 등급 경계(a_min=3) = 실전 값
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    ev = report.entry_evals[TARGET]
    assert ev.conviction_grade in ("B", "C")          # 전제: 픽스처가 실제 비-A 등급
    assert ev.intent_demoted_by == "conviction"       # C1b 강등 provenance(측정 무결)
    assert ev.trigger_intent == "queue"               # IMMEDIATE → QUEUE(리테스트 대기)
    assert ev.would_trigger is False                  # QUEUE ∉ triggering
    # 시장가 주문은 구조적으로 0 — 강등 후 진입로는 리테스트 지정가(사다리 leg)뿐.
    assert all(
        rec.order_type is not OrderType.MARKET for rec in rt.observe.osm.all_orders()
    )
    sub = report.submissions.get(TARGET)
    if sub is not None and sub.submitted:
        assert sub.action == "ENTER_LIMIT_PULLBACK"   # 허용된 유일 제출 = resting LIMIT leg


def test_stub_indicator_submits_one_market_buy(tmp_path):
    """rvol 2.0 + atr 1000 + IMMEDIATE watcher + session open -> ENTER -> one market BUY, acked
    (OSM ACKNOWLEDGED, sidecar carries the ODNO + EntryDecision)."""
    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is True
    assert sub.action in ("ENTER_NOW", "ENTER_SMALL")
    assert sub.qty >= 1
    assert sub.broker_order_no == "0000117057"
    assert report.orders_submitted == 1

    # OSM order is ACKNOWLEDGED (registered -> submitted -> acked) and the sidecar holds the
    # ODNO map + the EntryDecision for deferred Position construction.
    osm_orders = rt.observe.osm.all_orders()
    assert len(osm_orders) == 1
    rec = osm_orders[0]
    assert rec.side is Side.BUY
    # MAJOR-7 regression guard: after _submit_market_buy→_submit_entry_buy, the IMMEDIATE path must
    # still emit a MARKET order with no limit_price (a flipped is_limit would silently rest a LIMIT).
    assert rec.order_type is OrderType.MARKET
    assert rec.limit_price is None
    assert rec.state is OrderState.ACKNOWLEDGED
    sidecar = rt.sidecar.get(rec.order_id)
    assert sidecar is not None
    assert sidecar.broker_order_no == "0000117057"
    assert sidecar.decision is not None and sidecar.decision.is_entering


def test_loose_watch_becomes_immediate_with_one_third_qty_and_one_r_cap(tmp_path):
    full_runtime, full_rt, _ = _rt(tmp_path / "full")
    order_tick(
        full_runtime, full_rt, {}, candidates=[_candidate(trigger_level=72000.0)],
        account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    loose_runtime, loose_rt, _ = _rt(tmp_path / "loose")
    loose_ledger = LoopLedger()
    loose = order_tick(
        loose_runtime, loose_rt, {},
        candidates=[_candidate(trigger_level=73000.0, loose_ladder=True)],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=loose_ledger,
    )

    full_decision = full_rt.sidecar.get(full_rt.observe.osm.all_orders()[0].order_id).decision
    loose_decision = loose_rt.sidecar.get(loose_rt.observe.osm.all_orders()[0].order_id).decision
    assert full_decision is not None and loose_decision is not None
    assert loose.entry_evals[TARGET].trigger_intent == "immediate"
    _loose_meta = loose.entry_evals[TARGET].entry_meta
    assert _loose_meta["loose_entry"] == {
        "loose": True,
        "tranche_fraction": 1.0 / 3.0,
        "reason": "loose_immediate",
        "original_trigger_intent": "watch",
        "original_limit_price": None,
    }
    # L1-3: 평가행에는 결정 시점 유동성 분모·계보만 실린다(사이징 결과는 저널·deny 원장 소관 —
    # 평가행에 섞으면 shadow 평가행과 파리티가 깨진다).
    # STR-6: 스톱 floor provenance(``stop_floor``)와 라이브 축 판정(``scenario_verdict``)이 키 집합에
    # 추가됐다 — 둘 다 결정 시점 관측 스탬프이고 두 루프가 **같은 계약**으로 각인한다(파리티 유지).
    assert set(_loose_meta) == {"loose_entry", "liquidity", "stop_floor", "scenario_verdict"}
    assert set(_loose_meta["liquidity"]) == {
        "avg_daily_turnover_krw", "adv_basis", "adv_official_days", "adv_proxy_days",
    }
    assert loose_decision.qty == int(full_decision.qty * (1.0 / 3.0))
    assert loose_decision.risk_amount_krw == loose_decision.per_share_risk * loose_decision.qty
    assert loose_decision.risk_amount_krw <= full_decision.risk_amount_krw
    trigger = next(iter(loose_ledger.ladder_triggers.values()))
    campaign_risk = (
        loose_decision.qty * loose_decision.per_share_risk
        + trigger.leg2_qty * (trigger.leg2_price - trigger.plan_stop)
        + (trigger.leg3_qty or 0) * ((trigger.leg3_price or trigger.plan_stop) - trigger.plan_stop)
    )
    assert loose_decision.plan_target_qty == loose_decision.qty + trigger.leg2_qty + (trigger.leg3_qty or 0)
    assert campaign_risk <= full_decision.risk_amount_krw


def test_loose_entry_order_observe_parity_and_risk_engine_traversal(tmp_path):
    runtime, rt, _ = _rt(tmp_path)
    calls = []
    real_risk_engine = rt.risk_engine

    class _RiskSpy:
        params = real_risk_engine.params

        def evaluate(self, ctx, portfolio, rr_ratio=None):
            calls.append((ctx, portfolio))
            return real_risk_engine.evaluate(ctx, portfolio, rr_ratio)

    rt = replace(rt, risk_engine=_RiskSpy())
    candidate = _candidate(trigger_level=73000.0, loose_ladder=True)
    snapshot = PriceSnapshot(
        symbol=TARGET, ts_iso=NOW, price=72600.0, volume=1_000_000.0,
        vwap=72600.0, bid=72550.0, ask=72650.0,
    )
    order_row, submission = _evaluate_and_submit_entry(
        runtime, rt, candidate, snapshot, True,
        open_symbols=frozenset(), ledger=LoopLedger(), skip_submit=False,
        account_equity=_EQUITY, kill_switch_active=False, daily_pnl_pct=0.0,
        data_quality_status="ok", trading_date="2026-05-29", now=_FRI_MIDDAY,
    )
    observe_row = _dry_run_entry(
        replace(rt.observe, indicators=rt.indicators),
        candidate, snapshot, True, now=_FRI_MIDDAY,
    )

    assert order_row.trigger_intent == observe_row.trigger_intent == "immediate"
    # shadow==live 평가행 파리티(유동성 구획 포함 — 두 경로가 같은 분모·같은 계보를 본다).
    assert order_row.entry_meta == observe_row.entry_meta
    assert order_row.entry_meta["liquidity"]["adv_basis"] == (
        observe_row.entry_meta["liquidity"]["adv_basis"]
    )
    assert len(calls) == 1
    assert submission is not None and submission.submitted is True
    assert calls[0][0].proposed_qty == submission.qty
    assert calls[0][0].committed_notional_krw is not None
    assert calls[0][0].committed_risk_krw is not None
    assert calls[0][0].committed_risk_krw >= (
        calls[0][0].proposed_price - calls[0][0].proposed_stop_loss
    ) * calls[0][0].proposed_qty


def test_loose_live_gross_gate_uses_whole_plan_not_only_first_leg(tmp_path):
    from stockbot.risk.risk_engine import RiskParams

    runtime, rt, _ = _rt(
        tmp_path,
        risk_params=RiskParams(max_gross_exposure_pct=10.0),
    )
    report = order_tick(
        runtime,
        rt,
        {},
        candidates=[_candidate(trigger_level=73000.0, loose_ladder=True)],
        account_equity=_EQUITY,
        now=_FRI_MIDDAY,
    )
    submission = report.submissions[TARGET]
    assert submission.submitted is False
    assert submission.action == "BLOCK"
    assert "projected gross exposure 19.4%" in submission.reason
    assert rt.observe.osm.all_orders() == ()


def _loose_pullback_candidate(symbol: str = TARGET) -> CandidateItem:
    """PULLBACK_LIMIT 로 라우팅되면서 loose 승격까지 성립하는 후보(사다리 구조 보유).

    support 72000 = 눌림 지정가 자리(`_pullback_candidate` 와 같은 기하), 그 **아래** prior_low/
    weekly_support 두 구조가 있어 ``build_structures_below`` 가 2·3차 rung 을 공급한다 →
    ``apply_loose_entry`` 가 IMMEDIATE 로 승격(original_trigger_intent="pullback_limit")."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=72000.0, resistance=80000.0, prior_low=71000.0, weekly_support=70500.0,
        ),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _loose_pullback_snapshot() -> PriceSnapshot:
    return PriceSnapshot(
        symbol=TARGET, ts_iso=NOW, price=72360.0, volume=1_000_000.0,
        vwap=72360.0, bid=72310.0, ask=72410.0,
    )


def test_loose_plan_none_restores_pullback_limit_instead_of_crashing(tmp_path, monkeypatch):
    """STR-11 복원 **호출부** 통합(safety-audit S0-1): loose 승격 후 사다리 조립이 실패하면
    (``build_loose_tranche_plan`` -> None) 사다리 블록을 건너뛰고 원 눌림 지정가로 복원 제출한다.

    구 결함: 복원 분기에 else 가 없어 바로 아래 ``_loose_plan.total_qty()`` 가 None 을 참조 ->
    AttributeError -> order_tick 이 죽어 그 뒤 보호 청산·합성 스톱이 전부 멈췄다. 조립 실패는
    일상 경로다(rung 개수 불일치·anti-martingale 1R 검증 등)."""
    import stockbot.app.runtime.order_loop as order_loop_mod

    runtime, rt, _ = _rt(tmp_path, price=72360.0)
    monkeypatch.setattr(order_loop_mod, "build_loose_tranche_plan", lambda **kw: None)
    ledger = LoopLedger()
    row, submission = _evaluate_and_submit_entry(
        runtime, rt, _loose_pullback_candidate(), _loose_pullback_snapshot(), True,
        open_symbols=frozenset(), ledger=ledger, skip_submit=False,
        account_equity=_EQUITY, kill_switch_active=False, daily_pnl_pct=0.0,
        data_quality_status="ok", trading_date="2026-05-29", now=_FRI_MIDDAY,
    )
    assert row.entry_meta["loose_entry"]["original_trigger_intent"] == "pullback_limit"
    assert row.entry_meta["loose_entry"]["restored_to_pullback_limit"] == "loose_plan_none"
    assert submission is not None and submission.submitted is True
    assert submission.action == "ENTER_LIMIT_PULLBACK"
    order = rt.observe.osm.get(submission.osm_order_id)
    assert order.order_type is OrderType.LIMIT
    assert order.limit_price == 72000.0            # 원 눌림 자리(support) 복원
    assert ledger.ladder_triggers == {}            # 사다리 arm 은 서지 않는다
    assert _lk.get(ledger.open_buys, TARGET).stop_loss < 72000.0   # 복원 지정가 아래 durable stop


def test_loose_plan_none_without_strategy_id_does_not_restore(tmp_path, monkeypatch):
    """전략 미등록은 복원해도 같은 지점에서 다시 막힌다 — 없는 자리를 만들지 않고 미제출
    (복원 조건에 ``_entry_strategy_id is not None`` 이 들어간 이유)."""
    import stockbot.app.runtime.order_loop as order_loop_mod

    runtime, rt, _ = _rt(tmp_path, price=72360.0)
    monkeypatch.setattr(order_loop_mod, "build_loose_tranche_plan", lambda **kw: None)
    monkeypatch.setattr(order_loop_mod, "resolve_strategy", lambda *a, **k: None)
    row, submission = _evaluate_and_submit_entry(
        runtime, rt, _loose_pullback_candidate(), _loose_pullback_snapshot(), True,
        open_symbols=frozenset(), ledger=LoopLedger(), skip_submit=False,
        account_equity=_EQUITY, kill_switch_active=False, daily_pnl_pct=0.0,
        data_quality_status="ok", trading_date="2026-05-29", now=_FRI_MIDDAY,
    )
    assert submission is not None and submission.submitted is False
    assert submission.reason == "loose_plan_none"   # 조립 실패 사유가 먼저(사실 표기)
    assert rt.observe.osm.all_orders() == ()
    assert row.entry_meta["loose_entry"].get("restored_to_pullback_limit") is None


def test_loose_entry_is_blocked_by_existing_risk_engine_and_persists_meta(tmp_path):
    runtime, rt, _ = _rt(tmp_path)
    candidate = _candidate(trigger_level=73000.0, loose_ladder=True)
    snapshot = PriceSnapshot(
        symbol=TARGET, ts_iso=NOW, price=72600.0, volume=1_000_000.0,
        vwap=72600.0, bid=72550.0, ask=72650.0,
    )
    row, submission = _evaluate_and_submit_entry(
        runtime, rt, candidate, snapshot, True,
        open_symbols=frozenset(), ledger=LoopLedger(), skip_submit=False,
        account_equity=_EQUITY, kill_switch_active=False, daily_pnl_pct=-10.0,
        data_quality_status="ok", trading_date="2026-05-29", now=_FRI_MIDDAY,
    )
    assert row.entry_meta["loose_entry"]["loose"] is True
    assert submission is not None and submission.submitted is False
    assert submission.action == "BLOCK"
    assert rt.observe.osm.all_orders() == ()
    deny = _read_order_deny(runtime)
    assert deny[0]["features"]["loose_entry"] == row.entry_meta["loose_entry"]


def _read_order_deny(runtime) -> list[dict]:
    """W5-L2: 파티션 log_dir 아래 order 루프 entry-deny 원장(일자 파티션)을 판독."""
    from pathlib import Path
    out: list[dict] = []
    for p in sorted(Path(runtime.partition.log_dir).glob("entry_deny-*.jsonl")):
        out.extend(read_jsonl(p))
    return out


def test_order_reject_records_deny_ledger(tmp_path):
    """W5-L2 (양 루프 동형): would_trigger 후보가 사이징 불가(tiny equity)로 REJECT → armed-but-denied
    원장에 source=order 레코드 1건(shadow 동형). 정상 진입 경로는 무기입(별도 submit 테스트가 확인)."""
    # tiny live equity → 1R 예산 < per-share-risk → qty 0 → not_sizable REJECT(사이저는 balance equity 소비).
    runtime, rt, _ = _rt(tmp_path, live_equity=100_000.0)
    assert rt.deny_ledger is not None  # build_order_runtime 이 파티션 홈으로 배선
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=100_000.0, now=_FRI_MIDDAY,
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert sub.action == "REJECT"  # would_trigger ∧ not sizable
    rows = _read_order_deny(runtime)
    assert len(rows) == 1
    r = rows[0]
    assert r["source"] == "order" and r["action"] == "REJECT"
    assert r["symbol"] == TARGET and r["would_trigger"] is True
    assert r["playbook"] == "SWING_BREAKOUT" and r["situation"] == "breakout_retest"


def test_order_successful_entry_records_no_deny(tmp_path):
    """정상 진입(would_trigger ∧ sizable) = deny 원장 미기입(REJECT/BLOCK 만 영속)."""
    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert report.submissions[TARGET].submitted is True
    assert _read_order_deny(runtime) == []


def test_live_entry_decision_stamps_atr_and_target(tmp_path):
    """alpha C2 (shadow-live 파리티): live 진입 결정이 진입 시점 daily ATR(feed get_atr) +
    candidate scenario_target 을 stamp 한다 → build_position 이 Position 으로 운반 → chandelier 트레일·
    target-앵커 TP1 이 live 에서도 실평가된다(종전엔 항상 None → fixed-R/r_multiple 폴백)."""
    runtime, rt, _ = _rt(tmp_path, indicators=_StubIndicators(rvol=2.0, atr=1_000.0))
    cand = replace(_candidate(), scenario_target=80_000.0)
    report = order_tick(
        runtime, rt, {}, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.submissions[TARGET].submitted is True
    rec = rt.observe.osm.all_orders()[0]
    decision = rt.sidecar.get(rec.order_id).decision
    assert decision is not None
    # atr = the feed's get_atr (1000), NOT _finite_or_zero'd; target = candidate persisted scenario_target.
    assert decision.atr_at_entry == 1_000.0
    assert decision.target_at_entry == 80_000.0


def test_live_entry_decision_absent_atr_target_are_none(tmp_path):
    """feed atr 부재(None)·candidate scenario_target 부재 → stamp None(byte-불변 폴백·날조 없음).
    _StubIndicators(atr=None) 은 activation/sizing 을 죽이므로, atr 은 sizer 폴백(rvol 만으로 activation)로
    진입시키기 위해 target 부재만 별도 검증한다."""
    runtime, rt, _ = _rt(tmp_path, indicators=_StubIndicators(rvol=2.0, atr=1_000.0))
    cand = _candidate()  # scenario_target 미설정(None)
    report = order_tick(
        runtime, rt, {}, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.submissions[TARGET].submitted is True
    rec = rt.observe.osm.all_orders()[0]
    decision = rt.sidecar.get(rec.order_id).decision
    assert decision.target_at_entry is None  # candidate carried no scenario_target -> honest None
    assert decision.atr_at_entry == 1_000.0  # atr present -> stamped


def test_vi_active_holds_entry_submission(tmp_path):
    """S0D X-3: the SAME would_trigger candidate (rvol 2.0 + IMMEDIATE) submits NOTHING while the
    live inquire-price reports VI active (vi_cls_code != 'N') — soft hold, not a reject. The eval
    row records would_trigger False + the hold reason (WATCH kept, setup preserved)."""
    runtime, rt, _ = _rt(tmp_path, vi_code="1")  # static VI active
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.orders_submitted == 0
    assert TARGET not in report.submissions
    ev = report.entry_evals[TARGET]
    assert ev.would_trigger is False
    assert ev.entry_confirm_hold == "hold_vi_active"


def test_low_turnover_holds_breakout_entry(tmp_path):
    """S0D X-1: a breakout that fires but has intraday turnover (price x acml_vol) below the floor
    (small-cap single-fill spike) is held this tick. Same would_trigger precursors, no submit."""
    # price 72600 x acml_vol 1000 = ~7,260만 < 50억 floor
    runtime, rt, _ = _rt(tmp_path, acml_vol="1000")
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.orders_submitted == 0
    ev = report.entry_evals[TARGET]
    assert ev.would_trigger is False
    assert ev.entry_confirm_hold == "hold_turnover_below_min"


def test_rvol_below_min_holds_breakout_entry(tmp_path):
    """S0D X-1: a breakout firing with rvol below BREAKOUT_RVOL_MIN(2.0) is held this tick. rvol 1.6
    is >= the tri-band cold-start CONFIRMED bar (1.5) so activation PASSES rvol_confirm and
    would_trigger's precursors align — the NEW absolute E3 floor is what holds it (not a duplicate)."""
    runtime, rt, _ = _rt(tmp_path, indicators=_StubIndicators(rvol=1.6, atr=1000.0))
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.orders_submitted == 0
    ev = report.entry_evals[TARGET]
    assert ev.would_trigger is False
    assert ev.entry_confirm_hold == "hold_rvol_below_min"


def test_trading_disarmed_pauses_entry_submission(tmp_path):
    """B-1-4: with trading_disarmed=True the SAME would_trigger candidate is still EVALUATED
    (entry_eval populated for observability) but submits NOTHING — the unattended-BUY defense. The
    exact contrast to test_stub_indicator_submits_one_market_buy (default trading_disarmed=False)."""
    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        now=_FRI_MIDDAY, trading_disarmed=True,
    )
    assert report.trading_disarmed is True
    assert report.orders_submitted == 0
    assert TARGET not in report.submissions          # skip_submit → no submission row
    assert TARGET in report.entry_evals              # still evaluated (observability preserved)
    assert not [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]  # no BUY order placed


def test_submit_rejection_marks_order_unknown(tmp_path):
    """A KIS rejection (rt_cd != 0) raises KisApiError. MAJOR-2: never assume flat — the OSM
    order is marked UNKNOWN (BLOCKING) and the symbol is frozen for new entries."""
    runtime, rt, _ = _rt(tmp_path, order_response=_REJECT)
    alerts: list[str] = []
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        alert=alerts.append, now=_FRI_MIDDAY,
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert sub.action == "submit_error"
    assert report.orders_submitted == 0

    rec = rt.observe.osm.all_orders()[0]
    assert rec.state is OrderState.UNKNOWN
    assert TARGET in rt.observe.osm.symbols_blocking_new_orders()
    assert any("UNKNOWN" in a for a in alerts)


def test_kisautherror_is_not_kisapierror_premise():
    """deep-review #5 premise (원칙 A): KisAuthError is NOT a KisApiError subclass, so the
    submit wrappers' `except KisApiError` did NOT catch it — it escaped to crash the loop. The
    fix widens those guards to `except (KisApiError, KisAuthError)`; this locks the premise so a
    future re-parenting of the exceptions makes the dependency explicit rather than silently inert."""
    assert not issubclass(KisAuthError, KisApiError)


def test_submit_buy_auth_error_marks_unknown_no_escape(tmp_path, monkeypatch):
    """deep-review #5 (BUY, end-to-end): a KisAuthError raised inside submit_buy — a token-expiry
    force-refresh that FAILED inside the submit transport, AFTER durable state was written — must
    NOT escape order_tick and crash the live loop. It is folded into the SAME graceful UNKNOWN +
    reconcile contract as a KisApiError (the AUTH PROBE at step A keeps its own fail-loud, which
    this test does not trip because the probe token succeeds)."""
    runtime, rt, _ = _rt(tmp_path)

    def _raise_auth(*_a, **_k):
        raise KisAuthError("token http 500 msg_cd=EGW00133")

    monkeypatch.setattr(rt.order_client, "submit_buy", _raise_auth)
    alerts: list[str] = []
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        alert=alerts.append, now=_FRI_MIDDAY,
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert sub.action == "submit_error"
    assert report.orders_submitted == 0

    rec = rt.observe.osm.all_orders()[0]
    assert rec.state is OrderState.UNKNOWN  # graceful — never assumed flat
    assert TARGET in rt.observe.osm.symbols_blocking_new_orders()
    assert any("UNKNOWN" in a for a in alerts)


def test_submit_sell_auth_error_marks_unknown_no_escape(tmp_path, monkeypatch):
    """deep-review #5 (SELL): a KisAuthError raised inside submit_sell (force-refresh failed,
    durable OSM/sidecar already written) must NOT escape — the protective exit is marked UNKNOWN
    (BLOCKING) and reconcile owns its fate, never crashing the loop nor assuming flat/held."""
    runtime, rt, _ = _rt(tmp_path)
    pos = _position()

    def _raise_auth(*_a, **_k):
        raise KisAuthError("token http 500 msg_cd=EGW00133")

    monkeypatch.setattr(rt.order_client, "submit_sell", _raise_auth)
    alerts: list[str] = []
    row = _submit_market_sell(
        runtime, rt, pos, pos.qty_open, sell_qty=pos.qty_open,
        reason="synthetic_stop", alert=alerts.append,
    )
    assert row.submitted is False
    assert row.action == "submit_error"

    rec = rt.observe.osm.all_orders()[0]
    assert rec.state is OrderState.UNKNOWN
    assert any("UNKNOWN" in a for a in alerts)


def test_already_managed_symbol_is_not_re_entered(tmp_path):
    """공존 B: 같은 (symbol, strategy) setup 이 이미 관리 중이면 재진입 skip — no double-entry.
    managed 는 **후보와 같은 setup(S04_swing_breakout)** 복합키로 시딩(managed 게이트가 setup 단위)."""
    runtime, rt, _ = _rt(tmp_path)
    same = replace(_position(), strategy_id="S04_swing_breakout")  # 후보 primary(SWING_BREAKOUT)와 동일 setup
    managed = {make_position_key(TARGET, "S04_swing_breakout"): same}
    report = order_tick(
        runtime, rt, managed, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.entry_evals[TARGET].would_trigger is True  # armed + triggered + gated
    assert TARGET not in report.submissions             # but skipped: same setup already managed
    assert report.orders_submitted == 0


def test_different_setup_same_symbol_coexists_after_first_fills(tmp_path):
    """공존 B 개방: managed 가 **다른 setup**(S08)으로 그 심볼을 관리 중이면, 후보(setup=S04)는
    공존 진입(같은 종목 서로 다른 전략 setup 별개 포지션). dedup 은 (symbol, strategy) 단위 — 직렬화는
    working_order 축이라 첫 setup 이 in-flight/보유(체결 완료)면 두 번째 setup 진입 가능(shadow ③-b 미러)."""
    runtime, rt, _ = _rt(tmp_path)
    # 다른 setup(S08)으로 그 심볼을 관리 중 — 복합키로 시딩(프로덕션 managed 형상·체결 완료·working 없음).
    other = replace(_position(), strategy_id="S08_event_continuation")
    managed = {make_position_key(TARGET, "S08_event_continuation"): other}
    report = order_tick(
        runtime, rt, managed, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.entry_evals[TARGET].would_trigger is True   # armed + triggered
    assert TARGET in report.submissions                        # 공존 진입(다른 setup)
    assert report.submissions[TARGET].submitted is True
    assert report.orders_submitted == 1
    # 관리 중이던 다른 setup 포지션은 무접촉(복합키 유지).
    assert managed[
        make_position_key(TARGET, "S08_event_continuation")
    ].strategy_id == "S08_event_continuation"


def test_zero_atr_is_not_sizable_no_submit(tmp_path):
    """No atr (NullIndicator parity) -> sizing not sizable -> decider REJECT -> no order, even
    though activation activates and the watcher fires."""
    runtime, rt, _ = _rt(tmp_path, indicators=_StubIndicators(rvol=2.0, atr=None))
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert sub.action == "REJECT"
    assert report.orders_submitted == 0


def test_zero_account_equity_is_not_sizable_no_submit(tmp_path):
    """account_equity 0 (the --account-equity 0 live default) -> sizing not sizable -> no order.
    An extra safety on top of the rvol/atr gate. live_equity=None (no balance summary) so the
    injected 0 is authoritative; equity_source_stale stays False (0 is not > 0) — the structural
    no-size path, NOT the equity-stale block (which targets a POSITIVE stale fallback)."""
    runtime, rt, _ = _rt(tmp_path, live_equity=None)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=0.0, now=_FRI_MIDDAY
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert report.orders_submitted == 0
    # 경계 고정(>0 vs >=0 mutant 사살): account_equity=0은 equity_stale=False(0 not > 0) → 이건 no-size
    # 경로지 EQUITY_SOURCE_STALE 차단이 아니다. mutant가 `> 0`을 `>= 0`으로 뒤집으면 stale 차단이 돼 reason에
    # 'stale'이 들어오므로 이 단언이 잡는다.
    assert "stale" not in (sub.reason or "").lower()


def test_non_immediate_trigger_does_not_submit(tmp_path):
    """트리거 레벨이 라이브 가격 위 -> watcher WATCH (not IMMEDIATE). would_trigger is False
    so the submission loop never calls the entry path."""
    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate(trigger_level=99000.0)],
        account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert report.entry_evals[TARGET].trigger_intent != "immediate"
    assert report.entry_evals[TARGET].would_trigger is False
    assert TARGET not in report.submissions


# --------------------------- deferred-fill -> Position ---------------------------


def test_fill_on_next_tick_builds_managed_position(tmp_path):
    """tick 1 submits (balance polled before the order, so no holding yet -> no position). After
    the (simulated) fill appears in the balance, tick 2's reconcile records the fill into the OSM
    and _build_position_on_fill turns the FILLED BUY into a managed Position."""
    box: dict[str, list] = {"rows": []}
    runtime, rt, box = _rt(tmp_path, holdings_box=box)
    managed: dict[str, Position] = {}
    cand = _candidate()

    r1 = order_tick(runtime, rt, managed, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY)
    qty = r1.submissions[TARGET].qty
    assert r1.submissions[TARGET].submitted is True
    assert not _lk.has(managed, TARGET)   # fill not yet visible in the balance

    # The market BUY fills: the holding appears at the next balance poll (full fill = order qty).
    box["rows"] = [_balance_row(TARGET, qty, avg=72600.0)]
    r2 = order_tick(runtime, rt, managed, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY)

    assert _lk.has(managed, TARGET)
    pos = _lk.get(managed, TARGET)
    assert pos.qty_open == qty
    assert pos.entry_price == 72600.0           # W1: R recomputed from the actual fill
    assert pos.current_stop < pos.entry_price   # W2: stop below the fill
    built = [fr for fr in r2.fill_rows if fr.symbol == TARGET and fr.built]
    assert len(built) == 1
    assert pos.journal_trade_id == built[0].osm_order_id
    # tick 2 must NOT re-enter the now-managed symbol.
    assert TARGET not in r2.submissions


def _pullback_candidate(symbol: str = TARGET, *, support: float = 72000.0) -> CandidateItem:
    """SWING_PULLBACK_BUY: the watcher fires PULLBACK_LIMIT(limit=support) when the live price sits
    in the pullback band (support <= price <= support*1.01). rvol_confirm is the only activation gate."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=support, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def test_pullback_limit_submits_resting_limit_buy(tmp_path):
    """L1/L2: a PULLBACK_LIMIT trigger submits a RESTING LIMIT buy at the pullback target (support),
    not a market order. price 72360 is within 1% above support 72000 -> PULLBACK_LIMIT(limit=72000)."""
    runtime, rt, _ = _rt(tmp_path, price=72360.0)
    ledger = LoopLedger()
    report = order_tick(runtime, rt, {}, candidates=[_pullback_candidate()],
                        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger)
    sub = report.submissions.get(TARGET)
    assert sub is not None and sub.submitted is True
    assert sub.action == "ENTER_LIMIT_PULLBACK"
    order = rt.observe.osm.get(sub.osm_order_id)
    assert order.order_type is OrderType.LIMIT
    assert order.limit_price == 72000.0              # resting at the pullback target (support)
    assert _lk.get(ledger.open_buys, TARGET).stop_loss < 72000.0   # durable stop below the limit fill (no naked)


def test_pullback_limit_non_tick_aligned_rounds_consistently(tmp_path):
    """Slice0(Codex MAJOR): raw support 72,055(tick 100, 격자 밖). 진입가를 sizing 前에 내림 정렬 →
    entry_px=72,000으로 OSM limit·stop·송신가가 모두 일치(raw로 sizing 후 wire만 내리면 stop이 raw와
    rounded 사이에 끼어 체결가 아래로 떨어지는 naked 윈도우). price 72,400은 [72,055, 72,055*1.01] 안."""
    runtime, rt, _ = _rt(tmp_path, price=72_400.0)
    ledger = LoopLedger()
    report = order_tick(runtime, rt, {}, candidates=[_pullback_candidate(support=72_055.0)],
                        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger)
    sub = report.submissions.get(TARGET)
    assert sub is not None and sub.submitted is True
    order = rt.observe.osm.get(sub.osm_order_id)
    assert order.limit_price == 72_000.0                  # 내림 정렬(raw 72,055 아님) = OSM·wire 단일
    assert _lk.get(ledger.open_buys, TARGET).stop_loss < 72_000.0  # stop이 정렬 진입가 아래 → 체결가 아래 → no naked


def test_pullback_limit_sizes_stop_on_limit_not_snapshot(tmp_path):
    """CRITICAL-1: the stop is sized on the LIMIT (72000), not the live price (72360). With a small
    atr the snapshot-based stop (72360 - k*atr) would sit ABOVE the 72000 fill (naked); sizing on the
    limit keeps it below. M4 이후 cap 없는 픽스처 후보의 tier="unknown" atr_mult=2.0, atr=100 ->
    stop distance 200: snapshot stop 72160 (>72000, naked) vs limit stop 71800 (<72000, safe), so
    `< 72000` FAILS under the old snapshot-sizing and PASSES under the fix (still discriminating)."""
    runtime, rt, _ = _rt(tmp_path, price=72360.0, indicators=_StubIndicators(rvol=2.0, atr=100.0))
    ledger = LoopLedger()
    order_tick(runtime, rt, {}, candidates=[_pullback_candidate(support=72000.0)],
               account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger)
    assert _lk.has(ledger.open_buys, TARGET)
    assert _lk.get(ledger.open_buys, TARGET).stop_loss < 72000.0   # below the limit fill -> no naked


def test_pullback_limit_submit_failure_marks_unknown_and_keeps_intent(tmp_path):
    """LIMIT submit-failure (MAJOR-2 + Fix-D): a KIS rejection on the resting LIMIT raises KisApiError
    -> the OSM LIMIT order is UNKNOWN (BLOCKING), and the durable OpenBuyIntent (recorded BEFORE the
    broker call) survives with its stop below the limit, so a crash/raise never loses the stop or
    under-counts dedup/gross commitments. Single-source _submit_entry_buy, so this mirrors the MARKET path."""
    runtime, rt, _ = _rt(tmp_path, price=72360.0, order_response=_REJECT)
    ledger = LoopLedger()
    alerts: list[str] = []
    report = order_tick(runtime, rt, {}, candidates=[_pullback_candidate()],
                        account_equity=_EQUITY, alert=alerts.append, now=_FRI_MIDDAY, ledger=ledger)
    assert report.submissions[TARGET].submitted is False
    assert report.submissions[TARGET].action == "submit_error"
    rec = rt.observe.osm.all_orders()[0]
    assert rec.order_type is OrderType.LIMIT and rec.limit_price == 72000.0
    assert rec.state is OrderState.UNKNOWN
    assert TARGET in rt.observe.osm.symbols_blocking_new_orders()
    assert _lk.get(ledger.open_buys, TARGET).stop_loss < 72000.0   # intent survived the raise (Fix-D)
    assert any("UNKNOWN" in a for a in alerts)


def test_pullback_limit_fill_builds_position_stop_below_fill(tmp_path):
    """L1/L2 end-to-end (deferred-fill): a resting LIMIT submitted, then a (simulated) fill at the
    72000 limit appears in the balance -> the order-type-agnostic build turns it into a managed
    Position whose synthetic stop sits BELOW the real fill (no naked) — the new path's safety-critical
    fill leg, which paper cannot otherwise exercise (balance-poll fill, not a true resting fill)."""
    box: dict[str, list] = {"rows": []}
    runtime, rt, box = _rt(tmp_path, price=72360.0, holdings_box=box)
    managed: dict[str, Position] = {}
    cand = _pullback_candidate()
    r1 = order_tick(runtime, rt, managed, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY)
    qty = r1.submissions[TARGET].qty
    assert r1.submissions[TARGET].action == "ENTER_LIMIT_PULLBACK"
    assert not _lk.has(managed, TARGET)                          # fill not yet visible

    box["rows"] = [_balance_row(TARGET, qty, avg=72000.0)]   # the LIMIT fills at the 72000 target
    order_tick(runtime, rt, managed, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY)
    assert _lk.has(managed, TARGET)
    pos = _lk.get(managed, TARGET)
    assert pos.qty_open == qty
    assert pos.current_stop < pos.entry_price             # stop below the real fill -> no naked


def test_partial_fill_builds_then_grows_position(tmp_path):
    """C3 S6b: a partial fill (holding < order qty) BUILDS a managed Position on its first filled
    share (synthetic stop armed); a later fill on the SAME order GROWS qty_open to the new cumulative
    fill and re-derives the VWAP entry. The order stays PARTIALLY_FILLED until fully filled."""
    box: dict[str, list] = {"rows": []}
    runtime, rt, box = _rt(tmp_path, holdings_box=box)
    ledger = LoopLedger()
    managed: dict[str, Position] = {}
    cand = _candidate()

    r1 = order_tick(
        runtime, rt, managed, candidates=[cand], account_equity=_EQUITY,
        now=_FRI_MIDDAY, ledger=ledger,
    )
    qty = r1.submissions[TARGET].qty
    assert qty >= 2  # need room for a strict partial

    # First partial: one share short of full -> PARTIALLY_FILLED -> BUILT.
    box["rows"] = [_balance_row(TARGET, qty - 1, avg=72600.0)]
    r2 = order_tick(
        runtime, rt, managed, candidates=[cand], account_equity=_EQUITY,
        now=_FRI_MIDDAY, ledger=ledger,
    )
    assert _lk.has(managed, TARGET)
    assert _lk.get(managed, TARGET).qty_open == qty - 1  # tracks the partial cum
    assert rt.observe.osm.all_orders()[0].state is OrderState.PARTIALLY_FILLED
    assert any(fr.built and not fr.grown for fr in r2.fill_rows)

    # Remainder fills -> FILLED -> GROW to the full qty.
    box["rows"] = [_balance_row(TARGET, qty, avg=72600.0)]
    r3 = order_tick(
        runtime, rt, managed, candidates=[cand], account_equity=_EQUITY,
        now=_FRI_MIDDAY, ledger=ledger,
    )
    assert _lk.get(managed, TARGET).qty_open == qty  # grown to full cumulative fill
    assert rt.observe.osm.all_orders()[0].state is OrderState.FILLED
    assert any(fr.grown and fr.qty == qty for fr in r3.fill_rows)


def test_synthesize_fill_carries_osm_price_and_qty(tmp_path):
    """The deferred-fill adapter carries the OSM avg_fill_price + cum_filled_qty into a PaperFill
    build_position can consume; paper-only cost fields are 0 (KIS bills out-of-band)."""
    runtime, rt, _ = _rt(tmp_path)
    rt.observe.osm.register(
        order_id="oid-1", run_id=runtime.run_id, symbol=TARGET, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=5,
    )
    rt.observe.osm.submit("oid-1")
    rt.observe.osm.acknowledge("oid-1")
    rt.observe.osm.record_fill("oid-1", fill_qty=5, fill_price=72600.0)
    rec = rt.observe.osm.get("oid-1")

    decision = _make_decision(runtime.run_id)
    fill = _synthesize_fill(rec, decision)
    assert fill.side is Side.BUY
    assert fill.qty == 5
    assert fill.fill_price == 72600.0
    assert fill.commission_krw == 0.0 and fill.tax_krw == 0.0 and fill.slippage_krw == 0.0


def test_fill_build_reject_surfaces_unmanaged(tmp_path):
    """build_position rejecting a fill (here: the market filled BELOW the stop, W2) must surface
    LOUDLY — alert + a not-built row — never silently adopt a position we cannot manage. The
    EntryDecision is valid (stop < entry); the actual fill landing under the stop is what W2
    catches. go-flat is S6."""
    runtime, rt, _ = _rt(tmp_path)
    decision = _make_decision(runtime.run_id, entry=72600.0, stop=71000.0)
    rt.observe.osm.register(
        order_id="oid-2", run_id=runtime.run_id, symbol=TARGET, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=3,
    )
    rt.observe.osm.submit("oid-2")
    rt.observe.osm.acknowledge("oid-2")
    rt.observe.osm.record_fill("oid-2", fill_qty=3, fill_price=70000.0)  # below stop -> W2
    rt.sidecar.register_intent(
        order_id="oid-2", symbol=TARGET, side=Side.BUY, qty_at_submit=0,
        created_at_utc="2026-05-29T05:00:00+00:00", decision=decision,
    )

    managed: dict[str, Position] = {}
    alerts: list[str] = []
    rows = _build_position_on_fill(rt, managed, LoopLedger(), alert=alerts.append)
    assert not _lk.has(managed, TARGET)
    assert len(rows) == 1 and rows[0].built is False
    assert rows[0].reject == "stop_at_or_above_fill"
    assert any("UNMANAGED" in a for a in alerts)


def test_duplicate_candidate_rows_submit_once(tmp_path):
    """MAJOR-3 (Risk Reviewer): two candidate rows for the SAME symbol in ONE tick must not
    double-submit. The working-order set is read once before the submission loop, so without an
    intra-tick dedup the second row would pass skip_submit and place a second BUY."""
    runtime, rt, _ = _rt(tmp_path)  # StubIndicators -> the ENTER submission path is reachable
    cand = _candidate(trigger_level=72000.0)
    report = order_tick(
        runtime, rt, {}, candidates=[cand, cand], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    assert report.orders_submitted == 1  # deduped, not 2
    buys = [o for o in rt.observe.osm.all_orders() if o.side is Side.BUY]
    assert len(buys) == 1


def _make_decision(run_id: str, *, entry: float = 72600.0, stop: float = 71000.0):
    """A minimal ENTER_NOW EntryDecision for the deferred-fill unit tests."""
    from stockbot.shared.contracts.entry_decision_schema import (
        SCHEMA_VERSION,
        EntryAction,
        EntryDecision,
    )

    return EntryDecision(
        schema_version=SCHEMA_VERSION, run_id=run_id,
        decided_at_utc="2026-05-29T05:00:00+00:00", trading_date="2026-05-29",
        symbol=TARGET, action=EntryAction.ENTER_NOW, reason="full_size",
        qty=5, entry_price=entry, stop_loss=stop, limit_price=None,
        per_share_risk=entry - stop, risk_amount_krw=(entry - stop) * 5,
        risk_score=10.0, rr_checked=False, hard_block=None,
    )


def test_gross_cap_blocks_second_same_tick_buy(tmp_path):
    """RG-M2 (Codex /codex-safety + deep-review): the gross exposure cap GROWS within a tick. The
    risk check sizes each proposal at the FULL sizing.qty (27 sh * 72_600 = 19.6% of 10M equity); the
    1st passes a 25% cap and commits (ENTER_SMALL halves it to ~9.4%, recorded as a durable open-buy
    intent with its commit_price). The 2nd candidate's projected gross = committed 9.4% + proposed
    19.6% = ~29% > 25% → hard-blocked BEFORE submit (so it never reaches the broker). Same growth
    mechanism as the committed_open commitments, applied to notional."""
    from stockbot.app.runtime.order_loop import LoopLedger
    from stockbot.risk.risk_engine import RiskParams

    http = httpx.Client(transport=_router(holdings_box={"rows": []}, price=72600.0))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    # gross cap is what binds here (no count cap).
    rt = build_order_runtime(
        runtime, indicators=_StubIndicators(),
        risk_params=RiskParams(max_gross_exposure_pct=25.0),
        # C1b 게이트 직교화(_rt 와 동일 사유): gross 캡 역학 검증용 — A등급 고정.
        conviction_params=ConvictionParams(grade_a_min=-1, grade_b_min=-2),
    )
    ledger = LoopLedger()
    report = order_tick(
        runtime, rt, {},
        candidates=[_candidate("000660"), _candidate("005930")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    # 1st submits (proposed 19.6% < 25%); 2nd gross-blocked (9.4%+19.6% > 25%) before the broker.
    assert report.orders_submitted == 1
    assert len(ledger.open_buys) == 1 and _lk.has(ledger.open_buys, "000660")
    assert _lk.get(ledger.open_buys, "000660").commit_price == 72600.0  # MARKET commit = entry price
    blocked = report.submissions["005930"]
    assert blocked.submitted is False
    assert "gross exposure" in (blocked.reason or "").lower()


# --------------------------- R3-s2 L3: resting open-buy intent risk in the heat cap ---------------------------


def _resting_intent(symbol="005930", *, qty=30, commit=72600.0, stop=52600.0, priced=True):
    """A submitted-but-not-yet-built (resting/in-flight) BUY intent with a deterministic planned
    risk (commit_price - stop_loss) * qty. ``priced=False`` = a legacy pre-RG-M2 intent with NO
    commit_price (planned risk uncomputable → 0 heat contribution)."""
    from stockbot.position.position_store import OpenBuyIntent

    return OpenBuyIntent(
        order_id=f"paper-20260530060000-ab12:{symbol}:entry:resting",
        symbol=symbol, qty=qty, stop_loss=stop,
        run_id="paper-20260530T0600Z-ab12", created_at_utc="2026-05-29T05:00:00+00:00",
        commit_price=(commit if priced else None),
    )


def _heat_rt(tmp_path, *, heat_pct=5.0):
    from stockbot.risk.risk_engine import RiskParams

    http = httpx.Client(transport=_router(holdings_box={"rows": []}, price=72600.0))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    # gross high so only the heat cap can bind on the resting-intent risk.
    rt = build_order_runtime(
        runtime, indicators=_StubIndicators(),
        risk_params=RiskParams(
            max_gross_exposure_pct=100.0, portfolio_heat_limit_pct=heat_pct
        ),
        # C1b 게이트 직교화(_rt 와 동일 사유): heat 캡 역학 검증용 — 전 후보 A등급 고정.
        conviction_params=ConvictionParams(grade_a_min=-1, grade_b_min=-2),
    )
    return runtime, rt


def test_resting_open_buy_risk_counts_toward_heat_cap(tmp_path):
    """R3-s2 L3 (+C3 층 갱신 2026-07-12): an in-flight/resting BUY intent's PLANNED risk is committed
    at SUBMIT (not fill) and consumes the portfolio risk budget. Intent 005930 risk = (72600-52600)*30
    = 600k = 6% of 10M equity, already over the 5% budget → a NEW entry (000660) is refused before the
    broker. C3 Allocator(배분층)가 heat 게이트(차단 backstop)보다 먼저 예산을 소진 판정하므로 사유 =
    allocator_budget_exhausted (같은 보호 불변식 — resting risk 가 신규 진입 예산을 선점한다)."""
    runtime, rt = _heat_rt(tmp_path, heat_pct=5.0)
    ledger = LoopLedger()
    ledger.open_buys["005930"] = _resting_intent("005930")
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate("000660")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert report.orders_submitted == 0
    blocked = report.submissions["000660"]
    assert blocked.submitted is False
    assert "allocator_budget" in (blocked.reason or "").lower()  # C3: 배분층이 선차단(예산 0)


def test_c3_deep_drawdown_downsizes_but_never_blocks_new_entries(tmp_path):
    """누적 DD 25% → **차단 아님**(STR-5 `STRATEGY.md` §8 대표님 "킬라인은 굳이?").

    DD 규칙은 "임계 도달 → 사이징 0.5x" **하나**이고 그 적용 지점은
    ``risk_sizer.final_size_multiplier`` 의 dd 축이다. RiskEngine 의 DD hard block 은 삭제됐고
    배분층 Bridgewater 버킷 이중 감쇠도 제거됐다 — 이 깊이에서도 진입은 성립하고 **크기만** 준다."""
    runtime, rt, _ = _rt(tmp_path)
    full_ledger = LoopLedger()
    full = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        now=_FRI_MIDDAY, ledger=full_ledger,
    )
    assert full.submissions[TARGET].submitted is True

    dd_runtime, dd_rt, _ = _rt(tmp_path / "dd")
    ledger = LoopLedger()
    ledger.peak_equity_krw = _EQUITY / 0.75  # (peak-eq)/peak = 정확히 25% drawdown
    report = order_tick(
        dd_runtime, dd_rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        now=_FRI_MIDDAY, ledger=ledger,
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is True                       # 진입은 계속 성립한다
    assert 0 < sub.qty < full.submissions[TARGET].qty  # 크기만 준다(dd 곱수)


def test_entry_not_heat_blocked_without_resting_intent(tmp_path):
    """Control: same 5% cap, no resting intent → only the entry's own small risk counts → it submits.
    Isolates that the block above comes from the resting-intent contribution, not the entry itself."""
    runtime, rt = _heat_rt(tmp_path, heat_pct=5.0)
    ledger = LoopLedger()  # empty open_buys
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate("000660")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert report.orders_submitted == 1


def test_legacy_intent_without_commit_price_contributes_zero_heat(tmp_path):
    """R3-s2 L3 하위호환: a legacy intent with NO commit_price cannot price its planned risk → 0
    contribution (날조 금지) → the entry is NOT heat-blocked despite the huge stop distance."""
    runtime, rt = _heat_rt(tmp_path, heat_pct=5.0)
    ledger = LoopLedger()
    ledger.open_buys["005930"] = _resting_intent("005930", priced=False)  # commit_price=None
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate("000660")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert report.orders_submitted == 1  # legacy intent added 0 heat → entry proceeds


def test_heat_contribution_cleared_when_intent_leaves_open_buys(tmp_path):
    """R3-s2 L3: the aggregate reads ledger.open_buys LIVE each tick, so once the intent fills/cancels
    (leaves open_buys) its risk is gone — the same entry that was blocked now submits."""
    runtime, rt = _heat_rt(tmp_path, heat_pct=5.0)
    ledger = LoopLedger()
    ledger.open_buys["005930"] = _resting_intent("005930")
    r1 = order_tick(
        runtime, rt, {}, candidates=[_candidate("000660")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert r1.orders_submitted == 0  # blocked while the resting intent is committed
    ledger.open_buys.pop("005930")   # intent filled/cancelled → pruned from the ledger
    r2 = order_tick(
        runtime, rt, {}, candidates=[_candidate("000660")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert r2.orders_submitted == 1  # risk gone → entry proceeds


def test_account_equity_stale_alerts_when_live_unavailable(tmp_path):
    # C8 (Codex /codex-safety REAL): live equity 소싱 실패(router에 output2.tot_evlu_amt 없음 →
    # get_balance_and_equity live_equity=None) + 양수 fallback(account_equity>0)을 조용히 사용 →
    # CRITICAL account_equity_stale alert로 표면화(양수 stale 침묵 금지, gate_inert[<=0]와 별개).
    runtime, rt, _ = _rt(tmp_path, indicators=NullIndicatorFeed(), live_equity=None)
    alerts: list[str] = []
    order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        now=_FRI_MIDDAY, alert=alerts.append,
    )
    assert any("EQUITY STALE" in a for a in alerts), alerts


def test_equity_stale_blocks_new_entry(tmp_path):
    # C8 점화 preflight (이 슬라이스): live equity 소싱 실패(live_equity=None) + 양수 fallback이면
    # 분모를 신뢰할 수 없으므로 would_trigger 후보라도 신규 진입을 PAUSE한다(EQUITY_SOURCE_STALE 하드블록).
    # _StubIndicators(would_trigger=True) + live_equity=None + 양수 account_equity = 정확히 그 조건.
    # alert(C8)도 같은 조건에 발화 → 가시성 + 리스크 제거가 단일 소스. 보유 포지션 관리는 불변(여기선
    # 보유 없음). live_equity가 정상이면(test_stub_indicator_submits_one_market_buy) 동일 후보가 진입.
    runtime, rt, _ = _rt(tmp_path, live_equity=None)  # stub indicators (would_trigger) by default
    alerts: list[str] = []
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        now=_FRI_MIDDAY, alert=alerts.append,
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert report.orders_submitted == 0
    assert "equity" in (sub.reason or "").lower() and "stale" in (sub.reason or "").lower()
    assert any("EQUITY STALE" in a for a in alerts), alerts  # block + alert from one condition


def test_expired_candidate_skipped_from_entry(tmp_path):
    # C1: 만료된 후보(expires_at 과거)는 진입 평가서 제외 — 부팅 시 로드된 후보가 만료된 스캔 근거로
    # 진입을 구동하던 갭(트레이더 감사 D1-#2) 차단. _FRI_MIDDAY(2026)보다 과거 expires_at.
    from dataclasses import replace

    runtime, rt, _ = _rt(tmp_path)
    expired = replace(_candidate(), expires_at="2020-01-01T00:00:00+00:00")
    report = order_tick(
        runtime, rt, {}, candidates=[expired], account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert expired.symbol not in report.entry_evals  # 만료 → 진입 평가 자체 skip
    assert report.orders_submitted == 0


def test_non_expired_candidate_still_evaluated(tmp_path):
    # C1 대조: 미래 만료 후보는 정상 평가(만료체크가 유효 후보를 죽이지 않음 — 고recall 보존).
    from dataclasses import replace

    runtime, rt, _ = _rt(tmp_path)
    fresh = replace(_candidate(), expires_at="2099-01-01T00:00:00+00:00")
    report = order_tick(
        runtime, rt, {}, candidates=[fresh], account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert fresh.symbol in report.entry_evals  # 미래 만료 → 평가 진행


def test_naive_expires_at_does_not_crash_order_tick(tmp_path):
    # CRITICAL (Codex safety audit): a naive expires_at (no tz offset) must NOT raise TypeError
    # inside order_tick. The expiry check runs AFTER the protective-SELL pass, so a raise here would
    # crash the loop every tick and freeze trailing stops. naive past -> treated as UTC-expired and
    # skipped, with no exception escaping order_tick.
    from dataclasses import replace

    runtime, rt, _ = _rt(tmp_path)
    naive_expired = replace(_candidate(), expires_at="2020-01-01T00:00:00")  # naive, far past
    report = order_tick(
        runtime, rt, {}, candidates=[naive_expired], account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert naive_expired.symbol not in report.entry_evals  # naive past → expired → skip (no crash)
    assert report.orders_submitted == 0


# --------------------------- M4: tier derived from market cap ---------------------------


def test_tier_derived_from_market_cap_reaches_sizer(tmp_path):
    """audit 2026-06-10 M4: a 2000억(micro) candidate must be sized as micro (2.5xATR stop),
    not the old hardcoded "large" (1.2xATR). atr=1000, price 72600 -> stop 72600-2500=70100.

    P0-4: micro 2.5xATR stop = 3.44% > DAY 3% 상한 → 이 tier-derivation 검증만 하려 손절폭 상한을
    넓게(0.49) 연 runtime 사용(손절폭 게이트 자체는 test_order_loop_entry 별도 케이스에서 검증)."""
    from stockbot.risk.risk_engine import RiskParams
    runtime, rt, _ = _rt(tmp_path, risk_params=RiskParams())
    ledger = LoopLedger()
    cand = _candidate()
    cand = replace(cand, market_cap_krw=200_000_000_000.0)  # 2000억 -> micro
    report = order_tick(
        runtime, rt, {}, candidates=[cand], account_equity=_EQUITY, now=_FRI_MIDDAY,
        ledger=ledger,
    )
    assert report.submissions[TARGET].submitted is True
    assert _lk.get(ledger.open_buys, TARGET).stop_loss == 72600.0 - 2.5 * 1000.0


def test_missing_market_cap_falls_back_to_unknown_tier(tmp_path):
    """No stamped cap -> tier "unknown" -> sizer atr_mult_fallback 2.0 (wider than the old
    "large" 1.2 = conservative direction), entry still possible."""
    runtime, rt, _ = _rt(tmp_path)
    ledger = LoopLedger()
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY,
        ledger=ledger,
    )
    assert report.submissions[TARGET].submitted is True
    assert _lk.get(ledger.open_buys, TARGET).stop_loss == 72600.0 - 2.0 * 1000.0


def test_tier_drives_activation_gate_not_just_sizer(tmp_path):
    """deep-review 2026-06-10 MAJOR(activation-tier-wiring-unpinned): mutation 실증 — order_loop의
    ActivationContext에서 tier=tier를 지워도(기본값 "large" 회귀) 전 스위트가 통과했었다. 이 테스트가
    그 배선을 고정한다: 같은 +24% VWAP 과확장이 micro(cap 22%)에선 차단, large(cap 30%)에선 통과."""
    # price 72600, vwap 58548 -> 과확장 = (72600-58548)/58548 = +24.0% (22 < 24 < 30)
    base = _candidate()
    overext = replace(base, activation_required=("rvol_confirm", "vwap_control"))

    micro = replace(overext, market_cap_krw=200_000_000_000.0)   # 2000억 -> micro, cap 22% -> FAIL
    runtime, rt, _ = _rt(tmp_path / "micro", price=72600.0, vwap=58548.0)
    rep = order_tick(runtime, rt, {}, candidates=[micro], account_equity=_EQUITY, now=_FRI_MIDDAY)
    ev = rep.entry_evals[TARGET]
    assert ev.activated is False
    assert "vwap_control" in ev.unmet
    assert TARGET not in rep.submissions          # 과확장 micro에 BUY 미제출

    large = replace(overext, market_cap_krw=50_000_000_000_000.0)  # 50조 -> large, cap 30% -> PASS
    runtime2, rt2, _ = _rt(tmp_path / "large", price=72600.0, vwap=58548.0)
    rep2 = order_tick(runtime2, rt2, {}, candidates=[large], account_equity=_EQUITY, now=_FRI_MIDDAY)
    assert rep2.entry_evals[TARGET].activated is True
    assert rep2.submissions[TARGET].submitted is True


def test_kill_switch_reaps_the_resting_buy_and_alerts_once(tmp_path):
    """STR-15(§8 "kill 발동 시 미체결 BUY 전량 취소"): 구 코드는 "운영자가 HTS 에서 직접 취소하라"는
    CRITICAL 만 냈다(무인 방어 공백). 이제 **봇이 취소를 요청**하고, 취소가 확인되기 전에는 그
    주문을 운명 미확정(UNKNOWN)으로 잡아 그 심볼의 신규 진입을 막는다. 알림은 에피소드당 1회."""
    runtime, rt, _ = _rt(tmp_path, price=72360.0)
    ledger = LoopLedger()
    # tick 1: kill OFF -> resting LIMIT BUY 제출(ACKNOWLEDGED, paper에선 balance 반영 전까지 잔존)
    rep1 = order_tick(runtime, rt, {}, candidates=[_pullback_candidate()],
                      account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger)
    assert rep1.submissions[TARGET].submitted is True
    alerts: list[str] = []
    # tick 2: kill ON + BUY가 아직 non-terminal -> 회수 요청 + CRITICAL alert 1회
    order_tick(runtime, rt, {}, candidates=[], kill_switch_active=True,
               account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger, alert=alerts.append)
    halt_alerts = [a for a in alerts if "STR-15 미체결 BUY 회수" in a]
    assert len(halt_alerts) == 1
    assert TARGET in halt_alerts[0]
    rec = rt.observe.osm.all_orders()[0]
    assert rec.is_terminal is False                  # 취소 ACK 는 종결이 아니다(reconcile 소관)
    assert TARGET in rt.observe.osm.symbols_blocking_new_orders() or (
        rec.state is OrderState.PENDING_CANCEL
    )
    # tick 3: 같은 episode -> dedup(재알림 없음)
    order_tick(runtime, rt, {}, candidates=[], kill_switch_active=True,
               account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger, alert=alerts.append)
    assert len([a for a in alerts if "STR-15 미체결 BUY 회수" in a]) == 1


# ------------------------------ R1: strategy_id=None entry reject (shadow mirror) ------------------------------


def test_registered_strategy_candidate_submits_and_carries_strategy_id(tmp_path):
    """R1 positive control: SWING_BREAKOUT → S04_swing_breakout (registered) → the gate does NOT fire; the
    entry submits and the decision carried a non-None strategy_id (그 외 경로 diff 0)."""
    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is True
    assert sub.reason != "no_registered_strategy"
    # the decision persisted in the sidecar carried the resolved strategy_id
    rec = rt.observe.osm.all_orders()[0]
    sidecar = rt.sidecar.get(rec.order_id)
    assert sidecar.decision.strategy_id == "S04_swing_breakout"


def test_entry_rejected_when_decision_has_no_strategy_id(tmp_path, monkeypatch):
    """R1: is_entering ∧ strategy_id=None → submitted=False·reason=no_registered_strategy (shadow
    `_open` 미러). RiskEngine/decider 무접촉 — 제출 직전 게이트 1블록. decider 를 strategy_id=None
    엔터링 결정으로 몽키패치해(등록 playbook 이 전부 registry 에 있어 실 candidate 로는 재현 불가) 게이트만 격리."""
    from stockbot.shared.contracts.entry_decision_schema import (
        SCHEMA_VERSION,
        EntryAction,
        EntryDecision,
    )

    runtime, rt, _ = _rt(tmp_path)

    def _decide_no_strategy(**kwargs):
        return EntryDecision(
            schema_version=SCHEMA_VERSION, run_id=runtime.run_id,
            decided_at_utc="2026-05-29T05:00:00+00:00", trading_date="2026-05-29",
            symbol=TARGET, action=EntryAction.ENTER_NOW, reason="full_size",
            qty=5, entry_price=72600.0, stop_loss=71000.0, limit_price=None,
            per_share_risk=1600.0, risk_amount_krw=8000.0,
            risk_score=10.0, rr_checked=False, hard_block=None,
            strategy_id=None,  # 정책 조회 키 부재
        )

    monkeypatch.setattr(rt.decider, "decide", _decide_no_strategy)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert sub.reason == "no_registered_strategy"
    assert sub.action == "ENTER_NOW"
    assert report.orders_submitted == 0
    # gate fired BEFORE any broker submit — no OSM order registered
    assert len(rt.observe.osm.all_orders()) == 0


def test_pullback_limit_entry_rejected_when_no_strategy_id(tmp_path, monkeypatch):
    """R1 검수 S3-2: 게이트는 action-불문 단일 제출 경로 앞 — ENTER_LIMIT_PULLBACK(+None)도
    resting LIMIT 제출 자체가 일어나지 않는다(회귀 가드)."""
    from stockbot.shared.contracts.entry_decision_schema import (
        SCHEMA_VERSION,
        EntryAction,
        EntryDecision,
    )

    runtime, rt, _ = _rt(tmp_path)

    def _decide_pullback_no_strategy(**kwargs):
        return EntryDecision(
            schema_version=SCHEMA_VERSION, run_id=runtime.run_id,
            decided_at_utc="2026-05-29T05:00:00+00:00", trading_date="2026-05-29",
            symbol=TARGET, action=EntryAction.ENTER_LIMIT_PULLBACK, reason="pullback_limit",
            qty=5, entry_price=72600.0, stop_loss=71000.0, limit_price=71800.0,
            per_share_risk=1600.0, risk_amount_krw=8000.0,
            risk_score=10.0, rr_checked=False, hard_block=None,
            strategy_id=None,
        )

    monkeypatch.setattr(rt.decider, "decide", _decide_pullback_no_strategy)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is False
    assert sub.reason == "no_registered_strategy"
    assert sub.action == "ENTER_LIMIT_PULLBACK"
    assert report.orders_submitted == 0
    # no resting LIMIT registered anywhere — OSM empty, no open-buy intent recorded
    assert len(rt.observe.osm.all_orders()) == 0


def test_same_tick_multi_candidate_cannot_stack_past_heat_cap(tmp_path):
    """통합검수 F-1(2026-07-06·S2): heat 분자가 틱-상수면 같은 틱의 후보 N개가 전원 "기존 committed
    + 자기 리스크"만 보고 통과해 cap 을 합산 초과한다. 수정 = 제출마다 open_buys 기반 재계산
    (committed_open·gross 재계산과 동형 grow). 캡은 첫 후보의 실계획 리스크에서
    파생(x1.5 — 1개는 들어가고 2개는 초과)해 픽스처 기하에 비의존."""
    # 1) 계측 런: 후보 1개를 느슨한 캡으로 통과시켜 실계획 리스크를 intent 에서 읽는다.
    runtime, rt = _heat_rt(tmp_path, heat_pct=50.0)
    probe_ledger = LoopLedger()
    order_tick(runtime, rt, {}, candidates=[_candidate("005930")],
               account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=probe_ledger)
    intent = _lk.get(probe_ledger.open_buys, "005930")
    per_risk = (intent.commit_price - intent.stop_loss) * intent.qty
    assert per_risk > 0

    # 2) 본 런(C3 층 갱신 2026-07-12): 캡 = 1.5x 단일 리스크. 보호 불변식은 동일 — 같은 틱의 후보들이
    # grow 된 분자를 보고 합산이 캡을 넘지 못한다. 단 집행층이 바뀌었다: C3 Allocator(배분)가 2번째
    # 후보를 차단이 아니라 **남은 예산(0.5x)으로 축소**해 들여보낸다(owner 비대칭 공격 — 차단보다 사이즈
    # 다운). heat 게이트는 hard backstop 으로 잔존. 틱-상수 회귀(F-1)였다면 2번째가 전액으로 들어와
    # 합산 1.5x 를 초과했을 것 — 축소 후 총합 <= 캡 단정이 그 회귀를 계속 잡는다.
    cap_pct = per_risk * 1.5 / _EQUITY * 100.0
    runtime2, rt2 = _heat_rt(tmp_path, heat_pct=cap_pct)
    ledger = LoopLedger()
    report = order_tick(
        runtime2, rt2, {}, candidates=[_candidate("005930"), _candidate("000660")],
        account_equity=_EQUITY, now=_FRI_MIDDAY, ledger=ledger,
    )
    assert report.orders_submitted == 2  # C3: 2번째 = 축소 진입(차단 아님)
    first = _lk.get(ledger.open_buys, "005930")
    second = _lk.get(ledger.open_buys, "000660")
    assert second.qty < first.qty  # 남은 0.5x 예산으로 축소됨
    total_risk = sum(
        max(0.0, i.commit_price - i.stop_loss) * i.qty for i in ledger.open_buys.values()
    )
    assert total_risk <= per_risk * 1.5 + 1e-6  # 합산이 캡을 넘지 않는다(스택 초과 회귀 가드)


def test_entry_tick_clock_wins_over_wall_clock(tmp_path, monkeypatch):
    """회귀 잠금(2026-07-18): entry 경로 X-5 점심 억제가 **주입 틱 now**로 판정돼야 한다.

    구 결함: `_evaluate_and_submit_entry` 가 `_confirm_now = utc_now()` 로 실벽시계를 읽어,
    실행 시각이 KST 점심 창(11:30~13:00)이면 주입 now 와 무관하게 breakout IMMEDIATE 가
    QUEUE 로 강등 — 테스트 40건이 실행 시각에 따라 통째로 뒤집혔고(관측), 라이브에선 run 루프의
    "틱당 벽시계 1회" 계약을 깨는 제2의 시계였다. 이 테스트는 실벽시계를 점심으로 고정해도
    주입 now(오후)가 이김을 잠근다 — 어느 실행 시각에서도 결정론.
    """
    from datetime import datetime as _dt

    from stockbot.app.runtime import order_loop as ol

    # 실벽시계 = KST 12:00(점심 창 정중앙·UTC 03:00) 로 고정
    lunch_utc = _dt(2026, 5, 29, 3, 0, tzinfo=UTC)
    monkeypatch.setattr(ol, "utc_now", lambda: lunch_utc)

    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY,
        now=_FRI_MIDDAY,  # KST 14:00 — 점심 아님 → 강등 없어야
    )
    assert report.entry_evals[TARGET].would_trigger is True, (
        "주입 now(KST 14:00)가 아니라 실벽시계(점심)로 X-5 가 판정됐다 — 제2의 시계 회귀"
    )


def test_entry_lunch_suppress_fires_on_injected_lunch_now(tmp_path):
    """대칭 검증: 주입 now 가 점심 창이면 breakout IMMEDIATE → QUEUE 강등이 실제로 발화한다
    (X-5 자체가 죽은 게 아니라 시계 소스만 정정됐음을 증명)."""
    from datetime import datetime as _dt

    lunch_kst = _dt(2026, 5, 29, 3, 0, tzinfo=UTC)  # = KST 12:00 금요일
    runtime, rt, _ = _rt(tmp_path)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=lunch_kst,
    )
    ev = report.entry_evals[TARGET]
    assert ev.would_trigger is False and ev.breakout_retest_queue is True, (
        "점심 창 주입 now 에서 X-5 강등이 발화해야 한다(QUEUE·리테스트 대기)"
    )
