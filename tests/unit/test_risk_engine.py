"""Tests for RiskEngine (hard blocks + soft penalties) and KillSwitch."""
from __future__ import annotations

import json
from pathlib import Path

from v3_trader.risk.kill_switch import KillSwitch
from v3_trader.risk.models import (
    HardBlockCode,
    PortfolioState,
    RiskContext,
    SoftPenaltyCode,
)
from v3_trader.risk.risk_engine import RiskEngine, RiskParams

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def _portfolio(
    *,
    kill_switch_active: bool = False,
    daily_pnl_pct: float = 0.0,
    open_symbols: frozenset | None = None,
    account_equity: float = 10_000_000.0,
    data_quality_status: str = "OK",
    cumulative_drawdown_pct: float = 0.0,
) -> PortfolioState:
    return PortfolioState(
        kill_switch_active=kill_switch_active,
        daily_pnl_pct=daily_pnl_pct,
        open_symbols=open_symbols if open_symbols is not None else frozenset(),
        account_equity=account_equity,
        data_quality_status=data_quality_status,
        cumulative_drawdown_pct=cumulative_drawdown_pct,
    )


def _ctx(
    *,
    symbol: str = "005930",
    proposed_price: float = 70_000.0,
    proposed_stop_loss: float | None = 68_000.0,
    proposed_qty: int = 10,
    current_spread_pct: float = 0.1,
    volume_ratio: float = 1.5,
    candidate_risk_flags: tuple = (),
    rsi_14: float | None = None,
    is_mtf_aligned: bool = True,
    sector_score: float = 70.0,
) -> RiskContext:
    return RiskContext(
        symbol=symbol,
        proposed_price=proposed_price,
        proposed_stop_loss=proposed_stop_loss,
        proposed_qty=proposed_qty,
        current_spread_pct=current_spread_pct,
        volume_ratio=volume_ratio,
        candidate_risk_flags=candidate_risk_flags,
        rsi_14=rsi_14,
        is_mtf_aligned=is_mtf_aligned,
        sector_score=sector_score,
    )


ENGINE = RiskEngine()


# ---------------------------------------------------------------------------
# Clean-pass baseline
# ---------------------------------------------------------------------------

def test_clean_pass():
    result = ENGINE.evaluate(_ctx(), _portfolio())
    assert result.allowed is True
    assert result.hard_block is None
    assert result.soft_penalties == ()
    assert result.risk_score == 0.0


# ---------------------------------------------------------------------------
# Hard block — 9 cases, each in isolation
# ---------------------------------------------------------------------------

def test_hard_block_kill_switch():
    result = ENGINE.evaluate(_ctx(), _portfolio(kill_switch_active=True))
    assert result.allowed is False
    assert result.hard_block == HardBlockCode.KILL_SWITCH_ON


def test_hard_block_data_stale():
    result = ENGINE.evaluate(_ctx(), _portfolio(data_quality_status="STALE"))
    assert result.hard_block == HardBlockCode.DATA_STALE_OR_CORRUPT


def test_hard_block_data_corrupt():
    result = ENGINE.evaluate(_ctx(), _portfolio(data_quality_status="CORRUPT"))
    assert result.hard_block == HardBlockCode.DATA_STALE_OR_CORRUPT


def test_hard_block_data_warn_is_allowed():
    # WARN is not a hard block
    result = ENGINE.evaluate(_ctx(), _portfolio(data_quality_status="WARN"))
    assert result.allowed is True


def test_hard_block_missing_stop_loss():
    result = ENGINE.evaluate(_ctx(proposed_stop_loss=None), _portfolio())
    assert result.hard_block == HardBlockCode.MISSING_STOP_LOSS


def test_hard_block_stop_loss_above_price():
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=71_000.0), _portfolio()
    )
    assert result.hard_block == HardBlockCode.MISSING_STOP_LOSS


def test_hard_block_stop_loss_equal_price():
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=70_000.0), _portfolio()
    )
    assert result.hard_block == HardBlockCode.MISSING_STOP_LOSS


def test_hard_block_duplicate_position():
    result = ENGINE.evaluate(
        _ctx(symbol="005930"), _portfolio(open_symbols=frozenset({"005930"}))
    )
    assert result.hard_block == HardBlockCode.DUPLICATE_POSITION


def test_hard_block_daily_loss_limit_exact():
    params = RiskParams(daily_loss_limit_pct=2.0)
    engine = RiskEngine(params)
    # exactly at limit → blocked
    result = engine.evaluate(_ctx(), _portfolio(daily_pnl_pct=-2.0))
    assert result.hard_block == HardBlockCode.DAILY_LOSS_LIMIT_REACHED


