"""Tests for RiskEngine (hard blocks + soft penalties) and KillSwitch."""
from __future__ import annotations

import json
import math
from pathlib import Path

import pytest

from engine.risk.kill_switch import KillSwitch
from engine.risk.models import (
    HardBlockCode,
    PortfolioState,
    RiskContext,
    SoftPenaltyCode,
)
from engine.risk.risk_engine import RiskEngine, RiskParams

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
    gross_exposure_krw: float = 0.0,
    open_risk_krw: float = 0.0,
    equity_source_stale: bool = False,
) -> PortfolioState:
    return PortfolioState(
        kill_switch_active=kill_switch_active,
        daily_pnl_pct=daily_pnl_pct,
        open_symbols=open_symbols if open_symbols is not None else frozenset(),
        account_equity=account_equity,
        data_quality_status=data_quality_status,
        cumulative_drawdown_pct=cumulative_drawdown_pct,
        gross_exposure_krw=gross_exposure_krw,
        open_risk_krw=open_risk_krw,
        equity_source_stale=equity_source_stale,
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
    is_mtf_aligned: bool | None = True,
    sector_score: float | None = 70.0,
    style: str | None = None,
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
        style=style,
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


# ---------------------------------------------------------------------------
# C8 점화 preflight — equity-source-stale hard block (live 소싱 실패 + 양수 fallback)
# ---------------------------------------------------------------------------

def test_hard_block_equity_source_stale():
    # 라이브 잔고 equity 소싱 실패 + 양수 fallback → 분모 신뢰불가 → 신규 진입 PAUSE
    result = ENGINE.evaluate(_ctx(), _portfolio(equity_source_stale=True))
    assert result.allowed is False
    assert result.hard_block == HardBlockCode.EQUITY_SOURCE_STALE


def test_equity_source_stale_default_false_is_inert():
    # 미배선 호출(default False)은 절대 차단하지 않는다(하위호환). 라이브 정상 run은 live_equity가
    # 실값이라 항상 False → 평소엔 무영향.
    result = ENGINE.evaluate(_ctx(), _portfolio())  # equity_source_stale defaults to False
    assert result.allowed is True
    assert result.hard_block is None


def test_equity_source_stale_checked_before_proposal_valid():
    # equity-stale은 data_quality 직후, proposal_valid 앞 — 분모를 모르면 제안 검증 전에 거부.
    # qty=0(INVALID_PROPOSAL 후보)이어도 equity-stale이 먼저 잡힌다(체인 순서 고정 검증).
    result = ENGINE.evaluate(
        _ctx(proposed_qty=0), _portfolio(equity_source_stale=True)
    )
    assert result.hard_block == HardBlockCode.EQUITY_SOURCE_STALE


def test_equity_source_stale_after_data_quality():
    # data_quality(STALE)가 equity-stale보다 먼저(체인 순서) — 둘 다 무결성 거부라 의미상 동등하나
    # data_quality가 상단. 둘 다 set이면 DATA_STALE_OR_CORRUPT가 보고된다.
    result = ENGINE.evaluate(
        _ctx(), _portfolio(data_quality_status="STALE", equity_source_stale=True)
    )
    assert result.hard_block == HardBlockCode.DATA_STALE_OR_CORRUPT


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
    # Isolate the liquidation buffer (single-position 97% cap) from the RG-M2 gross cap (100%):
    # 70_000*14 = 980_000 / 1_000_000 = 98% — passes gross (<100%) but exceeds the 97% buffer.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=14),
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
# RG-M2: portfolio gross exposure cap (committed gross + proposed vs equity)
# ---------------------------------------------------------------------------

def test_gross_exposure_default_cap_is_100():
    # No-leverage default: cash 100% ceiling.
    assert RiskParams().max_gross_exposure_pct == 100.0


def test_gross_exposure_under_cap_passes():
    # committed 5M + proposed 700k = 5.7M / 10M = 57% < 100% → allowed.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=10),
        _portfolio(account_equity=10_000_000.0, gross_exposure_krw=5_000_000.0),
    )
    assert result.allowed is True


def test_gross_exposure_over_cap_blocks():
    # committed 9.8M + proposed 700k = 10.5M / 10M = 105% > 100% → blocked.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=10),
        _portfolio(account_equity=10_000_000.0, gross_exposure_krw=9_800_000.0),
    )
    assert result.hard_block == HardBlockCode.GROSS_EXPOSURE_EXCEEDED


