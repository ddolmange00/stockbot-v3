"""STR-8 주간 회고 producer — 손실 4분류 · 준수율 · 스코어보드 · 강제 의제 · 판정 창.

네트워크·LLM 0. ClosedTrade 계약 객체를 직접 조립해 분류 규칙만 검증한다.
"""
from __future__ import annotations

from datetime import date, datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.learning.measurement import weekly_review as wr
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    ClosedTrade,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    PnlAttribution,
    TradeFill,
    TradeSide,
    TradeStatus,
)

_KST = ZoneInfo("Asia/Seoul")


def _trade(
    trade_id: str,
    *,
    setup: str = "SWING_BREAKOUT",
    net_r: float = -0.5,
    net_krw: float = -50_000.0,
    exit_reason: ExitReason = ExitReason.PROTECTIVE_STOP_HIT,
    exit_day: str = "2026-09-09",
    final_stop: float = 95_000.0,
) -> ClosedTrade:
    entry = EntrySnapshot(
        trade_id=trade_id,
        symbol="005930",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts="2026-09-08T00:30:00+00:00",
        target_qty=10,
        entry_avg_fill_price_krw=100_000.0,
        initial_stop_price_krw=95_000.0,
        initial_risk_per_share_krw=5_000.0,
        setup_archetype=setup,
        strategy_id="S04_swing_breakout",
    )
    return ClosedTrade(
        entry=entry,
        status=TradeStatus.CLOSED,
        outcome=ClosedOutcome(
            exit_reason=exit_reason,
            exit_tier=ExitTier.FINAL,
            closed_qty=10,
            exit_decision_ts=f"{exit_day}T05:00:00+00:00",
            exit_avg_fill_price_krw=95_000.0,
            final_stop_price_krw=final_stop,
            risk_per_share=5_000.0,
            planned_risk_per_share=5_000.0,
            pnl=PnlAttribution(
                realized_gross_pnl_krw=net_krw,
                realized_net_pnl_krw=net_krw,
                realized_r_multiple=net_r,
            ),
        ),
        fills=(
            TradeFill(side=TradeSide.LONG, qty=10, price_krw=100_000.0,
                      ts="2026-09-08T00:30:00+00:00"),
            TradeFill(side=TradeSide.LONG, qty=10, price_krw=95_000.0,
                      ts=f"{exit_day}T05:00:00+00:00"),
        ),
    )


def test_review_period_is_the_iso_week_that_just_closed() -> None:
    # 2026-09-20 = 일요일. 회고 구간은 그 주 월~일이다(다음 주로 넘기지 않는다).
    assert wr.review_period(date(2026, 9, 20)) == (date(2026, 9, 14), date(2026, 9, 20))
    assert wr.iso_week_key(date(2026, 9, 20)) == "2026-W38"


def test_monthly_decision_window_is_the_first_sunday() -> None:
    assert wr.monthly_decision_window(date(2026, 9, 6))["is_window"] is True
    assert wr.monthly_decision_window(date(2026, 9, 13))["is_window"] is False
    assert wr.monthly_decision_window(date(2026, 9, 13))["first_sunday"] == "2026-09-06"


def test_excluded_exit_reasons_go_to_the_data_defect_bucket() -> None:
    """측정 제외 사유(§11)는 규칙 판정 3통에 섞이지 않는다."""
    losses = wr.classify_losses([
        _trade("t1", exit_reason=ExitReason.DATA_STALE_FORCED_EXIT),
    ])
    assert losses["counts"][wr.BUCKET_DATA_DEFECT] == 1
    assert losses["counts"][wr.BUCKET_RULE_VIOLATION] == 0
    assert losses["eligible_total"] == 0
    assert losses["compliance_rate"] is None       # 표본 0 = 준수율 없음(100% 아님)


def test_a_loss_beyond_the_risk_budget_is_a_rule_violation() -> None:
    losses = wr.classify_losses([_trade("t1", net_r=-1.8)])
    row = losses["buckets"][wr.BUCKET_RULE_VIOLATION][0]
    assert row["reasons"] == [wr.VIOLATION_RISK_BUDGET]
    assert losses["compliance_rate"] == 0.0


def test_a_lowered_stop_is_a_rule_violation() -> None:
    """§7 불변식: 롱 스탑은 올릴 수만 있다. 최종 스탑 < 진입 스탑 = 집행이 명세를 어긴 것."""
    losses = wr.classify_losses([_trade("t1", final_stop=90_000.0)])
    assert losses["buckets"][wr.BUCKET_RULE_VIOLATION][0]["reasons"] == [wr.VIOLATION_STOP_LOWERED]