def test_hard_block_daily_loss_limit_exceeded():
    result = ENGINE.evaluate(_ctx(), _portfolio(daily_pnl_pct=-2.5))
    assert result.hard_block == HardBlockCode.DAILY_LOSS_LIMIT_REACHED


def test_hard_block_daily_loss_limit_not_reached():
    result = ENGINE.evaluate(_ctx(), _portfolio(daily_pnl_pct=-1.99))
    assert result.allowed is True


# ── A3: cumulative drawdown circuit-breaker (peak equity HWM) ──


def test_hard_block_cumulative_drawdown_exact():
    params = RiskParams(cumulative_drawdown_limit_pct=8.0)
    engine = RiskEngine(params)
    result = engine.evaluate(_ctx(), _portfolio(cumulative_drawdown_pct=8.0))  # exactly at limit
    assert result.hard_block == HardBlockCode.CUMULATIVE_DRAWDOWN_LIMIT_REACHED


def test_hard_block_cumulative_drawdown_exceeded():
    result = ENGINE.evaluate(_ctx(), _portfolio(cumulative_drawdown_pct=12.0))
    assert result.hard_block == HardBlockCode.CUMULATIVE_DRAWDOWN_LIMIT_REACHED


def test_hard_block_cumulative_drawdown_not_reached():
    result = ENGINE.evaluate(_ctx(), _portfolio(cumulative_drawdown_pct=7.99))
    assert result.allowed is True


def test_cumulative_drawdown_default_zero_is_inert():
    # 미배선 호출(default 0.0)은 절대 차단하지 않는다(하위호환·equity 미상 inert)
    result = ENGINE.evaluate(_ctx(), _portfolio())  # cumulative_drawdown_pct defaults to 0.0
    assert result.allowed is True


def test_daily_loss_checked_before_cumulative_drawdown():
    # 둘 다 breach면 daily_loss가 먼저(check 순서) — 둘 다 진입차단이라 의미상 동등하나 순서 고정 검증
    result = ENGINE.evaluate(
        _ctx(), _portfolio(daily_pnl_pct=-5.0, cumulative_drawdown_pct=20.0)
    )
    assert result.hard_block == HardBlockCode.DAILY_LOSS_LIMIT_REACHED


def test_hard_block_spread_too_wide():
    result = ENGINE.evaluate(_ctx(current_spread_pct=0.6), _portfolio())
    assert result.hard_block == HardBlockCode.SPREAD_TOO_WIDE


def test_hard_block_spread_at_max_is_allowed():
    result = ENGINE.evaluate(_ctx(current_spread_pct=0.5), _portfolio())
    assert result.allowed is True


def test_hard_block_liquidity_flag():
    result = ENGINE.evaluate(
        _ctx(candidate_risk_flags=("low_liquidity",)), _portfolio()
    )
    assert result.hard_block == HardBlockCode.LIQUIDITY_TOO_LOW


def test_hard_block_rr_below_min():
    result = ENGINE.evaluate(_ctx(), _portfolio(), rr_ratio=1.0)
    assert result.hard_block == HardBlockCode.RR_BELOW_ABSOLUTE_MIN


def test_hard_block_rr_exactly_at_min_allowed():
    result = ENGINE.evaluate(_ctx(), _portfolio(), rr_ratio=1.5)
    assert result.allowed is True


def test_hard_block_rr_none_skipped():
    # rr_ratio=None means check is skipped
    result = ENGINE.evaluate(_ctx(), _portfolio(), rr_ratio=None)
    assert result.allowed is True


def test_hard_block_liquidation_buffer():
    # account_equity=1_000_000, price=70_000, qty=30 → 70_000*30=2_100_000 > equity
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=30),
        _portfolio(account_equity=1_000_000.0),
    )
    assert result.hard_block == HardBlockCode.LIQUIDATION_BUFFER_BAD


def test_hard_block_liquidation_zero_equity():
    result = ENGINE.evaluate(_ctx(), _portfolio(account_equity=0.0))
    assert result.hard_block == HardBlockCode.LIQUIDATION_BUFFER_BAD


def test_hard_block_liquidation_buffer_fine():
    # 10 shares * 70_000 = 700_000 / 10_000_000 = 7% — well within buffer
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=10),
        _portfolio(account_equity=10_000_000.0),
    )
    assert result.allowed is True


# ---------------------------------------------------------------------------
# Hard block priority: kill_switch beats everything else
# ---------------------------------------------------------------------------

