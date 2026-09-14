"""Golden tests for run_enrichers (U2) — byte-identical to the prior inline if-chain.

Each enrich_* is patched to return a single marker == its toggle name, so the resulting ``votes``
list is exactly the toggle names of the enrichers that ran, IN TABLE ORDER. That lets us assert the
gates (toggle / intraday-cap / provider-presence / news_now / factor-OR) and the order and the
partial-failure semantics precisely.
"""
from __future__ import annotations

from datetime import datetime

import pytest

from stockbot.strategies.engine_registry import EngineToggleConfig
from stockbot.strategies.signals.enrich import enrich_runner
from stockbot.strategies.signals.enrich.enrich_runner import (
    ENRICH_RUNNERS,
    EnrichContext,
    run_enrichers,
)

# enrich function name → the toggle name its table row uses (function name ≠ toggle name for several)
_FN_TO_TOGGLE = {
    "enrich_supply_short": "supply_short",
    "enrich_news": "news_velocity",
    "enrich_intraday": "intraday_signals",
    "enrich_obi": "order_book_imbalance",
    "enrich_broker_flow": "broker_flow",
    "enrich_foreign_member": "foreign_member",
    "enrich_sector": "sector_rs",
    "enrich_rs_rating": "rs_rating",
    "enrich_factor_momentum": "factor_momentum",
    "enrich_fundamentals": "fundamentals",
    "enrich_disclosure": "dart_disclosure",
    "enrich_credit_balance": "credit_balance",
}

_TABLE_ORDER = [name for name, _capped, _run in ENRICH_RUNNERS]


def _patch_all(monkeypatch) -> None:
    """Every enrich_* returns [<its toggle name>] (late-bound global lookup → monkeypatchable)."""
    for fn, toggle in _FN_TO_TOGGLE.items():
        monkeypatch.setattr(enrich_runner, fn, (lambda t: lambda *a, **k: [t])(toggle))


def _ctx(**over) -> EnrichContext:
    base = {
        "symbol": "005930", "trading_date": "20260605", "news_now": datetime(2026, 6, 5, 9, 0),
        "intraday_eligible": True, "supply": "P", "short": "P", "news": "P", "intraday": "P",
        "order_book": "P", "broker": "P", "foreign_member": "P", "sector_rs": "P", "rs_rating": "P",
        "residual_momentum": "P", "dynamic_momentum": "P", "fundamentals": "P", "disclosure": "P",
        "credit": "P",
    }
    base.update(over)
    return EnrichContext(**base)


def test_all_enabled_runs_every_enricher_in_table_order(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(), None)
    assert votes == _TABLE_ORDER  # all 12, in declared order


def test_toggle_disables_named_enrichers(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(), EngineToggleConfig(disabled=frozenset({"sector_rs", "news_velocity"})))
    assert votes == [n for n in _TABLE_ORDER if n not in {"sector_rs", "news_velocity"}]


def test_expensive_provider_cap_gates_intraday_and_krx_families(monkeypatch) -> None:
    _patch_all(monkeypatch)
    capped = {name for name, capped, _ in ENRICH_RUNNERS if capped}
    assert capped == {
        "supply_short",
        "intraday_signals",
        "order_book_imbalance",
        "broker_flow",
        "foreign_member",
    }
    votes: list = []
    run_enrichers(votes, _ctx(intraday_eligible=False), None)
    assert votes == [n for n in _TABLE_ORDER if n not in capped]


def test_absent_provider_skips_that_enricher_but_supply_short_has_no_gate(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(sector_rs=None, credit=None), None)
    assert "sector_rs" not in votes and "credit_balance" not in votes
    # supply_short is the ONE branch with no provider-presence gate (enrich_supply_short handles None)
    votes2: list = []
    run_enrichers(votes2, _ctx(supply=None, short=None), None)
    assert "supply_short" in votes2


def test_news_requires_news_now(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(news_now=None), None)
    assert "news_velocity" not in votes


def test_factor_momentum_or_gate(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(residual_momentum=None), None)  # dynamic still set → runs
    assert "factor_momentum" in votes
    votes2: list = []
    run_enrichers(votes2, _ctx(residual_momentum=None, dynamic_momentum=None), None)  # both None → skip
    assert "factor_momentum" not in votes2