def test_a_raised_stop_and_a_normal_loss_are_variance_not_violation() -> None:
    losses = wr.classify_losses([_trade("t1", final_stop=97_000.0, net_r=-0.6)])
    assert losses["counts"][wr.BUCKET_RULE_VIOLATION] == 0
    assert losses["counts"][wr.BUCKET_NORMAL_VARIANCE] == 1
    assert losses["compliance_rate"] == 1.0


def test_a_repeating_negative_setup_becomes_rule_wrong_only_with_enough_sample() -> None:
    two = [_trade("t1", net_r=-0.5), _trade("t2", net_r=-0.5)]
    assert wr.classify_losses(two)["counts"][wr.BUCKET_RULE_WRONG] == 0   # n<3 = 분산

    three = [*two, _trade("t3", net_r=-0.5)]
    losses = wr.classify_losses(three)
    assert losses["counts"][wr.BUCKET_RULE_WRONG] == 3
    assert losses["negative_setups"] == ["SWING_BREAKOUT"]


def test_scoreboard_stays_silent_without_a_sample() -> None:
    board = wr.hypothesis_scoreboard([])
    assert board["sample"] == 0
    assert "표본 부족" in board["blank_reason"]
    assert board["by_setup"] == []


def test_scoreboard_groups_by_setup_and_strategy() -> None:
    board = wr.hypothesis_scoreboard([_trade("t1", net_r=-0.5), _trade("t2", net_r=1.5)])
    assert board["by_setup"] == [
        {"key": "SWING_BREAKOUT", "n": 2, "net_r_sum": 1.0, "net_r_avg": 0.5, "wins": 1}
    ]
    assert board["by_strategy"][0]["key"] == "S04_swing_breakout"


def test_build_weekly_review_lifts_expired_accumulate_reviews_into_forced_agenda(tmp_path) -> None:
    from stockbot.shared.paths import holding_events_path
    from stockbot.shared.utils.atomic_json import write_json

    state_dir = tmp_path / "state"
    write_json(holding_events_path(state_dir), {
        "schema_version": "holding_events.v1",
        "symbols": ["005930"],
        "axes": {
            "accumulate_review": {"status": "LIVE", "rows": [
                {"symbol": "005930", "next_review_at": "2026-08-01", "due": True,
                 "hard_due": False},
                {"symbol": "000660", "next_review_at": "2026-12-01", "due": False,
                 "hard_due": False},
            ]},
        },
    })
    review = wr.build_weekly_review(
        trades=[_trade("t1", net_r=-1.8, exit_day="2026-09-16")],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        state_dir=state_dir,
        observe_dir=tmp_path / "observe",
        nominal_equity_krw=20_000_000.0,
        today=date(2026, 9, 20),
    )
    assert review["schema_version"] == "weekly_review.v1"
    assert review["period"] == {"start": "2026-09-14", "end": "2026-09-20"}
    assert review["loss_classification"]["counts"][wr.BUCKET_RULE_VIOLATION] == 1
    kinds = [row["kind"] for row in review["forced_agenda"]]
    assert kinds == ["accumulate_review_due"]
    assert "005930" in review["forced_agenda"][0]["detail"]
    # 규칙 변경은 제안까지만 — 이 산출은 어떤 파라미터도 바꾸지 않는다.
    assert all(row["status"] == "PROPOSED_ONLY" for row in review["rule_change_proposals"])
    assert review["portfolio"]["status"] == "OFFLINE"        # 토스 스냅샷 없음 = 정직


def test_trades_outside_the_week_are_not_counted(tmp_path) -> None:
    review = wr.build_weekly_review(
        trades=[_trade("t1", exit_day="2026-09-01")],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        state_dir=tmp_path / "state",
        observe_dir=tmp_path / "observe",
        nominal_equity_krw=None,
        today=date(2026, 9, 20),
    )
    assert review["loss_classification"]["closed_total"] == 0


def test_refresh_writes_one_file_per_week(tmp_path) -> None:
    review = wr.refresh_weekly_review(
        learning_dir=tmp_path / "learning",
        ledger_partition_dir=tmp_path / "ledger" / "counterfactual",
        state_dir=tmp_path / "state",
        observe_dir=tmp_path / "observe",
        nominal_equity_krw=None,
        now=datetime(2026, 9, 20, 10, 0, tzinfo=_KST),
    )
    dest = tmp_path / "learning" / "weekly_review" / "2026-09-20.json"
    assert dest.is_file()
    assert review["week"] == "2026-W38"


