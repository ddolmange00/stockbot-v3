"""Tests for the read-only live observe loop (trade/infra/runtime/observe_loop.py).

Drives observe_once / run_observe_loop against a MockTransport that serves the real
KIS paper endpoints (token / balance / price / orderbook). The balance fixture is the
live-confirmed 빙그레 (005180) 1-share holding. Invariants under test: the observe pass
submits NO orders, quarantines the manual external position, and dry-runs the real
activation + watcher path on live prices without ordering.
"""
from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

import httpx
import pytest

from stockbot.app.runtime import observe_loop
from stockbot.app.runtime.idle_policy import (
    DEFAULT_IDLE_TICK_SEC,
    IdlePhase,
    resolve_idle_plan,
)
from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import (
    ObservePassView,
    ScenarioQueueReloader,
    _dry_run_entry,
    build_observe_runtime,
    observe_once,
    run_observe_loop,
)
from stockbot.app.runtime.observe_scheduler import (
    ObserveScheduler,
    SchedulerParams,
    Tier,
)
from stockbot.entry.conviction import ConvictionParams
from stockbot.execution.position_ownership import OwnershipStatus
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError
from stockbot.shared.kis.order_records import BalanceParseError
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
_KST_TZ = KST  # 세션 인지 절전 테스트의 KST 기준(market_session SSOT — 리터럴 재선언 금지)
NOW = "2026-05-29T06:00:00+00:00"
ACCT = "12345678"
BINGGRAE = "005180"

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures" / "kis"

_PRICE = {
    "rt_cd": "0",
    "output": {
        "stck_prpr": "72600", "wghn_avrg_stck_prc": "72500",
        "stck_hgpr": "73000", "stck_lwpr": "72000", "acml_vol": "1000000",
    },
}
_BOOK = {"rt_cd": "0", "output1": {"bidp1": "72500", "askp1": "72600"}}



# C1b conviction intent 게이트 직교화: 이 파일은 관측/shadow **역학**을 검증한다(등급 정책 아님) —
# 기본 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. 모듈-로컬 래퍼로 전 호출부에
# A 컷=1(전 후보 A등급·게이트 무발동)을 주입한다(명시 conviction_params 는 존중). 게이트 검증 =
# test_conviction_intent_gate.py + test_order_loop_entry.py::test_c1b_b_grade_immediate_demoted_*.
_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)
_real_build_observe_runtime = build_observe_runtime


def build_observe_runtime(runtime, **kwargs):
    kwargs.setdefault("conviction_params", _C1B_GRADE_A)
    return _real_build_observe_runtime(runtime, **kwargs)

def _balance_fixture() -> dict:
    return json.loads((_FIXTURES / "inquire_balance_with_holding.json").read_text(encoding="utf-8"))


def _candidate(symbol: str = "000660", *, trigger_level: float = 72000.0) -> CandidateItem:
    """An SWING_BREAKOUT candidate. 돌파 트리거(``prior_high`` = S04 trigger_chain 2순위)가 라이브
    가격(72600) 아래면 watcher 가 IMMEDIATE, 위면 WATCH 로 남는다. rvol_confirm 이 유일한 activation
    게이트(라이브 producer 부재 → activation 은 미충족으로 남는다).

    ``resistance`` 는 비운다 — S04 의 ``stop_source`` 가 resistance 라 값이 있으면 사이저가 구조
    스톱으로 전환돼 스톱 기하가 트리거 위치에 따라 갈린다(ATR 고정)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(prior_high=trigger_level, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _settings(tmp_path, **overrides):
    base = {
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
    }
    base.update(overrides)
    return Settings({k: v for k, v in base.items() if v is not None}, "test")


def _router(*, balance=None, price=None, book=None, token_status=200):
    balance = balance if balance is not None else _balance_fixture()
    price = price if price is not None else _PRICE
    book = book if book is not None else _BOOK

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            if token_status != 200:
                return httpx.Response(token_status, json={"msg_cd": "EGW00133"})
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(200, json=balance)
        if "inquire-price" in path:
            return httpx.Response(200, json=price)
        if "inquire-asking-price" in path:
            return httpx.Response(200, json=book)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _runtime(tmp_path, transport, **overrides):
    http = httpx.Client(transport=transport)
    rt = build_live_runtime(
        _settings(tmp_path, **overrides), now_iso=NOW, nonce="ab12", http=http
    )
    return rt, http


# --------------------------- kospi regime (slice 3) ---------------------------


def test_observe_default_no_kospi_regime(tmp_path):
    """Default observe leaves the regime off (None) — tests/order-loop path unchanged."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
    assert obs.kospi_regime_feed is None


def test_observe_enable_kospi_regime_creates_feed(tmp_path):
    """observe's main() opts in (order-free -> safe) so the dry-run evaluates kospi_trend_ok."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt, enable_kospi_regime=True)
    assert obs.kospi_regime_feed is not None


# ------------------- live indicator feed 빌드 게이트 (env-agnostic) -------------------


def test_observe_live_indicators_built_in_prod(tmp_path):
    """2026-07-17 owner prod 조회전용 전환(KIS_ENV=prod·ENABLE_TRADING=false): 지표 피드는 quote
    클라이언트(rate 격리) 트래픽이라 main env 와 무관 — 구 `env == "paper"` 게이트(f986348 잔재)가
    prod 에서 피드를 NullIndicatorFeed 로 떨어뜨려 rvol·intraday_swing_low·W7-1b rescue 를 무력화하던
    결함의 회귀 핀."""
    from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed

    rt, http = _runtime(tmp_path, _router(), KIS_ENV="prod", KIS_BASE_URL=PROD_URL)
    with http:
        obs = build_observe_runtime(rt, enable_live_indicators=True)
    assert isinstance(obs.indicators, KisIndicatorFeed)


def test_observe_live_indicators_built_in_paper(tmp_path):
    """paper(shadow) 도 종전대로 라이브 피드 빌드(env-agnostic — paper 회귀 없음)."""
    from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed

    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt, enable_live_indicators=True)
    assert isinstance(obs.indicators, KisIndicatorFeed)


def test_observe_indicators_null_without_optin(tmp_path):
    """enable_live_indicators=False(기본) = NullIndicatorFeed(pre-S4 byte-identical) — opt-in 유지."""
    from stockbot.market_data.feed.replay_feed import NullIndicatorFeed

    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
    assert isinstance(obs.indicators, NullIndicatorFeed)


# --------------------------- 안 B board별 레짐 라우팅 ---------------------------


def test_observe_kosdaq_feed_absent_without_iscd(tmp_path):
    """KOSDAQ 지수코드 미주입 → KOSDAQ feed 미구성(None) → board 라우팅 KOSPI 폴백(byte-identical)."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt, enable_kospi_regime=True)
    assert obs.kosdaq_regime_feed is None


def test_observe_kosdaq_feed_built_when_iscd_given(tmp_path):
    """KOSDAQ 지수코드 주입 + kospi regime 활성 → KOSDAQ feed 구성(kospi feed 옆 병렬)."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(
            rt, enable_kospi_regime=True, kosdaq_index_iscd="1001",
        )
    assert obs.kosdaq_regime_feed is not None
    assert obs.kospi_regime_feed is not None  # kospi 는 그대로 병존


def test_observe_kosdaq_feed_not_built_without_kospi_regime(tmp_path):
    """kospi regime 미활성이면 iscd 가 있어도 KOSDAQ feed 미구성(kospi 와 동형 게이트)."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt, kosdaq_index_iscd="1001")  # enable_kospi_regime 기본 False
    assert obs.kosdaq_regime_feed is None


def _dry_run_regime(tmp_path, *, board, kospi_state, kosdaq_state):
    """한 KOSDAQ/KOSPI 후보를 _dry_run_entry 로 평가해 board-routed 레짐 결과를 반환."""
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
    # 돌파 후보·현재가 아래 트리거 레벨 → watcher IMMEDIATE. board 만 바꿔 라우팅 검증.
    cand = replace(_candidate(trigger_level=72000.0), board=board)
    snap = PriceSnapshot(symbol=cand.symbol, ts_iso=NOW, price=72600.0)
    return _dry_run_entry(
        obs, cand, snap, True,
        kospi_regime_state=kospi_state, kosdaq_regime_state=kosdaq_state,
        now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC),
    )


def test_dry_run_kosdaq_bear_breakout_applies_kosdaq_regime(tmp_path):
    # board=KOSDAQ + kosdaq bear + ORB(BREAKOUT) → regime_mult 0.6(그 종목 자기 보드 레짐 적용).
    # kospi_state 는 None(폴백이었다면 1.0 이 되어야 함 = 라우팅이 실제로 kosdaq 를 골랐음을 증명).
    row = _dry_run_regime(tmp_path, board="KOSDAQ", kospi_state=None, kosdaq_state="bear")
    assert row.context_mults["regime_mult"] == 0.6
    assert row.regime_state_used == "bear"  # 측정 스탬프 = kosdaq


def test_dry_run_kospi_board_uses_kospi_regime_bytewise(tmp_path):
    # board=KOSPI → kospi_state 사용(kosdaq bear 무시) — 현 거동 byte-identical.
    row = _dry_run_regime(tmp_path, board="KOSPI", kospi_state=None, kosdaq_state="bear")
    assert row.context_mults["regime_mult"] == 1.0  # kospi None → 중립(폴백 아님·자기 축)
    assert row.regime_state_used is None


