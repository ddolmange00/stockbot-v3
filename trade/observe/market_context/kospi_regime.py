"""KOSPI market-regime computation (pure) — derives the BULL/SIDEWAYS/BEAR cohort LABEL.

2026-06-15 섀도우 기본거래 전환: market regime is NOT a gate. The kospi_trend_ok / market_regime_ok
activation conditions were permanently removed; this module survives only to derive the
KospiRegimeState cohort label (cohort axis, RG-M3) for regime-stratified forward-edge
measurement. Nothing here blocks an entry.

V2 parity (engine/market_regime.py:417,419,426,428, line-confirmed 2026-06-03):

    price_now  = close[-1]                       # latest completed index close
    ma20       = mean(close[-20:])               # 20-bar MA, INCLUDES latest
    p20        = close[-21]                       # close 20 trading days ago
    index_20d  = (price_now / p20 - 1) * 100      # 20-day index return, %
    above_ma20 = price_now > ma20

``classify_kospi_state`` maps these to BULL (above_ma20 AND index_20d > bull threshold) /
BEAR (symmetric opposite) / SIDEWAYS (between). The thresholds live in KospiRegimeStateParams.

Honest-None: too-few bars (< window+1), or a non-finite / non-positive close anywhere in
the window, yields None — the regime is "couldn't compute", never a fabricated neutral. A None
regime simply leaves the label unstamped this pass (a measurement gap, never an entry block).

Inputs are plain closes (Sequence[float], chronological oldest-first) so this stays free of
any KIS/index-bar import — the feed extracts ``[b.close for b in bars]`` before calling.
"""
from __future__ import annotations

import itertools
import math
from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum

# V2 market_regime.py requires len(close) >= 25 because it also derives p60/index_60d.
# kospi_trend_ok needs only ma20 (20 bars) and p20 (the 21st-from-last bar), so the honest
# minimum is window + 1. Keeping it tight avoids discarding a usable regime early in a feed.
_DEFAULT_WINDOW = 20


class KospiRegimeState(StrEnum):
    """3-state market regime LABEL (P5-1 / RG-M3): a cohort axis for
    measuring forward edge by market state — NOT a gate (the regime activation gate was removed
    2026-06-15). Any state-specific behaviour change (exposure/sizing) is RG-G, wired prior-first.

    BULL = price>ma20 ∧ 20d return > bull threshold; BEAR is the symmetric opposite; SIDEWAYS is the
    dead-zone between (mixed: above MA but weak return, or below MA but mild drop).
    """

    BULL = "bull"
    SIDEWAYS = "sideways"
    BEAR = "bear"


@dataclass(frozen=True)
class KospiRegimeStateParams:
    """3-state classification + dwell-hysteresis params. Defaults: BULL threshold = the
    ActivationParams kospi_trend_min default (1.0) so BULL aligns with kospi_trend_ok; BEAR
    symmetric (-1.0); dwell 2 trading days (a 1-day boundary blip never flips the state)."""

    window: int = _DEFAULT_WINDOW
    bull_return_pct: float = 1.0    # BULL: price>ma20 ∧ 20d return > this
    bear_return_pct: float = -1.0   # BEAR: price<ma20 ∧ 20d return < this (dead-zone = [bear, bull])
    dwell_days: int = 2             # a state must hold this many CONSECUTIVE days to confirm
    # FIXED lookback for the confirmed-state scan (≈ 1 MA window = 1 regime timescale). The label =
    # the most recent dwell-run within EXACTLY these last N classifiable days, so the result is
    # DETERMINISTIC regardless of how many bars KIS returns (no oldest-day seed dependence — Codex
    # MAJOR). Must fit inside the feed's ~34 classifiable days (80 cal-day fetch); 20 is comfortable.
    lookback_days: int = _DEFAULT_WINDOW

    def __post_init__(self) -> None:
        if self.window < 1:
            raise ValueError(f"window must be >= 1, got {self.window}")
        if self.dwell_days < 1:
            raise ValueError(f"dwell_days must be >= 1, got {self.dwell_days}")
        if self.lookback_days < self.dwell_days:
            raise ValueError(
                f"lookback_days ({self.lookback_days}) must be >= dwell_days ({self.dwell_days}) "
                f"— else no dwell-run can ever fit in the lookback"
            )
        if not (math.isfinite(self.bull_return_pct) and math.isfinite(self.bear_return_pct)):
            raise ValueError(
                f"return thresholds must be finite, got bull={self.bull_return_pct} "
                f"bear={self.bear_return_pct}"
            )
        if not (self.bear_return_pct < self.bull_return_pct):
            raise ValueError(
                f"bear_return_pct ({self.bear_return_pct}) must be < bull_return_pct "
                f"({self.bull_return_pct}) — else the SIDEWAYS dead-zone is empty/inverted"
            )


