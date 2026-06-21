"""Multi-horizon forward-edge measurement (V3-EXCELLENCE measure-then-weight enhancement).

V3's measurement layer labels a signal's forward path at ONE fixed horizon (``forward_days``):
``triple_barrier.first_touch`` over the entry-date session plus ``forward_days - 1`` following
sessions. But a signal may carry edge at a 3-session hold and none at 1, or vice-versa. Measuring
the SAME forward path at MULTIPLE horizons {1,3,5,10} lets the system find where each signal/config's
edge actually LIVES — its optimal holding period — directly informing how long to hold (higher yield
by matching hold time to the edge). This is MEASUREMENT (evidence), never an auto-applied weight
(V3 ⑤ measure-then-weight): it produces per-horizon outcomes, it does not flip any bot parameter.

LOOK-AHEAD SAFETY (the whole reason truncation is legal). The forward bars are fetched ONCE to the
MAX horizon and are ALL strictly after entry (the same look-ahead gate ``build_signal_paths`` /
tag_verdict already enforce — entry reference = the prior session's close, forward = entry-date
session onward, all unseen at the premarket scan). Horizon ``h`` re-labels the SAME path TRUNCATED to
its first ``h`` forward bars (``highs[:h]/lows[:h]/closes[:h]``). A shorter horizon = STRICTLY LESS
future data, never more — truncation cannot introduce a future bar that the full path did not already
contain. We do NOT re-fetch per horizon (one fetch, many truncations).

CONSISTENCY WITH THE FIXED-HORIZON LAYER: each horizon's outcome is computed by the EXISTING
``label_signal`` (which calls ``first_touch``) on the truncated window with the vertical barrier
re-capped to that horizon (``max_bars = h``). So horizon ``h``'s number is BYTE-IDENTICAL to what a
single-horizon ``run_backtest`` with ``forward_days = h`` would have produced on the same fetched path
(``first_touch`` already does ``horizon = min(n, max_bars)``, so truncating the bars OR capping
``max_bars`` are equivalent — we do BOTH, belt-and-suspenders, and assert it in tests). Net-of-cost,
win, MFE/MAE all flow through ``label_signal`` unchanged — no second labeling convention.

Pure: stdlib only, consumes ``engine.shared.quant`` siblings (``backtest``/``triple_barrier``/``cost_model``),
no upward imports (engine/shared/ dependency rule). Raise on bad input; honest-None where a horizon has no
evaluable bar (never a fabricated outcome).
"""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass

from engine.shared.quant.backtest import LabeledSignal, SignalPath, label_signal
from engine.shared.quant.cost_model import DEFAULT_KR_COST, KrCostModel
from engine.shared.quant.triple_barrier import Barriers


def validate_horizons(horizons: Sequence[int]) -> tuple[int, ...]:
    """Validated, de-duplicated, ascending horizons (each an int >= 1). Raise on malformed input.

    Sorting + dedup makes the result deterministic regardless of caller order and guarantees the
    truncation ``path.highs[:h]`` is well-defined (h >= 1). An empty horizon set is a caller bug.
    Public (deep-review 2026-06-10): runner main이 비싼 fetch 전에 입력 검증에 재사용.
    """
    if not horizons:
        raise ValueError("horizons must be a non-empty sequence")
    out: list[int] = []
    for h in horizons:
        if not isinstance(h, int) or isinstance(h, bool) or h < 1:
            raise ValueError(f"each horizon must be an int >= 1, got {h!r}")
        out.append(h)
    return tuple(sorted(set(out)))


_validate_horizons = validate_horizons  # back-compat alias


def _truncate(path: SignalPath, h: int) -> SignalPath:
    """A copy of ``path`` whose forward bars are truncated to the first ``h`` (look-ahead-safe).

    Slicing keeps only the EARLIEST ``h`` forward bars — strictly less future than the full path,
    never more. ``entry_price`` / ``label`` are unchanged; ``warmup_bars`` (pre-entry, used only by a
    trailing exit rule) is preserved verbatim — truncation is a FORWARD-window operation only.
    """
    return SignalPath(
        entry_price=path.entry_price,
        highs=path.highs[:h],
        lows=path.lows[:h],
        closes=path.closes[:h],
        label=path.label,
        warmup_bars=path.warmup_bars,
        # 진입-시점 메타(turnover)·갭스루 입력(opens)도 보존 — truncation은 forward-window 연산일
        # 뿐, 경로 메타를 떨구면 안 된다(deep-review: 떨굼 = 소비자별 침묵 flat-cost 강등 위험).
        opens=path.opens[:h] if path.opens is not None else None,
        turnover_krw=path.turnover_krw,
    )