def test_partial_failure_keeps_votes_accumulated_before_it(monkeypatch) -> None:
    """A raising enricher does NOT lose the votes added before it — run_enrichers extends in place,
    so the caller's soft-enrichment try/except (in run_scan) keeps them (original behavior)."""
    _patch_all(monkeypatch)

    def _boom(*a, **k):
        raise RuntimeError("boom")

    monkeypatch.setattr(enrich_runner, "enrich_intraday", _boom)  # 3rd row
    votes: list = []
    with pytest.raises(RuntimeError):
        run_enrichers(votes, _ctx(), None)
    # supply_short (1st) + news_velocity (2nd) ran before intraday_signals (3rd) → kept
    assert votes == ["supply_short", "news_velocity"]


def test_production_mode_records_failure_and_runs_later_independent_enrichers(monkeypatch) -> None:
    _patch_all(monkeypatch)

    def _boom(*_args, **_kwargs):
        raise RuntimeError("boom")

    monkeypatch.setattr(enrich_runner, "enrich_intraday", _boom)
    votes: list = []
    errors = []

    run_enrichers(votes, _ctx(), None, errors=errors)

    assert [error.enricher_name for error in errors] == ["intraday_signals"]
    assert "news_velocity" in votes
    assert "fundamentals" in votes
    assert "dart_disclosure" in votes
    assert "intraday_signals" not in votes


# --------------------------------------------------------------------------- #
# 신선도 한계선 (2026-07-21) — stale 데이터가 진입 기하를 고르지 못하게
# --------------------------------------------------------------------------- #

class _StaleShortProvider:
    """마지막 공시가 아주 오래된 공매도 provider(공시 중단 시뮬)."""

    def __init__(self, as_of: str) -> None:
        self._as_of = as_of

    def get_short_balances(self, symbol, trading_date):
        from stockbot.strategies.signals.flow_signals.short_interest import ShortBalanceDay
        # cover_meets 가 성립하도록 급감 시계열(신호 자체는 발화 조건 충족)
        return [
            ShortBalanceDay(date="20260601", short_ratio_pct=2.0, balance_qty=1_000_000.0),
            ShortBalanceDay(date=self._as_of, short_ratio_pct=0.5, balance_qty=250_000.0),
        ]


def test_stale_short_data_does_not_vote():
    """공시가 끊겨 12일(연휴 버퍼 포함 상한)을 넘긴 잔고는 신호를 내지 않는다.

    이 신호는 SCREENER_SHORT_SQUEEZE_SETUP → T01_OPEN_UPSIDE(시가 상방 추격) 로 **진입 기하를
    고른다**. 묵은 잔고로 "스퀴즈 임박"을 판정하면 오늘의 진입 계획이 옛 사실 위에 세워진다.
    """
    from stockbot.strategies.signals.enrich.flow import enrich_supply_short

    votes = enrich_supply_short(
        "005930", "2026-07-21",
        short_provider=_StaleShortProvider("20260701"),  # 20일 경과
    )
    assert votes == [], "20일 묵은 공매도 잔고가 신호를 냈다 — stale 을 정상으로 강등"


def test_fresh_short_data_still_votes():
    """정상 공시 지연(실측 T+6)은 그대로 통과해야 한다 — 게이트가 정상 신호를 죽이면 안 된다."""
    from stockbot.strategies.signals.enrich.flow import enrich_supply_short

    votes = enrich_supply_short(
        "005930", "2026-07-21",
        short_provider=_StaleShortProvider("20260715"),  # 6일 = 실측 정상 주기
    )
    assert votes, "정상 공시 주기(T+6) 데이터가 차단됐다 — 게이트가 너무 빡빡"


def test_unparsable_as_of_does_not_block():
    """날짜 파싱 불가 = 판정 불가 → 막지 않는다(기존 거동 보존·조용한 차단 금지)."""
    from stockbot.strategies.signals.enrich.flow import _too_stale

    assert _too_stale(None, "2026-07-21", 6) is False
    assert _too_stale("garbage", "2026-07-21", 6) is False


def test_future_dated_data_is_not_silently_dropped():
    """미래 날짜는 신선도 문제가 아니라 별개 데이터 결함 — 여기서 삼키면 원인이 가려진다."""
    from stockbot.strategies.signals.enrich.flow import _too_stale

    assert _too_stale("20260801", "2026-07-21", 6) is False
