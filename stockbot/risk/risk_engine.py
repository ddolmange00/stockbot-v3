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

import math
from dataclasses import dataclass
from typing import Protocol

from stockbot.position.keys import make_position_key
from stockbot.risk.models import (
    HardBlockCode,
    PortfolioState,
    RiskContext,
    RiskResult,
    SoftPenalty,
    SoftPenaltyCode,
)
from stockbot.risk.portfolio_gates import (
    cumulative_drawdown_breached,
    daily_loss_breached,
    gross_exposure_breached,
    portfolio_heat_breached,
    rr_too_low,
    stop_width_breached,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.entry_gate import resolve_entry_gate

log = get_logger(__name__)


class _SettingsGetFloat(Protocol):
    """``Settings.get_float`` 만 요구하는 최소 계약(env_loader 를 risk 층에 끌어오지 않는다)."""

    def get_float(self, key: str, default: float) -> float: ...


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
    # RG-M2: 포트폴리오 gross 노출 합계 상한(%). (이미 커밋된 gross + 이번 제안 notional) / equity 가
    # 이 값을 초과하면 GROSS_EXPOSURE_EXCEEDED. 기본 100% = 무레버리지 상한(현금 100%까지만 노출).
    # max_position_pct(종목당 20%)는 종목당 한도일 뿐 — 5*20%=100%를 못 막으므로 이 합계 cap이 필요.
    # regime별 multiplier 없이 regime 무관 고정 자본보존(대표님 승인 숫자로 env 조정).
    max_gross_exposure_pct: float = 100.0
    # R2-b: 포트폴리오 총-R heat cap(%). (이미 커밋된 open-risk + 이번 제안 리스크) / equity 가 이 값을
    # 넘으면 PORTFOLIO_HEAT. 기본 6.0% = portfolio_allocator 의 총-R 예산 상수(6%)와 정합 — 계좌가 동시에
    # 감수하는 최대 손실을 6R(=equity 6%)로 bound. max_gross_exposure(notional)와 보완:
    # 손절폭이 넓은 다수 포지션이 notional 한도 아래에서도 총-R 을 과소모하는 것을 막는다(env 조정).
    portfolio_heat_limit_pct: float = 6.0
    # S0D Phase0 P0-4(2026-07-07): 손절폭 상한(진입가 대비 fraction). 최종 stop 이 이 비율보다 넓으면
    # STOP_TOO_WIDE 로 진입 REJECT(구조 레벨 부재 시 tier-ATR 폴백이 22~44% 과대 stop 을 내던 것을 차단
    # — 그런 셋업은 R 임계 도달 불가라 버린다). sleeve 축 = candidate.style(DAY/SWING). 문헌 prior:
    # DAY 3%(단타 타이트)·SWING 8%(변동 여유). env MAX_STOP_PCT_DAY/MAX_STOP_PCT_SWING(fraction 0..0.5).
    max_stop_pct_day: float = 0.03
    max_stop_pct_swing: float = 0.08
    # S0D Phase2 T-3(2026-07-07): sleeve 최소 R:R(scenario_target 기반). 최종 R:R 이 sleeve 최소보다
    # 낮으면 RR_TOO_LOW 로 진입 REJECT. 문헌 prior(§4): 데이 2:1(표준)·스윙 3:1(최고 셋업 3~5:1). target
    # 부재(트레일 모드)는 면제(rr_too_low fail-open). RR_BELOW_ABSOLUTE_MIN(min_rr_ratio·caller rr_ratio)
    # 과 별개 축 = candidate persisted scenario_target 으로 산출한 sleeve-aware 게이트.
    # env MIN_RR_DAY/MIN_RR_SWING(양수 (0, 20) — 0/음수=모든 진입 차단이거나 무력, >=20=사실상 무제한).
    min_rr_day: float = 2.0
    min_rr_swing: float = 3.0
    # F-3(PLAN §6-1) 동시 보유 수 캡 — **회귀 복원**(2026-06-02 must-fix → flow_V2 재설계서 소실).
    # None = off(구 거동 byte-보존·미배선 호출부). env MAX_POSITIONS 가 SSOT(두 루프가 같은 키를 읽음).
    # 기본을 None 으로 두는 이유: 캡 값은 **정책**(owner 소관)이지 코드가 조용히 고를 값이 아니다.
    # heat 6% / trade당 0.5% 가 주는 실질 N≈12 는 "리스크" 축의 부산물일 뿐 신선도를 겨냥한 값이 아니며,
    # 등급 C 0.5x 사이징이 연속 발화하면 heat 를 0.25%씩 소모해 N=24 까지 열린다(감사 재현) — 그때
    # 틱이 ~10분이 되어 스톱 감시가 사실상 정지한다. 값 산정 근거 = 위 콜 산식 + prod 콜 지연 실측(F-P).
    max_positions: int | None = None

    def __post_init__(self) -> None:
        # FAIL-CLOSED on a misconfigured gross cap. ``get_float`` accepts ``float('nan')`` /
        # ``float('inf')`` (an env typo), and ``projected_pct > nan`` / ``> inf`` is ALWAYS False —
        # which would SILENTLY DISABLE the cap (fail-OPEN into a trade). A safety cap must never
        # silently turn off: a non-finite / non-positive value raises at construction so the loader
        # halts loudly for the operator to fix (deep-review MAJOR). >0 (not >=0): a 0% cap would
        # block every entry, which is a kill switch, not a gross cap — reject it as a likely typo.
        if not math.isfinite(self.max_gross_exposure_pct) or self.max_gross_exposure_pct <= 0:
            raise ValueError(
                f"max_gross_exposure_pct must be a finite number > 0, "
                f"got {self.max_gross_exposure_pct!r}"
            )
        # R2-b: heat cap 도 동일하게 fail-CLOSED — 비유한/<=0 은 침묵 무력화(fail-OPEN into a trade)라
        # boot 에서 loud 하게 거부(gross cap 과 동형). >0 (0% cap = 모든 진입 차단 = kill 스위치이지 heat
        # cap 이 아님 → 오타로 간주해 거부).
        if not math.isfinite(self.portfolio_heat_limit_pct) or self.portfolio_heat_limit_pct <= 0:
            raise ValueError(
                f"portfolio_heat_limit_pct must be a finite number > 0, "
                f"got {self.portfolio_heat_limit_pct!r}"
            )
        # F-3: 보유 수 캡 — 설정 시 int >= 1(off 는 None). 0/음수 = 모든 진입 차단(= kill 스위치이지
        # 캡이 아님·무음 매매정지) → 오타로 간주해 거부. bool 은 int subclass footgun 이라 배제
        # (True 가 조용히 "캡 1"이 되면 계좌가 1 포지션에 묶인다). gross/heat cap 과 동형 fail-CLOSED.
        if self.max_positions is not None and (
            type(self.max_positions) is bool
            or not isinstance(self.max_positions, int)
            or self.max_positions < 1
        ):
            raise ValueError(
                f"max_positions must be an int >= 1 or None, got {self.max_positions!r}"
            )
        # P3-1: 잔여 임계/가중도 env-tunable이므로 boot에서 범위검증한다(기본값은 전부 통과). hard/soft
        # threshold는 >0(0이면 항상 트리거=무력), penalty 가중은 >=0(0=penalty off 유효).
        # 비유한은 전부 거부(NaN 비교가 gross cap을 침묵 무력화한 교훈을 다른 필드에도 적용).
        for _name, _val in (
            ("spread_max_pct", self.spread_max_pct),
            ("daily_loss_limit_pct", self.daily_loss_limit_pct),
            ("cumulative_drawdown_limit_pct", self.cumulative_drawdown_limit_pct),
            ("min_rr_ratio", self.min_rr_ratio),
            ("rsi_overbought", self.rsi_overbought),
            ("volume_ratio_min", self.volume_ratio_min),
        ):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"RiskParams.{_name} must be a finite number > 0, got {_val!r}")
        for _name, _val in (
            ("liquidation_buffer_pct", self.liquidation_buffer_pct),
            ("sector_score_weak", self.sector_score_weak),
            ("penalty_data_warn", self.penalty_data_warn),
            ("penalty_rsi_overbought", self.penalty_rsi_overbought),
            ("penalty_mtf_misaligned", self.penalty_mtf_misaligned),
            ("penalty_volume_low", self.penalty_volume_low),
            ("penalty_sector_weak", self.penalty_sector_weak),
            ("penalty_regime_weak", self.penalty_regime_weak),
            ("penalty_risk_flag", self.penalty_risk_flag),
        ):
            if not (math.isfinite(_val) and _val >= 0):
                raise ValueError(f"RiskParams.{_name} must be a finite number >= 0, got {_val!r}")
        # P0-4: 손절폭 상한은 (0, 0.5) fraction — 0/음수/비유한이면 모든 진입 차단(kill)이거나 침묵
        # 무력(fail-open)이고, >=0.5 면 사실상 무제한(50% 손절폭 = 상한 의미 소실) → boot fail-loud.
        for _name, _val in (
            ("max_stop_pct_day", self.max_stop_pct_day),
            ("max_stop_pct_swing", self.max_stop_pct_swing),
        ):
            if not (math.isfinite(_val) and 0.0 < _val < 0.5):
                raise ValueError(
                    f"RiskParams.{_name} must be a finite fraction in (0, 0.5), got {_val!r}"
                )
        # T-3: sleeve 최소 R:R 은 (0, 20) — 0/음수면 무력(모든 target 통과)이거나 kill, >=20 이면 사실상
        # 무제한(달성 불가)이라 boot fail-loud(max_stop_pct 규약 동형).
        for _name, _val in (
            ("min_rr_day", self.min_rr_day),
            ("min_rr_swing", self.min_rr_swing),
        ):
            if not (math.isfinite(_val) and 0.0 < _val < 20.0):
                raise ValueError(
                    f"RiskParams.{_name} must be a finite number in (0, 20), got {_val!r}"
                )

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


