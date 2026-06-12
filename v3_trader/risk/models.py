"""RiskEngine data models.

PortfolioState  — portfolio-level inputs (kill switch, daily P&L, open positions)
RiskContext     — trade-level proposal (price, stop, spread, volume, RSI, ...)
RiskResult      — output: hard block OR soft penalties + risk_score
"""
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum


class HardBlockCode(StrEnum):
    KILL_SWITCH_ON = "KILL_SWITCH_ON"
    DATA_STALE_OR_CORRUPT = "DATA_STALE_OR_CORRUPT"
    INVALID_PROPOSAL = "INVALID_PROPOSAL"        # qty <= 0 or price <= 0
    MISSING_STOP_LOSS = "MISSING_STOP_LOSS"
    DUPLICATE_POSITION = "DUPLICATE_POSITION"
    MAX_POSITIONS_REACHED = "MAX_POSITIONS_REACHED"  # 동시 보유 포지션 수 상한(env MAX_POSITIONS)
    GROSS_EXPOSURE_EXCEEDED = "GROSS_EXPOSURE_EXCEEDED"  # 포트폴리오 gross 노출 합계 상한(RG-M2)
    DAILY_LOSS_LIMIT_REACHED = "DAILY_LOSS_LIMIT_REACHED"
    CUMULATIVE_DRAWDOWN_LIMIT_REACHED = "CUMULATIVE_DRAWDOWN_LIMIT_REACHED"  # 누적 DD(peak 대비) 한계
    # 라이브 잔고 equity 소싱 실패(get_balance_and_equity → None)인데 양수 fallback을 sizer·daily-loss
    # 분모로 쓰는 상태(C8). 분모를 신뢰할 수 없으므로 신규 진입을 PAUSE(보유 관리/청산은 불변; daily-loss·
    # drawdown과 동일 정책). 소싱 복구 시 자동 해제. 같은 조건이 C8 CRITICAL alert도 발화(단일 소스).
    EQUITY_SOURCE_STALE = "EQUITY_SOURCE_STALE"
    SPREAD_TOO_WIDE = "SPREAD_TOO_WIDE"
    LIQUIDITY_TOO_LOW = "LIQUIDITY_TOO_LOW"
    RR_BELOW_ABSOLUTE_MIN = "RR_BELOW_ABSOLUTE_MIN"
    LIQUIDATION_BUFFER_BAD = "LIQUIDATION_BUFFER_BAD"


class SoftPenaltyCode(StrEnum):
    DATA_QUALITY_WARN = "DATA_QUALITY_WARN"
    RSI_OVERBOUGHT = "RSI_OVERBOUGHT"
    MTF_MISALIGNED = "MTF_MISALIGNED"
    VOLUME_BELOW_THRESHOLD = "VOLUME_BELOW_THRESHOLD"
    SECTOR_WEAK = "SECTOR_WEAK"
    REGIME_WEAK = "REGIME_WEAK"
    CANDIDATE_RISK_FLAG = "CANDIDATE_RISK_FLAG"


