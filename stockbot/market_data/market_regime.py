"""Market regime sub-state — index(KOSPI/KOSDAQ) OHLCV 기반 trend/volatility 분류 (flow/03 2단계, pure).

자료조사 SSOT = flow/03/research/market_regime_substate.md. 역할 경계: 이 모듈은 시장
국면을 *분류*만 한다 — composite_regime 가중 배선은 prior-first로 진행(family={} 정합). completed daily
bars only(look-ahead-safe — 미완료봉 미포함은 호출자 보장). 신규 pure 지표(SMA·Wilder ADX·Donchian) +
trend 분류. composite·board별 종합은 provider 소관; 이 함수는 단일 완료봉 raw state. (구 dwell 개념은 S3-SL2에서 소멸)

순수: stdlib(math)만. 상위 레이어 비의존(engine/shared/ 단방향). DailyBar(공통 입력 모델) 재사용.
"""

from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.market_data.indicators.daily_indicators import wilder_atr
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.quant._numeric import _all_finite, _finite

# SMA200 + ret63(close[-64]) + slope20(SMA200 20봉 전) → 최소 264 완료봉 필요.
_MIN_TREND_BARS = 264

# 초기 vote 임계 (research §1, 측정 후 튜닝 — 하드코딩 아님: 모듈 상수 + provenance raw로 재튜닝).
_MA200_DIST_TH = 1.0       # %
_MA50_200_TH = 0.5         # %
_SLOPE_TH = 0.5            # %
_RET63_TH = 3.0           # %
_DONCH_HI = 0.66
_DONCH_LO = 0.34
_ADX_TREND_MIN = 20.0     # ADX < 20 = 추세 약함 → sideways


@dataclass(frozen=True)
class TrendMetrics:
    """trend 분류의 raw 입력 (provenance 동결 — state별 forward verdict 측정용). None = 산출 불가."""

    ma200_dist_pct: float | None
    ma50_200_spread_pct: float | None
    ma200_slope_20d_pct: float | None
    ret_63d_pct: float | None
    donchian_60_pos: float | None
    adx_14: float | None
    vote: int

    def to_dict(self) -> dict:
        return {
            "ma200_dist_pct": self.ma200_dist_pct,
            "ma50_200_spread_pct": self.ma50_200_spread_pct,
            "ma200_slope_20d_pct": self.ma200_slope_20d_pct,
            "ret_63d_pct": self.ret_63d_pct,
            "donchian_60_pos": self.donchian_60_pos,
            "adx_14": self.adx_14,
            "vote": self.vote,
        }


def _sma(closes: Sequence[float], n: int) -> float | None:
    if len(closes) < n:
        return None
    return sum(closes[-n:]) / n


def _donchian_pos(bars: Sequence[DailyBar], n: int) -> float | None:
    """(close - low_n) / (high_n - low_n) over last n bars. degenerate range → None."""
    if len(bars) < n:
        return None
    window = bars[-n:]
    hi = max(b.high for b in window)
    lo = min(b.low for b in window)
    rng = hi - lo
    if not (_finite(hi) and _finite(lo)) or rng <= 0:
        return None
    pos = (bars[-1].close - lo) / rng
    return pos if _finite(pos) else None


def _wilder_smooth(vals: Sequence[float], period: int) -> list[float]:
    """Wilder RMA: 첫 값 = first `period` 합, 이후 prior - prior/period + current. (ADX 내부용.)"""
    if len(vals) < period:
        return []
    smoothed = [sum(vals[:period])]
    for v in vals[period:]:
        smoothed.append(smoothed[-1] - smoothed[-1] / period + v)
    return smoothed