def load_portfolio_risk_limits(settings: _SettingsGetFloat) -> RiskParams:
    """포트폴리오-레벨 자본보존 한도 4종을 env 에서 읽어 ``RiskParams`` 로 돌려준다(SSOT 로더).

    읽는 키·기본값은 order_loop 의 전체-필드 빌더와 **같다**: ``DAILY_LOSS_LIMIT_PCT``(2.0) ·
    ``CUMULATIVE_DRAWDOWN_LIMIT_PCT``(8.0) · ``MAX_GROSS_EXPOSURE_PCT``(100.0) ·
    ``RISK_PORTFOLIO_HEAT_LIMIT_PCT``(6.0). 나머지 필드는 :class:`RiskParams` 기본값이다 — 이
    로더의 소비자(KR shadow 진입 게이트 · US shadow 등록 게이트)는 **포트폴리오 4축만** 판정하고
    spread/liquidity 같은 per-proposal 축은 쓰지 않는다.

    이 함수가 생긴 이유: 같은 4줄이 observe(shadow)와 US 러너에 각각 복사되면 한쪽만 env 키를
    바꿔도 KR/US 임계가 조용히 갈린다(단일 장부인데 한도가 둘). ``__post_init__`` 가 비유한/<=0
    을 boot fail-loud 로 거부하므로 오설정이 캡을 침묵 무력화하지 못한다.
    """
    _def = RiskParams()
    return RiskParams(
        daily_loss_limit_pct=settings.get_float(
            "DAILY_LOSS_LIMIT_PCT", _def.daily_loss_limit_pct
        ),
        cumulative_drawdown_limit_pct=settings.get_float(
            "CUMULATIVE_DRAWDOWN_LIMIT_PCT", _def.cumulative_drawdown_limit_pct
        ),
        max_gross_exposure_pct=settings.get_float(
            "MAX_GROSS_EXPOSURE_PCT", _def.max_gross_exposure_pct
        ),
        portfolio_heat_limit_pct=settings.get_float(
            "RISK_PORTFOLIO_HEAT_LIMIT_PCT", _def.portfolio_heat_limit_pct
        ),
    )