def test_hard_block_priority_kill_switch_first():
    result = ENGINE.evaluate(
        _ctx(proposed_stop_loss=None),   # would also trigger MISSING_STOP_LOSS
        _portfolio(kill_switch_active=True),
    )
    assert result.hard_block == HardBlockCode.KILL_SWITCH_ON


# ---------------------------------------------------------------------------
# Soft penalties — individual
# ---------------------------------------------------------------------------

def test_soft_rsi_overbought():
    result = ENGINE.evaluate(_ctx(rsi_14=75.0), _portfolio())
    assert result.allowed is True
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.RSI_OVERBOUGHT in codes


def test_soft_rsi_none_no_penalty():
    result = ENGINE.evaluate(_ctx(rsi_14=None), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.RSI_OVERBOUGHT not in codes


def test_soft_rsi_at_threshold_no_penalty():
    # exactly at 70 → no penalty (strict >)
    result = ENGINE.evaluate(_ctx(rsi_14=70.0), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.RSI_OVERBOUGHT not in codes


def test_soft_mtf_misaligned():
    result = ENGINE.evaluate(_ctx(is_mtf_aligned=False), _portfolio())
    assert result.allowed is True
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.MTF_MISALIGNED in codes


def test_soft_volume_below_threshold():
    result = ENGINE.evaluate(_ctx(volume_ratio=0.8), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.VOLUME_BELOW_THRESHOLD in codes


def test_soft_volume_at_min_no_penalty():
    result = ENGINE.evaluate(_ctx(volume_ratio=1.2), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.VOLUME_BELOW_THRESHOLD not in codes


def test_soft_sector_weak():
    result = ENGINE.evaluate(_ctx(sector_score=30.0), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.SECTOR_WEAK in codes


def test_soft_regime_weak():
    result = ENGINE.evaluate(
        _ctx(candidate_risk_flags=("market_regime_bearish",)), _portfolio()
    )
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.REGIME_WEAK in codes


def test_soft_extra_risk_flag():
    result = ENGINE.evaluate(
        _ctx(candidate_risk_flags=("earnings_imminent",)), _portfolio()
    )
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.CANDIDATE_RISK_FLAG in codes


def test_soft_low_liquidity_not_in_soft_penalties():
    # low_liquidity is a hard block trigger, not a soft penalty
    result = ENGINE.evaluate(
        _ctx(candidate_risk_flags=("low_liquidity",)), _portfolio()
    )
    assert result.hard_block == HardBlockCode.LIQUIDITY_TOO_LOW
    assert all(p.code != SoftPenaltyCode.CANDIDATE_RISK_FLAG for p in result.soft_penalties)


# ---------------------------------------------------------------------------
# Soft penalties accumulate and cap at 100
# ---------------------------------------------------------------------------

def test_soft_penalty_accumulate():
    result = ENGINE.evaluate(
        _ctx(
            rsi_14=80.0,
            is_mtf_aligned=False,
            volume_ratio=0.5,
            sector_score=20.0,
            candidate_risk_flags=("market_regime_bearish", "earnings_imminent"),
        ),
        _portfolio(),
    )
    assert result.allowed is True
    assert result.risk_score > 0.0
    assert len(result.soft_penalties) >= 5


def test_soft_penalty_risk_score_capped_at_100():
    params = RiskParams(
        penalty_rsi_overbought=60.0,
        penalty_mtf_misaligned=60.0,
    )
    engine = RiskEngine(params)
    result = engine.evaluate(
        _ctx(rsi_14=80.0, is_mtf_aligned=False), _portfolio()
    )
    assert result.risk_score <= 100.0


# ---------------------------------------------------------------------------
# Hard block suppresses soft penalties
# ---------------------------------------------------------------------------

def test_hard_block_no_soft_penalties():
    result = ENGINE.evaluate(
        _ctx(rsi_14=80.0, is_mtf_aligned=False),
        _portfolio(kill_switch_active=True),
    )
    assert result.hard_block is not None
    assert result.soft_penalties == ()
    assert result.risk_score == 0.0


# ---------------------------------------------------------------------------
# KillSwitch
# ---------------------------------------------------------------------------

def test_kill_switch_initially_inactive(tmp_path: Path):
    ks = KillSwitch(tmp_path / "ks.json")
    assert ks.is_active() is False


def test_kill_switch_activate(tmp_path: Path):
    ks = KillSwitch(tmp_path / "ks.json")
    ks.activate("daily loss limit reached")
    assert ks.is_active() is True
    data = json.loads((tmp_path / "ks.json").read_text())
    assert data["active"] is True
    assert data["reason"] == "daily loss limit reached"


def test_kill_switch_activate_idempotent(tmp_path: Path):
    ks = KillSwitch(tmp_path / "ks.json")
    ks.activate("first")
    ks.activate("second")
    data = json.loads((tmp_path / "ks.json").read_text())
    assert data["reason"] == "first"


def test_kill_switch_survives_restart(tmp_path: Path):
    path = tmp_path / "ks.json"
    ks1 = KillSwitch(path)
    ks1.activate("test")
    ks2 = KillSwitch(path)
    assert ks2.is_active() is True


def test_kill_switch_deactivate(tmp_path: Path):
    ks = KillSwitch(tmp_path / "ks.json")
    ks.activate("test")
    ks.deactivate()
    assert ks.is_active() is False
    ks2 = KillSwitch(tmp_path / "ks.json")
    assert ks2.is_active() is False


def test_kill_switch_fail_safe_on_corrupt_state(tmp_path: Path):
    path = tmp_path / "ks.json"
    path.write_text("not valid json{{{")
    ks = KillSwitch(path)
    assert ks.is_active() is True


def test_kill_switch_missing_file_is_inactive(tmp_path: Path):
    ks = KillSwitch(tmp_path / "nonexistent" / "ks.json")
    assert ks.is_active() is False


# ---------------------------------------------------------------------------
# Reviewer-requested additions
# ---------------------------------------------------------------------------

def test_hard_block_invalid_qty_zero():
    result = ENGINE.evaluate(_ctx(proposed_qty=0), _portfolio())
    assert result.hard_block == HardBlockCode.INVALID_PROPOSAL


def test_hard_block_invalid_qty_negative():
    result = ENGINE.evaluate(_ctx(proposed_qty=-5), _portfolio())
    assert result.hard_block == HardBlockCode.INVALID_PROPOSAL


def test_rr_checked_false_when_rr_ratio_none():
    result = ENGINE.evaluate(_ctx(), _portfolio(), rr_ratio=None)
    assert result.allowed is True
    assert result.rr_checked is False


def test_rr_checked_true_when_rr_ratio_provided():
    result = ENGINE.evaluate(_ctx(), _portfolio(), rr_ratio=2.0)
    assert result.allowed is True
    assert result.rr_checked is True


def test_soft_data_quality_warn():
    result = ENGINE.evaluate(_ctx(), _portfolio(data_quality_status="WARN"))
    assert result.allowed is True
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.DATA_QUALITY_WARN in codes


def test_soft_data_quality_ok_no_penalty():
    result = ENGINE.evaluate(_ctx(), _portfolio(data_quality_status="OK"))
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.DATA_QUALITY_WARN not in codes


# ---------------------------------------------------------------------------
# MAX_POSITIONS hard block (Codex HIGH-2 — env MAX_POSITIONS enforcement)
# ---------------------------------------------------------------------------

def test_max_positions_blocks_new_symbol_when_full():
    """이미 max개 보유 + NEW 심볼 → MAX_POSITIONS_REACHED 차단."""
    engine = RiskEngine(RiskParams(max_positions=3))
    pf = _portfolio(open_symbols=frozenset({"A", "B", "C"}))
    result = engine.evaluate(_ctx(symbol="D"), pf)
    assert result.allowed is False
    assert result.hard_block is HardBlockCode.MAX_POSITIONS_REACHED


def test_max_positions_allows_when_under_cap():
    engine = RiskEngine(RiskParams(max_positions=3))
    pf = _portfolio(open_symbols=frozenset({"A", "B"}))  # 2 < 3
    result = engine.evaluate(_ctx(symbol="D"), pf)
    assert result.allowed is True


def test_max_positions_existing_symbol_is_duplicate_not_max():
    """이미 보유한 심볼 재진입은 DUPLICATE가 먼저(MAX 아님) — 같은 심볼은 새 슬롯 아님."""
    engine = RiskEngine(RiskParams(max_positions=3))
    pf = _portfolio(open_symbols=frozenset({"A", "B", "C"}))
    result = engine.evaluate(_ctx(symbol="A"), pf)
    assert result.allowed is False
    assert result.hard_block is HardBlockCode.DUPLICATE_POSITION


def test_max_positions_default_is_five():
    """RiskParams 기본 max_positions=5 (env MAX_POSITIONS 미주입 시 안전 기본)."""
    assert RiskParams().max_positions == 5
    engine = RiskEngine()  # default
    pf = _portfolio(open_symbols=frozenset({"A", "B", "C", "D", "E"}))  # 5 == default cap
    result = engine.evaluate(_ctx(symbol="F"), pf)
    assert result.allowed is False
    assert result.hard_block is HardBlockCode.MAX_POSITIONS_REACHED