def test_dry_run_none_board_falls_back_to_kospi_bytewise(tmp_path):
    # board=None(구파일/미상) → kospi_state 폴백(byte-identical). kospi bear → 0.6, kosdaq 무시.
    row = _dry_run_regime(tmp_path, board=None, kospi_state="bear", kosdaq_state="bull")
    assert row.context_mults["regime_mult"] == 0.6
    assert row.regime_state_used == "bear"


def test_dry_run_kosdaq_board_missing_kosdaq_falls_back_to_kospi(tmp_path):
    # board=KOSDAQ 이지만 kosdaq feed 값 부재(None) → KOSPI 폴백(byte-identical) — kospi bear → 0.6.
    row = _dry_run_regime(tmp_path, board="KOSDAQ", kospi_state="bear", kosdaq_state=None)
    assert row.context_mults["regime_mult"] == 0.6
    assert row.regime_state_used == "bear"


def test_shadow_conviction_demote_logs_live_parity_event_and_extra(tmp_path, caplog):
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = _real_build_observe_runtime(rt, conviction_params=ConvictionParams())
    candidate = _candidate(trigger_level=72000.0)
    snapshot = PriceSnapshot(symbol=candidate.symbol, ts_iso=NOW, price=72600.0)
    with caplog.at_level("INFO", logger="stockbot.app.runtime.observe_loop"):
        row = _dry_run_entry(
            obs, candidate, snapshot, True,
            now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC),
        )

    assert row.intent_demoted_by == "conviction"
    record = next(r for r in caplog.records if r.msg == "c1b_conviction_intent_demote")
    assert record.symbol == candidate.symbol
    assert record.grade == row.conviction_grade
    assert record.score == row.conviction_score
    assert record.demoted_to == row.trigger_intent
    assert record.queue_limit == row.limit_price


# --------------------------- observe_once ---------------------------


def test_observe_pass_reads_holding_and_quarantines_external(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])

    assert report.auth_ok is True
    assert report.orders_submitted == 0
    # the live-confirmed 빙그레 holding parsed
    assert [h.symbol for h in report.holdings] == [BINGGRAE]
    assert report.holdings[0].qty == 1
    assert report.holdings[0].avg_price == pytest.approx(72600.0)
    # no bot orders -> 빙그레 is EXTERNAL and quarantined
    assert report.ownership.external_symbols == frozenset({BINGGRAE})
    classes = {c.symbol: c.status for c in report.ownership.classifications}
    assert classes[BINGGRAE] is OwnershipStatus.EXTERNAL


def test_observe_no_local_orders_reconciles_clean(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    # empty OSM -> no per-order views -> reconciler sweep is benign/empty
    assert report.reconcile_findings == ()
    assert report.blocked_symbols == frozenset()


def test_observe_snapshots_held_and_candidate(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    # both the held symbol and the candidate get a live snapshot
    assert set(report.snapshots) == {BINGGRAE, "000660"}
    snap = report.snapshots[BINGGRAE]
    assert snap is not None and snap.price == pytest.approx(72600.0)
    assert snap.bid == pytest.approx(72500.0) and snap.ask == pytest.approx(72600.0)


def test_scenario_watch_symbols_polled_even_when_not_candidates(tmp_path):
    """감시 실효 회귀 락(2026-07-20 실사고): 시나리오 큐 감시 심볼은 오늘 후보 파일에 없어도
    **항상 폴링**돼야 한다. watch 집합이 held+shadow+후보+sweep 뿐이라 스윙 시나리오(수일 생존)가
    다음날 후보에서 빠지면 시세 0 → 트리거 평가 0 → 승격 불가인데 화면은 "감시 중"으로 표시됐다
    (큐 10건 중 4건 실증 — 현재가 공백·수십 분 stale)."""

    class _FakeLedger:
        def watching_symbols(self):
            return ["069500"]  # 오늘 후보(000660)에 없는 감시 심볼

        # observe_once 가 optional 로 만지는 표면 — no-op 로 충분(감시 폴링만 검증)
        def state_for(self, symbol, playbook):
            return None

        def advance(self, *a, **k):
            return None

        def fire_entry(self, *a, **k):
            return None

        def handoff_managed(self, *a, **k):
            return None

        def reconcile_pending(self, *a, **k):
            return None

    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()], entry_ledger=_FakeLedger())
    assert "069500" in report.snapshots, "큐 감시 심볼이 폴링에서 제외됨(감시 중 표시가 거짓)"


def test_observe_once_reconciles_pending_every_pass(tmp_path):
    """⚠️ SH-8.18 잔여(2026-07-22 · owner "shadow 인데 왜 미체결이 평생 남냐"): shadow 는 브로커
    체결 통보가 없어, 백킹 shadow 가 사라진 SUBMITTED 마커는 영구 좀비다(261520). 구 코드는 이 정리를
    **부팅 시 1회**만 했다 — observe_once 가 **매 패스** reconcile_pending 을 부르는지 못박는다(배선
    회귀). 프리미티브 안전(백킹 있으면 handoff·submitted 보호·백킹 없으면 void)은 test_scenario_queue_
    cutover 의 3개 계약 테스트가 커버 — 여기서는 '매 패스 호출된다'만."""
    calls = {"reconcile": 0}

    class _SpyLedger:
        def watching_symbols(self):
            return []

        def state_for(self, symbol, playbook):
            return None

        def advance(self, *a, **k):
            return None

        def fire_entry(self, *a, **k):
            return None

        def handoff_managed(self, *a, **k):
            return None

        def reconcile_pending(self, real_symbols, *, submitted_symbols=frozenset(), now, alert=None):
            calls["reconcile"] += 1
            # per-pass 는 조용히 정리 — alert 폭탄 방지(부팅과 달리 alert=None 이어야 한다).
            assert alert is None, "per-pass reconcile 이 alert 를 켜면 매 패스 알림 폭탄"
            return (0, 0)

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    # per-pass reconcile 배선은 `if shadow_book is not None:` 블록 안(shadow 모드 전용)이라, 실 shadow_book
    # 을 주입해야 그 경로를 탄다. 빈 book(open/pending/plan 전부 비움) — 좀비 정리가 실제로 도는 조건.
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(tmp_path, run_id="test")
        spy = _SpyLedger()
        observe_once(rt, obs, candidates=[_candidate()], entry_ledger=spy, shadow_book=book)
        observe_once(rt, obs, candidates=[_candidate()], entry_ledger=spy, shadow_book=book)
    assert calls["reconcile"] == 2, "observe_once 가 매 패스 reconcile_pending 을 부르지 않음(좀비 잔류)"


def test_observe_gate_allows_clean_candidate(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    decision = report.gate_decisions["000660"]
    assert decision.allowed is True
    assert decision.reasons == ()


def test_observe_gate_blocks_external_candidate(tmp_path):
    # a candidate that is ALSO the manual holding must be blocked (quarantine)
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate(BINGGRAE)])
    decision = report.gate_decisions[BINGGRAE]
    assert decision.allowed is False
    assert "external_position" in decision.reasons


def test_observe_gate_blocks_on_kill_switch(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[_candidate()], kill_switch_active=True
        )
    decision = report.gate_decisions["000660"]
    assert decision.allowed is False
    assert "kill_switch_active" in decision.reasons
    # 2.6-⑥: report 가 권위 kill 값을 운반(대시보드가 직접 읽음·gate reasons 역산 폐기).
    assert report.kill_switch_active is True


def test_observe_gate_blocks_on_protective_blocked(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[_candidate()], protective_blocked=["000660"]
        )
    decision = report.gate_decisions["000660"]
    assert decision.allowed is False
    assert "symbol_blocked" in decision.reasons
    assert "000660" in report.blocked_symbols


# --------------------------- entry dry-run ---------------------------


def test_entry_dry_run_evaluates_activation_and_watcher(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        # 트리거 레벨이 라이브 가격 아래 -> the watcher fires IMMEDIATE on real data
        report = observe_once(rt, obs, candidates=[_candidate(trigger_level=72000.0)],
                              now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC))  # 결정론(점심 창 실시각 무관)
    row = report.entry_evals["000660"]
    assert row.trigger_intent == "immediate"            # watcher fired on live price
    assert row.activated is False                       # no live rvol producer -> not activated
    assert "rvol_confirm" in row.unmet                  # the honest blocker surfaces
    assert row.gate_allowed is True
    assert row.would_trigger is False                   # precursors NOT all aligned (activation)


class _StubIndicators:
    """Live rvol/atr stub so observe's activation can PASS (default NullIndicatorFeed → rvol None →
    never activated). rvol 3.0 ≥ tri-band cold-start CONFIRMED bar → rvol_confirm PASS."""

    def __init__(self, rvol: float | None = 3.0, atr: float | None = 1000.0) -> None:
        self._rvol, self._atr = rvol, atr

    def get_rvol(self, symbol, today_volume=None):
        return self._rvol

    def get_atr(self, symbol):
        return self._atr

    def get_rsi(self, symbol):
        return None


def test_entry_dry_run_vi_active_holds(tmp_path):
    """S0D X-3 (shadow parity): with a live rvol producer (activation passes) and IMMEDIATE, a VI-
    active snapshot holds the dry-run would_trigger (same evaluate_entry_confirm the order loop
    uses). entry_confirm_hold surfaces the reason."""
    price_vi = json.loads(json.dumps(_PRICE))
    price_vi["output"]["vi_cls_code"] = "1"  # static VI active
    price_vi["output"]["ovtm_vi_cls_code"] = "N"
    rt, http = _runtime(tmp_path, _router(price=price_vi))
    with http:
        obs = build_observe_runtime(rt, indicators=_StubIndicators())
        report = observe_once(rt, obs, candidates=[_candidate(trigger_level=72000.0)],
                              now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC))  # 결정론(점심 창 실시각 무관)
    row = report.entry_evals["000660"]
    assert row.activated is True                         # rvol producer → rvol_confirm PASS
    assert row.trigger_intent == "immediate"
    assert row.would_trigger is False                    # VI holds this tick (soft)
    assert row.entry_confirm_hold == "hold_vi_active"