def test_telegram_summary_quotes_the_artifact(tmp_path) -> None:
    review = wr.build_weekly_review(
        trades=[_trade("t1", net_r=-1.8, exit_day="2026-09-02")],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        state_dir=tmp_path / "state",
        observe_dir=tmp_path / "observe",
        nominal_equity_krw=20_000_000.0,
        today=date(2026, 9, 6),
    )
    message = wr.format_weekly_review_message(review)
    assert "주간 회고" in message
    assert "월간 판정 창" in message       # 2026-09-06 = 9월 첫 일요일
    assert "규칙 준수율 0.0%" in message


@pytest.mark.parametrize("day", [date(2026, 9, 14), date(2026, 9, 20)])
def test_period_boundaries_are_inclusive(day) -> None:
    start, end = wr.review_period(date(2026, 9, 20))
    assert start <= day <= end


def test_a_profitable_trade_that_lowered_its_stop_still_counts_as_a_violation() -> None:
    """준수율은 **결과가 아니라 집행**을 센다 — 운 좋게 이긴 위반을 빼면 점검 장치가 눈을 감는다."""
    losses = wr.classify_losses([
        _trade("t1", net_r=2.0, net_krw=100_000.0, final_stop=90_000.0,
               exit_reason=ExitReason.TAKE_PROFIT),
    ])
    assert losses["loss_total"] == 0                      # 손실 통은 비어 있다
    assert losses["counts"][wr.BUCKET_RULE_VIOLATION] == 0
    assert losses["violation_total"] == 1                 # 위반은 전수 판정에서 잡힌다
    assert losses["violations"][0]["reasons"] == [wr.VIOLATION_STOP_LOWERED]
    assert losses["compliance_rate"] == 0.0
    assert losses["action_items"][0]["trade_id"] == "t1"


def test_compliance_rate_mixes_winning_and_losing_violations() -> None:
    losses = wr.classify_losses([
        _trade("t1", net_r=2.0, net_krw=100_000.0, final_stop=90_000.0,
               exit_reason=ExitReason.TAKE_PROFIT),      # 수익 + 위반
        _trade("t2", net_r=-0.4, final_stop=97_000.0),   # 손실 + 준수
    ])
    assert losses["eligible_total"] == 2
    assert losses["violation_total"] == 1
    assert losses["compliance_rate"] == 0.5


def test_forced_agenda_says_the_tranche_halt_is_not_enforced(tmp_path) -> None:
    """§7-2 '신규 트랜치 매수 정지'는 미배선이다 — 집행되는 것처럼 적지 않는다."""
    from stockbot.shared.paths import holding_events_path
    from stockbot.shared.utils.atomic_json import write_json

    state_dir = tmp_path / "state"
    write_json(holding_events_path(state_dir), {
        "schema_version": "holding_events.v1",
        "symbols": ["005930"],
        "axes": {
            "accumulate_review": {"status": "LIVE", "rows": [
                {"symbol": "005930", "next_review_at": "2026-08-01", "due": True,
                 "hard_due": False},
            ]},
        },
    })
    review = wr.build_weekly_review(
        trades=[],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        state_dir=state_dir,
        observe_dir=tmp_path / "observe",
        nominal_equity_krw=None,
        today=date(2026, 9, 20),
    )
    row = review["forced_agenda"][0]
    assert row["enforced"] is False
    assert "미배선" in row["detail"] and "수동 판단" in row["detail"]
    assert all(item["enforced"] is False for item in review["forced_agenda"])


def test_refresh_without_now_uses_the_kst_clock(monkeypatch, tmp_path) -> None:
    """tz 없는 로컬 시계를 쓰면 다른 tz 호스트에서 전 주 파일을 덮어쓴다."""
    seen = {}

    class _Clock(datetime):
        @classmethod
        def now(cls, tz=None):
            seen["tz"] = tz
            return datetime(2026, 9, 20, 10, 0, tzinfo=_KST)

    monkeypatch.setattr(wr, "datetime", _Clock)
    wr.refresh_weekly_review(
        learning_dir=tmp_path / "learning",
        ledger_partition_dir=tmp_path / "ledger" / "counterfactual",
        state_dir=tmp_path / "state",
        observe_dir=tmp_path / "observe",
        nominal_equity_krw=None,
    )
    assert seen["tz"] is not None and str(seen["tz"]) == "Asia/Seoul"