def _adx(bars: Sequence[DailyBar], period: int = 14) -> float | None:
    """Wilder ADX (trend STRENGTH, not direction). Needs >= ~2*period+1 bars. honest None otherwise.

    TR / +DM / -DM per bar → Wilder-smoothed → +DI/-DI → DX = 100|+DI - -DI|/(+DI + -DI) →
    ADX = Wilder-smoothed DX. 표준 Wilder(1978).
    """
    if period < 1 or len(bars) < 2 * period + 1:
        return None
    trs: list[float] = []
    plus_dms: list[float] = []
    minus_dms: list[float] = []
    for i in range(1, len(bars)):
        h, lo, c_prev = bars[i].high, bars[i].low, bars[i - 1].close
        h_prev, lo_prev = bars[i - 1].high, bars[i - 1].low
        if not _all_finite(h, lo, c_prev, h_prev, lo_prev):
            return None
        tr = max(h - lo, abs(h - c_prev), abs(lo - c_prev))
        up = h - h_prev
        down = lo_prev - lo
        plus_dms.append(up if (up > down and up > 0) else 0.0)
        minus_dms.append(down if (down > up and down > 0) else 0.0)
        trs.append(tr)

    atr_s = _wilder_smooth(trs, period)
    plus_s = _wilder_smooth(plus_dms, period)
    minus_s = _wilder_smooth(minus_dms, period)
    if not atr_s:
        return None

    dxs: list[float] = []
    for a, p, m in zip(atr_s, plus_s, minus_s, strict=True):
        if a <= 0:
            continue  # 무변동 구간 — DX 미정의(skip, 날조 금지)
        plus_di = 100.0 * p / a
        minus_di = 100.0 * m / a
        denom = plus_di + minus_di
        dxs.append(0.0 if denom <= 0 else 100.0 * abs(plus_di - minus_di) / denom)
    if len(dxs) < period:
        return None

    adx = sum(dxs[:period]) / period  # 첫 ADX = first `period` DX 평균
    for dx in dxs[period:]:
        adx = (adx * (period - 1) + dx) / period  # Wilder RMA
    return adx if _finite(adx) else None


def _bar_ok(b: DailyBar) -> bool:
    """OHLC coherence (data-honest 게이트): finite ∧ 양수 ∧ low<=open/close<=high. 손상 → 분류 None."""
    return (
        _all_finite(b.open, b.high, b.low, b.close)
        and b.low > 0.0
        and b.low <= b.open <= b.high
        and b.low <= b.close <= b.high
    )


def _vote_one(value: float | None, hi: float, lo: float) -> int:
    """+1 if value > hi, -1 if value < lo, 0 otherwise (None → 0 기여)."""
    if value is None:
        return 0
    if value > hi:
        return 1
    if value < lo:
        return -1
    return 0


def compute_trend_state(bars: Sequence[DailyBar]) -> tuple[str, TrendMetrics] | None:
    """index 완료봉 → (trend_state, TrendMetrics). bars 부족/손상 → None(honest).

    state ∈ {bull, sideways, bear}. bull = vote >= +3 ∧ ADX14 >= 20; bear = vote <= -3 ∧ ADX14 >= 20;
    그 외 sideways(ADX<20 = 추세 약함 포함). raw metrics 전부 보존(forward 측정·원칙 G).
    """
    if len(bars) < _MIN_TREND_BARS:
        return None
    # data-honest: 손상 OHLC(non-finite·high<low·close가 [low,high] 밖)는 분류 None — corrupt 입력을
    # 'sideways'로 조용히 변환 금지(Codex MAJOR). 소비하는 모든 완료봉을 검증(close-only 검증은 high/low
    # NaN·high<low가 bogus ADX/donchian으로 새는 걸 못 막았다).
    if not all(_bar_ok(b) for b in bars):
        return None
    closes = [b.close for b in bars]

    sma200 = _sma(closes, 200)
    sma50 = _sma(closes, 50)
    sma200_prev = _sma(closes[:-20], 200)  # 20 완료봉 전 SMA200 (slope)
    close = closes[-1]
    prev63 = closes[-64]  # 63 완료봉 전

    ma200_dist = (close / sma200 - 1.0) * 100.0 if sma200 else None
    ma50_200 = (sma50 / sma200 - 1.0) * 100.0 if (sma50 and sma200) else None
    slope = (sma200 / sma200_prev - 1.0) * 100.0 if (sma200 and sma200_prev) else None
    ret63 = (close / prev63 - 1.0) * 100.0 if prev63 > 0 else None
    donch = _donchian_pos(bars, 60)
    adx = _adx(bars, 14)

    vote = (
        _vote_one(ma200_dist, _MA200_DIST_TH, -_MA200_DIST_TH)
        + _vote_one(ma50_200, _MA50_200_TH, -_MA50_200_TH)
        + _vote_one(slope, _SLOPE_TH, -_SLOPE_TH)
        + _vote_one(ret63, _RET63_TH, -_RET63_TH)
        + _vote_one(donch, _DONCH_HI, _DONCH_LO)
    )

    adx_strong = adx is not None and adx >= _ADX_TREND_MIN
    if vote >= 3 and adx_strong:
        state = "bull"
    elif vote <= -3 and adx_strong:
        state = "bear"
    else:
        state = "sideways"

    metrics = TrendMetrics(
        ma200_dist_pct=ma200_dist,
        ma50_200_spread_pct=ma50_200,
        ma200_slope_20d_pct=slope,
        ret_63d_pct=ret63,
        donchian_60_pos=donch,
        adx_14=adx,
        vote=vote,
    )
    return state, metrics