def test_entry_dry_run_confirm_pass_when_all_met(tmp_path):
    """S0D X-A: rvol ≥ 2.0 + turnover ok + no VI → would_trigger True (confirm PASS, no hold)."""
    rt, http = _runtime(tmp_path, _router())  # _PRICE: vi absent (None→fail-open), acml_vol big
    with http:
        obs = build_observe_runtime(rt, indicators=_StubIndicators(rvol=3.0))
        report = observe_once(rt, obs, candidates=[_candidate(trigger_level=72000.0)],
                              now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC))  # 결정론(점심 창 실시각 무관)
    row = report.entry_evals["000660"]
    assert row.activated is True
    assert row.would_trigger is True
    assert row.entry_confirm_hold is None


def test_entry_dry_run_watch_when_price_below_trigger(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        # 72600은 76000 트리거의 3% 근접밴드 밖 -> 기존 WATCH 유지.
        report = observe_once(rt, obs, candidates=[_candidate(trigger_level=76000.0)],
                              now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC))  # 결정론(점심 창 실시각 무관)
    row = report.entry_evals["000660"]
    assert row.trigger_intent == "watch"
    assert row.entry_meta["loose_entry"]["reason"] == "outside_proximity_band"


def test_entry_dry_run_skipped_when_no_snapshot(tmp_path):
    # price endpoint returns an empty output -> feed yields no snapshot -> dry-run skipped
    rt, http = _runtime(tmp_path, _router(price={"rt_cd": "0", "output": {}}))
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    assert report.snapshots["000660"] is None
    assert "000660" not in report.entry_evals


def test_entry_dry_run_in_redacted_summary(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    red = report.redacted()
    assert "entry_evals" in red
    assert "000660" in red["entry_evals"]


# --------------------------- slice 2: 호가(spread_ok) 배선 ---------------------------
# spread_ok is the UNIVERSAL baseline activation condition (always required on real candidates,
# merged in by candidate_ranker via merge_activation_conditions). Before slice 2 the observe loop
# polled with_depth=False → snapshot.bid/ask None → spread_bps omitted → spread_ok permanently NA →
# would_trigger 영구 False → 섀도우 진입 0. These tests pin that with depth ON the live book drives the
# gate (the order_loop already polls full depth — this is parity), and that depth OFF blocks (the
# diagnosis), so the regression can never silently return.

def _spread_gated_candidate(symbol: str = "000660", *, trigger_level: float = 72000.0) -> CandidateItem:
    """A candidate carrying spread_ok in activation_required, exactly as candidate_ranker merges it
    (universal baseline). 트리거 레벨이 라이브 가격(72600) 아래 → watcher IMMEDIATE."""
    return replace(
        _candidate(symbol, trigger_level=trigger_level),
        activation_required=("spread_ok", "rvol_confirm"),
    )


def test_spread_ok_evaluates_pass_from_live_book_with_depth(tmp_path):
    # Default book (bid 72500 / ask 72600) → ~13.8 bps spread < every tier reject bar → PASS.
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)  # default with_depth=True (the production main() now matches)
        report = observe_once(rt, obs, candidates=[_spread_gated_candidate()])
    snap = report.snapshots["000660"]
    assert snap is not None and snap.bid == 72500.0 and snap.ask == 72600.0  # depth was fetched
    row = report.entry_evals["000660"]
    assert "spread_ok" not in row.unmet  # the live book drove the gate to PASS (not a blank NA)


def test_spread_ok_fails_on_wide_book_with_depth(tmp_path):
    # Wide book (bid 72000 / ask 72600) → ~83 bps spread > the loosest tier reject (50) → FAIL.
    # Asserts the SPREAD-specific outcome only: spread_ok joins unmet. (would_trigger is intentionally
    # NOT asserted here — it is overdetermined by rvol_confirm NA in this fixture, so it would carry no
    # spread signal; the spread_ok membership IS the precise signal.)
    wide = {"rt_cd": "0", "output1": {"bidp1": "72000", "askp1": "72600"}}
    rt, http = _runtime(tmp_path, _router(book=wide))
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_spread_gated_candidate()])
    row = report.entry_evals["000660"]
    assert "spread_ok" in row.unmet           # toxic spread blocks (the gate is doing its job)


def test_spread_ok_na_blocks_when_depth_off(tmp_path):
    # Regression guard for the 진입 0 diagnosis: with_depth=False → no orderbook call → bid/ask None →
    # spread_bps omitted → spread_ok NA → blocks. This is the state the production loop was stuck in.
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt, with_depth=False)
        report = observe_once(rt, obs, candidates=[_spread_gated_candidate()])
    snap = report.snapshots["000660"]
    assert snap is not None and snap.bid is None and snap.ask is None  # no depth fetched
    row = report.entry_evals["000660"]
    assert "spread_ok" in row.unmet           # NA (honest blank) hard-blocks the universal gate


# ----- slice 2: main() call-site wiring (the production daemon, not the build_* default) -----
# All of slice 2's behavioral change lives in main(): the with_depth=True flip and the
# OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK env chain. The build_observe_runtime DEFAULT is already True,
# so the spread tests above would stay green even if someone reverted main()'s arg back to False
# (the exact 진입 0 regression). These tests pin the ACTUAL call site by capturing what main() passes.

def _write_observe_env(tmp_path, **extra) -> Path:
    lines = [
        "KIS_ENV=paper", f"KIS_BASE_URL={PAPER_URL}",
        f"KIS_APP_KEY={'k' * 36}", f"KIS_APP_SECRET={'s' * 180}",
        f"KIS_ACCOUNT_NO={ACCT}", "KIS_ACCOUNT_PD=01", "ENABLE_TRADING=false",
        f"DATA_STATE_DIR={tmp_path / 'state'}", f"DATA_LEDGER_DIR={tmp_path / 'logs'}",
    ]
    lines += [f"{k}={v}" for k, v in extra.items()]
    p = tmp_path / "trader.observe.env"
    p.write_text("\n".join(lines) + "\n")
    return p


def _run_main_capturing(tmp_path, monkeypatch, **env_extra) -> dict:
    """Invoke observe_loop.main() with build_observe_runtime + run_observe_loop stubbed so we capture
    the production call-site args without any network or real loop. build_live_runtime runs for real
    (network-free by contract) so the env→partition→ShadowBook wiring is genuinely exercised."""
    import stockbot.app.runtime.observe_loop as ol
    captured: dict = {}

    def _fake_build_observe_runtime(runtime, **kwargs):
        captured["with_depth"] = kwargs.get("with_depth")
        # run_observe_loop 은 stub 이라 obs 본체는 안 쓰이지만, main 이 절전 정책에 넘길
        # trading_calendar(휴장 판정 seam)는 실제 ObserveRuntime 과 같은 이름으로 존재해야 한다.
        return SimpleNamespace(trading_calendar=None)

    def _fake_run_observe_loop(runtime, obs, **kwargs):
        captured["calls_per_tick"] = kwargs["scheduler"]._p.calls_per_tick
        captured["kill_switch_active"] = kwargs.get("kill_switch_active")
        captured["policy_lineage"] = kwargs["shadow_book"]._policy_lineage
        captured["idle_plan_fn"] = kwargs.get("idle_plan_fn")
        captured["idle_tick_sec"] = kwargs.get("idle_tick_sec")
        captured["shadow_comparison_books"] = kwargs.get("shadow_comparison_books")

    monkeypatch.setattr(ol, "build_observe_runtime", _fake_build_observe_runtime)
    monkeypatch.setattr(ol, "run_observe_loop", _fake_run_observe_loop)
    env = _write_observe_env(tmp_path, **env_extra)
    ol.main(["--env-file", str(env)])
    return captured


def test_main_passes_with_depth_true_and_default_budget(tmp_path, monkeypatch):
    captured = _run_main_capturing(tmp_path, monkeypatch)
    assert captured["with_depth"] is True      # 진입 0 회귀 차단: 프로덕션 데몬이 호가를 폴링한다
    assert captured["calls_per_tick"] == 8     # default snapshot budget when no env override
    assert captured["policy_lineage"] is not None
    assert captured["policy_lineage"].version.startswith("policy-v1-")
    comparison = captured["shadow_comparison_books"]
    assert [item.arm.value for item in comparison] == [
        "DETERMINISTIC_BASELINE", "ELIGIBLE_NOT_SELECTED",
    ]
    assert len({item.book._book_path for item in comparison}) == 2
    assert all(item.book._risk_budget_krw == comparison[0].book._risk_budget_krw for item in comparison)
    assert all(item.book._policy_lineage == captured["policy_lineage"] for item in comparison)


def test_main_budget_reads_common_key(tmp_path, monkeypatch):
    captured = _run_main_capturing(tmp_path, monkeypatch, CANDIDATE_SNAPSHOTS_PER_TICK="5")
    assert captured["with_depth"] is True
    assert captured["calls_per_tick"] == 5


