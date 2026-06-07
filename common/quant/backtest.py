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
) -> LabeledSignal:
    """한 신호의 forward 경로 → NET-of-cost 라벨. GROSS first-touch에서 왕복비용 차감."""
    outcome = first_touch(path.entry_price, path.highs, path.lows, path.closes, barriers)
    evaluable = outcome.label is not TouchLabel.NONE
    if not evaluable:
        return LabeledSignal(outcome=outcome, net_return_pct=0.0, win=False, evaluable=False)
    net = outcome.return_pct - cost.round_trip_pct()
    return LabeledSignal(outcome=outcome, net_return_pct=net, win=net > 0.0, evaluable=True)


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
