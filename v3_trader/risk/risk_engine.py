"""RiskEngine -- evaluates entry proposals against hard blocks and soft penalties.

Hard blocks are minimal and binary: first match exits immediately.
Soft penalties accumulate into risk_score but never block alone.
The EntryDecider uses risk_score to downgrade size (ENTER_SMALL vs ENTER_NOW).

Caller supplies rr_ratio (computed from proposed_tp1 and proposed_stop_loss)
because RiskContext does not hold a TP target.
When rr_ratio=None, the R:R check is skipped and RiskResult.rr_checked=False.
EntryDecider must treat rr_checked=False as uncertain and should apply caution.
"""
from __future__ import annotations

from dataclasses import dataclass

from common.utils.logging import get_logger
from v3_trader.risk.models import (
    HardBlockCode,
    PortfolioState,
    RiskContext,
    RiskResult,
    SoftPenalty,
    SoftPenaltyCode,
)

log = get_logger(__name__)


@dataclass(frozen=True)
class RiskParams:
    """Thresholds loaded from env/settings. Defaults suit KR intraday paper trading."""

    # Hard block thresholds
    spread_max_pct: float = 0.5          # > this -> SPREAD_TOO_WIDE
    daily_loss_limit_pct: float = 2.0    # |daily_pnl_pct| >= this -> DAILY_LOSS_LIMIT_REACHED
    # 누적 drawdown(peak equity 대비) >= 이 값 -> CUMULATIVE_DRAWDOWN_LIMIT_REACHED. daily_loss(당일)와
    # 보완: 며칠에 걸친 campaign 손실을 잡는다(여러 작은 -1.5%일이 누적해도 daily는 매일 리셋). 기본 8%
    # = daily 2%의 4배(보수적 자본보존 floor). daily_loss_limit_pct와 동일하게 RiskParams 기본값을 쓰며
    # (로더가 RiskParams 구성 시 주입 가능), 루프의 alert 상수도 같은 기본값을 미러해 block/alert를 정렬.
    cumulative_drawdown_limit_pct: float = 8.0
    min_rr_ratio: float = 1.5            # R:R < this -> RR_BELOW_ABSOLUTE_MIN
    liquidation_buffer_pct: float = 3.0  # position must leave >= this % equity free
    max_positions: int = 5               # open positions >= this (new symbol) -> MAX_POSITIONS_REACHED

    # Soft penalty thresholds
    rsi_overbought: float = 70.0
    volume_ratio_min: float = 1.2
    sector_score_weak: float = 40.0

    # Soft penalty score weights (added to risk_score per trigger)
    penalty_data_warn: float = 12.0
    penalty_rsi_overbought: float = 15.0
    penalty_mtf_misaligned: float = 20.0
    penalty_volume_low: float = 10.0
    penalty_sector_weak: float = 10.0
    penalty_regime_weak: float = 15.0
    penalty_risk_flag: float = 8.0       # per extra risk flag (low_liquidity excluded)