@pytest.mark.parametrize(
    "legacy_key",
    [
        "OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK",
        "OBSERVE_CALLS_PER_TICK",
        "ORDER_CANDIDATE_SNAPSHOTS_PER_TICK",
    ],
)
def test_main_ignores_legacy_budget_keys(tmp_path, monkeypatch, legacy_key):
    """SH-2.5③: 구 모드별 예산 키는 제거됐다 — 설정돼도 무시되고 기본 8을 쓴다.

    모드별 키가 살아 있으면 observe/order 예산이 조용히 갈리고 shadow 관측이 live 대비
    신선해져 prior 가 낙관 편향된다(F-7). 되살아나는 것을 이 테스트가 막는다.
    """
    captured = _run_main_capturing(tmp_path, monkeypatch, **{legacy_key: "3"})
    assert captured["calls_per_tick"] == 8


def test_main_wires_kill_switch_source(tmp_path, monkeypatch):
    # 2.6-⑥ deep-review MAJOR: main 이 kill_switch_active 콜러블을 실제 kill_switch.json 리더로 주입해야 한다
    # (이전엔 미주입 → default lambda:False → observe 가 kill 영구 무시·inert). 콜러블이 파일을 fail-safe 재읽기.
    import json as _json
    captured = _run_main_capturing(tmp_path, monkeypatch)
    reader = captured["kill_switch_active"]
    assert callable(reader)
    assert reader() is False                              # kill 파일 없음 → 비활성
    kill_path = tmp_path / "state" / "kill_switch.json"   # DATA_STATE_DIR=<tmp>/state
    kill_path.parent.mkdir(parents=True, exist_ok=True)
    kill_path.write_text(_json.dumps({"active": True, "reason": "test"}))
    assert reader() is True                               # kill ON → 콜러블이 즉시 재읽어 반영


# --------------------------- fail-fast / fail-loud ---------------------------


def test_observe_auth_failure_is_fail_fast(tmp_path):
    rt, http = _runtime(tmp_path, _router(token_status=500))
    with http, pytest.raises(KisAuthError):
        obs = build_observe_runtime(rt)
        observe_once(rt, obs, candidates=[_candidate()])


def test_observe_unparseable_balance_is_fail_loud(tmp_path):
    bad = _balance_fixture()
    bad["output1"][0]["pchs_avg_pric"] = "-nan"  # undefined avg -> must not default to 0
    rt, http = _runtime(tmp_path, _router(balance=bad))
    with http, pytest.raises(BalanceParseError):
        obs = build_observe_runtime(rt)
        observe_once(rt, obs, candidates=[_candidate()])


# --------------------------- structural / loop ---------------------------


def test_observe_runtime_has_no_order_path(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
    # the read-only client must expose no state-changing order methods (structural 0-order)
    for forbidden in ("submit_buy", "submit_sell", "cancel", "replace", "order_cash"):
        assert not hasattr(obs.client, forbidden)


def test_observe_redacted_has_no_secret(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    blob = str(report.redacted())
    assert rt.config.app_key not in blob
    assert rt.config.app_secret not in blob
    assert ACCT not in blob
    assert rt.run_id in blob


def test_run_observe_loop_bounded_passes(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    sleeps: list[float] = []
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            max_passes=2, interval_sec=3.0, sleep_fn=sleeps.append,
        )
    assert len(reports) == 2
    assert all(r.orders_submitted == 0 for r in reports)
    # sleeps between passes only (not after the last)
    assert sleeps == [3.0]


def test_run_observe_loop_active_session_keeps_base_cadence(tmp_path):
    """세션 인지 절전(owner 2026-08-01): KR 장중 국면이면 tick·패스 거동이 절전 배선 전과 동일하다."""
    rt, http = _runtime(tmp_path, _router())
    sleeps: list[float] = []
    active = resolve_idle_plan(datetime(2026, 7, 29, 12, 0, tzinfo=_KST_TZ))  # 수요일 12:00
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            max_passes=2, interval_sec=3.0, sleep_fn=sleeps.append,
            idle_plan_fn=lambda _now: active, idle_tick_sec=120.0,
        )
    assert len(reports) == 2                 # 패스 스킵 0 — 절전은 장중에 발동하지 않는다
    assert sleeps == [3.0]                   # 활성 tick 그대로(슬라이스 분할도 없음)


def test_run_observe_loop_off_session_extends_tick_and_keeps_heartbeat(tmp_path):
    """장이 닫히면 tick 이 절전 주기로 늘고, 그 대기는 heartbeat 슬라이스로 쪼개진다.

    슬라이스가 없으면 절전 tick(120s) 이 표면 liveness 임계(90s)/체커 임계(180s)를 넘겨
    '봇 응답 없음' 오탐이 난다. 판정·KIS 폴은 여전히 패스당 1회뿐이다(진짜 절전)."""
    rt, http = _runtime(tmp_path, _router())
    sleeps: list[float] = []
    beats: list[tuple[int, str]] = []
    idle = resolve_idle_plan(datetime(2026, 8, 1, 23, 0, tzinfo=_KST_TZ))  # 토요일 밤
    assert idle.idle is True
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            max_passes=2, interval_sec=3.0, sleep_fn=sleeps.append,
            heartbeat=lambda tick, status: beats.append((tick, status)),
            idle_plan_fn=lambda _now: idle, idle_tick_sec=120.0,
        )
    assert len(reports) == 2                 # 기능 제거 0 — 패스는 계속 돈다(주기만 늘어난다)
    assert sleeps == [30.0, 30.0, 30.0, 30.0]
    assert sum(sleeps) == 120.0
    # 슬라이스 사이 heartbeat 3회(마지막 슬라이스 뒤엔 패스 자체가 찍는다) → 최대 무스탬프 간격 30s
    assert beats.count((1, "running")) == 1 + 3


def test_run_observe_loop_without_policy_is_byte_identical(tmp_path):
    """절전 미배선(None) = 기존 단일 sleep 호출(회귀 0)."""
    rt, http = _runtime(tmp_path, _router())
    sleeps: list[float] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate()],
            max_passes=2, interval_sec=45.0, sleep_fn=sleeps.append,
        )
    assert sleeps == [45.0]


def test_main_wires_session_aware_idle(tmp_path, monkeypatch):
    """프로덕션 데몬이 절전 정책을 실제로 주입한다(plumb 됐으나 inert 회귀 차단)."""
    captured = _run_main_capturing(tmp_path, monkeypatch)
    plan_fn = captured["idle_plan_fn"]
    assert callable(plan_fn)
    assert plan_fn(datetime(2026, 8, 1, 23, 0, tzinfo=_KST_TZ)).phase is IdlePhase.ALL_CLOSED
    assert plan_fn(datetime(2026, 7, 29, 12, 0, tzinfo=_KST_TZ)).phase is IdlePhase.KR_ACTIVE
    assert captured["idle_tick_sec"] == DEFAULT_IDLE_TICK_SEC


def test_main_idle_can_be_disabled_by_env(tmp_path, monkeypatch):
    captured = _run_main_capturing(tmp_path, monkeypatch, OFF_SESSION_IDLE_ENABLED="false")
    assert captured["idle_plan_fn"] is None


def test_run_observe_loop_rereads_kill_switch(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    flips = iter([False, True])
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            kill_switch_active=lambda: next(flips),
            max_passes=2, sleep_fn=lambda _s: None,
        )
    assert reports[0].gate_decisions["000660"].allowed is True
    assert reports[1].gate_decisions["000660"].allowed is False


# --------------------------- P1-5 (AC-7): reload-failure health ---------------------------
def test_candidate_reloader_last_load_failed_flag(tmp_path):
    # A raising rehydrate → current() returns [] (fail-soft) AND flags last_load_failed; a subsequent
    # good (even empty) reload clears the flag. Missing queue file → signature stays None → re-attempts.
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    calls = {"n": 0}

    def _flaky():
        calls["n"] += 1
        if calls["n"] == 1:
            raise RuntimeError("scenario queue read error")
        return []

    r = ScenarioQueueReloader(settings, records_fn=_flaky)
    assert r.current() == []
    assert r.last_load_failed() is True          # 1st attempt raised
    assert r.current() == []
    assert r.last_load_failed() is False         # 2nd attempt succeeded (empty) → flag cleared


def test_run_observe_loop_alerts_once_on_sustained_reload_failure(tmp_path):
    # Sustained reload failure (>= threshold consecutive) escalates to ONE alert (episode-dedup),
    # not one per pass — and the message says 고장 의심, never a false '정상 0건'.
    rt, http = _runtime(tmp_path, _router())
    alerts: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs,
            candidate_reloader=lambda: [],     # no candidates this pass (fail-soft [])
            reloader_failed=lambda: True,      # every pass reports a load failure
            alert=lambda m: alerts.append(m),
            max_passes=5, sleep_fn=lambda _s: None,
        )
    assert len(alerts) == 1                     # alerted once at the threshold, not 5x
    assert "고장 의심" in alerts[0]


def test_run_observe_loop_no_alert_when_reload_healthy(tmp_path):
    # A healthy reloader (no failures) never escalates, even with an empty candidate set ('정상 0건').
    rt, http = _runtime(tmp_path, _router())
    alerts: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs,
            candidate_reloader=lambda: [],
            reloader_failed=lambda: False,
            alert=lambda m: alerts.append(m),
            max_passes=5, sleep_fn=lambda _s: None,
        )
    assert alerts == []