def test_gross_exposure_exactly_at_cap_passes():
    # committed 9.3M + proposed 700k = 10M / 10M = 100.0% — strict >, so exactly-at-cap is allowed.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=10),
        _portfolio(account_equity=10_000_000.0, gross_exposure_krw=9_300_000.0),
    )
    assert result.allowed is True


def test_gross_exposure_inert_when_equity_unsourced():
    # equity<=0: cannot compute % → gross check inert (no fabricated block); the later
    # liquidation_buffer check owns the equity<=0 case instead (LIQUIDATION_BUFFER_BAD).
    result = ENGINE.evaluate(
        _ctx(),
        _portfolio(account_equity=0.0, gross_exposure_krw=999_000_000.0),
    )
    assert result.hard_block == HardBlockCode.LIQUIDATION_BUFFER_BAD


def test_gross_exposure_custom_cap_blocks_below_100():
    # A tighter env cap (50%) blocks a 60% projected gross that the default 100% would allow.
    engine = RiskEngine(RiskParams(max_gross_exposure_pct=50.0))
    result = engine.evaluate(
        # P0-4: default stop(68000) 는 600000 대비 88% 폭 → STOP_TOO_WIDE 가 gross 前 발화하므로
        # gross 검사를 실제로 도달시키려 realistic 폭(1.67% < DAY 3%) 스톱을 준다.
        _ctx(proposed_price=600_000.0, proposed_stop_loss=590_000.0, proposed_qty=10),  # 6M / 10M = 60%
        _portfolio(account_equity=10_000_000.0),
    )
    assert result.hard_block == HardBlockCode.GROSS_EXPOSURE_EXCEEDED


def test_gross_exposure_cap_rejects_non_finite_or_non_positive():
    # FAIL-CLOSED: a misconfigured cap must raise at construction, never silently disable the cap
    # (projected_pct > nan / > inf is always False -> fail-OPEN). deep-review MAJOR.
    for bad in (float("nan"), float("inf"), 0.0, -5.0):
        with pytest.raises(ValueError):
            RiskParams(max_gross_exposure_pct=bad)
    # a finite positive cap constructs fine
    assert RiskParams(max_gross_exposure_pct=50.0).max_gross_exposure_pct == 50.0
    assert math.isfinite(RiskParams().max_gross_exposure_pct)


def test_gross_exposure_inert_when_equity_non_finite():
    # Non-finite equity (inf/nan) cannot yield a trustworthy % -> the gross check is inert (does NOT
    # fire GROSS_EXPOSURE_EXCEEDED via a nan-compares-False fail-open); the entry is still
    # fail-CLOSED downstream by the liquidation buffer (RiskEngine is a sound standalone boundary).
    for eq in (float("inf"), float("nan")):
        result = ENGINE.evaluate(
            _ctx(), _portfolio(account_equity=eq, gross_exposure_krw=999_000_000.0)
        )
        assert result.hard_block != HardBlockCode.GROSS_EXPOSURE_EXCEEDED
        assert result.hard_block == HardBlockCode.LIQUIDATION_BUFFER_BAD  # fail-closed, not allowed


def test_gross_exposure_wins_over_liquidation_when_both_violated():
    # A single 210%-of-equity proposal violates BOTH the gross cap (100%) and the liquidation
    # buffer (97%). The gross check sits earlier in the chain (next to max_positions), so it wins —
    # the entry is still hard-blocked either way; this locks the ordering intentionally.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_qty=30),  # 2.1M / 1M = 210%
        _portfolio(account_equity=1_000_000.0),
    )
    assert result.hard_block == HardBlockCode.GROSS_EXPOSURE_EXCEEDED


# ---------------------------------------------------------------------------
# R2-b portfolio heat cap (16th hard block)
# ---------------------------------------------------------------------------

def test_portfolio_heat_exact_limit_blocks():
    # committed open-risk 55만 + 이번 제안 리스크 5만 = 60만 / 1000만 = 6.0% == 한계 → 차단(>=).
    # 제안: entry 70000, stop 65000 (R 5000) * qty 10 = 50,000 리스크.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=65_000.0, proposed_qty=10, style="SWING"),  # 7.14% = SWING 폭(P0-4 DAY 상한 회피·heat 검사 도달)
        _portfolio(account_equity=10_000_000.0, open_risk_krw=550_000.0),
    )
    assert result.hard_block == HardBlockCode.PORTFOLIO_HEAT