class RiskEngine:
    """Stateless evaluator. Instantiate once with params; call evaluate() per proposal."""

    def __init__(self, params: RiskParams | None = None) -> None:
        self._p = params or RiskParams()

    def evaluate(
        self,
        ctx: RiskContext,
        portfolio: PortfolioState,
        rr_ratio: float | None = None,
    ) -> RiskResult:
        """Evaluate an entry proposal.

        rr_ratio = (tp1_target - entry) / (entry - stop_loss). Caller computes this.
        Pass None to skip the R:R check; RiskResult.rr_checked will be False.
        """
        block = self._check_hard_blocks(ctx, portfolio, rr_ratio)
        if block is not None:
            code, reason = block
            log.info(
                "risk_hard_block",
                extra={"symbol": ctx.symbol, "block": code.value, "reason": reason},
            )
            return RiskResult.blocked(code, reason)

        penalties = tuple(self._collect_soft_penalties(ctx, portfolio))
        result = RiskResult.passed(penalties, rr_checked=rr_ratio is not None)
        if penalties:
            log.info(
                "risk_soft_penalties",
                extra={
                    "symbol": ctx.symbol,
                    "penalties": [p.code.value for p in penalties],
                    "risk_score": result.risk_score,
                    "rr_checked": result.rr_checked,
                },
            )
        return result

    # ------------------------------------------------------------------
    # Hard block checks -- ordered by severity (kill switch first)
    # ------------------------------------------------------------------

    def _check_hard_blocks(
        self,
        ctx: RiskContext,
        portfolio: PortfolioState,
        rr_ratio: float | None,
    ) -> tuple[HardBlockCode, str] | None:
        checks = (
            self._chk_kill_switch,
            self._chk_data_quality,
            self._chk_proposal_valid,
            self._chk_stop_loss,
            self._chk_duplicate,
            self._chk_max_positions,
            self._chk_daily_loss_limit,
            self._chk_cumulative_drawdown,
            self._chk_spread,
            self._chk_liquidity,
            self._chk_rr_ratio,
            self._chk_liquidation_buffer,
        )
        for check in checks:
            result = check(ctx, portfolio, rr_ratio)
            if result is not None:
                return result
        return None

    def _chk_kill_switch(
        self, _c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if p.kill_switch_active:
            return HardBlockCode.KILL_SWITCH_ON, "kill switch is active -- all entries blocked"
        return None

    def _chk_data_quality(
        self, _c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if p.data_quality_status in ("STALE", "CORRUPT"):
            return (
                HardBlockCode.DATA_STALE_OR_CORRUPT,
                f"data quality is {p.data_quality_status} -- refusing entry",
            )
        return None

    def _chk_proposal_valid(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if c.proposed_qty < 1:
            return (
                HardBlockCode.INVALID_PROPOSAL,
                f"proposed_qty must be >= 1, got {c.proposed_qty}",
            )
        if c.proposed_price <= 0:
            return (
                HardBlockCode.INVALID_PROPOSAL,
                f"proposed_price must be > 0, got {c.proposed_price}",
            )
        return None

    def _chk_stop_loss(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if c.proposed_stop_loss is None:
            return HardBlockCode.MISSING_STOP_LOSS, "proposed_stop_loss must be set before entry"
        if c.proposed_stop_loss >= c.proposed_price:
            return (
                HardBlockCode.MISSING_STOP_LOSS,
                f"stop_loss {c.proposed_stop_loss} >= entry price {c.proposed_price}",
            )
        return None

    def _chk_duplicate(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if c.symbol in p.open_symbols:
            return HardBlockCode.DUPLICATE_POSITION, f"{c.symbol} already has an open position"
        return None

    def _chk_max_positions(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # 동시 보유 포지션 수 상한(env MAX_POSITIONS). 기존 심볼 재진입은 _chk_duplicate가 먼저
        # 잡으므로 여기선 NEW 심볼만 본다: 이미 max개 보유 + 새 심볼 → 차단(포트폴리오 집중도/
        # worst-case 노출 한계). 같은 tick 다수 후보가 한도를 넘어 진입하던 갭(Codex HIGH-2) 차단.
        if c.symbol not in p.open_symbols and len(p.open_symbols) >= self._p.max_positions:
            return (
                HardBlockCode.MAX_POSITIONS_REACHED,
                f"open positions {len(p.open_symbols)} >= max {self._p.max_positions}",
            )
        return None

    def _chk_daily_loss_limit(
        self, _c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if p.daily_pnl_pct <= -self._p.daily_loss_limit_pct:
            return (
                HardBlockCode.DAILY_LOSS_LIMIT_REACHED,
                (
                    f"daily P&L {p.daily_pnl_pct:.2f}% "
                    f"breached limit -{self._p.daily_loss_limit_pct:.2f}%"
                ),
            )
        return None

    def _chk_cumulative_drawdown(
        self, _c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # 누적 DD(durable peak equity 대비)가 한계 도달 → 신규 진입 차단(자본 보존). daily_loss와
        # 동일 정책: 진입만 막고 청산/킬스위치는 강제하지 않는다(운영자 판단). cumulative_drawdown_pct는
        # 음수 아님(0=peak에 있음). 미상(equity 미소싱)이면 호출부가 0.0을 넘겨 비활성(무날조).
        if p.cumulative_drawdown_pct >= self._p.cumulative_drawdown_limit_pct:
            return (
                HardBlockCode.CUMULATIVE_DRAWDOWN_LIMIT_REACHED,
                (
                    f"cumulative drawdown {p.cumulative_drawdown_pct:.2f}% "
                    f"breached limit {self._p.cumulative_drawdown_limit_pct:.2f}%"
                ),
            )
        return None

    def _chk_spread(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if c.current_spread_pct > self._p.spread_max_pct:
            return (
                HardBlockCode.SPREAD_TOO_WIDE,
                f"spread {c.current_spread_pct:.3f}% > max {self._p.spread_max_pct:.3f}%",
            )
        return None

    def _chk_liquidity(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if "low_liquidity" in c.candidate_risk_flags:
            return HardBlockCode.LIQUIDITY_TOO_LOW, "candidate flagged low_liquidity"
        return None

    def _chk_rr_ratio(
        self, _c: RiskContext, _p: PortfolioState, rr_ratio: float | None
    ) -> tuple | None:
        if rr_ratio is not None and rr_ratio < self._p.min_rr_ratio:
            return (
                HardBlockCode.RR_BELOW_ABSOLUTE_MIN,
                f"R:R {rr_ratio:.2f} < minimum {self._p.min_rr_ratio:.2f}",
            )
        return None

    def _chk_liquidation_buffer(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if p.account_equity <= 0:
            return HardBlockCode.LIQUIDATION_BUFFER_BAD, "account_equity is zero or negative"
        position_value = c.proposed_price * c.proposed_qty
        exposure_pct = position_value / p.account_equity * 100.0
        max_allowed = 100.0 - self._p.liquidation_buffer_pct
        if exposure_pct > max_allowed:
            return (
                HardBlockCode.LIQUIDATION_BUFFER_BAD,
                (
                    f"position exposure {exposure_pct:.1f}% leaves less than "
                    f"{self._p.liquidation_buffer_pct:.1f}% liquidation buffer"
                ),
            )
        return None

    # ------------------------------------------------------------------
    # Soft penalty collection
    # ------------------------------------------------------------------

    def _collect_soft_penalties(
        self, ctx: RiskContext, portfolio: PortfolioState
    ) -> list[SoftPenalty]:
        penalties: list[SoftPenalty] = []

        if portfolio.data_quality_status == "WARN":
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.DATA_QUALITY_WARN,
                description="data quality is WARN -- entry proceeds with caution",
                score_impact=self._p.penalty_data_warn,
            ))

        if ctx.rsi_14 is not None and ctx.rsi_14 > self._p.rsi_overbought:
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.RSI_OVERBOUGHT,
                description=f"RSI(14) {ctx.rsi_14:.1f} > {self._p.rsi_overbought:.0f}",
                score_impact=self._p.penalty_rsi_overbought,
            ))

        if not ctx.is_mtf_aligned:
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.MTF_MISALIGNED,
                description="multi-timeframe alignment missing",
                score_impact=self._p.penalty_mtf_misaligned,
            ))

        if ctx.volume_ratio < self._p.volume_ratio_min:
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.VOLUME_BELOW_THRESHOLD,
                description=f"volume ratio {ctx.volume_ratio:.2f} < {self._p.volume_ratio_min:.2f}",
                score_impact=self._p.penalty_volume_low,
            ))

        if ctx.sector_score < self._p.sector_score_weak:
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.SECTOR_WEAK,
                description=f"sector score {ctx.sector_score:.0f} < {self._p.sector_score_weak:.0f}",
                score_impact=self._p.penalty_sector_weak,
            ))

        if "market_regime_bearish" in ctx.candidate_risk_flags:
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.REGIME_WEAK,
                description="market_regime_bearish flag present",
                score_impact=self._p.penalty_regime_weak,
            ))

        # All other risk flags (excluding low_liquidity which is a hard block)
        extra_flags = {
            f for f in ctx.candidate_risk_flags
            if f not in ("low_liquidity", "market_regime_bearish")
        }
        for flag in sorted(extra_flags):
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.CANDIDATE_RISK_FLAG,
                description=f"candidate risk flag: {flag}",
                score_impact=self._p.penalty_risk_flag,
            ))

        return penalties