# ── market_posture (다층 국면 — 장기 추세 x 단기 방향, owner 2026-07-19) ──────────────────
# 배경: trend_state("bull")는 장기 앵커(SMA200·63d) 기준이라 수직 랠리 후 -25% 급락에서도 "강세"로
# 남는다 — 화면이 이 라벨만 노출하면 급락장 추격 매수 오독을 만든다(owner 지적). posture 는 장기
# (trend_state 그대로)와 **단기 방향**(20일 수익률·60일 고점 대비 낙폭·MA20)을 분리 분류해 "장기
# 추세 생존 · 단기 급락 — 지지 분할매수 대기" 류의 행동 자세 라벨을 산출한다. 표시/브리핑 소비
# (soft cohort — 랭킹·게이트 무영향). 임계 = 문헌 관례 앵커(조정 = 고점比 -10%·심층 -15~-20% bear
# 경계 보수측·월간 +5% = 유의미 모멘텀) — compute_trend_state 의 literature-standard 고정 앵커와
# 동일 스타일(env 아님·분류 라벨은 게이트가 아니라 서사 축).

_MIN_POSTURE_BARS = 61           # 60일 고점 + ma20 + 20일 수익률
_POSTURE_RET20_DOWN = -10.0      # 20일 수익률 <= -10% = 단기 급락(조정 표준)
_POSTURE_DD60_DOWN = -15.0       # 60일 고점 대비 <= -15% = 심층 조정(bear 경계 -20% 의 보수측)
_POSTURE_RET20_UP = 5.0          # 20일 수익률 >= +5% ∧ MA20 위 = 단기 상승


@dataclass(frozen=True)
class PostureMetrics:
    """단기 방향 raw 사실(provenance 동결·forward 측정 축)."""

    ret_20d_pct: float | None
    dd_from_high_60d_pct: float | None
    ma20_dist_pct: float | None
    ma50_dist_pct: float | None
    short_state: str  # up | down | flat

    def to_dict(self) -> dict:
        return {
            "ret_20d_pct": self.ret_20d_pct,
            "dd_from_high_60d_pct": self.dd_from_high_60d_pct,
            "ma20_dist_pct": self.ma20_dist_pct,
            "ma50_dist_pct": self.ma50_dist_pct,
            "short_state": self.short_state,
        }


# (장기 trend_state x 단기 short_state) → posture 라벨(분기표 — 원칙 H 전수).
_POSTURE_MATRIX: dict[tuple[str, str], str] = {
    ("bull", "down"): "correction_in_uptrend",   # 장기 생존·단기 급락 = 추격 금지·지지 대기
    ("bull", "up"): "uptrend_run",               # 추세 순항
    ("bull", "flat"): "uptrend_pause",           # 추세 내 숨고르기
    ("bear", "down"): "downtrend",               # 하락추세 진행
    ("bear", "up"): "bear_rally",                # 하락추세 내 반등(추격 경계)
    ("bear", "flat"): "basing_watch",            # 바닥 탐색
    ("sideways", "down"): "range_break_down_watch",
    ("sideways", "up"): "range_break_up_watch",
    ("sideways", "flat"): "range",
}