@dataclass(frozen=True)
class KospiRegime:
    """Derived KOSPI regime numbers. All finite; the condition does the thresholding.

    ``state`` is the optional 3-state hysteresis label (P5-1). ``compute_kospi_regime`` leaves it
    None (single-day numbers can't carry dwell history); :class:`KospiRegimeFeed` populates it from
    ``classify_kospi_state`` over the close window. Optional → back-compat with callers/tests that
    build a regime from numbers alone.
    """

    price: float            # latest completed index close
    ma20: float             # mean of the last `window` closes (includes latest)
    return_20d_pct: float   # (price / close_`window`_ago - 1) * 100
    state: KospiRegimeState | None = None  # P5-1 3-state label (dwell-hysteresis); None = unclassified
    # P3(flow/13 S00): 같은 완료-종가 윈도우의 실현변동성(연율화 %·std(일수익률) x sqrt(252) x 100).
    # vol-targeting 소프트 배수 입력(Barroso-Santa-Clara prior — research 04 F2-1). None = 미산출(back-compat).
    realized_vol_annual_pct: float | None = None

    @property
    def above_ma20(self) -> bool:
        return self.price > self.ma20


def compute_kospi_regime(
    closes: Sequence[float], *, window: int = _DEFAULT_WINDOW
) -> KospiRegime | None:
    """Chronological (oldest-first) index closes -> KospiRegime, or None if uncomputable.

    Requires at least ``window + 1`` bars: ``window`` for the MA and one more for the
    return's lookback anchor (close ``window`` trading days ago). Any non-finite or
    non-positive close in the MA window or at the anchor -> None (honest no-regime).
    """
    if window < 1:
        raise ValueError(f"window must be >= 1, got {window}")
    if len(closes) < window + 1:
        return None

    ma_window = closes[-window:]
    anchor = closes[-(window + 1)]  # close `window` trading days ago (V2 p20)
    price = closes[-1]

    for c in (*ma_window, anchor):
        if not math.isfinite(c) or c <= 0.0:
            return None

    ma = math.fsum(ma_window) / window
    # V2 parity: market_regime.py:426 rounds index_20d to 2 decimals BEFORE the `> 1` test
    # (market_regime.py:498). Rounding here keeps the boundary identical — e.g. a raw 1.004%
    # is 1.00 (FAIL), not a 1.004 PASS. ma20/price are not rounded in V2, so only the return is.
    return_pct = round((price / anchor - 1.0) * 100.0, 2)
    if not math.isfinite(ma) or not math.isfinite(return_pct):
        return None

    # P3: 실현변동성(같은 MA 윈도우의 일수익률 표본표준편차·연율화). window+1 종가 → window개 수익률.
    # 산출 불가(수익률 0/1개·비유한)면 None(honest) — 소비자(vol-targeting)는 None 이면 배수 1.0.
    realized_vol: float | None = None
    rets = []
    tail = closes[-(window + 1):]
    for prev, cur in itertools.pairwise(tail):
        if math.isfinite(prev) and prev > 0 and math.isfinite(cur) and cur > 0:
            rets.append(cur / prev - 1.0)
    if len(rets) >= 2:
        mean_r = math.fsum(rets) / len(rets)
        var = math.fsum((r - mean_r) ** 2 for r in rets) / (len(rets) - 1)
        vol = math.sqrt(var) * math.sqrt(252.0) * 100.0
        realized_vol = vol if math.isfinite(vol) else None

    return KospiRegime(
        price=price, ma20=ma, return_20d_pct=return_pct,
        realized_vol_annual_pct=realized_vol,
    )


def _raw_state(
    closes_upto: Sequence[float], params: KospiRegimeStateParams
) -> KospiRegimeState | None:
    """One day's RAW (pre-hysteresis) 3-state, from closes ending that day (look-ahead-safe:
    uses only closes_upto). None if the regime is uncomputable for that day."""
    reg = compute_kospi_regime(closes_upto, window=params.window)
    if reg is None:
        return None
    # Symmetric strict comparisons (price > ma20 for BULL, price < ma20 for BEAR), so price == ma20
    # is the dead-zone (SIDEWAYS) on BOTH sides — never asymmetrically BEAR-eligible (Codex quant).
    if reg.price > reg.ma20 and reg.return_20d_pct > params.bull_return_pct:
        return KospiRegimeState.BULL
    if reg.price < reg.ma20 and reg.return_20d_pct < params.bear_return_pct:
        return KospiRegimeState.BEAR
    return KospiRegimeState.SIDEWAYS