# --------------------------- P1-6: transient KIS-read pass-failure resilience ---------------------------
def test_run_observe_loop_survives_transient_kis_read_failure(tmp_path, monkeypatch):
    # observe_once의 transient KIS read 실패(KisApiError)가 read-only 루프를 죽이지 않는다 — 그 패스만
    # skip·다음 패스 재시도. 첫 2패스 실패 후 성공 → 루프 완주(5패스 전부 실행, 성공 3패스만 report).
    rt, http = _runtime(tmp_path, _router())
    calls = {"n": 0}

    def _flaky(*a, **kw):
        calls["n"] += 1
        if calls["n"] <= 2:
            raise KisApiError("transport error: ConnectError")
        return observe_once(*a, **kw)

    monkeypatch.setattr("stockbot.app.runtime.observe_loop.observe_once", _flaky)
    alerts: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            alert=alerts.append, max_passes=5, sleep_fn=lambda _s: None,
        )
    assert calls["n"] == 5      # 모든 패스 실행(루프 안 죽음)
    assert len(reports) == 3    # 성공 3패스만 report(실패 2패스 skip)
    assert alerts == []         # 최대 연속 2 < threshold 3


def test_run_observe_loop_escalates_once_on_sustained_pass_failure(tmp_path, monkeypatch):
    # 지속 KIS read 실패(매 패스 KisApiError)는 threshold(3)서 ONE alert(에피소드 dedup)·루프는 생존.
    rt, http = _runtime(tmp_path, _router())

    def _always_fail(*a, **kw):
        raise KisApiError("transport error: ConnectError")

    monkeypatch.setattr("stockbot.app.runtime.observe_loop.observe_once", _always_fail)
    alerts: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            alert=alerts.append, max_passes=5, sleep_fn=lambda _s: None,
        )
    assert reports == []        # 전 패스 실패 → report 0(그래도 루프 완주)
    assert len(alerts) == 1     # threshold서 1회만(매 패스 X)
    assert "연속 실패" in alerts[0]


def test_run_observe_loop_pass_failure_recovery_resets_counter(tmp_path, monkeypatch):
    # 2 실패 → 성공 → 2 실패: 연속 3 도달 안 함(성공이 카운터 리셋) → 에스컬레이션 없음.
    rt, http = _runtime(tmp_path, _router())
    seq = iter([True, True, False, True, True])  # True=fail

    def _patterned(*a, **kw):
        if next(seq):
            raise KisApiError("transport error: ConnectError")
        return observe_once(*a, **kw)

    monkeypatch.setattr("stockbot.app.runtime.observe_loop.observe_once", _patterned)
    alerts: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate()],
            alert=alerts.append, max_passes=5, sleep_fn=lambda _s: None,
        )
    assert alerts == []         # 최대 연속 2 < 3


def test_run_observe_loop_propagates_non_kis_error_fail_loud(tmp_path, monkeypatch):
    # 프로그래밍 버그(KIS 데이터레이어 아닌 예외)는 잡지 않고 전파 — fail-loud(크래시→heartbeat 경보) 유지.
    rt, http = _runtime(tmp_path, _router())

    def _bug(*a, **kw):
        raise ValueError("programming bug")

    monkeypatch.setattr("stockbot.app.runtime.observe_loop.observe_once", _bug)
    with http:
        obs = build_observe_runtime(rt)
        with pytest.raises(ValueError):
            run_observe_loop(
                rt, obs, candidates=[_candidate()],
                max_passes=5, sleep_fn=lambda _s: None,
            )


def test_run_observe_loop_stamps_entry_heartbeat_before_first_pass(tmp_path, monkeypatch):
    # P1-6 (Codex LOW): 첫 패스에서 크래시해도(per-pass stamp 전) ENTRY "running" stamp가 남아 체커가
    # staleness로 검출 가능 — first-pass liveness 사각 폐쇄.
    rt, http = _runtime(tmp_path, _router())
    beats: list[tuple[int, str]] = []

    def _bug(*a, **kw):
        raise ValueError("first-pass crash")

    monkeypatch.setattr("stockbot.app.runtime.observe_loop.observe_once", _bug)
    with http:
        obs = build_observe_runtime(rt)
        with pytest.raises(ValueError):
            run_observe_loop(
                rt, obs, candidates=[_candidate()],
                heartbeat=lambda n, s: beats.append((n, s)),
                max_passes=5, sleep_fn=lambda _s: None,
            )
    assert beats and beats[0] == (0, "running")   # 크래시 전 entry stamp 존재


def test_reloader_empty_queue_does_not_raise(tmp_path):
    # A missing queue file is '정상 0건' — current() returns [] without raising and never flags failure.
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    r = ScenarioQueueReloader(settings)
    assert r.current() == []
    assert r.last_load_failed() is False


def test_run_observe_loop_writes_heartbeat_running_then_stopped(tmp_path):
    """P1-2: observe stamps 'running' each pass and 'stopped' on the clean max_passes exit."""
    rt, http = _runtime(tmp_path, _router())
    beats: list[tuple[int, str]] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate()], max_passes=2, sleep_fn=lambda _s: None,
            heartbeat=lambda tick, status: beats.append((tick, status)),
        )
    assert (1, "running") in beats
    assert beats[-1] == (2, "stopped")


def test_candidate_reloader_flags_corrupt_queue_end_to_end(tmp_path):
    # End-to-end: a corrupt scenario_queue.json → active_records raises ScenarioStoreError → current()
    # catches → [] AND last_load_failed() True (the health signal the AC-7 feature exists for).
    (tmp_path / "scenario_queue.json").write_text("{not valid json", encoding="utf-8")
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    r = ScenarioQueueReloader(settings)  # uses the real store.records_watching (F1)
    assert r.current() == []
    assert r.last_load_failed() is True


# --------------------------- AC-4: adaptive observation cadence ---------------------------


def _no_holdings_balance() -> dict:
    """The live balance fixture but with NO holdings — isolates candidate polling from the held
    force-poll so the budget/coverage assertions are about candidates only."""
    bal = _balance_fixture()
    bal["output1"] = []
    return bal


def _mono(values):
    """A deterministic monotonic clock for the loop (start tick + one per pass)."""
    it = iter(values)
    return lambda: next(it)


def test_observe_once_poll_symbols_restricts_candidate_snapshots(tmp_path):
    # poll_symbols limits WHICH candidate snapshots are fetched; an unpolled candidate is skipped
    # entirely (no snapshot, no eval) so its schedule/cache stay untouched this pass.
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[_candidate("000660"), _candidate("000661")],
            poll_symbols=["000660"],
        )
    assert "000660" in report.snapshots and "000661" not in report.snapshots
    assert set(report.entry_evals) == {"000660"}
    # the gate is still evaluated for BOTH (cheap, no fetch) so blocks surface for unpolled too
    assert set(report.gate_decisions) == {"000660", "000661"}


def test_observe_once_records_tier_to_scheduler(tmp_path):
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8), jitter=lambda: 1.0)
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[_candidate("000660", trigger_level=72000.0)],  # price 72600 >= orb -> IMMEDIATE
            poll_symbols=["000660"], scheduler=sched, now_mono=10.0,
        )
    row = report.entry_evals["000660"]
    assert row.tier == "hot"  # IMMEDIATE intent is actionable -> HOT regardless of proximity
    assert row.proximity is not None and 0.0 <= row.proximity <= 1.0
    entry = sched.entry("000660")
    assert entry is not None and entry.tier is Tier.HOT


def test_observe_once_fetch_failure_backs_off_scheduler(tmp_path):
    # a polled candidate with no usable price = fetch gap -> recorded fetch_ok=False so cadence backs off
    # 관측 축: backoff 배수는 cadence 대비 stale_cap(60s) 비율로 상한이 잡힌다 — COLD/SWING cadence(90s)는
    # 이미 상한보다 길어 배수가 1.0 에 고정되므로, 빠른 폴 family(EVENT_DRIVEN → COLD 30s) 후보로 잡는다.
    rt, http = _runtime(
        tmp_path, _router(price={"rt_cd": "0", "output": {}}, balance=_no_holdings_balance())
    )
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8), jitter=lambda: 1.0)
    fast_family = replace(_candidate("000660"), candidate_types=("EVENT_DRIVEN",))
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[fast_family],
            poll_symbols=["000660"], scheduler=sched, now_mono=0.0,
        )
    assert report.snapshots["000660"] is None
    assert "000660" not in report.entry_evals
    entry = sched.entry("000660")
    assert entry is not None and entry.stale_mult > 1.0  # backed off, not re-hammered


def test_adaptive_loop_budget_coverage_and_show_all_cache(tmp_path):
    # 4 COLD candidates (orb far above price -> WATCH, prox 0), budget 2/tick. Over passes the loop
    # covers all 4, and the show-all cache makes the MERGED report span every candidate (no flicker)
    # while FRESH holds only this pass's polled subset; ages reflect staleness.
    cands = [_candidate(f"00010{i}", trigger_level=80000.0) for i in range(4)]
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=2), jitter=lambda: 1.0)
    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=cands, scheduler=sched, max_passes=4,
            sleep_fn=lambda _s: None, mono_fn=_mono([0, 0, 100, 200, 300]),
            dashboard_sink=views.append,
        )
    syms = {c.symbol for c in cands}
    assert len(views) == 4
    assert all(r.orders_submitted == 0 for r in reports)
    # each pass polls at most the budget (FRESH = real observation this pass)
    assert all(len(v.fresh.entry_evals) <= 2 for v in views)
    # over the passes every candidate gets polled at least once (coverage, no permanent starvation)
    polled = set().union(*(set(v.fresh.entry_evals) for v in views))
    assert polled == syms
    # the LAST merged report shows ALL candidates (cached + fresh) even those not polled this pass
    last = views[-1]
    assert set(last.merged.entry_evals) == syms
    assert set(last.fresh.entry_evals) <= syms and len(last.fresh.entry_evals) <= 2
    # ages: candidates polled this pass are fresh (0.0); cached-but-not-polled are stale (>0)
    assert set(last.age_by_symbol) == syms
    assert any(a == 0.0 for a in last.age_by_symbol.values())
    assert any(a > 0.0 for a in last.age_by_symbol.values())
    # every observed candidate carries a tier (COLD here: far from the breakout level)
    assert all(row.tier == "cold" for row in last.merged.entry_evals.values())