class RiskEngine:
    """Stateless evaluator. Instantiate once with params; call evaluate() per proposal."""

    def __init__(self, params: RiskParams | None = None) -> None:
        self._p = params or RiskParams()

    @property
    def params(self) -> RiskParams:
        """The active RiskParams — the SINGLE source for both the hard-block thresholds AND the
        order loop's daily-loss / cumulative-drawdown ALERT thresholds (P3-1: the loop reads these
        live from here so an env override can never desync the alert from the block)."""
        return self._p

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
            self._chk_equity_source_stale,
            self._chk_proposal_valid,
            self._chk_stop_loss,
            self._chk_stop_width,
            self._chk_min_rr,
            self._chk_duplicate,
            self._chk_max_positions,
            self._chk_gross_exposure,
            self._chk_portfolio_heat,
            self._chk_daily_loss_limit,
            self._chk_cumulative_drawdown,
            self._chk_spread,
            self._chk_liquidity,
            self._chk_disclosure,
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

    def _chk_equity_source_stale(
        self, _c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # C8 점화 preflight: 라이브 잔고 equity 소싱이 실패했는데 양수 fallback을 sizing·daily-loss 분모로
        # 쓰는 상태(order_loop이 live_equity=None ∧ account_equity>0일 때 True로 세움). 분모를 신뢰할 수
        # 없으면 사이징이 과대/과소이고 daily-loss %도 오염되므로 신규 진입을 PAUSE한다 — daily-loss·
        # drawdown과 동일하게 진입만 막고 청산/킬스위치는 강제하지 않는다(보유 포지션 관리 불변). 소싱이
        # 복구되면 자동 해제. 같은 조건이 C8 CRITICAL alert도 발화(order_loop) → 운영자 가시성 + 리스크
        # 제거가 단일 소스. data_quality 바로 다음에 둬 "분모를 모르면 거래하지 않는다" 무결성 게이트를
        # 체인 상단에 묶는다(원칙 B: 경고가 아니라 제거).
        if p.equity_source_stale:
            return (
                HardBlockCode.EQUITY_SOURCE_STALE,
                "live account equity source stale (using a positive fallback) -- refusing NEW "
                "entry until the balance equity feed is restored",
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
        for name, value in (
            ("committed_notional_krw", c.committed_notional_krw),
            ("committed_risk_krw", c.committed_risk_krw),
        ):
            if value is not None and (not math.isfinite(value) or value <= 0.0):
                return HardBlockCode.INVALID_PROPOSAL, f"{name} must be finite > 0, got {value}"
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

    def _chk_stop_width(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # P0-4: 최종 손절폭(entry 대비)이 sleeve 상한을 넘으면 진입 REJECT. 판정식은 shadow 와 공통
        # (portfolio_gates.stop_width_breached). _chk_stop_loss 가 이미 None/>=entry 를 차단하므로 여기
        # 도달 시 stop 은 유효(<entry). 상한은 candidate.style(DAY/SWING)이 고른다(None=DAY=보수).
        # EB-0: 시나리오 백드 경로는 hard REJECT 면제 — 시나리오 우선 vs 전역 % 충돌 해소.
        # 넓은 stop → sizer 1R 로 qty 축소; qty<1 은 INVALID_PROPOSAL/사이징 skip. heat·naked·kill 유지.
        # stop_width_breached 판정식 자체는 측정/표시용으로 잔존(거절 사유 아님).
        if c.scenario_backed:
            return None
        if stop_width_breached(
            c.proposed_price,
            c.proposed_stop_loss,
            style=c.style,
            day_cap_frac=self._p.max_stop_pct_day,
            swing_cap_frac=self._p.max_stop_pct_swing,
        ):
            cap = self._p.max_stop_pct_swing if c.style == "SWING" else self._p.max_stop_pct_day
            stop_pct = (c.proposed_price - c.proposed_stop_loss) / c.proposed_price
            return (
                HardBlockCode.STOP_TOO_WIDE,
                (
                    f"stop width {stop_pct * 100:.2f}% > max "
                    f"{cap * 100:.2f}% (style={c.style or 'DAY-default'})"
                ),
            )
        return None

    def _chk_min_rr(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # T-3: scenario_target 기반 sleeve 최소 R:R 미달 시 진입 REJECT. 판정식은 shadow 와 공통
        # (portfolio_gates.rr_too_low). target=None(트레일 모드)·무효 stop/target 은 면제(fail-open).
        # EntryGateProfile.enforce_min_rr=False(돌파 open upside)도 면제 — strategy_id 로 해석
        # (미등록/None = 보수 기본 enforce=True). target 은 candidate 가 확정한 proposed_target 그대로.
        gate = resolve_entry_gate(strategy_id=c.strategy_id)
        if rr_too_low(
            c.proposed_price,
            c.proposed_stop_loss,
            c.proposed_target,
            style=c.style,
            min_rr_day=self._p.min_rr_day,
            min_rr_swing=self._p.min_rr_swing,
            enforce=gate.enforce_min_rr,
        ):
            cap = self._p.min_rr_swing if c.style == "SWING" else self._p.min_rr_day
            rr = (c.proposed_target - c.proposed_price) / (
                c.proposed_price - c.proposed_stop_loss
            )
            return (
                HardBlockCode.RR_TOO_LOW,
                (
                    f"R:R {rr:.2f} < min {cap:.2f} "
                    f"(style={c.style or 'DAY-default'}, target={c.proposed_target})"
                ),
            )
        return None

    @staticmethod
    def _dedup_axis(c: RiskContext, p: PortfolioState) -> tuple[str, frozenset]:
        """공존 live 슬라이스 B: dedup 이 판정할 (현재 키, 점유 키 집합).

        공존 배선(``open_setup_keys`` 비어있지 않음 ∧ ``strategy_id`` 있음) → **(symbol, strategy) 복합키
        축**(같은 종목의 다른 전략 setup 공존 허용·같은 setup 재진입만 차단·shadow ``has_setup``
        미러). 미배선/레거시/미등록전략 → **symbol 축**(open_symbols·byte-identical 폴백). 오늘 1 setup 1:1
        이면 두 축의 membership 판정이 동일 — 신 거동은 복수 setup 공존에만."""
        if p.open_setup_keys and c.strategy_id is not None:
            return make_position_key(c.symbol, c.strategy_id), p.open_setup_keys
        return c.symbol, p.open_symbols

    def _chk_duplicate(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # 공존 B: dedup 은 (symbol, strategy) 복합키 단위(공존 배선 시) — 같은 종목의 다른 setup 은 통과,
        # 같은 (symbol, strategy) 재진입만 차단. 미배선이면 symbol 축(byte-identical).
        cur, occupied = self._dedup_axis(c, p)
        if cur in occupied:
            return HardBlockCode.DUPLICATE_POSITION, f"{c.symbol} already has an open position"
        return None

    def _chk_max_positions(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # F-3 동시 보유 수 캡(회귀 복원 — 2026-06-02 must-fix 가 flow_V2 재설계서 소실).
        #
        # ⚠️ 카운트 축은 **_dedup_axis 를 재사용하지 않는다**(safety-audit S3-1). dedup 은 *멤버십*
        # 질문("이 키가 이미 있나")이라 축이 제안의 strategy_id 를 따라가도 무해하지만, 캡은
        # *cardinality* 질문("몇 개나 열려 있나")이다 — 축이 제안마다 흔들리면 같은 포트폴리오가
        # 제안에 따라 다른 크기로 세어진다. 실측 재현(cap=3, 심볼 2개에 setup 3개):
        #   strategy_id='S03' → open_setup_keys(3) → 차단 ✓
        #   strategy_id=None  → open_symbols(2)    → 통과 ✗ = 4번째 setup 진입 = 캡 돌파
        # (`_entry_strategy_id` 는 미해결 playbook 에서 None 이 될 수 있다.)
        # → **포트폴리오 상태만으로** 축을 정한다: open_setup_keys 가 있으면 그것(공존 = setup 각각
        # 1개 = 관리·스톱·신선도 비용이 개별), 없으면 symbol 축(미배선·레거시 폴백).
        #
        # 체인 순서: _chk_duplicate **뒤**. 이미 보유한 setup 의 재진입은 "캡 초과"가 아니라 "중복"이라
        # 사유가 정확해야 한다(캡이 앞서면 오분류).
        # None = off(inert). 여기 도달한 제안은 dedup 을 통과한 미보유 setup 이므로 진입 시 N+1 →
        # len >= cap 이면 차단(= 최대 cap 개까지만 보유). within-tick 다수 후보는 caller 가 매 BUY 마다
        # open_setup_keys/open_symbols 를 GROW 시켜 같은 틱 초과도 bound(2026-06-02 committed_open 패턴).
        if self._p.max_positions is None:
            return None
        occupied = p.open_setup_keys or p.open_symbols
        if len(occupied) >= self._p.max_positions:
            return (
                HardBlockCode.MAX_POSITIONS_REACHED,
                f"open positions {len(occupied)} >= cap {self._p.max_positions}",
            )
        return None

    def _chk_gross_exposure(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # RG-M2 포트폴리오 gross 노출 합계 cap. liquidation_buffer(종목당 cap)와
        # 보완: 이미 커밋된 gross(managed + working/open BUY notional, caller가 집계)에 이번 제안의
        # notional(proposed_price * qty, _chk_liquidation_buffer와 동일 basis)을 더한 합계가 equity 대비
        # cap을 넘으면 차단 → 5*20%=100% 같은 누적 과노출을 RiskEngine 레벨에서 집행. account_equity <= 0
        # (라이브 미소싱 default)이면 %를 계산할 수 없어 inert로 통과(날조 금지·A3 동형) — equity<=0 자체는
        # 체인 후단 _chk_liquidation_buffer가 LIQUIDATION_BUFFER_BAD로 별도 차단. 여기 도달하는 건 아직
        # 보유/약정되지 않은 NEW (symbol,strategy) setup 뿐(같은 setup 재진입은 _chk_duplicate 선행 차단;
        # 공존 B: 같은 종목의 2번째 setup 은 직렬화로 1번째 setup 이 이미 held/resting 인 뒤에만 도달하므로
        # 그 setup 의 gross 는 committed 에 잡혀 있고 proposed 는 진짜 추가분 = 이중 합산 없음·shadow
        # _entry_risk_gate_blocked 의 전-포지션 Σ 미러). caller가 same-tick BUY마다 gross를 GROW시켜 다중 후보
        # 진입도 합계로 bound.
        # account_equity가 비유한(inf/nan)이거나 <=0이면 %를 신뢰성 있게 계산할 수 없어 inert(A3 동형) —
        # nan equity는 projected_pct=nan→비교 항상 False=fail-open이 되므로 명시 가드로 차단.
        if not math.isfinite(p.account_equity) or p.account_equity <= 0:
            return None
        proposed_notional = (
            c.committed_notional_krw
            if c.committed_notional_krw is not None
            else c.proposed_price * c.proposed_qty
        )
        projected_gross = p.gross_exposure_krw + proposed_notional
        projected_pct = projected_gross / p.account_equity * 100.0
        if gross_exposure_breached(projected_pct, self._p.max_gross_exposure_pct):
            return (
                HardBlockCode.GROSS_EXPOSURE_EXCEEDED,
                (
                    f"projected gross exposure {projected_pct:.1f}% "
                    f"(committed {p.gross_exposure_krw:.0f} + proposed {proposed_notional:.0f} KRW) "
                    f"> max {self._p.max_gross_exposure_pct:.1f}%"
                ),
            )
        return None

    def _chk_portfolio_heat(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # R2-b 포트폴리오 총-R heat cap. 이미 커밋된 open-risk(managed Σ qty_open*per_share_risk, caller
        # 집계)에 이번 제안의 리스크((entry-stop)*qty)를 더한 합계가 equity*portfolio_heat_limit_pct 를
        # 넘으면 차단 → 손절폭 넓은 다수 포지션의 총-R 과소모를 개수/notional cap 아래에서도 집행.
        # account_equity 가 비유한/<=0 이면 %를 신뢰성 있게 계산할 수 없어 inert(gross·A3 동형·날조 금지).
        # stop_loss 는 체인 상단 _chk_stop_loss 가 이미 None/>=entry 를 차단하므로 여기 도달 시 유효하나,
        # 방어적으로 None 이면 이 제안의 리스크를 알 수 없어 skip(committed-only 판정은 하지 않음 —
        # _chk_stop_loss 가 먼저 blocked). 여기 도달분은 NEW (symbol,strategy) setup 뿐(같은 setup 재진입은
        # _chk_duplicate 선행 차단; 공존 B: 2번째 setup 은 직렬화로 1번째 setup 이 이미 heat 에 잡힌 뒤에만
        # 도달 → proposed 리스크는 진짜 추가분·이중계상 없음·shadow 미러) → open_risk_krw 에 미포함된
        # proposed 리스크를 더하는 게 정확.
        if not math.isfinite(p.account_equity) or p.account_equity <= 0:
            return None
        if c.proposed_stop_loss is None:
            return None
        proposed_risk = (
            c.committed_risk_krw
            if c.committed_risk_krw is not None
            else (c.proposed_price - c.proposed_stop_loss) * c.proposed_qty
        )
        projected_heat = p.open_risk_krw + proposed_risk
        projected_pct = projected_heat / p.account_equity * 100.0
        if portfolio_heat_breached(projected_pct, self._p.portfolio_heat_limit_pct):
            return (
                HardBlockCode.PORTFOLIO_HEAT,
                (
                    f"projected portfolio heat {projected_pct:.2f}% "
                    f"(committed {p.open_risk_krw:.0f} + proposed {proposed_risk:.0f} KRW risk) "
                    f">= max {self._p.portfolio_heat_limit_pct:.2f}%"
                ),
            )
        return None

    def _chk_daily_loss_limit(
        self, _c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        if daily_loss_breached(p.daily_pnl_pct, self._p.daily_loss_limit_pct):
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
        # 동일 정책: RiskEngine 은 진입만 막고 청산은 강제하지 않는다(청산=자본보존, 차단 무관). 무인
        # 킬스위치 auto-trip 은 이 RiskEngine 이 아니라 루프층(order_loop 메인 while — env AUTO_KILL_ON_
        # BREACH 기본 true)이 breach 시 KillSwitch.activate 로 집행하며, 다음 틱부터 kill 이 진입을 차단한다
        # (해제는 수동). cumulative_drawdown_pct는 음수 아님(0=peak에 있음). 미상(equity 미소싱)이면
        # 호출부가 0.0을 넘겨 비활성(무날조).
        if cumulative_drawdown_breached(
            p.cumulative_drawdown_pct, self._p.cumulative_drawdown_limit_pct
        ):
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

    def _chk_disclosure(
        self, c: RiskContext, _p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # DART block 등급 위험공시(상폐/횡령/감사거절/부도/거래정지) — 전략 신호가 아닌 거래불가-급
        # 객관 리스크라 소프트 가중 대상이 아님(hard block). 생산 = fundamentals.disclosure_vote →
        # ranker risk_flags 병합 → candidate.risk_flags.
        if "disclosure_block" in c.candidate_risk_flags:
            return (
                HardBlockCode.DISCLOSURE_RISK,
                "candidate flagged disclosure_block (DART block-grade disclosure)",
            )
        return None

    def _chk_rr_ratio(
        self, c: RiskContext, _p: PortfolioState, rr_ratio: float | None
    ) -> tuple | None:
        # M-F2(§3-J latent 봉인): caller rr_ratio 기반 절대 R:R floor. live 호출부는 전부 rr_ratio=None
        # 이라 현재 휴면이나, 후일 배선 시 돌파(open upside) 진입이 _chk_min_rr 은 enforce_min_rr=False 로
        # 면제되는데 여기서 조용히 이중차단되는 것을 방지 — _chk_min_rr 과 동일 면제 정합(미상/None
        # strategy_id = 보수 기본 enforce=True 라 배선 전 거동 불변).
        if rr_ratio is None:
            return None
        gate = resolve_entry_gate(strategy_id=c.strategy_id)
        if gate.enforce_min_rr and rr_ratio < self._p.min_rr_ratio:
            return (
                HardBlockCode.RR_BELOW_ABSOLUTE_MIN,
                f"R:R {rr_ratio:.2f} < minimum {self._p.min_rr_ratio:.2f}",
            )
        return None

    def _chk_liquidation_buffer(
        self, c: RiskContext, p: PortfolioState, _r: float | None
    ) -> tuple | None:
        # Non-finite (nan/inf) or non-positive equity cannot yield a trustworthy exposure % —
        # block (fail-CLOSED) rather than let a nan comparison pass. In the live order path the
        # RiskSizer already refuses to size against non-finite equity (no entry reaches here), but
        # this keeps RiskEngine a sound STANDALONE safety boundary (Codex /codex-safety).
        if not math.isfinite(p.account_equity) or p.account_equity <= 0:
            return HardBlockCode.LIQUIDATION_BUFFER_BAD, "account_equity is non-finite, zero, or negative"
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

        # None = MTF 신호 부재(producer 미배선) → 스킵(honest-absent). False(실측 misaligned)만 발화.
        if ctx.is_mtf_aligned is False:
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

        # None = sector feed 부재 → 스킵(honest-absent). 실측 점수가 약할 때만 발화.
        if ctx.sector_score is not None and ctx.sector_score < self._p.sector_score_weak:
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

        # All other risk flags (excluding low_liquidity / disclosure_block which are hard blocks)
        extra_flags = {
            f for f in ctx.candidate_risk_flags
            if f not in ("low_liquidity", "market_regime_bearish", "disclosure_block")
        }
        for flag in sorted(extra_flags):
            penalties.append(SoftPenalty(
                code=SoftPenaltyCode.CANDIDATE_RISK_FLAG,
                description=f"candidate risk flag: {flag}",
                score_impact=self._p.penalty_risk_flag,
            ))

        return penalties
