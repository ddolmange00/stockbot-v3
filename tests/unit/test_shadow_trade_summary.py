"""R7-D2/D5 — shadow_trade_summary SSOT (로더·요약).

E2E(실 로직·mock 0): ShadowBook 이 counterfactual 파티션에 trade_events 기록 → load_shadow_closed_trades →
summarize_shadow_trades. /pnl 커맨드·일일 digest 가 이 요약을 공유(이원화 금지).
"""
from __future__ import annotations

import dataclasses as _dc
from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.measurement.shadow_trade_summary import (
    entry_date,
    load_shadow_closed_trades,
    load_shadow_closed_trades_with_malformed,
    summarize_shadow_trades,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN = "counterfactual-20260626010000-ab12"


def _cand(symbol="005930", *, stop=70000.0, playbook="INTRADAY_ORB") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=stop,
    )


def _snap(symbol="005930", *, price=72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _partition(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    return log_dir, ShadowBook(log_dir, run_id=_RUN)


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


def test_closed_loss_trade_summarized(tmp_path):
    """진입 후 stop-out 전량 청산 → 1 청산·1 loss·gross<0·전략 버킷 1개 + persisted net 노출."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # 69000<stop 70000 → stop_hit
    trades = load_shadow_closed_trades(_log_dir)
    s = summarize_shadow_trades(trades)
    assert s.n_closed == 1
    assert s.losses == 1 and s.wins == 0
    assert s.total_gross_krw < 0
    assert len(s.by_strategy) == 1
    assert s.by_strategy[0].n == 1
    # net 노출: 청산 1건 전부 net 보유 → net_available True, net 필드 채워짐
    assert s.net_available is True
    assert s.net_losses == 1 and s.net_wins == 0
    # 손실이라 net 은 gross 보다 비용만큼 더 나쁨(net < gross < 0)
    assert s.total_net_krw is not None and s.total_net_krw < s.total_gross_krw < 0
    assert s.avg_net_r is not None and s.avg_net_r < s.avg_gross_r < 0
    b = s.by_strategy[0]
    assert b.net_win_rate == 0.0 and b.total_net_krw is not None and b.avg_net_r is not None


def _strip_net(t):
    """실 ClosedTrade 에서 net 만 제거(legacy pre-cost 원장 재현) — frozen dc.replace."""
    lp = _dc.replace(t.outcome.pnl, realized_net_pnl_krw=None, realized_r_multiple=None)
    return _dc.replace(t, outcome=_dc.replace(t.outcome, pnl=lp))


def test_mixed_net_population_suppresses_net(tmp_path):
    """mixed(net 일부 결측) → net_available False + 집계·버킷 net 전부 None(partial net 오표시 금지).

    quant-review F4: 기존 테스트는 empty→False·all-net→True 만 덮어 핵심 honesty 분기
    (legacy/mixed→False)가 미고정이었다. 이 락이 부분 net 누출 회귀를 잡는다."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    real = load_shadow_closed_trades(_log_dir)[0]
    legacy = _strip_net(real)  # net 없는 legacy 1건 합성
    s = summarize_shadow_trades([real, legacy])
    assert s.n_closed == 2
    assert s.net_available is False          # 하나라도 net 결측 → 전역 False
    assert s.total_net_krw is None and s.avg_net_r is None
    assert s.net_wins is None and s.net_losses is None and s.net_win_rate is None
    assert all(b.total_net_krw is None and b.avg_net_r is None for b in s.by_strategy)
    assert s.total_gross_krw is not None      # gross 는 정상(2건 집계)


def test_net_reads_persisted_attribution_without_recompute(tmp_path):
    """net = gross - (commission + STT) 를 원장 attribution 에서 직독(재계산 금지) 증명.

    summary 의 total_gross - total_net 이 청산 시 영속된 commission+STT 와 byte 수준으로 일치하고,
    avg_net_r 이 attribution 의 realized_r_multiple 과 같아야 한다(비용 재계산이면 rate 드리프트로 갈림).
    """
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    trades = load_shadow_closed_trades(_log_dir)
    s = summarize_shadow_trades(trades)
    pnl = trades[0].outcome.pnl
    assert pnl is not None
    assert s.total_gross_krw - s.total_net_krw == round(
        pnl.commission_krw + pnl.securities_transaction_tax_krw, 2
    )
    assert s.avg_net_r == round(pnl.realized_r_multiple, 4)


def test_mexcursions_closed_trade_has_mae(tmp_path):
    """M-excursions E2E: 진입 후 dip→stop-out 청산 → outcome.excursions 에 MAE(low_water) 산출."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=70500.0), now=_NOW)   # HOLD·low_water=70500
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)   # <stop → stop-out(low 69000)
    trades = load_shadow_closed_trades(_log_dir)
    closed = [t for t in trades if t.outcome is not None]
    assert len(closed) == 1
    ex = closed[0].outcome.excursions
    assert ex is not None                      # 구 None 아님 = 배선 확인
    assert ex.mae_pct < 0                       # 진입가 아래로 하락(MAE)
    assert ex.mae_r is not None and ex.mae_r <= -1.0   # (69000-72000)/2000 = -1.5R
    assert ex.mfe_pct == 0.0 and ex.mfe_r == 0.0       # 진입가 위로 안 올랐음


def test_exit_reason_distribution(tmp_path):
    """M-book: 청산 사유별 분포 — stop-out 1건이면 {STOP사유:1}·합=n_closed. OPEN 은 제외."""
    from stockbot.learning.measurement.shadow_trade_summary import exit_reason_distribution
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand("005930"), _snap("005930", price=72000.0),
                        would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap("005930", price=69000.0), now=_NOW)  # stop-out
    book.consider_entry(_cand("000660"), _snap("000660", price=72000.0),
                        would_trigger=True, now=_NOW)  # OPEN (미청산)
    trades = load_shadow_closed_trades(_log_dir)
    dist = exit_reason_distribution(trades)
    assert sum(dist.values()) == 1  # closed 1건만(OPEN 제외)
    assert all(isinstance(k, str) and v > 0 for k, v in dist.items())


def test_exit_reason_distribution_empty():
    from stockbot.learning.measurement.shadow_trade_summary import exit_reason_distribution
    assert exit_reason_distribution([]) == {}


def test_mfe_mae_summary(tmp_path):
    """M-book MFE/MAE 집계 — excursions 있는 청산 trade 의 mean mfe_r/mae_r(승자반납 진단)."""
    from stockbot.learning.measurement.shadow_trade_summary import mfe_mae_summary
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)   # stop-out·MAE
    trades = load_shadow_closed_trades(_log_dir)
    s = mfe_mae_summary(trades)
    assert s["n_with_excursions"] == 1
    assert s["mean_mae_r"] is not None and s["mean_mae_r"] <= -1.0


def test_mfe_mae_summary_empty():
    from stockbot.learning.measurement.shadow_trade_summary import mfe_mae_summary
    s = mfe_mae_summary([])
    assert s["n_with_excursions"] == 0 and s["mean_mfe_r"] is None


def test_open_trade_counted_but_not_closed(tmp_path):
    """미청산 포지션 → n_open 카운트·n_closed 미포함(round-trip 오염 차단)."""
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    trades = load_shadow_closed_trades(_log_dir)
    s = summarize_shadow_trades(trades)
    assert s.n_open == 1 and s.n_closed == 0


def test_entry_date_attribution(tmp_path):
    _log_dir, book = _partition(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    trades = load_shadow_closed_trades(_log_dir)
    assert entry_date(trades[0]) == "2026-06-26"