def test_adaptive_loop_always_polls_held(tmp_path):
    # held (the manual 빙그레 holding) is force-polled EVERY pass even though it is not a candidate
    # and never "due" — synthetic-stop / external-position monitoring must not be starved by budget.
    rt, http = _runtime(tmp_path, _router())  # default balance carries the 빙그레 holding
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=1), jitter=lambda: 1.0)
    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate("000660"), _candidate("000661")],
            scheduler=sched, max_passes=3, sleep_fn=lambda _s: None,
            mono_fn=_mono([0, 0, 100, 200]), dashboard_sink=views.append,
        )
    assert all(BINGGRAE in v.fresh.snapshots for v in views)


def test_adaptive_loop_held_does_not_starve_candidate_budget(tmp_path):
    # deep-review MAJOR: a held position is force-polled by observe_once but must NOT consume the
    # candidate poll budget. With 1 holding (빙그레) + calls_per_tick=1, a candidate is still polled
    # EVERY pass (the old held=last_held made pass 2+ poll only 빙그레 and starved candidates).
    rt, http = _runtime(tmp_path, _router())  # default balance carries the 빙그레 holding
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=1), jitter=lambda: 1.0)
    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate("000660"), _candidate("000661")],
            scheduler=sched, max_passes=3, sleep_fn=lambda _s: None,
            mono_fn=_mono([0, 0, 100, 200]), dashboard_sink=views.append,
        )
    assert all(len(v.fresh.entry_evals) >= 1 for v in views)  # a candidate polled every pass
    assert all(BINGGRAE in v.fresh.snapshots for v in views)  # held still force-polled on top


def test_adaptive_loop_max_runtime_sec_stops(tmp_path):
    # the wall-clock bound stops the loop deterministically regardless of pass count
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8), jitter=lambda: 1.0)
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate("000660")], scheduler=sched,
            sleep_fn=lambda _s: None, mono_fn=_mono([0, 0, 5, 50]),
            max_runtime_sec=10.0, max_passes=None,
        )
    # start=0; pass1 tick=0 (<10) runs, pass2 tick=5 (<10) runs, pass3 tick=50 (>=10) breaks
    assert len(reports) == 2


def test_adaptive_loop_drops_removed_candidate_from_show_all(tmp_path):
    # Codex MAJOR fix: candidate_symbols is recomputed each pass, so a candidate removed from the live
    # list is pruned from the show-all cache the next pass (no lingering row with a default-open gate).
    cands = [_candidate("000660", trigger_level=80000.0), _candidate("000661", trigger_level=80000.0)]
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    sched = ObserveScheduler(SchedulerParams(calls_per_tick=8), jitter=lambda: 1.0)
    views: list[ObservePassView] = []

    def sink(v: ObservePassView) -> None:
        views.append(v)
        if len(views) == 1:
            cands.pop()  # drop 000661 after the first pass

    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=cands, scheduler=sched, max_passes=2,
            sleep_fn=lambda _s: None, mono_fn=_mono([0, 0, 100]), dashboard_sink=sink,
        )
    assert set(views[0].merged.entry_evals) == {"000660", "000661"}  # both observed pass 1
    assert set(views[1].merged.entry_evals) == {"000660"}            # 000661 pruned after the drop
    assert "000661" not in views[1].age_by_symbol


def test_observe_loop_uses_candidate_reloader_each_pass(tmp_path):
    # AC-6: candidates are sourced LIVE each pass via the reloader (an intraday rescan that adds a
    # candidate is picked up mid-run), not pinned to a boot snapshot.
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    sets = [[_candidate("000660")], [_candidate("000660"), _candidate("000661")]]
    calls = {"n": 0}

    def reloader():
        batch = sets[min(calls["n"], len(sets) - 1)]
        calls["n"] += 1
        return batch

    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, max_passes=2, sleep_fn=lambda _s: None,
            candidate_reloader=reloader, dashboard_sink=views.append,
        )
    assert {c.symbol for c in views[0].candidates} == {"000660"}
    assert {c.symbol for c in views[1].candidates} == {"000660", "000661"}  # live reload picked up B
    assert "000661" in views[1].fresh.entry_evals                          # newly-reloaded one observed
    # invariant 7 (deep-review): fresh observations are a subset of the pass's ACTIVE candidate set —
    # the stockbot/surface/dashboard/history can never project a candidate the pass did not actually observe.
    for v in views:
        assert set(v.fresh.entry_evals) <= {c.symbol for c in v.candidates}


def test_observe_loop_expiry_mid_session_stops_accumulation(tmp_path):
    # AC-6: a candidate valid early (pass 1) but expiring mid-session (pass 2) drops out of the active
    # set the pass it expires. Pins the "expiry stops further accumulation" path — the default expiry
    # (16:00 KST) is after the 15:30 launchd run end, so this transition is otherwise never exercised.
    c = replace(_candidate("000660"), expires_at="2026-06-12T05:00:00+00:00")
    before = datetime(2026, 6, 12, 4, 0, 0, tzinfo=UTC)  # pass 1: not yet expired
    after = datetime(2026, 6, 12, 6, 0, 0, tzinfo=UTC)   # pass 2: expired
    clocks = iter([before, after])
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[c], max_passes=2, sleep_fn=lambda _s: None,
            now_fn=lambda: next(clocks), dashboard_sink=views.append,
        )
    assert {x.symbol for x in views[0].candidates} == {"000660"}  # valid pass 1
    assert views[1].candidates == ()                             # expired pass 2 -> dropped
    assert views[1].fresh.entry_evals == {}                      # no longer observed/accumulated


def test_observe_loop_drops_expired_candidates(tmp_path):
    # AC-6: an expired candidate (expires_at in the past relative to now_fn) is not observed / polled /
    # surfaced — mirrors the order loop's per-tick is_expired skip, so it never feeds observation_history.
    fresh_c = _candidate("000660")  # expires_at None -> never expired
    expired_c = replace(_candidate("000661"), expires_at="2020-01-01T00:00:00+00:00")
    fixed_now = datetime(2026, 6, 12, 4, 0, 0, tzinfo=UTC)
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[fresh_c, expired_c], max_passes=1, sleep_fn=lambda _s: None,
            now_fn=lambda: fixed_now, dashboard_sink=views.append,
        )
    v = views[0]
    assert {c.symbol for c in v.candidates} == {"000660"}  # expired 000661 dropped from active set
    assert "000661" not in v.fresh.entry_evals
    assert "000661" not in v.fresh.snapshots               # not even polled


def test_uniform_loop_passview_fresh_is_merged(tmp_path):
    # scheduler=None -> uniform polling -> the sink gets fresh IS merged and no staleness ages
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    views: list[ObservePassView] = []
    with http:
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate("000660")], max_passes=1,
            sleep_fn=lambda _s: None, dashboard_sink=views.append,
        )
    assert views[0].fresh is views[0].merged
    assert views[0].age_by_symbol == {}


def test_observe_once_reports_kis_call_count(tmp_path):
    """P2-7: the report carries THIS process's rolling KIS call count (last 60s) from the per-process
    limiter, surfaced in redacted(). An observe pass makes >=1 data call (balance + snapshots) that the
    transport counts via the limiter's acquire()."""
    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    assert report.kis_calls_in_window > 0  # balance + snapshot calls counted by the limiter
    assert "kis_calls_in_window" in report.redacted()