def _barriers_for_horizon(
    barriers: Barriers | Mapping[int, Barriers], h: int
) -> Barriers:
    """The Barriers to use at horizon ``h``.

    - A FIXED ``Barriers``: reuse its upper/lower %, but re-cap the vertical barrier to ``max_bars =
      h`` so the time barrier expires at horizon ``h`` (``min(len(bars), h)`` inside ``first_touch``).
      This is what makes horizon ``h``'s outcome equal a single-horizon run with ``forward_days = h``.
    - A per-horizon ``Mapping[int, Barriers]``: the caller supplies an explicit Barriers for each
      horizon (e.g. wider stop for a longer hold). Every requested horizon MUST be present — a missing
      key is a caller bug (fail loud, never silently fall back to a default).
    """
    if isinstance(barriers, Mapping):
        if h not in barriers:
            raise ValueError(f"no Barriers supplied for horizon {h} (per-horizon mapping incomplete)")
        return barriers[h]
    return Barriers(upper_pct=barriers.upper_pct, lower_pct=barriers.lower_pct, max_bars=h)


def label_signal_multi_horizon(
    path: SignalPath,
    barriers: Barriers | Mapping[int, Barriers],
    horizons: Sequence[int],
    cost: KrCostModel = DEFAULT_KR_COST,
) -> dict[int, LabeledSignal]:
    """Re-label ONE forward path (fetched to max horizon) at EACH horizon → per-horizon LabeledSignal.

    For each horizon ``h`` in ``horizons``: truncate the forward bars to ``[:h]`` (look-ahead-safe —
    shorter = less future), cap/select the Barriers for ``h`` (``_barriers_for_horizon``), and run the
    EXISTING ``label_signal`` (first-touch + net-of-cost + MFE/MAE) on that truncated window. No new
    barrier loop, no re-fetch. A horizon with no evaluable bar (e.g. the path is shorter than the
    other horizons but ``h`` slices to an all-non-finite window) yields a ``LabeledSignal`` with
    ``evaluable=False`` — honest, not a fabricated outcome.

    Returns ``{h: LabeledSignal}`` for every (validated, de-duplicated) horizon. ``barriers`` is either
    a single ``Barriers`` (its ``max_bars`` re-capped to each ``h``) or a ``Mapping[int, Barriers]``
    giving an explicit barrier per horizon (every requested horizon must be present).
    """
    hs = validate_horizons(horizons)
    return {
        h: label_signal(_truncate(path, h), _barriers_for_horizon(barriers, h), cost)
        for h in hs
    }


@dataclass(frozen=True)
class HorizonNet:
    """One signal's net-of-cost outcome at one horizon (the minimal cross-horizon comparison unit)."""

    horizon: int
    net_return_pct: float    # 0.0 if not evaluable (flat — same convention as the fixed-horizon layer)
    label: str               # TouchLabel value (upper/lower/vertical/none)
    evaluable: bool
    win: bool


def net_by_horizon(
    path: SignalPath,
    barriers: Barriers | Mapping[int, Barriers],
    horizons: Sequence[int],
    cost: KrCostModel = DEFAULT_KR_COST,
) -> dict[int, HorizonNet]:
    """``{h: HorizonNet}`` — the per-horizon net-of-cost summary of one signal (thin over labeling).

    Convenience over ``label_signal_multi_horizon`` for the measurement entry point: it carries the
    net return a config's per-period column needs, plus the label/evaluable/win flags, per horizon.
    A non-evaluable horizon reports ``net_return_pct = 0.0`` (flat) — identical to how the existing
    ``run_overfitting_analysis`` treats a non-evaluable forward (it is NOT counted as a loss; §G).
    """
    labeled = label_signal_multi_horizon(path, barriers, horizons, cost)
    return {
        h: HorizonNet(
            horizon=h,
            net_return_pct=ls.net_return_pct if ls.evaluable else 0.0,
            label=str(ls.outcome.label.value),
            evaluable=ls.evaluable,
            win=ls.win,
        )
        for h, ls in labeled.items()
    }


__all__ = [
    "HorizonNet",
    "label_signal_multi_horizon",
    "net_by_horizon",
]
