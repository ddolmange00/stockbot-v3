"""KOSPI market context — regime NUMBERS (ma20) + canonical BULL/SIDEWAYS/BEAR cohort LABEL.

Two distinct outputs, on purpose (2026-07-11 D3-4 — regime canonical single-source):

  * NUMBERS (``compute_kospi_regime``) — the simple V2-parity ma20 / 20-day-return / realized-vol
    of the index. These feed the report (kospi_price / kospi_ma20 / kospi_return_20d_pct) and the
    vol-targeting multiplier (realized_vol_annual_pct). UNCHANGED.
  * LABEL (``classify_kospi_state``) — the 3-state {BULL,SIDEWAYS,BEAR} regime that drives the
    conviction regime multiplier (conviction.py: BREAKOUT damped in BEAR/SIDEWAYS). The label is now
    delegated to the frozen, literature-standard classifier
    :func:`trade.shared.quant.market_regime.compute_trend_state` (5-factor trend vote + Wilder ADX
    gate). The legacy ma20 / 20d-return label (KospiRegimeStateParams + dwell hysteresis) is REMOVED —
    a single canonical regime engine, no parallel classifier (도리 B).

NOTE — the LABEL and the NUMBERS now use DIFFERENT math BY DESIGN. The old label agreed with
"price>ma20" by construction; the canonical label is a richer trend/strength classification, so a
day can be "above ma20" (positive numbers) yet SIDEWAYS (ADX<20, no confirmed trend) or vice-versa.
This is the intended upgrade — not a bug — and shifts how often the conviction regime damping fires.

Neither output is a gate. The kospi_trend_ok / market_regime_ok activation gates were permanently
removed 2026-06-15; this module survives only to derive the regime numbers and the cohort LABEL for
regime-stratified forward-edge measurement + prior-first conviction sizing. Nothing here blocks entry.

Honest-None: too-few bars, or a non-finite / non-positive / incoherent bar, yields None — the regime
is "couldn't compute", never a fabricated neutral. A None LABEL simply leaves the state unstamped this
pass (a measurement/sizing-context gap, never an entry block); the NUMBERS survive independently
(they need only window+1 bars, the LABEL needs the full 264-bar trend history).
"""
from __future__ import annotations

import itertools
import math
from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum

from stockbot.market_data.market_regime import compute_trend_state
from stockbot.shared.contracts.daily_bar import DailyBar

# V2 market_regime.py requires len(close) >= 25 because it also derives p60/index_60d.
# The regime NUMBERS need only ma20 (20 bars) and p20 (the 21st-from-last bar), so the honest
# minimum is window + 1. Keeping it tight avoids discarding usable NUMBERS early in a feed.
_DEFAULT_WINDOW = 20


class KospiRegimeState(StrEnum):
    """3-state market regime LABEL (P5-1 / RG-M3): a cohort axis for measuring forward edge by
    market state + a conviction sizing-context input — NOT a gate (the regime activation gate was
    removed 2026-06-15).

    Canonical values equal the ``compute_trend_state`` output strings ("bull"/"sideways"/"bear"),
    so the map from the classifier to this enum is exact (drift-guarded by tests).
    """

    BULL = "bull"
    SIDEWAYS = "sideways"
    BEAR = "bear"


@dataclass(frozen=True)
class KospiRegime:
    """Derived KOSPI regime numbers. All finite; the condition does the thresholding.

    ``state`` is the optional canonical 3-state LABEL (P5-1). ``compute_kospi_regime`` leaves it
    None (single-pass numbers can't carry the 264-bar trend classification); :class:`KospiRegimeFeed`
    populates it from ``classify_kospi_state`` over the completed OHLC bars. Optional → back-compat
    with callers/tests that build a regime from numbers alone.
    """

    price: float            # latest completed index close
    ma20: float             # mean of the last `window` closes (includes latest)
    return_20d_pct: float   # (price / close_`window`_ago - 1) * 100
    state: KospiRegimeState | None = None  # P5-1 3-state LABEL (canonical trend); None = unclassified
    # P3(flow/13 S00): 같은 완료-종가 윈도우의 실현변동성(연율화 %·std(일수익률) x sqrt(252) x 100).
    # vol-targeting 소프트 배수 입력(Barroso-Santa-Clara prior — research 04 F2-1). None = 미산출(back-compat).
    realized_vol_annual_pct: float | None = None
    # trend x vol 결합(owner 2026-07-19): 같은 완료봉의 변동성 분류(calm|normal|elevated|panic —
    # compute_volatility_state). manage 주입 직전 effective_manage_regime(state, 이 값)이 소비 —
    # bull ∧ elevated/panic = +여유 중립화. None = 미산출(fail-open·trend 그대로). cohort 스탬프 무접촉.
    volatility_state: str | None = None

    @property
    def above_ma20(self) -> bool:
        return self.price > self.ma20


