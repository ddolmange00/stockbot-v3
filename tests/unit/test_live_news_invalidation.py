"""S0D live 배선 s2 — order_loop(live) NEWS_INVALIDATION 즉시 전량청산 (exit-side only).

M-6(shadow, bc6f751)은 보유 종목 악재공시(DART) 감지 시 즉시 전량청산을 shadow 에 배선했다. live
order_tick 은 미배선이었다(order_loop 에 news_monitor grep 0). 이 슬라이스는 live 의 priced manage 틱
(anticipatory 옆)에 **동일 판정 함수** ``evaluate_news_invalidation`` 을 배선해 보유 포지션 악재공시
전량청산을 live 에서도 발화 가능하게 한다 — shadow 와 **판정 동형(parity)**.

parity 기준 = engine.position.news_invalidation.evaluate_news_invalidation (순수·양 경로 공유 SSOT).
발화 경로 = 기존 _submit_market_sell(reason="news_invalidation", action="full_exit") 재사용(신규 주문
코드 0). exit_reason_map 은 M-6 이 "news_invalidation"→NEWS_INVALIDATION FINAL 을 이미 등록(live 배선 대비).
"""
from __future__ import annotations

from datetime import UTC, datetime

import httpx

from engine.orchestration.runtime.live_boot import build_live_runtime
from engine.orchestration.runtime.order_loop import (
    LoopLedger,
    build_order_runtime,
    order_tick,
)
from engine.orchestration.runtime.shadow_lifecycle import (
    DEFAULT_SHADOW_RISK_BUDGET_KRW,
    ShadowBook,
)
from engine.position.models import Position, PositionState
from engine.position.news_invalidation import (
    NewsDisclosureMonitor,
    NewsInvalidationParams,
    evaluate_news_invalidation,
)
from engine.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from engine.shared.contracts.feed_models import PriceSnapshot
from engine.signals.fundamentals.dart_disclosure import (
    DisclosureAssessment,
    DisclosureClassification,
)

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
_HELD = 71000.0  # in (stop, entry] -> no synthetic stop / TP fires this tick (isolate the news path)

_KST = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)  # KST 10:00 (mid continuous-session, a KR trading day)


def _malaise_assessment() -> DisclosureAssessment:
    """A DART assessment carrying an immediate-liquidation category (delisting = block grade)."""
    worst = DisclosureClassification(
        category="delisting", severity=-90, matched_keyword="상장폐지", block_entry=True, warn=True,
    )
    return DisclosureAssessment(
        block_entry=True, min_severity=-90, n_filings=1, worst=worst, categories=["delisting"],
    )


def _clean_assessment() -> DisclosureAssessment:
    """A DART assessment with no malaise category (a benign filing) -> must NEVER invalidate."""
    return DisclosureAssessment(
        block_entry=False, min_severity=0, n_filings=1, worst=None, categories=["neutral"],
    )


class _StubDisclosureSource:
    """DatedDisclosureSource seam stub: returns a FIXED assessment for the target symbol, None else.

    Mirrors DartDisclosureProvider.get_assessment(symbol, *, bgn_de, end_de) shape faithfully — the
    real provider window is injected the same way (principle A: full contract, not a partial mock).
    """

    def __init__(self, assessment: DisclosureAssessment | None, *, symbol: str = SYM) -> None:
        self._assessment = assessment
        self._symbol = symbol
        self.calls: list[tuple[str, str, str]] = []

    def get_assessment(
        self, symbol: str, *, bgn_de: str, end_de: str
    ) -> DisclosureAssessment | None:
        self.calls.append((symbol, bgn_de, end_de))
        return self._assessment if symbol == self._symbol else None


def _monitor(assessment: DisclosureAssessment | None, *, symbol: str = SYM) -> NewsDisclosureMonitor:
    # interval 0 = every priced tick polls (deterministic test); production uses 300s.
    return NewsDisclosureMonitor(
        provider=_StubDisclosureSource(assessment, symbol=symbol),
        kst_date_fn=lambda now: now.strftime("%Y%m%d"),
        interval_sec=0.0,
    )


def _rt(tmp_path, *, price: float):
    holdings_box = {"rows": [_balance_row(SYM, 10)]}
    price_box = {"price": price}
    http = httpx.Client(transport=_router(holdings_box=holdings_box, price_box=price_box))
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    return runtime, build_order_runtime(runtime)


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


# --------------------------- parity: live verdict == shadow verdict (same SSOT) ---------------------------


def test_parity_verdict_identical_on_same_assessment():
    """The pure judgment function is the single SSOT both paths call. Same assessment + params ->
    identical verdict (shadow and live cannot diverge because there is one function)."""
    params = NewsInvalidationParams()
    malaise = _malaise_assessment()
    v_malaise = evaluate_news_invalidation(malaise, params)
    assert v_malaise.invalidated is True
    assert v_malaise.reason_token == "news_invalidation:delisting"

    clean = _clean_assessment()
    v_clean = evaluate_news_invalidation(clean, params)
    assert v_clean.invalidated is False

    # no-data (unpolled / poll-failed) never invalidates (tri-state honest).
    assert evaluate_news_invalidation(None, params).invalidated is False