def compute_market_posture(
    bars: Sequence[DailyBar], trend_state: str | None,
) -> tuple[str, PostureMetrics] | None:
    """index 완료봉 + 장기 trend_state → (posture, PostureMetrics). 부족/손상/미분류 → None(honest).

    단기 방향 분기(원칙 H): down = ret20 <= -10% OR dd60 <= -15% · up = ret20 >= +5% ∧ MA20 위 ·
    그 외 flat. posture = _POSTURE_MATRIX[(trend_state, short)]. trend_state None(장기 미분류) =
    posture None — 반쪽 라벨 날조 금지. look-ahead-safe(완료봉 trailing 윈도우만).
    """
    if trend_state not in ("bull", "sideways", "bear"):
        return None
    if len(bars) < _MIN_POSTURE_BARS:
        return None
    if not all(_bar_ok(b) for b in bars):
        return None
    closes = [b.close for b in bars]
    close = closes[-1]
    prev20 = closes[-21]
    ret20 = (close / prev20 - 1.0) * 100.0 if prev20 > 0 else None
    hi60 = max(b.high for b in bars[-60:])
    dd60 = (close / hi60 - 1.0) * 100.0 if hi60 > 0 else None
    ma20 = _sma(closes, 20)
    ma50 = _sma(closes, 50)
    ma20_dist = (close / ma20 - 1.0) * 100.0 if ma20 else None
    ma50_dist = (close / ma50 - 1.0) * 100.0 if ma50 else None

    if (ret20 is not None and ret20 <= _POSTURE_RET20_DOWN) or (
        dd60 is not None and dd60 <= _POSTURE_DD60_DOWN
    ):
        short = "down"
    elif ret20 is not None and ret20 >= _POSTURE_RET20_UP and (
        ma20_dist is not None and ma20_dist > 0
    ):
        short = "up"
    else:
        short = "flat"

    metrics = PostureMetrics(
        ret_20d_pct=ret20,
        dd_from_high_60d_pct=dd60,
        ma20_dist_pct=ma20_dist,
        ma50_dist_pct=ma50_dist,
        short_state=short,
    )
    return _POSTURE_MATRIX[(trend_state, short)], metrics


def effective_manage_regime(
    trend_state: str | None, volatility_state: str | None,
    flow_state: str | None = None,
) -> str | None:
    """manage/decider 주입용 유효 레짐 — 장기 trend x 변동성 결합 (owner 2026-07-19 승인).

    배경: manage 의 regime 축(exit_forecast._regime_bias)은 trend 라벨만 소비해 왔다 — 수직 랠리 후
    -25% 급락(패닉 변동성)에서도 "bull" 이 +bias(보유 여유)를 줬다. 이 함수가 그 주입 직전에 vol 을
    결합한다: **bull ∧ elevated/panic → "sideways"**(+여유 중립화 = 위험 감소 방향·demote-only).
    bear 는 vol 무관 bear 유지(EXIT 민감 - 방향 보존 — 위험 감소를 깎지 않음). vol None(미산출) =
    trend 그대로(fail-open — vol 축은 관측될 때만 추가 브레이크·미관측을 페널티로 쓰지 않음).

    ⚠️ 소비 경계: **manage/decider 주입 전용.** cohort 측정 스탬프(regime_state 라벨)는 순수 trend 를
    유지한다 — 측정축 의미가 바뀌면 과거 cohort 와 비교 불능(측정 오염 금지).
    """
    if trend_state not in ("bull", "sideways", "bear"):
        return None
    if effective_demote_axes(trend_state, volatility_state, flow_state):
        return "sideways"
    return trend_state


def effective_demote_axes(
    trend_state: str | None, volatility_state: str | None,
    flow_state: str | None = None,
) -> tuple[str, ...]:
    """:func:`effective_manage_regime` 의 bull→sideways 강등을 만든 축 나열 — **조건식 SSOT**.

    강등 조건은 이 함수 하나가 소유하고 effective_manage_regime 이 소비한다(빈 튜플 ⇔ 무강등 —
    두 함수가 어긋날 표면 자체가 없음). 표면 투영(O-3 거울: "왜 sideways 로 사고하나")이 두 번째
    소비자다. 축 의미:
    - "vol": elevated/panic 변동성 — 수직 랠리 후 급락에서 bull +여유 중립화(owner 2026-07-19).
    - "flow": R3(owner /loop) 외인 분산(foreign_distrib) — 별도 bias 축이 아니라 이 결합 안에서만
      소비(quant must-fix #4: 시장 전체 flow 를 가산 축으로 두면 regime 공선성 이중계상 — 같은
      단일 레짐 축의 정제로 흡수). 외인 = KR marginal price setter prior.
    accum/neutral/None = 무영향(fail-open)·bear/sideways 는 강등 대상 아님(위험 감소 보존).
    """
    if trend_state != "bull":
        return ()
    axes: list[str] = []
    if volatility_state in ("elevated", "panic"):
        axes.append("vol")
    if flow_state == "foreign_distrib":
        axes.append("flow")
    return tuple(axes)