def test_portfolio_heat_exceeded_blocks():
    # committed 60만 + 제안 5만 = 65만 / 1000만 = 6.5% > 6% → 차단.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=65_000.0, proposed_qty=10, style="SWING"),  # 7.14% = SWING 폭(P0-4 DAY 상한 회피·heat 검사 도달)
        _portfolio(account_equity=10_000_000.0, open_risk_krw=600_000.0),
    )
    assert result.hard_block == HardBlockCode.PORTFOLIO_HEAT


def test_portfolio_heat_below_limit_allows():
    # committed 50만 + 제안 5만 = 55만 / 1000만 = 5.5% < 6% → 통과.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=65_000.0, proposed_qty=10, style="SWING"),  # 7.14% = SWING 폭(P0-4 DAY 상한 회피·heat 검사 도달)
        _portfolio(account_equity=10_000_000.0, open_risk_krw=500_000.0),
    )
    assert result.hard_block is None
    assert result.allowed is True


def test_portfolio_heat_backcompat_default_open_risk_zero():
    # 하위호환 축: open_risk_krw default 0.0 이면 정상 1R 사이징(제안 리스크만)은 heat 6% 아래라 무차단.
    # 제안 리스크 5만 / 1000만 = 0.5% << 6%.
    result = ENGINE.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=65_000.0, proposed_qty=10, style="SWING"),  # 7.14% = SWING 폭(P0-4 DAY 상한 회피·heat 검사 도달)
        _portfolio(account_equity=10_000_000.0),  # open_risk_krw 미지정 → 0.0
    )
    assert result.hard_block is None


def test_portfolio_heat_custom_env_cap_blocks_tighter():
    # 더 좁은 env 캡(3%)은 default 6% 이면 통과할 4% heat 를 차단.
    engine = RiskEngine(RiskParams(portfolio_heat_limit_pct=3.0))
    result = engine.evaluate(
        _ctx(proposed_price=70_000.0, proposed_stop_loss=65_000.0, proposed_qty=10, style="SWING"),  # 7.14% = SWING 폭(P0-4 DAY 상한 회피·heat 검사 도달)  # 5만 리스크
        _portfolio(account_equity=10_000_000.0, open_risk_krw=350_000.0),  # 40만 총 = 4%
    )
    assert result.hard_block == HardBlockCode.PORTFOLIO_HEAT


def test_portfolio_heat_cap_rejects_non_finite_or_non_positive():
    # gross cap 과 동형 FAIL-CLOSED: 비유한/<=0 은 boot 에서 loud 하게 거부(침묵 무력화 금지).
    for bad in (float("nan"), float("inf"), 0.0, -1.0):
        with pytest.raises(ValueError):
            RiskParams(portfolio_heat_limit_pct=bad)
    assert RiskParams(portfolio_heat_limit_pct=3.0).portfolio_heat_limit_pct == 3.0


def test_portfolio_heat_inert_when_equity_non_finite():
    # 비유한 equity 는 % 신뢰불가 → heat inert(nan-compares-False fail-open 방지); liquidation 이 fail-closed.
    for eq in (float("inf"), float("nan")):
        result = ENGINE.evaluate(
            _ctx(), _portfolio(account_equity=eq, open_risk_krw=999_000_000.0)
        )
        assert result.hard_block != HardBlockCode.PORTFOLIO_HEAT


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
    # False = 실측 misaligned → 페널티 발화(기존 동작 보존, P0-2)
    result = ENGINE.evaluate(_ctx(is_mtf_aligned=False), _portfolio())
    assert result.allowed is True
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.MTF_MISALIGNED in codes


def test_soft_mtf_none_no_penalty():
    # None = MTF 신호 부재(producer 미배선) → honest-absent, 페널티 미발화(P0-2)
    result = ENGINE.evaluate(_ctx(is_mtf_aligned=None), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.MTF_MISALIGNED not in codes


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


def test_soft_sector_none_no_penalty():
    # None = sector feed 부재 → honest-absent, SECTOR_WEAK 미발화(P0-2)
    result = ENGINE.evaluate(_ctx(sector_score=None), _portfolio())
    codes = [p.code for p in result.soft_penalties]
    assert SoftPenaltyCode.SECTOR_WEAK not in codes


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


def test_hard_disclosure_block():
    # DART block 등급 공시(disclosure_block) = hard block — 소프트 이중계상 없음(P0-3)
    result = ENGINE.evaluate(
        _ctx(candidate_risk_flags=("disclosure_block",)), _portfolio()
    )
    assert result.allowed is False
    assert result.hard_block == HardBlockCode.DISCLOSURE_RISK
    assert result.soft_penalties == ()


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