def test_parity_shadow_and_live_agree_on_malaise(tmp_path):
    """Drive BOTH a shadow book and the live loop over the same malaise assessment: both liquidate
    the position (shadow via _force_full_exit, live via _submit_market_sell) — same trigger, same
    outcome (position gone)."""
    # --- shadow ---
    shadow = ShadowBook(
        tmp_path / "shadow", run_id="counterfactual-20260629010000-nv01",
        risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW,
        news_invalidation_params=NewsInvalidationParams(),
    )
    shadow.consider_entry(
        _cand(), PriceSnapshot(symbol=SYM, ts_iso=NOW, price=_ENTRY),
        would_trigger=True, now=_KST,
    )
    assert _pos(shadow, SYM) is not None
    shadow.consider_news_invalidation(
        SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=_HELD),
        _malaise_assessment(), now=_KST,
    )
    assert _pos(shadow, SYM) is None  # shadow liquidated on the malaise disclosure

    # --- live ---
    runtime, rt = _rt(tmp_path / "live", price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    rep = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_malaise_assessment()),
    )
    assert rep.exits_submitted == 1
    assert rep.exit_submissions[SYM].submitted is True


# --------------------------- firing: live full-exit + correct reason label ---------------------------


def test_live_news_invalidation_fires_full_exit(tmp_path):
    """Held position + malaise disclosure on a priced tick -> ONE market SELL, action full_exit,
    reason 'news_invalidation' (the exit_reason_map-registered token -> NEWS_INVALIDATION FINAL)."""
    runtime, rt = _rt(tmp_path, price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    rep = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_malaise_assessment()),
    )
    assert rep.exits_submitted == 1
    sub = rep.exit_submissions[SYM]
    assert sub.submitted is True and sub.action == "full_exit"
    assert sub.reason == "news_invalidation"
    assert rep.manage_evals[SYM].reason == "news_invalidation"


# --------------------------- no-fire preservation: byte-behaviour unchanged ---------------------------


def test_no_fire_without_monitor(tmp_path):
    """news_monitor=None (unwired / DART_API_KEY absent) -> no poll, no fire (byte-identical)."""
    runtime, rt = _rt(tmp_path, price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    rep = order_tick(runtime, rt, managed, ledger=ledger, now=_KST)  # no news_monitor
    assert rep.exits_submitted == 0
    assert SYM in managed


def test_no_fire_on_clean_disclosure(tmp_path):
    """A benign (no-malaise) disclosure -> verdict.invalidated False -> no fire, position held."""
    runtime, rt = _rt(tmp_path, price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    rep = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_clean_assessment()),
    )
    assert rep.exits_submitted == 0
    assert SYM in managed


def test_no_fire_for_disclosure_on_other_symbol(tmp_path):
    """The monitor returns None for a non-held symbol's poll -> no_data -> no fire (held symbol only
    is polled; a disclosure on an UNHELD symbol never touches the position)."""
    runtime, rt = _rt(tmp_path, price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    # provider only has a malaise assessment for a DIFFERENT symbol -> get_assessment(SYM) = None.
    rep = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_malaise_assessment(), symbol="000660"),
    )
    assert rep.exits_submitted == 0
    assert SYM in managed


def test_disabled_params_never_fire(tmp_path):
    """NewsInvalidationParams(enabled=False) -> verdict 'disabled' -> no fire even on malaise."""
    runtime, rt = _rt(tmp_path, price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    monitor = _monitor(_malaise_assessment())
    rep = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=monitor,
        news_invalidation_params=NewsInvalidationParams(enabled=False),
    )
    assert rep.exits_submitted == 0
    assert SYM in managed


# --------------------------- double-SELL exclusion: contention with stop / working SELL ---------------------------


def test_single_sell_when_stop_hit_preempts_news(tmp_path):
    """Price BELOW the stop -> manage() returns FULL_EXIT (stop_hit) FIRST; the news path is only
    reached when manage did NOT exit (exit_sub None). So a stop-hit tick submits EXACTLY ONE SELL,
    labelled stop_hit — the news check must not add a second SELL."""
    runtime, rt = _rt(tmp_path, price=69000.0)  # < stop 70000 -> synthetic stop fires
    ledger = LoopLedger()
    managed = {SYM: _position()}
    rep = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_malaise_assessment()),
    )
    assert rep.exits_submitted == 1  # exactly one SELL (no double)
    assert rep.manage_evals[SYM].reason == "stop_hit"


def test_no_fire_when_working_sell_exists(tmp_path):
    """A working SELL already in flight for the symbol -> the news path is skipped (has_working_sell
    guard, same dedup discipline as anticipatory) so no second SELL is submitted this tick."""
    runtime, rt = _rt(tmp_path, price=_HELD)
    ledger = LoopLedger()
    managed = {SYM: _position()}
    # first tick: news fires a SELL -> that SELL is now working (non-terminal in the OSM).
    order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_malaise_assessment()),
    )
    # second tick same session: the working SELL exists -> news must NOT re-fire (no double-sell).
    rep2 = order_tick(
        runtime, rt, managed, ledger=ledger, now=_KST,
        news_monitor=_monitor(_malaise_assessment()),
    )
    assert rep2.exits_submitted == 0