# ── volatility_state (slice ②) ──────────────────────────────────────────────

_ANNUALIZE = math.sqrt(252.0)
_MIN_VOL_BARS = 61               # rv60 = 60 log-returns → 61 closes
_MIN_HISTORY_PCTILE = 252        # percentile rule 활성 최소 rv20 표본(약 1년)
_VOV_WINDOW = 20                 # vol-of-vol z-score lookback
# 절대값 fallback 임계 (history 부족 시, KOSPI 기준 — research §2). KOSDAQ은 구조적 고변동이라 절대값
# 금지 → history 부족 시 honest None.
_RV_KOSPI_ABS = (12.0, 22.0, 35.0)  # calm<12 · normal<22 · elevated<35 · panic>=35
_VALID_BOARDS = ("KOSPI", "KOSDAQ")


@dataclass(frozen=True)
class VolMetrics:
    """volatility 분류 raw 입력 (provenance 동결). None = 산출 불가(history 부족·degenerate)."""

    rv20_annual_pct: float | None
    rv60_annual_pct: float | None
    atr_pct: float | None
    rv20_percentile: float | None   # 0~100, history >= _MIN_HISTORY_PCTILE 일 때만
    atr_percentile: float | None    # 0~100, ATR% history percentile (calm/elevated 보조축)
    vol_of_vol_z: float | None

    def to_dict(self) -> dict:
        return {
            "rv20_annual_pct": self.rv20_annual_pct,
            "rv60_annual_pct": self.rv60_annual_pct,
            "atr_pct": self.atr_pct,
            "rv20_percentile": self.rv20_percentile,
            "atr_percentile": self.atr_percentile,
            "vol_of_vol_z": self.vol_of_vol_z,
        }


def _realized_vol(closes: Sequence[float], window: int) -> float | None:
    """annualized realized volatility (%) over last `window` log-returns. close<=0/부족 → None."""
    if window < 2 or len(closes) < window + 1:
        return None
    seg = closes[-(window + 1):]
    rets: list[float] = []
    for i in range(1, len(seg)):
        if not (seg[i - 1] > 0 and seg[i] > 0) or not (_finite(seg[i - 1]) and _finite(seg[i])):
            return None
        ratio = seg[i] / seg[i - 1]
        if not (ratio > 0 and _finite(ratio)):
            return None
        r = math.log(ratio)
        if not _finite(r):  # 병적 close(1e-308/1e308 교대 등)에서 domain error/nan 방지 (Codex MINOR)
            return None
        rets.append(r)
    n = len(rets)
    if n < 2:
        return None
    mean = sum(rets) / n
    var = sum((r - mean) ** 2 for r in rets) / (n - 1)  # sample (ddof=1)
    return math.sqrt(var) * _ANNUALIZE * 100.0


def _rv_series(closes: Sequence[float], window: int) -> list[float]:
    """각 완료봉 시점의 rv(window) 시계열 (percentile/vol-of-vol 입력). O(N·window)."""
    out: list[float] = []
    for t in range(window + 1, len(closes) + 1):
        rv = _realized_vol(closes[:t], window)
        if rv is not None:
            out.append(rv)
    return out


def _percentile_rank(series: Sequence[float], value: float) -> float | None:
    """value 의 mid-rank percentile (0~100) = (#(x<value) + #(x<=value)) / (2N) · 100.

    동률을 중간으로 보정한다(상수/동률 series가 strict `<=` 에서 100 → panic 오분류되는 것을 차단,
    Codex MAJOR). 완전 zero-dispersion(전 구간 동일)은 변별력이 없어 호출자가 별도로 None 처리한다.
    empty → None.
    """
    if not series:
        return None
    n = len(series)
    below = sum(1 for x in series if x < value)
    at_or_below = sum(1 for x in series if x <= value)
    return (below + at_or_below) / (2 * n) * 100.0


def _atr_pct_series(bars: Sequence[DailyBar], period: int = 14) -> list[float]:
    """각 완료봉 시점의 ATR%(=ATR/close·100) 시계열 (atr percentile 입력). O(N^2·period) — 스캔당 1회."""
    out: list[float] = []
    for t in range(2 * period + 1, len(bars) + 1):
        atr = wilder_atr(bars[:t], period)
        c = bars[t - 1].close
        if atr is not None and c > 0:
            out.append(atr / c * 100.0)
    return out