# ---------------------------------------- WatchSweeper (owner 2026-07-19: 1h 스윕 + 관심 승격)
class TestWatchSweeper:
    def _sweeper(self, tmp_path, **kw):
        from datetime import UTC, datetime

        from stockbot.app.runtime.observe_loop import WatchSweeper
        from stockbot.scenario.watchlist import WatchlistCurationStore, add_registration
        from stockbot.shared.paths import watchlist_path
        from stockbot.shared.utils.atomic_json import write_json
        store = WatchlistCurationStore(watchlist_path(tmp_path))
        recs = {}
        for s in ("005930", "000660", "035720"):
            recs = add_registration(recs, s, "auto", "test", on_date="2026-07-15")
        store.save(recs)
        # EOD 기준가(승격 판정 축) — 글로벌 watch_marks_path()를 monkeypatch 없이 쓰기 위해
        # sweeper 생성 후 _marks_path를 tmp로 교체(관측 전용 보조라 허용).
        sw = WatchSweeper(state_dir=tmp_path, interval_min=60.0, promote_move_pct=3.0,
                          session_gate=lambda now: True, **kw)
        sw._marks_path = tmp_path / "watch_marks.json"
        write_json(sw._marks_path, {"marks": {
            "005930": {"close": 100.0, "trading_date": "2026-07-16"},
            "000660": {"close": 200.0, "trading_date": "2026-07-16"},
        }})
        return sw, datetime(2026, 7, 20, 1, 0, 0, tzinfo=UTC)

    def _snap(self, symbol, price):
        from stockbot.shared.contracts.feed_models import PriceSnapshot
        return PriceSnapshot(symbol=symbol, ts_iso="2026-07-20T01:00:00+00:00", price=price)

    def test_rotation_covers_all_symbols_within_interval(self, tmp_path):
        from datetime import timedelta
        sw, now = self._sweeper(tmp_path)
        seen = set()
        t = now
        for _ in range(10):  # 3심볼·60분 간격 = 20분/심볼 — 25분씩 전진하면 전원 순회
            t += timedelta(minutes=25)
            seen.update(s for s in sw.due_symbols(t) if True)
        assert seen == {"005930", "000660", "035720"}

    def test_rotation_completes_within_interval_at_real_pass_cadence(self, tmp_path):
        """⚠️ 실사고(2026-07-22): 실제 관측 패스 주기(≈20초)로 돌 때 로테이션이 설계 60분 대신 321분
        (5.3시간)까지 밀렸다. 구 방식 `int(elapsed/step)` 은 패스 주기 < step(=interval/n) 이면 매 패스
        0종목을 내 진도가 밀린다. 기존 테스트는 25분씩 큰 스텝으로 전진해 이 결함을 못 잡았다 —
        여기서는 **실제 짧은 패스 주기**로 돌려 interval 안에 전 큐가 완주하는지 못박는다."""
        from datetime import timedelta
        sw, now = self._sweeper(tmp_path)
        first_seen: dict[str, float] = {}
        # 20초 패스로 60분(180패스) 시뮬 — 3심볼이 60분 훨씬 안에 전원 최소 1회 폴돼야.
        for i in range(180):
            t = now + timedelta(seconds=i * 20)
            for s in sw.due_symbols(t):
                first_seen.setdefault(s, i * 20)
        assert set(first_seen) == {"005930", "000660", "035720"}, "전 심볼이 한 바퀴 안에 폴돼야"
        # 마지막 심볼이 처음 폴되기까지 interval(3600초) 이내 — 5시간 지연 재발 차단.
        assert max(first_seen.values()) <= 3600, f"한 바퀴가 interval 초과: {max(first_seen.values())}초"

    def test_promotion_on_move_and_single_alert(self, tmp_path):
        from datetime import timedelta
        alerts = []
        sw, now = self._sweeper(tmp_path, alert=alerts.append)
        sw.due_symbols(now)  # 사이클 로드
        # +5% 급변 → 승격 + 알림 1회
        sw.observe({"005930": self._snap("005930", 105.0)}, ["005930"], now)
        assert "005930" in sw._promoted and len(alerts) == 1
        # 승격 심볼은 이후 due에 매번 포함(집중 관찰)
        assert "005930" in sw.due_symbols(now + timedelta(seconds=10))
        # 재관측해도 알림은 1회/일
        sw.observe({"005930": self._snap("005930", 106.0)}, ["005930"], now)
        assert len(alerts) == 1
        # 마크 캐시 노출(대시보드 병합용)
        assert sw.marks()["005930"]["price"] == 106.0

    def test_no_promotion_below_threshold_or_without_baseline(self, tmp_path):
        sw, now = self._sweeper(tmp_path)
        sw.due_symbols(now)
        sw.observe({"000660": self._snap("000660", 204.0)}, ["000660"], now)   # +2% < 3%
        sw.observe({"035720": self._snap("035720", 999.0)}, ["035720"], now)   # 기준가 없음
        assert sw._promoted == {}
        assert sw.marks()["035720"]["price"] == 999.0  # 마크는 판정과 무관하게 기록

    def test_session_gate_blocks_offhours(self, tmp_path):
        sw, now = self._sweeper(tmp_path)
        sw._session_gate = lambda n: False
        assert sw.due_symbols(now) == []


def test_run_observe_loop_falls_back_to_active_tick_when_idle_plan_raises(tmp_path, caplog):
    """절전 판정 실패 = 활성 케이던스 폴백(더 자주 본다 = 안전 방향) + 사유 로그."""
    rt, http = _runtime(tmp_path, _router())
    sleeps: list[float] = []

    def _boom(_now):
        raise RuntimeError("clock exploded")

    with http, caplog.at_level("WARNING", logger="stockbot.app.runtime.observe_loop"):
        obs = build_observe_runtime(rt)
        run_observe_loop(
            rt, obs, candidates=[_candidate()],
            max_passes=2, interval_sec=3.0, sleep_fn=sleeps.append,
            idle_plan_fn=_boom, idle_tick_sec=120.0,
        )
    assert sleeps == [3.0]
    assert "idle_plan_failed" in [r.msg for r in caplog.records]


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d — 포폴 목표·core 보유 심볼의 라이브 마크 합류(marks.json 유일 writer)
# ══════════════════════════════════════════════════════════════════════════════════════
# 이 union 이 없으면 스캔 후보가 아닌 목표 종목은 marks 에 영원히 안 실리고, core 적립 집행이
# 매일 no_live_mark 로 전멸한다(배선이 살아 있는데 아무 일도 일어나지 않는 프로덕션 무동작).

class _StubPortfolioFeed:
    """폴링된 심볼을 기록하는 최소 feed 스텁(``get_snapshot`` 만 쓴다)."""

    def __init__(self, prices: dict, *, fail: set | None = None) -> None:
        self.prices = prices
        self.fail = fail or set()
        self.polled: list[str] = []

    def get_snapshot(self, symbol: str):
        from stockbot.shared.contracts.feed_models import PriceSnapshot

        self.polled.append(symbol)
        if symbol in self.fail:
            raise RuntimeError("boom")
        price = self.prices.get(symbol)
        if price is None:
            return None
        return PriceSnapshot(
            symbol=symbol, ts_iso="2026-08-04T02:00:00+00:00", price=price
        )


class _StubObs:
    def __init__(self, feed) -> None:
        self.feed = feed


def _write_portfolio_target(ledger_dir, symbol: str) -> None:
    from stockbot.shared.contracts.portfolio_ledger import (
        PortfolioAdmission,
        PortfolioTarget,
        PortfolioTargetSet,
    )
    from stockbot.shared.paths import portfolio_targets_path
    from stockbot.shared.utils.atomic_json import write_json as _wj

    target_set = PortfolioTargetSet(
        revision=1, asof_utc="2026-08-03T00:00:00+00:00", mode="counterfactual",
        targets=(PortfolioTarget(
            symbol=symbol, sleeve="CORE", target_weight_frac=0.04,
            admission=PortfolioAdmission(
                source="COMPANY_ANALYSIS", asof_utc="2026-08-03T00:00:00+00:00",
                analysis_revision="rev-1",
            ),
            added_date="2026-08-03", reason_codes=("core_accumulation",),
        ),),
    )
    _wj(portfolio_targets_path(ledger_dir, mode="counterfactual"), target_set.to_dict())


@pytest.fixture(autouse=True)
def _fresh_portfolio_mark_cache():
    observe_loop.clear_portfolio_mark_cache()
    yield
    observe_loop.clear_portfolio_mark_cache()


def test_portfolio_target_symbol_gets_a_live_mark_even_without_a_scan_candidate(tmp_path):
    """목표 종목이 스캔 후보/워치/시나리오 어디에도 없어도 marks 에 실린다(CR-1 배선)."""
    ledger = tmp_path / "ledger"
    ledger.mkdir()
    _write_portfolio_target(ledger, "005930")
    feed = _StubPortfolioFeed({"005930": 70_000.0})

    marks = observe_loop.portfolio_marks(
        _StubObs(feed), ledger_dir=ledger, mode="counterfactual",
        now_iso="2026-08-04T02:00:00+00:00",
    )

    assert feed.polled == ["005930"]
    assert marks["005930"]["price"] == 70_000.0
    assert marks["005930"]["at"] == "2026-08-04T02:00:00+00:00"


def test_portfolio_marks_are_polled_at_most_once_per_period(tmp_path):
    """폴 주기(기본 60초) 안에서는 캐시를 쓴다 — 초 단위 패스마다 quote 를 태우지 않는다."""
    ledger = tmp_path / "ledger"
    ledger.mkdir()
    _write_portfolio_target(ledger, "005930")
    feed = _StubPortfolioFeed({"005930": 70_000.0})
    obs = _StubObs(feed)

    first = observe_loop.portfolio_marks(
        obs, ledger_dir=ledger, mode="counterfactual", now_iso="2026-08-04T02:00:00+00:00"
    )
    second = observe_loop.portfolio_marks(
        obs, ledger_dir=ledger, mode="counterfactual", now_iso="2026-08-04T02:00:30+00:00"
    )
    assert len(feed.polled) == 1                 # 두 번째는 캐시
    assert second == first                       # ``at`` 도 **실제 폴 시각** 그대로(나이 정직)

    third = observe_loop.portfolio_marks(
        obs, ledger_dir=ledger, mode="counterfactual",
        now_iso="2026-08-04T02:05:00+00:00", poll_sec=0.0,
    )
    assert len(feed.polled) == 2 and third["005930"]["at"] == "2026-08-04T02:05:00+00:00"


def test_portfolio_marks_never_raise_on_a_broken_ledger_or_feed(tmp_path):
    """원장 판독·심볼 폴링 실패는 그 부분만 빠지고 나머지로 진행한다(마크맵 write 무중단)."""
    ledger = tmp_path / "ledger"
    ledger.mkdir()
    # 원장 자체가 없다 → 심볼 0건(예외 없음).
    assert observe_loop.portfolio_marks(
        _StubObs(_StubPortfolioFeed({})), ledger_dir=ledger, mode="counterfactual",
        now_iso="2026-08-04T02:00:00+00:00",
    ) == {}

    observe_loop.clear_portfolio_mark_cache()
    _write_portfolio_target(ledger, "005930")
    feed = _StubPortfolioFeed({"005930": 70_000.0}, fail={"005930"})
    assert observe_loop.portfolio_marks(
        _StubObs(feed), ledger_dir=ledger, mode="counterfactual",
        now_iso="2026-08-04T02:00:00+00:00",
    ) == {}
    assert feed.polled == ["005930"]              # 폴은 시도했고 실패만 흡수됐다


