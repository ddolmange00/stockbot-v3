"""Signal-labeling + net-of-cost aggregation core (T3/AB-0001 backtest substrate).

Binds the three measurement primitives into one honest implementation (principle D — single
source for "did this signal work, net of cost"):
  - triple_barrier.first_touch  → which barrier a signal's forward path hit first (GROSS)
  - cost_model.KrCostModel      → round-trip KR cost subtracted to get NET return
  - (FDR via multiple_testing)  → applied downstream when comparing many signals/strategies

A "win" is a NET-positive outcome (return after round-trip cost > 0), NOT merely an UPPER touch:
a +5% target that costs 0.33% round-trip is a +4.67% net win, but a VERTICAL exit at +0.2% gross
is a NET LOSS once cost is paid. This is the anti-optimism the window-max measurement lacked.

This is the pure labeling/aggregation layer. The HISTORICAL DATA FEED (look-ahead-gated bar replay,
V2_1 HistoricalMarketDataProvider) is the next AB-0001 slice; it produces the SignalPath inputs this
consumes. NONE outcomes (no evaluable bars) are excluded from rates — honest, not counted as loss.

EXIT-RULE COMPARISON (additive, default unchanged): ``label_signal``/``run_backtest`` exit on the
fixed triple-barrier by DEFAULT (existing behavior, byte-for-byte). An OPTIONAL ``exit_rule`` swaps
the exit hypothesis for the SAME forward path — currently a Chandelier ATR trailing stop
(``chandelier_exit_outcome``). This lets the measure-then-weight loop (§G) compare a trailing exit
against the fixed barrier on identical signals and report each one's net-of-cost stats / Sharpe /
CVaR — exit-rule edge measured BEFORE any trailing stop touches the live order path (post-shakeout).
Both exit rules produce a ``BarrierOutcome``-shaped result (label + gross return_pct + touch_index),
so the net-of-cost / win / MFE-MAE machinery downstream is identical regardless of exit rule.

Pure: stdlib only, consumes engine.shared.quant siblings, no upward imports.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Protocol

from engine.shared.quant.chandelier import ChandelierParams, chandelier_exit_outcome
from engine.shared.quant.cost_model import DEFAULT_KR_COST, KrCostModel
from engine.shared.quant.risk_metrics import (
    conditional_value_at_risk,
    max_drawdown,
    returns_to_equity,
)
from engine.shared.quant.slippage import (
    DEFAULT_SIZE_AWARE_SLIPPAGE,
    SizeAwareSlippageModel,
    size_aware_slippage_bps,
)
from engine.shared.quant.trade_attribution import Excursions, compute_mfe_mae
from engine.shared.quant.triple_barrier import BarrierOutcome, Barriers, TouchLabel, first_touch


@dataclass(frozen=True)
class SignalPath:
    """한 진입 신호 + 그 이후 forward 봉 경로(시간 오름차순, 동일 길이).

    ``warmup_bars`` (optional): pre-entry OHLC bars ``(high, low, close)`` oldest-first, used ONLY by
    a trailing exit rule (Chandelier) to arm its ATR stop from forward bar 0 (the realistic case — at
    entry you already hold the prior month of daily bars). The fixed triple-barrier exit IGNORES it.
    """

    entry_price: float
    highs: Sequence[float]
    lows: Sequence[float]
    closes: Sequence[float]
    label: str = ""  # optional provenance (symbol/date/tag) — 집계엔 무관, 추적용
    warmup_bars: Sequence[tuple[float, float, float]] | None = None
    # Forward bar OPENS (optional, 동일 길이) — LOWER 갭스루 체결가 정직화 입력: open<=stop 갭다운이면
    # 스톱가가 아닌 시가로 손실 기재 = 보수. None = 기존 동작(스톱/배리어 레벨 기재). BOTH exit rules가
    # 동일 적용 — first_touch(고정배리어)와 chandelier_exit_outcome(트레일링) 둘 다 opens=path.opens를
    # 받아 갭다운을 시가로 체결한다(2026-06-14 교차검증 감사: 둘이 비대칭이면 트레일링 비교가 갭일에
    # 유리하게 편향됨 → 대칭화). 일봉 OHLC 봉-단위 한계는 opens 미제공 시에만 잔존.
    opens: Sequence[float] | None = None
    # 진입 직전(참조) 세션의 거래대금(원) — size-aware 비용(round_trip_for) 입력. None = 미상
    # (보수 fallback). run_backtest 자체는 사용하지 않음(flat cost) — 소비자가 rebase에 쓴다.
    turnover_krw: float | None = None


class ExitRule(Protocol):
    """An exit hypothesis: a SignalPath's forward bars → a ``BarrierOutcome``-shaped result.

    The default is the fixed triple-barrier (``TripleBarrierExit``); ``ChandelierExit`` swaps in a
    trailing stop. Both return a ``BarrierOutcome`` (label + GROSS return_pct + touch_index) so the
    net-of-cost / win / MFE-MAE layer in ``label_signal`` is exit-rule-agnostic.
    """

    def evaluate(self, path: SignalPath) -> BarrierOutcome: ...


@dataclass(frozen=True)
class TripleBarrierExit:
    """Fixed triple-barrier exit (the DEFAULT — wraps ``triple_barrier.first_touch`` unchanged)."""

    barriers: Barriers

    def evaluate(self, path: SignalPath) -> BarrierOutcome:
        return first_touch(
            path.entry_price, path.highs, path.lows, path.closes, self.barriers,
            opens=path.opens,
        )


@dataclass(frozen=True)
class ChandelierExit:
    """Chandelier ATR trailing-stop exit (the alternative — wraps ``chandelier_exit_outcome``).

    Produces a ``BarrierOutcome`` from the ``ChandelierOutcome`` so ``label_signal`` treats it exactly
    like a triple-barrier result (LOWER = trailing-stop hit, VERTICAL = held to horizon, NONE =
    no evaluable path). ``params`` carries the lookback/multiplier/tier (V2 chandelier config).
    """

    params: ChandelierParams = field(default_factory=ChandelierParams)

    def evaluate(self, path: SignalPath) -> BarrierOutcome:
        out = chandelier_exit_outcome(
            path.entry_price, path.highs, path.lows, path.closes, self.params,
            warmup_bars=path.warmup_bars, opens=path.opens,
        )
        return BarrierOutcome(
            label=out.label, return_pct=out.return_pct, touch_index=out.touch_index
        )


@dataclass(frozen=True)
class LabeledSignal:
    outcome: BarrierOutcome      # GROSS first-touch result
    net_return_pct: float        # outcome.return_pct - round_trip cost (NONE → 0.0)
    win: bool                    # net_return_pct > 0 (NONE/loss → False)
    evaluable: bool              # outcome.label is not NONE (rate denominators exclude non-evaluable)
    excursions: Excursions | None = None  # MFE/MAE over the forward path (None if path empty)


@dataclass(frozen=True)
class BacktestSummary:
    n: int                              # total signals
    n_evaluable: int                    # signals with a usable forward (excludes NONE)
    wins: int                           # net-positive outcomes
    win_rate: float | None              # wins / n_evaluable (None if none evaluable)
    avg_net_return_pct: float | None    # mean net return over evaluable (None if none)
    total_net_return_pct: float         # sum of net returns over evaluable (1-unit-per-signal)
    label_counts: dict[str, int]        # {upper,lower,vertical,none: count}
    # Tail / path risk over the per-signal NET returns (the left tail Sharpe/win-rate hide). Both are
    # measurement-only (reported, never auto-gating §G). None when fewer evaluable signals than the
    # tail floor (cvar_5pct) / no evaluable signals (max_drawdown_pct). Same cross-sectional sample as
    # win_rate — treat each signal's net return as one observation (NOT a time series).
    cvar_5pct: float | None = None       # CVaR(alpha=0.05) of net returns, % loss magnitude (>=0); honest-None if <30
    max_drawdown_pct: float | None = None  # peak-to-trough of the compounded net-return equity curve, %

    def to_dict(self) -> dict:
        return {
            "n": self.n,
            "n_evaluable": self.n_evaluable,
            "wins": self.wins,
            "win_rate": self.win_rate,
            "avg_net_return_pct": self.avg_net_return_pct,
            "total_net_return_pct": self.total_net_return_pct,
            "label_counts": dict(self.label_counts),
            "cvar_5pct": self.cvar_5pct,
            "max_drawdown_pct": self.max_drawdown_pct,
        }


def label_signal(
    path: SignalPath,
    barriers: Barriers,
    cost: KrCostModel = DEFAULT_KR_COST,
    *,
    stop_price: float | None = None,
    exit_rule: ExitRule | None = None,
) -> LabeledSignal:
    """한 신호의 forward 경로 → NET-of-cost 라벨 + MFE/MAE 경로 진단.

    GROSS first-touch에서 왕복비용 차감(net). 추가로 MFE/MAE 발췌(excursions) — "어떻게 그 EXIT에
    도달했나"(진입/스톱 품질 진단, 원칙 D 단일 소스). **보유한 봉 구간만** 본다: forward high/low를
    outcome.touch_index까지(포함) 슬라이스해 측정 — 그래야 bar0 익절 후 bar1 하락 같은 '보유하지 않은'
    봉을 MAE로 날조하지 않는다(look-ahead 금지와 동형). ⚠️ 일봉 OHLC는 같은 봉 안에서 high/low의
    순서를 모르므로(exit봉의 그 봉 내 low가 익절 전인지 후인지 불명) 이는 **봉-단위 보수적 excursion**
    이다(정확한 intrabar 경로는 분봉 필요 — Codex). ``stop_price`` 주면 R-정규화도 채움(없으면 pct만).
    NONE(보유봉 없음) → excursions None.

    EXIT RULE: ``exit_rule=None`` (default) → the fixed triple-barrier on ``barriers`` (existing
    behavior, unchanged). Pass an ``ExitRule`` (e.g. ``ChandelierExit``) to swap the exit hypothesis
    for the SAME path — ``barriers`` is then ignored for the EXIT (the rule decides), and net-of-cost
    / win / MFE-MAE are computed identically on the rule's ``BarrierOutcome``.
    """
    if exit_rule is None:
        outcome = first_touch(
            path.entry_price, path.highs, path.lows, path.closes, barriers, opens=path.opens
        )
    else:
        outcome = exit_rule.evaluate(path)
    evaluable = outcome.label is not TouchLabel.NONE
    # Excursions over only the HELD bars (entry .. touch_index inclusive). NONE → touch_index -1 →
    # no held bars → None (never measure an excursion on a bar the trade didn't hold).
    if evaluable and outcome.touch_index >= 0:
        held = outcome.touch_index + 1
        excursions = compute_mfe_mae(
            path.entry_price, path.highs[:held], path.lows[:held], stop_price=stop_price
        )
    else:
        excursions = None
    if not evaluable:
        return LabeledSignal(
            outcome=outcome, net_return_pct=0.0, win=False, evaluable=False,
            excursions=excursions,
        )
    net = outcome.return_pct - cost.round_trip_pct()
    return LabeledSignal(
        outcome=outcome, net_return_pct=net, win=net > 0.0, evaluable=True,
        excursions=excursions,
    )


def run_backtest(
    signals: Sequence[SignalPath],
    barriers: Barriers,
    cost: KrCostModel = DEFAULT_KR_COST,
    *,
    exit_rule: ExitRule | None = None,
) -> BacktestSummary:
    """신호 묶음 → NET-of-cost 집계. NONE(평가불가)은 분모서 제외(정직 — 손실로 세지 않음).

    가정(Codex): **신호당 1단위 equal-weight**(포지션 사이징·자본가중 없음). total_net_return_pct는
    단위-합이지 자본수익률 아님 — 사이징은 RiskSizer 영역(이 측정 레이어 밖).

    EXIT RULE: ``exit_rule=None`` (default) → fixed triple-barrier (unchanged). Pass an ``ExitRule``
    (e.g. ``ChandelierExit(params)``) to score the SAME signals under a trailing exit — the
    measure-then-weight exit comparison. Both report the same summary shape; the caller compares
    Sharpe/CVaR/maxDD across exit rules.

    Also reports the LEFT TAIL the central-tendency stats hide: ``cvar_5pct`` (Expected Shortfall of
    the per-signal net returns at alpha=5%, honest-None below 30 evaluable signals) and
    ``max_drawdown_pct`` (peak-to-trough of the equity curve formed by compounding the evaluable net
    returns IN SIGNAL ORDER — a cross-signal path proxy, NOT a calendar-time drawdown).
    """
    labeled = [label_signal(s, barriers, cost, exit_rule=exit_rule) for s in signals]
    evaluable = [ls for ls in labeled if ls.evaluable]
    wins = sum(1 for ls in evaluable if ls.win)
    counts = {label.value: 0 for label in TouchLabel}
    for ls in labeled:
        counts[ls.outcome.label.value] += 1

    n_eval = len(evaluable)
    win_rate = (wins / n_eval) if n_eval else None
    total_net = math.fsum(ls.net_return_pct for ls in evaluable)
    avg_net = (total_net / n_eval) if n_eval else None

    # Tail / path risk over the per-signal NET returns. net_return_pct is in PERCENT; CVaR/maxDD work
    # in fractions, so convert (÷100) on the way in and report back in % (x100). cvar honest-None
    # below its 30-obs floor; max_drawdown 0.0 on an empty/monotone curve.
    net_fracs = [ls.net_return_pct / 100.0 for ls in evaluable]
    cvar_frac = conditional_value_at_risk(net_fracs, alpha=0.05) if net_fracs else None
    cvar_5pct = (cvar_frac * 100.0) if cvar_frac is not None else None
    max_dd_pct: float | None = None
    if net_fracs:
        # Equity from compounding net returns in signal order. A per-signal net <= -100% is impossible
        # (a round trip cannot lose more than the stake), but guard defensively: returns_to_equity
        # raises on <= -100%, so clamp the (already bounded) fracs just above -1 before compounding.
        safe = [max(r, -0.999999) for r in net_fracs]
        # include_start=True seeds the curve with the 1.0 origin so a first-signal LOSS counts as a
        # drawdown from initial capital (else returns_to_equity drops the origin and understates it).
        max_dd_pct = max_drawdown(returns_to_equity(safe, include_start=True)) * 100.0

    return BacktestSummary(
        n=len(signals),
        n_evaluable=n_eval,
        wins=wins,
        win_rate=win_rate,
        avg_net_return_pct=avg_net,
        total_net_return_pct=total_net,
        label_counts=counts,
        cvar_5pct=cvar_5pct,
        max_drawdown_pct=max_dd_pct,
    )


def size_aware_round_trip_pct(
    cost: KrCostModel,
    *,
    notional: float,
    adv: float,
    sigma_daily_bps: float,
    spread_bps: float,
    market_entry: bool = True,
    market_exit: bool = True,
    slippage_model: SizeAwareSlippageModel = DEFAULT_SIZE_AWARE_SLIPPAGE,
) -> float:
    """Round-trip cost % using DEPTH/SIZE-AWARE slippage instead of ``cost``'s flat slippage_bps.

    Commission (both sides) + 증권거래세 (sell) come from ``cost`` UNCHANGED; the slippage on each
    MARKET leg is replaced by ``size_aware_slippage_bps`` (grows with notional/ADV — a large order
    pays more). This is the opt-in honest-cost basis for a backtest that knows the order's size and
    the name's liquidity; callers without size/ADV keep using ``cost.round_trip_pct()`` (flat).

    Returns the % to SUBTRACT from a gross move (same meaning as ``KrCostModel.round_trip_pct``).
    Does NOT mutate ``cost`` — ``KrCostModel`` behavior is unchanged (slippage.py is additive).
    Raises via the underlying validators on malformed size/liquidity inputs.
    """
    commission = cost.commission_rate_pct * 2.0
    tax = cost.tax_rate_pct
    slip_pct = 0.0
    for is_market in (market_entry, market_exit):
        if is_market:
            bps = size_aware_slippage_bps(
                notional=notional, adv=adv, sigma_daily_bps=sigma_daily_bps,
                spread_bps=spread_bps, is_market_order=True, model=slippage_model,
            )
            slip_pct += bps / 100.0  # bps → %
    return commission + tax + slip_pct