def _classify_vol(
    rv20: float | None,
    rv_pctile: float | None,
    atr_pctile: float | None,
    vov_z: float | None,
    board: str,
) -> str | None:
    """percentile 우선(rv history 충분), 없으면 board 절대값 fallback. KOSDAQ 절대값 금지 → None.

    research §2: calm = rv_pctile<=20 and atr_pctile<=30; elevated = rv_pctile>=75 or atr_pctile>=80;
    panic = rv_pctile>=95 or (vov_z>=2 and rv_pctile>=75). atr_pctile은 보조축(없으면 rv만).
    """
    if rv_pctile is not None:
        if rv_pctile >= 95.0 or (vov_z is not None and vov_z >= 2.0 and rv_pctile >= 75.0):
            return "panic"
        if rv_pctile >= 75.0 or (atr_pctile is not None and atr_pctile >= 80.0):
            return "elevated"
        if rv_pctile <= 20.0 and (atr_pctile is None or atr_pctile <= 30.0):
            return "calm"
        return "normal"
    # 절대값 fallback — KOSPI만(KOSDAQ 구조적 고변동 → 절대값 금지·honest None)
    if board == "KOSPI" and rv20 is not None:
        calm, normal, elevated = _RV_KOSPI_ABS
        if rv20 >= elevated:
            return "panic"
        if rv20 >= normal:
            return "elevated"
        if rv20 < calm:
            return "calm"
        return "normal"
    return None


def compute_volatility_state(
    bars: Sequence[DailyBar], *, board: str = "KOSPI"
) -> tuple[str, VolMetrics] | None:
    """index 완료봉 → (volatility_state, VolMetrics). bars 부족/손상/미분류 → None(honest).

    state ∈ {calm, normal, elevated, panic}. percentile 우선(rv20 history >= ~1년), 없으면 board 절대값
    fallback(KOSPI만; KOSDAQ은 절대값 금지 → history 부족 시 None). raw metrics 보존(forward 측정·원칙 G).
    """
    if board not in _VALID_BOARDS:
        raise ValueError(f"board must be one of {_VALID_BOARDS}, got {board!r}")
    if len(bars) < _MIN_VOL_BARS:
        return None
    if not all(_bar_ok(b) for b in bars):  # data-honest (slice ① 게이트 재사용)
        return None
    closes = [b.close for b in bars]

    rv20 = _realized_vol(closes, 20)
    rv60 = _realized_vol(closes, 60)
    atr = wilder_atr(bars, 14)
    atr_pct = (atr / closes[-1] * 100.0) if (atr is not None and closes[-1] > 0) else None

    rv_series = _rv_series(closes, 20)
    pctile: float | None = None
    atr_pctile: float | None = None
    vov_z: float | None = None
    if len(rv_series) >= _MIN_HISTORY_PCTILE and rv20 is not None:
        # zero-dispersion guard: 전 구간 rv가 동일하면 percentile은 변별력 0 → None(절대값 fallback)로,
        # 상수 series가 panic 으로 오분류되는 것 차단(Codex MAJOR).
        if max(rv_series) - min(rv_series) > 1e-9:
            pctile = _percentile_rank(rv_series, rv_series[-1])
        recent = rv_series[-_VOV_WINDOW:]
        if len(recent) >= 2:
            vm = sum(recent) / len(recent)
            vs = math.sqrt(sum((x - vm) ** 2 for x in recent) / (len(recent) - 1))
            vov_z = (rv_series[-1] - vm) / vs if vs > 1e-12 else None
    atr_series = _atr_pct_series(bars, 14)
    if len(atr_series) >= _MIN_HISTORY_PCTILE and atr_pct is not None and max(atr_series) - min(atr_series) > 1e-9:
        atr_pctile = _percentile_rank(atr_series, atr_series[-1])

    state = _classify_vol(rv20, pctile, atr_pctile, vov_z, board)
    if state is None:
        return None
    metrics = VolMetrics(
        rv20_annual_pct=rv20,
        rv60_annual_pct=rv60,
        atr_pct=atr_pct,
        rv20_percentile=pctile,
        atr_percentile=atr_pctile,
        vol_of_vol_z=vov_z,
    )
    return state, metrics