def test_portfolio_marks_reject_non_positive_prices(tmp_path):
    """0·음수·비유한 가격은 마크가 아니다(0 을 가격으로 실으면 수량 산출이 무한대가 된다)."""
    ledger = tmp_path / "ledger"
    ledger.mkdir()
    _write_portfolio_target(ledger, "005930")
    feed = _StubPortfolioFeed({"005930": 0.0})
    assert observe_loop.portfolio_marks(
        _StubObs(feed), ledger_dir=ledger, mode="counterfactual",
        now_iso="2026-08-04T02:00:00+00:00",
    ) == {}


def test_entry_dry_run_stamps_live_scenario_verdict_and_stop_floor(tmp_path):
    """STR-6/17: 라이브 축 판정(`decide_scenario_verdict`)과 스톱 floor provenance 가 진입 원장
    (``entry_meta``)에 각인된다 — 구 코드는 전자에 프로덕션 소비자가 0이었고 후자는 로그뿐이었다."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate(trigger_level=76000.0)],
                              now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC))
    meta = report.entry_evals["000660"].entry_meta
    verdict = meta["scenario_verdict"]
    assert verdict["verdict"] in ("YES", "WATCH", "DISCARD")
    assert verdict["reason"]
    assert set(meta["stop_floor"]) == {"source", "floor", "plan_source"}


# ------------- 관리 직전 스냅샷 재신선화 (2026-09-15 실측 P0 회귀 핀) -------------
#
# 러너 로그 2026-09-15: position_action 565건이 전부 hold/data_unreliable_hold 였다. 원인은 임계도
# 피드도 아니라 **소비 시점**이다 — 한 pass 가 보유·반사실 심볼을 맨 앞에서 한 번 조회한 뒤 후보·
# 시나리오 감시까지 수백 종목을 순차 조회(558~593 콜)하고, 그 스냅샷을 pass 끝의 관리 단계에서
# 소비하므로 나이가 항상 상한(120s)을 넘었다(장부 max_data_age_sec_seen 517~521s).
# 아래 두 테스트는 그 시간 구조를 가상 시계 피드로 결정론 재현한다.


class _ClockedFeed:
    """조회 1회마다 가상 시계가 ``tick`` 초 전진하고 ``ts_iso`` 가 그 시각인 피드.

    실제 러너의 "순차 폴이 pass 를 수백 초로 늘린다"를 결정론으로 세운다. ``fail_from_call`` 은
    심볼별로 N 번째 호출부터 None(조회 실패)을 반환시킨다 — 재조회 실패 경로용.
    """

    def __init__(self, base: datetime, *, tick: float, price: float = 72600.0,
                 fail_from_call: dict[str, int] | None = None) -> None:
        from stockbot.shared.contracts.feed_models import PriceSnapshot

        self._snapshot_cls = PriceSnapshot
        self._now = base
        self._tick = tick
        self._price = price
        self._fail_from_call = dict(fail_from_call or {})
        self.calls: list[tuple[str, datetime]] = []

    def now(self) -> datetime:
        return self._now

    def get_snapshot(self, symbol: str):
        from datetime import timedelta

        self._now = self._now + timedelta(seconds=self._tick)
        nth = sum(1 for sym, _ in self.calls if sym == symbol) + 1
        self.calls.append((symbol, self._now))
        fail_at = self._fail_from_call.get(symbol)
        if fail_at is not None and nth >= fail_at:
            return None
        return self._snapshot_cls(
            symbol=symbol, ts_iso=self._now.isoformat(), price=self._price,
            bid=self._price - 100.0, ask=self._price, vwap=self._price,
            day_high=self._price + 400.0, day_low=self._price - 600.0, volume=1_000_000.0,
        )


def _manage_freshness_harness(tmp_path, *, fail_from_call=None):
    """보유 1(빙그레) + 반사실 포지션 1(000660) + 후보 3(진입 안 함)인 한 pass 를 세운다."""
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook
    from stockbot.shared.contracts.feed_models import (
        DEFAULT_MAX_SNAPSHOT_AGE_SEC,
        PriceSnapshot,
    )

    base = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
    feed = _ClockedFeed(base, tick=60.0, fail_from_call=fail_from_call)
    rt, http = _runtime(tmp_path, _router())  # 호출자가 ``with http`` 로 닫는다(여기서 닫지 않음)
    obs = replace(build_observe_runtime(rt), feed=feed)
    book = ShadowBook(
        rt.partition.log_dir, run_id=rt.run_id,
        max_stop_pct_swing=0.49,
        max_snapshot_age_sec=DEFAULT_MAX_SNAPSHOT_AGE_SEC,
        age_now_fn=feed.now,  # 나이 클럭 = 같은 가상 시계(프로덕션 기본은 벽시계)
    )
    assert book.consider_entry(
        replace(_candidate(), scenario_stop=70000.0),
        PriceSnapshot(symbol="000660", ts_iso=base.isoformat(), price=72600.0),
        would_trigger=True,
        now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC),
    ) is True
    assert book.open_symbols() == ["000660"]
    # 후보는 트리거가 현재가 위(76000) → 진입 없음. pass 를 길게 만드는 순차 폴 부하만 담당.
    fillers = [_candidate(sym, trigger_level=76000.0) for sym in ("000111", "000222", "000333")]
    return rt, http, obs, book, feed, fillers


def _position_actions(caplog):
    return [r for r in caplog.records if r.msg == "position_action"]


def test_observe_pass_refetches_managed_symbols_right_before_manage(tmp_path, caplog):
    """보유·반사실 심볼은 관리 직전에 **다시** 조회되고, 관리는 그 신선한 스냅샷을 본다.

    가상 시계: 5심볼 x 60s = pass 300s. 재신선화가 없으면 000660 의 스냅샷 나이는 180s > 120s 라
    매 틱 data_unreliable_hold 다(실측 결함). 재신선화 후에는 관리가 보는 나이가 0~60s 다.
    """
    rt, http, obs, book, feed, fillers = _manage_freshness_harness(tmp_path)
    with http, caplog.at_level("INFO", logger="stockbot.position.position_manager"):
        report = observe_once(
            rt, obs, candidates=fillers, shadow_book=book,
            now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC),
        )

    first_fetch_at = next(at for sym, at in feed.calls if sym == "000660")
    last_fetch_at = [at for sym, at in feed.calls if sym == "000660"][-1]
    # (a) 재신선화 없이는 실제로 stale 이었을 시간 구조인가 — 테스트가 결함을 태우는지 스스로 증명.
    assert (feed.now() - first_fetch_at).total_seconds() > 120.0
    # (b) 관리 대상만 재조회됐고(보유 1 + 반사실 1), 후보는 그대로 1회.
    assert report.n_refetched_for_manage == 2
    assert [sym for sym, _ in feed.calls].count("000660") == 2
    assert [sym for sym, _ in feed.calls].count("000111") == 1
    # (c) 재조회가 pass 의 **마지막** 폴 구간이다(관리 직전).
    assert [sym for sym, _ in feed.calls][-2:] == [BINGGRAE, "000660"]
    # (d) report/관리가 보는 스냅샷이 재조회분으로 갈렸다.
    assert report.snapshots["000660"].ts_iso == last_fetch_at.isoformat()
    # (e) 관리가 실제로 정상 분기로 갔다(stale HOLD 아님).
    actions = _position_actions(caplog)
    assert actions, "관리 틱이 돌지 않았다(세션/포지션 전제 확인)"
    assert [r.symbol for r in actions] == ["000660"]
    assert all(r.reason != "data_unreliable_hold" for r in actions)
    # (f) 관측 축 3종이 report/로그에 실린다.
    red = report.redacted()
    assert red["n_refetched_for_manage"] == 2
    assert red["pass_seconds"] is not None and red["pass_seconds"] >= 0.0
    assert red["manage_snapshot_age_max_sec"] is not None  # 벽시계 기준 관측값(날조 0)


def test_observe_pass_keeps_old_snapshot_when_manage_refetch_fails(tmp_path, caplog):
    """재조회 실패(None)는 기존 스냅샷을 덮지 않는다 — 나이가 정직하게 늙어 stale 게이트가 발동한다.

    가짜 신선도를 만들지 않는 쪽이 계약이다: 000660 의 2번째 조회가 실패하면 관리는 1번째 조회
    스냅샷(180s 묵음)을 그대로 보고 data_unreliable_hold 로 보류한다.
    """
    rt, http, obs, book, feed, fillers = _manage_freshness_harness(
        tmp_path, fail_from_call={"000660": 2},
    )
    with http, caplog.at_level("INFO", logger="stockbot.position.position_manager"):
        report = observe_once(
            rt, obs, candidates=fillers, shadow_book=book,
            now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC),
        )

    first_fetch_at = next(at for sym, at in feed.calls if sym == "000660")
    assert [sym for sym, _ in feed.calls].count("000660") == 2      # 재조회는 시도했다
    assert report.n_refetched_for_manage == 1                        # 성공한 것은 보유분뿐
    snap = report.snapshots["000660"]
    assert snap is not None                                          # None 으로 덮지 않았다
    assert snap.ts_iso == first_fetch_at.isoformat()                 # 묵은 스냅샷 보존
    actions = _position_actions(caplog)
    assert [r.reason for r in actions] == ["data_unreliable_hold"]   # 정직한 stale 보류