@dataclass(frozen=True)
class PortfolioState:
    """Portfolio-level state supplied to RiskEngine on every evaluation."""

    kill_switch_active: bool
    daily_pnl_pct: float         # negative = loss (e.g. -1.5 means -1.5%)
    open_symbols: frozenset      # symbols with currently open positions
    account_equity: float        # total account equity in KRW
    data_quality_status: str     # OK / WARN / STALE / CORRUPT
    # 누적 drawdown: durable high-water mark(peak equity) 대비 현재 equity 하락폭(%, 음수 아님).
    # daily_pnl_pct(당일 MTM)와 달리 날짜를 넘어 누적 — campaign 자본 보존 circuit-breaker용.
    # 0.0 = 미상/peak에 도달(default: 미배선 호출=비활성, 하위호환).
    cumulative_drawdown_pct: float = 0.0
    # RG-M2: 이미 커밋된 포트폴리오 gross 노출(KRW) — managed 포지션 + working/open BUY 인텐트의 합계
    # (제안 중인 이번 진입은 제외; RiskEngine이 proposed_notional을 더해 cap과 비교). risk_sizer의
    # 종목당 max_position_pct(20%)는 종목당 한도일 뿐 — 5*20% = 100% 노출을 막지 못한다. 이 집계 필드가
    # RiskEngine 레벨에서 합계 cap(max_gross_exposure_pct)을 집행한다. 라이브 order-path는
    # order_loop._compute_gross_exposure로(holdings-external + working BUY), 섀도우 paper 경로는
    # TradingLoop._gross_exposure_krw로 채운다(managed 포지션 + go-flat 실패 naked 재고; paper엔 working
    # BUY가 없음 — 동일 cap을 섀도우에도 적용, naked 재고까지 세어 fail-open 차단). 0.0 = 미배선/레거시
    # 호출=비활성(default 100% cap + gross 0 → 절대 차단 안 함, 하위호환). account_equity <= 0이면 %를
    # 계산할 수 없어 체크 자체가 inert(A3 동형).
    gross_exposure_krw: float = 0.0
    # C8 점화 preflight: 라이브 잔고 equity 소싱이 실패(live_equity=None)인데 양수 fallback을
    # account_equity로 쓰는 상태(stale 분모). True면 RiskEngine이 EQUITY_SOURCE_STALE로 신규 진입을
    # hard-block — 분모를 신뢰할 수 없는 채로 사이징/진입하지 않는다(보유 관리·청산은 불변). default
    # False = 미배선/레거시 호출(하위호환). 라이브 정상 run은 live_equity가 실값이라 항상 False.
    equity_source_stale: bool = False


@dataclass(frozen=True)
class RiskContext:
    """Trade-level proposal evaluated by RiskEngine."""

    symbol: str
    proposed_price: float
    proposed_stop_loss: float | None    # None -> MISSING_STOP_LOSS hard block
    proposed_qty: int                   # shares; must be >= 1
    current_spread_pct: float           # (ask - bid) / mid * 100
    volume_ratio: float                 # current_volume / avg_volume; 1.0 = average
    candidate_risk_flags: tuple         # from CandidateItem.risk_flags
    rsi_14: float | None                # None = data unavailable (no penalty applied)
    is_mtf_aligned: bool                # multi-timeframe alignment confirmed
    sector_score: float                 # 0-100


@dataclass(frozen=True)
class SoftPenalty:
    code: SoftPenaltyCode
    description: str
    score_impact: float  # added to risk_score (higher = worse)


@dataclass(frozen=True)
class RiskResult:
    """Output of RiskEngine.evaluate().

    If hard_block is set, allowed=False and soft_penalties is empty.
    If hard_block is None, allowed=True and risk_score reflects penalty sum.

    rr_checked=False signals that the R:R check was skipped (rr_ratio=None
    was passed to evaluate()). EntryDecider should treat this as uncertain.
    """

    hard_block: HardBlockCode | None
    hard_block_reason: str | None
    soft_penalties: tuple
    risk_score: float    # 0-100, 0 when hard-blocked
    allowed: bool        # True only when no hard block
    rr_checked: bool     # False when rr_ratio=None was passed — EntryDecider must handle

    @classmethod
    def blocked(cls, code: HardBlockCode, reason: str) -> RiskResult:
        return cls(
            hard_block=code,
            hard_block_reason=reason,
            soft_penalties=(),
            risk_score=0.0,
            allowed=False,
            rr_checked=False,
        )

    @classmethod
    def passed(cls, soft_penalties: tuple, *, rr_checked: bool) -> RiskResult:
        score = min(sum(p.score_impact for p in soft_penalties), 100.0)
        return cls(
            hard_block=None,
            hard_block_reason=None,
            soft_penalties=soft_penalties,
            risk_score=score,
            allowed=True,
            rr_checked=rr_checked,
        )