def compute_composite_regime(trend_state: str | None, volatility_state: str | None) -> str | None:
    """trend x volatility -> composite regime LABEL (gate 아님·cohort 축, research §4). 한쪽 None -> None.

    예: bear_calm(장기지지 분할매수 기회)·bear_panic(방어). 절대 hard gate 아님 — cohort/soft 실험축(원칙 G).
    """
    if trend_state is None or volatility_state is None:
        return None
    return f"{trend_state}_{volatility_state}"


# ── kr_flow_state (외인/기관 수급, slice ④) ──────────────────────────────────

_KR_FLOW_WINDOW = 20
_KR_FLOW_Z_THRESHOLD = 1.0


@dataclass(frozen=True)
class KrFlowMetrics:
    """수급 분류 raw 입력 (provenance 동결). None = 산출 불가(history 부족·zero-dispersion)."""

    foreign_net_z20: float | None
    inst_net_z20: float | None
    foreign_cum5_krw: float | None
    foreign_cum20_krw: float | None

    def to_dict(self) -> dict:
        return {
            "foreign_net_z20": self.foreign_net_z20,
            "inst_net_z20": self.inst_net_z20,
            "foreign_cum5_krw": self.foreign_cum5_krw,
            "foreign_cum20_krw": self.foreign_cum20_krw,
        }


def _zscore_last(vals: Sequence[float], window: int) -> float | None:
    """마지막 값의 window-기간 z-score = (v[-1] - mean) / std(ddof=1). zero-disp/비유한 → None."""
    if len(vals) < window:
        return None
    seg = list(vals[-window:])
    if not all(_finite(x) for x in seg):
        return None
    n = len(seg)
    m = sum(seg) / n
    s = math.sqrt(sum((x - m) ** 2 for x in seg) / (n - 1))
    if s <= 1e-12:  # zero-dispersion → 변별력 없음(honest None)
        return None
    z = (seg[-1] - m) / s
    return z if _finite(z) else None


def _sum_last(vals: Sequence[float], n: int) -> float | None:
    if len(vals) < n:
        return None
    seg = vals[-n:]
    return sum(seg) if all(_finite(x) for x in seg) else None


def compute_kr_flow_state(
    foreign_nets: Sequence[float],
    inst_nets: Sequence[float],
    *,
    window: int = _KR_FLOW_WINDOW,
    z_threshold: float = _KR_FLOW_Z_THRESHOLD,
) -> tuple[str, KrFlowMetrics] | None:
    """외인/기관 순매수(시장 전체, KRW 부호有) → kr_flow_state + metrics. 결손/zero-disp → None(honest).

    state ∈ {foreign_accum, foreign_distrib, neutral} — 외인 순매수 z-score(현재값 포함 window일 inclusive)
    중심: z >= +z_threshold accum · z <= -z_threshold distrib · else neutral. inst z·5/20d 누적은 raw 보조.
    label·raw 보존, 가중 배선은 prior-first로 진행. primitive 입력(common 단방향 — 호출자가
    InvestorFlowDay → foreign_nets/inst_nets 변환). window/z_threshold 는 caller param → house-style 검증.
    """
    if not (isinstance(window, int) and not isinstance(window, bool) and window >= 2):
        raise ValueError(f"window must be int >= 2, got {window!r}")
    if (
        isinstance(z_threshold, bool)
        or not isinstance(z_threshold, (int, float))
        or not (math.isfinite(z_threshold) and z_threshold >= 0)
    ):
        raise ValueError(f"z_threshold must be a finite number >= 0, got {z_threshold!r}")
    fz = _zscore_last(foreign_nets, window)
    if fz is None:
        return None
    iz = _zscore_last(inst_nets, window)
    metrics = KrFlowMetrics(
        foreign_net_z20=fz,
        inst_net_z20=iz,
        foreign_cum5_krw=_sum_last(foreign_nets, 5),
        foreign_cum20_krw=_sum_last(foreign_nets, 20),
    )
    if fz >= z_threshold:
        state = "foreign_accum"
    elif fz <= -z_threshold:
        state = "foreign_distrib"
    else:
        state = "neutral"
    return state, metrics


__all__ = [
    "KrFlowMetrics",
    "PostureMetrics",
    "TrendMetrics",
    "VolMetrics",
    "compute_composite_regime",
    "compute_kr_flow_state",
    "compute_market_posture",
    "compute_trend_state",
    "compute_volatility_state",
    "effective_manage_regime",
]
