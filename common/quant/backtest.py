"""Signal-labeling + net-of-cost aggregation core (T3/AB-0001 backtest substrate).

Binds the three measurement primitives into one honest implementation (principle D — single
source for "did this signal work, net of cost"):
  - triple_barrier.first_touch  → which barrier a signal's forward path hit first (GROSS)
  - cost_model.KrCostModel      → round-trip KR cost subtracted to get NET return
  - (FDR via multiple_testing)  → applied downstream when comparing many signals/strategies

A "win" is a NET-positive outcome (return after round-trip cost > 0), NOT merely an UPPER touch:
a +5% target that costs 0.31% round-trip is a +4.69% net win, but a VERTICAL exit at +0.2% gross
is a NET LOSS once cost is paid. This is the anti-optimism the window-max measurement lacked.

This is the pure labeling/aggregation layer. The HISTORICAL DATA FEED (look-ahead-gated bar replay,
V2_1 HistoricalMarketDataProvider) is the next AB-0001 slice; it produces the SignalPath inputs this
consumes. NONE outcomes (no evaluable bars) are excluded from rates — honest, not counted as loss.

Pure: stdlib only, consumes common.quant siblings, no upward imports.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from common.quant.cost_model import DEFAULT_KR_COST, KrCostModel
from common.quant.slippage import (
    DEFAULT_SIZE_AWARE_SLIPPAGE,
    SizeAwareSlippageModel,
    size_aware_slippage_bps,
)
from common.quant.trade_attribution import Excursions, compute_mfe_mae
from common.quant.triple_barrier import BarrierOutcome, Barriers, TouchLabel, first_touch


@dataclass(frozen=True)
class SignalPath:
    """한 진입 신호 + 그 이후 forward 봉 경로(시간 오름차순, 동일 길이)."""

    entry_price: float
    highs: Sequence[float]
    lows: Sequence[float]
    closes: Sequence[float]
    label: str = ""  # optional provenance (symbol/date/tag) — 집계엔 무관, 추적용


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

    def to_dict(self) -> dict:
        return {
            "n": self.n,
            "n_evaluable": self.n_evaluable,
            "wins": self.wins,
            "win_rate": self.win_rate,
            "avg_net_return_pct": self.avg_net_return_pct,
            "total_net_return_pct": self.total_net_return_pct,
            "label_counts": dict(self.label_counts),
        }


def label_signal(
    path: SignalPath,
    barriers: Barriers,
    cost: KrCostModel = DEFAULT_KR_COST,
    *,
    stop_price: float | None = None,
) -> LabeledSignal:
    """한 신호의 forward 경로 → NET-of-cost 라벨 + MFE/MAE 경로 진단.

    GROSS first-touch에서 왕복비용 차감(net). 추가로 MFE/MAE 발췌(excursions) — "어떻게 그 EXIT에
    도달했나"(진입/스톱 품질 진단, 원칙 D 단일 소스). **보유한 봉 구간만** 본다: forward high/low를
    outcome.touch_index까지(포함) 슬라이스해 측정 — 그래야 bar0 익절 후 bar1 하락 같은 '보유하지 않은'
    봉을 MAE로 날조하지 않는다(look-ahead 금지와 동형). ⚠️ 일봉 OHLC는 같은 봉 안에서 high/low의
    순서를 모르므로(exit봉의 그 봉 내 low가 익절 전인지 후인지 불명) 이는 **봉-단위 보수적 excursion**
    이다(정확한 intrabar 경로는 분봉 필요 — Codex). ``stop_price`` 주면 R-정규화도 채움(없으면 pct만).
    NONE(보유봉 없음) → excursions None.
    """
    outcome = first_touch(path.entry_price, path.highs, path.lows, path.closes, barriers)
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
) -> BacktestSummary:
    """신호 묶음 → NET-of-cost 집계. NONE(평가불가)은 분모서 제외(정직 — 손실로 세지 않음).

    가정(Codex): **신호당 1단위 equal-weight**(포지션 사이징·자본가중 없음). total_net_return_pct는
    단위-합이지 자본수익률 아님 — 사이징은 RiskSizer 영역(이 측정 레이어 밖).
    """
    labeled = [label_signal(s, barriers, cost) for s in signals]
    evaluable = [ls for ls in labeled if ls.evaluable]
    wins = sum(1 for ls in evaluable if ls.win)
    counts = {label.value: 0 for label in TouchLabel}
    for ls in labeled:
        counts[ls.outcome.label.value] += 1

    n_eval = len(evaluable)
    win_rate = (wins / n_eval) if n_eval else None
    total_net = math.fsum(ls.net_return_pct for ls in evaluable)
    avg_net = (total_net / n_eval) if n_eval else None
    return BacktestSummary(
        n=len(signals),
        n_evaluable=n_eval,
        wins=wins,
        win_rate=win_rate,
        avg_net_return_pct=avg_net,
        total_net_return_pct=total_net,
        label_counts=counts,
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
