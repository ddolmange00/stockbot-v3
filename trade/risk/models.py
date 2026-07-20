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
    # F-3(PLAN §6-1) 동시 보유 수 캡. **회귀 복원**: 2026-06-02 적대 안전감사가 must-fix 로 지적해
    # 구현했던 것을(docs/phases_archive.md:37) flow_V2 재설계(2026-07-12)가 미승계 — 테스트까지 함께
    # 사라져 아무도 못 잡았다. 카운트 축 = _chk_duplicate 와 동일(공존 배선 시 (symbol,strategy) 복합키).
    # 두 가지를 동시에 집행한다: ①리스크(heat/gross 가 못 잡는 소형 사이징 연속 발화 = N 폭주)
    # ②**신선도 SLA** — 틱 콜 = 1 + 2(N+C) + 13N 이라 N 이 무감시 구간의 유일한 선형 증폭 인자다.
    MAX_POSITIONS_REACHED = "MAX_POSITIONS_REACHED"
    GROSS_EXPOSURE_EXCEEDED = "GROSS_EXPOSURE_EXCEEDED"  # 포트폴리오 gross 노출 합계 상한(RG-M2)
    DAILY_LOSS_LIMIT_REACHED = "DAILY_LOSS_LIMIT_REACHED"
    CUMULATIVE_DRAWDOWN_LIMIT_REACHED = "CUMULATIVE_DRAWDOWN_LIMIT_REACHED"  # 누적 DD(peak 대비) 한계
    # 라이브 잔고 equity 소싱 실패(get_balance_and_equity → None)인데 양수 fallback을 sizer·daily-loss
    # 분모로 쓰는 상태(C8). 분모를 신뢰할 수 없으므로 신규 진입을 PAUSE(보유 관리/청산은 불변; daily-loss·
    # drawdown과 동일 정책). 소싱 복구 시 자동 해제. 같은 조건이 C8 CRITICAL alert도 발화(단일 소스).
    EQUITY_SOURCE_STALE = "EQUITY_SOURCE_STALE"
    SPREAD_TOO_WIDE = "SPREAD_TOO_WIDE"
    LIQUIDITY_TOO_LOW = "LIQUIDITY_TOO_LOW"
    # DART block 등급 위험공시(상폐/횡령/감사거절/부도/거래정지) — candidate risk_flags의
    # "disclosure_block" 소비. 전략 신호가 아닌 거래불가-급 객관 리스크 → hard block(소프트게이트
    # 철학의 "안전+진짜 쓰레기" 범주).
    DISCLOSURE_RISK = "DISCLOSURE_RISK"
    RR_BELOW_ABSOLUTE_MIN = "RR_BELOW_ABSOLUTE_MIN"
    LIQUIDATION_BUFFER_BAD = "LIQUIDATION_BUFFER_BAD"
    # R2-b: 포트폴리오 총-R heat cap — 이미 커밋된 open-risk(managed Σ qty_open*per_share_risk) + 이번
    # 제안의 리스크(proposed_price-proposed_stop)*qty 합계가 equity*portfolio_heat_limit_pct 를 넘으면
    # 차단. max_gross_exposure(notional 합계 cap)와 보완: 손절폭이 넓은 다수
    # 포지션이 notional 한도 아래에서도 계좌 총-R 을 과다 소모하는 것을 L2 레벨에서 집행.
    PORTFOLIO_HEAT = "PORTFOLIO_HEAT"
    # S0D Phase0 P0-4: 최종 손절폭(entry 대비)이 sleeve 상한(DAY 3%/SWING 8%)을 초과 — 진입 REJECT.
    # 구조 레벨 부재 시 tier-ATR 폴백이 22~44% 과대 stop 을 내던 것을 차단(R 임계 미도달 셋업은 버림).
    # EB-0: 시나리오 백드(RiskContext.scenario_backed=True) 경로에서는 hard 미사용 — 1R 사이징으로 흡수.
    STOP_TOO_WIDE = "STOP_TOO_WIDE"
    # S0D Phase2 T-3: 시나리오 목표(scenario_target) 기반 R:R 이 sleeve 최소(DAY 2.0/SWING 3.0) 미달 —
    # 진입 REJECT. RR_BELOW_ABSOLUTE_MIN(caller 공급 rr_ratio·절대 floor 1.5)과 별개 축 = candidate 의
    # persisted scenario_target 으로 산출한 sleeve-aware 게이트(문헌 §4 데이 2:1·스윙 3:1). target 부재
    # (트레일 모드) = 면제(fail-open — 위에 저항 없는 신고가는 R:R 정의 불가·let winners run).
    RR_TOO_LOW = "RR_TOO_LOW"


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
    # capital_accounting.compute_gross_exposure(order_loop)로 채운다(holdings-external + working BUY).
    # (Gen1 paper TradingLoop._gross_exposure_krw 경로는 D6에서 retire — 학습루프는 Gen2 trade_events.) 0.0 = 미배선/레거시
    # 호출=비활성(default 100% cap + gross 0 → 절대 차단 안 함, 하위호환). account_equity <= 0이면 %를
    # 계산할 수 없어 체크 자체가 inert(A3 동형).
    gross_exposure_krw: float = 0.0
    # R2-b: 이미 커밋된 포트폴리오 총 open-risk(KRW) — managed 포지션의 Σ qty_open*per_share_risk
    # (=진입 시 각 포지션이 감수한 -1R 손실의 합). RiskEngine 이 이번 제안의 리스크를 더해
    # portfolio_heat_limit_pct(equity 대비)와 비교(_chk_portfolio_heat). gross_exposure_krw 동형 —
    # 라이브 order-path 는 order_loop 이 managed 순회로 채우고, shadow 는 _entry_risk_gate_blocked 미러.
    # 0.0 = 미배선/레거시 호출=비활성(하위호환 축 — committed open-risk 0 이면 이번 제안 리스크만으로
    # 판정하되 정상 1R 사이징은 heat 6% 아래라 무차단). account_equity <= 0 이면 % 계산 불가로 inert.
    open_risk_krw: float = 0.0
    # C8 점화 preflight: 라이브 잔고 equity 소싱이 실패(live_equity=None)인데 양수 fallback을
    # account_equity로 쓰는 상태(stale 분모). True면 RiskEngine이 EQUITY_SOURCE_STALE로 신규 진입을
    # hard-block — 분모를 신뢰할 수 없는 채로 사이징/진입하지 않는다(보유 관리·청산은 불변). default
    # False = 미배선/레거시 호출(하위호환). 라이브 정상 run은 live_equity가 실값이라 항상 False.
    equity_source_stale: bool = False
    # 공존 live 슬라이스 B: 현재 보유·in-flight 인 (symbol, strategy_id) 복합키 집합(dedup 축).
    # shadow ③-b 의 has_setup 미러 — dedup 을 (symbol, strategy) 단위로 완화해
    # 같은 종목이 서로 다른 전략 setup 으로 공존하게 하되 같은 (symbol, strategy) 재진입만 차단한다.
    # default 빈 집합 = 미배선/레거시 호출(하위호환) → dedup 이 open_symbols(symbol 축)로
    # 폴백(오늘 1 setup 1:1 = byte-identical). caller(order_loop·shadow)가 복합키로 채운다.
    open_setup_keys: frozenset = frozenset()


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
    # None = 신호 부재(producer 미배선) → 페널티 미발화(honest-absent: 부재를 벌점으로 날조 금지).
    # False만 MTF_MISALIGNED 소프트 페널티를 발화한다(신호가 실측되어 misaligned일 때만).
    is_mtf_aligned: bool | None         # multi-timeframe alignment confirmed / None = signal absent
    # None = sector feed 부재 → SECTOR_WEAK 페널티 미발화(honest-absent, 동일 계약).
    sector_score: float | None          # 0-100 / None = signal absent
    # S0D Phase0 P0-4: sleeve 축(candidate.style·DAY/SWING·candidate_schema.STYLES) — 손절폭 상한
    # (_chk_stop_width)이 DAY/SWING 별 cap 을 고른다. None/기타 = DAY 상한(더 타이트·보수). default None
    # = 미배선/레거시 호출(하위호환) → DAY 상한 적용.
    style: str | None = None
    # S0D Phase2 T-3: candidate 의 persisted scenario_target(구조 저항·상한가 클램프). _chk_min_rr 이
    # (target-price)/(price-stop) 를 sleeve 최소 R:R 과 비교한다. **재계산 금지**(스캐너가 확정한 값
    # 그대로 — 결정론·시점 혼입 차단). None = 트레일 모드(위에 저항 없음)면 R:R 게이트 면제(fail-open).
    # default None = 미배선/레거시 호출(하위호환) → 게이트 no-op.
    proposed_target: float | None = None
    # 공존 live 슬라이스 B: 이 제안의 전략 strategy_id — dedup 이 (symbol, strategy) 복합키를
    # 짓는 축. None = 미배선/레거시 호출(하위호환) 또는 미등록 전략(entry_reject_no_strategy 선행) → dedup 이
    # symbol 축(open_symbols) 폴백(byte-identical). 복합키 = f"{symbol}|{strategy_id}"(engine.position.keys).
    strategy_id: str | None = None
    # SH-3/4(flow_V2 strategy/entry plan): 시나리오 큐·사다리 등 **시나리오 백드** 진입이면 True.
    # True → _chk_stop_width hard REJECT 면제(넓은 구조 stop 은 1R 사이징으로 qty↓; qty=0 이면 sizer skip).
    # False(default·레거시/비시나리오) → P0-4 STOP_TOO_WIDE 유지. heat/naked/kill/missing-stop 불변.
    scenario_backed: bool = False
    # 사다리처럼 1차 주문과 전체 약정이 다른 제안은 gross/heat만 전체 계획 값으로 검사한다.
    # None이면 기존 price*qty / (price-stop)*qty 계산(byte-identical).
    committed_notional_krw: float | None = None
    committed_risk_krw: float | None = None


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
