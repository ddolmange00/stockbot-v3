"""R7-D2/D5 — shadow_trade_summary SSOT (로더·요약).

E2E(실 로직·mock 0): ShadowBook 이 counterfactual 파티션에 trade_events 기록 → load_shadow_closed_trades →
summarize_shadow_trades. /pnl 커맨드·일일 digest 가 이 요약을 공유(이원화 금지).
"""
from __future__ import annotations

from stockbot.learning.measurement.shadow_trade_summary import (
    load_shadow_closed_trades,
    load_shadow_closed_trades_with_malformed,
    summarize_shadow_trades,
)


def test_offline_no_partition_is_empty(tmp_path):
    """봇 미가동(파티션 부재) → 빈 리스트 → 요약 0(offline-honest·가짜 0 아님)."""
    assert load_shadow_closed_trades(tmp_path / "counterfactual") == []
    s = summarize_shadow_trades([])
    assert s.n_closed == 0 and s.n_open == 0 and s.by_strategy == ()
    assert s.total_gross_krw == 0.0
    assert s.win_rate is None and s.avg_gross_r is None
    # 빈 집합 = net 미완전 → net_available False, net_* 필드 None(partial 을 net 으로 오표시 금지)
    assert s.net_available is False
    assert s.total_net_krw is None and s.avg_net_r is None
    assert s.net_wins is None and s.net_losses is None and s.net_win_rate is None


def test_malformed_lines_are_counted_without_breaking_legacy_callers(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    (log_dir / "trade_events.jsonl").write_text(
        "{broken json\nnull\n{}\n",
        encoding="utf-8",
    )

    assert load_shadow_closed_trades(log_dir) == []
    trades, malformed = load_shadow_closed_trades_with_malformed(log_dir)
    assert trades == []
    assert malformed == 3


def test_exit_reason_distribution_empty():
    from stockbot.learning.measurement.shadow_trade_summary import exit_reason_distribution
    assert exit_reason_distribution([]) == {}


def test_mfe_mae_summary_empty():
    from stockbot.learning.measurement.shadow_trade_summary import mfe_mae_summary
    s = mfe_mae_summary([])
    assert s["n_with_excursions"] == 0 and s["mean_mfe_r"] is None