def classify_kospi_state(
    closes: Sequence[float], params: KospiRegimeStateParams | None = None
) -> KospiRegimeState | None:
    """Dwell-hysteresis 3-state regime from chronological (oldest-first) index closes.

    The confirmed state is the MOST RECENT state that held ``dwell_days`` CONSECUTIVE trading days
    within a FIXED ``lookback_days`` window — i.e. the last regime that "confirmed". A 1-day blip
    never forms a run, so it's ignored; a state that holds dwell_days persists until a different
    state confirms (standard dwell hysteresis), but bounded to the lookback so memory is finite.

    Look-ahead-safe: each day's raw state uses only its own trailing closes (closes[:end], causal),
    and the backward scan is over past days — today's label depends only on past closes.

    DETERMINISTIC by construction (deep-review/Codex MAJOR — the earlier forward-fold seeded from the
    OLDEST classifiable day, so when the raw sequence OSCILLATES with no run the seed persisted and
    the result depended on HOW MANY bars KIS returned). Here the scan looks at EXACTLY the last
    ``lookback_days`` classifiable days, so any payload with enough bars yields the SAME label
    (the seed is gone). Short payloads (< window + lookback_days usable bars) → honest-None, never a
    payload-dependent label; the regime NUMBERS (need only window+1) are unaffected and still feed
    kospi_trend_ok. ``dwell_days == 1`` ⇒ no hysteresis: the confirmed state is simply today's raw.

    None when bars are insufficient for a full lookback, OR no state held dwell_days within it (a
    genuinely choppy/indeterminate market — honest "no confirmed regime", excluded from cohorts).
    """
    p = params or KospiRegimeStateParams()
    n = len(closes)
    if n < p.window + p.lookback_days:
        return None  # not enough usable bars for a full, deterministic lookback

    raw_seq: list[KospiRegimeState] = []
    for end in range(n - p.lookback_days + 1, n + 1):  # EXACTLY the last lookback_days classifiable days
        raw = _raw_state(closes[:end], p)
        if raw is None:
            return None  # a corrupt bar inside a window we already passed the count guard for
        raw_seq.append(raw)
    return _most_recent_dwell_run(raw_seq, p.dwell_days)


def _most_recent_dwell_run(
    raw_seq: Sequence[KospiRegimeState], dwell_days: int
) -> KospiRegimeState | None:
    """The state of the MOST RECENT run of ``dwell_days`` CONSECUTIVE identical raw states (scanning
    backward from today). That run is the last regime to "confirm"; it equals the standard
    dwell-debounced confirmed state, but read off a finite window so it never carries a stale seed.
    None if no such run exists in ``raw_seq`` (oscillating/indeterminate) — honest no-confirmed-state.
    ``dwell_days == 1`` ⇒ a 1-day "run" = today's raw (no hysteresis)."""
    n = len(raw_seq)
    if n < dwell_days:
        return None
    for i in range(n - 1, dwell_days - 2, -1):  # latest window [i-dwell+1 .. i] that is all-identical
        first = raw_seq[i - dwell_days + 1]
        if all(raw_seq[j] == first for j in range(i - dwell_days + 1, i + 1)):
            return first
    return None


def select_board_regime_state(
    board: str | None,
    *,
    kospi_state: str | None,
    kosdaq_state: str | None,
) -> str | None:
    """후보의 소속 보드에 맞는 시장 레짐 상태 문자열을 고른다(안 B — board별 conviction 소프트 라우팅).

    같은 알고리즘(ma20/dwell)을 KOSPI/KOSDAQ 두 지수로 각각 산출한 라벨 중 하나를 선택하는 **순수
    선택자**(레짐 계산은 KospiRegimeFeed 두 인스턴스가 이미 수행). conviction 은 board 를 모르게 유지하고
    (호출자 라우팅), 이 함수가 board→state 선택만 담당한다(이원화 0 — 같은 KospiRegimeFeed 메커니즘).

    - board == "KOSDAQ" AND kosdaq_state 존재 → kosdaq_state(그 종목 자기 보드 레짐).
    - 그 외(KOSPI · None · 미상 board · KOSDAQ 인데 kosdaq feed 미가용→None) → kospi_state 폴백
      (현 거동 byte-identical — 변경은 KOSDAQ feed 가 실제로 값을 낼 때 KOSDAQ 종목에만).
    """
    if board == "KOSDAQ" and kosdaq_state is not None:
        return kosdaq_state
    return kospi_state