def compute_kospi_regime(
    closes: Sequence[float], *, window: int = _DEFAULT_WINDOW
) -> KospiRegime | None:
    """Chronological (oldest-first) index closes -> KospiRegime NUMBERS, or None if uncomputable.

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


def classify_kospi_state(bars: Sequence[DailyBar]) -> KospiRegimeState | None:
    """Canonical 3-state market-regime LABEL from completed index daily OHLC bars.

    Delegates to the frozen, literature-standard classifier
    :func:`trade.shared.quant.market_regime.compute_trend_state` (5-factor trend vote + Wilder ADX
    gate) — the D3-4 canonical single-source that REPLACES the legacy ma20/20d-return + dwell label.
    The vote factors are SMA200 distance, SMA50/200 spread, SMA200 20-bar slope, 63-bar return and
    60-bar Donchian position; ``|vote| >= 3`` with ``ADX14 >= 20`` confirms bull/bear, otherwise
    sideways (a weak/rangebound market defaults to SIDEWAYS instead of whipsawing bull/bear).

    Requires >= 264 completed OHLC bars (SMA200 + 63-bar return + 20-bar SMA200 slope anchor). Fewer
    bars, or any corrupt OHLC (non-finite / non-positive / high<low / close outside [low,high]),
    yields None — an honest no-label, never a fabricated neutral. The regime NUMBERS
    (``compute_kospi_regime``) need only window+1 bars and are unaffected by a None label.

    Look-ahead-safe: the classifier reads only trailing fixed windows anchored at ``bars[-1]``, so
    it is deterministic (independent of how many extra bars the caller supplies) and the caller
    passes completed bars only (today's partial excluded). The returned state string equals the
    KospiRegimeState values, so the enum map is exact.

    ``bars`` is any chronological (oldest-first) OHLCV sequence structurally matching
    :class:`~trade.shared.contracts.daily_bar.DailyBar` — the feed passes ``IndexBar`` (identical
    fields; an index level, not a share price), which compute_trend_state reads structurally.
    """
    result = compute_trend_state(bars)
    if result is None:
        return None
    state_str, _metrics = result
    return KospiRegimeState(state_str)


def select_board_regime_state(
    board: str | None,
    *,
    kospi_state: str | None,
    kosdaq_state: str | None,
) -> str | None:
    """후보의 소속 보드에 맞는 시장 레짐 상태 문자열을 고른다(안 B — board별 conviction 소프트 라우팅).

    같은 알고리즘(canonical trend classifier)을 KOSPI/KOSDAQ 두 지수로 각각 산출한 라벨 중 하나를
    선택하는 **순수 선택자**(레짐 계산은 KospiRegimeFeed 두 인스턴스가 이미 수행). conviction 은 board
    를 모르게 유지하고(호출자 라우팅), 이 함수가 board→state 선택만 담당한다(이원화 0 — 같은
    KospiRegimeFeed 메커니즘).

    - board == "KOSDAQ" AND kosdaq_state 존재 → kosdaq_state(그 종목 자기 보드 레짐).
    - 그 외(KOSPI · None · 미상 board · KOSDAQ 인데 kosdaq feed 미가용→None) → kospi_state 폴백
      (현 거동 byte-identical — 변경은 KOSDAQ feed 가 실제로 값을 낼 때 KOSDAQ 종목에만).
    """
    if board == "KOSDAQ" and kosdaq_state is not None:
        return kosdaq_state
    return kospi_state
