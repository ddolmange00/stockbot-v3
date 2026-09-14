"""Overhead supply (daily-OHLCV imputed volume-at-price) — 매물대 천장 추정 디텍터.

Market Map / Projection 레이어(2026-06-15). 후보의 "현재가 위 어디에 거래량(매물)이 쌓여
상승이 막히나"를 완료 일봉의 volume-at-price 히스토그램으로 추정한다. resistance_zone(구조적
레벨 confluence·volume 무관)·supply_flow(외국인/기관 수급)와 별개의 **거래량 질량** 측정축.

⚠️ 정직 명칭(Codex 검수): 일봉 OHLCV만으로 bar 내 가격별 분포를 모르므로 각 봉 volume을
[low,high]에 **균등 분배**(maximum-entropy 근사)한 **daily-OHLCV imputed** 매물대다 — tick 단위
진짜 VAP가 아니다. 거래대금(turnover)이 history 경로에 없어 **주식수(volume) 가중**이며 strength는
윈도우 총거래량 대비 비율([0,1])로 정규화한다(종목간 절대 거래량 편향 완화 — free-float 회전율 아님).

규율: 순수·stdlib·look-ahead-safe(완료봉만·bars_finite_valid degenerate 필터)·honest-None
(불충분/손상 → None)·adapter가 family={}로 vote만 emit(가중 배선은 prior-first로 예정).

설계 출처: 5 박사 토론(경제/주식/퀀트/데이터/아키텍처) + Codex 검수(overhead prominence 강화·
명칭 정직·degenerate 필터·CLEAR=upside-test 측정신호·OVERHEAD_SUPPLY_* 네임스페이스[SUPPLY_*는 수급]).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

# engine_votes 태그 — import 가능 상수(signal_unit_registry가 직접 import해 drift-guard, 원칙 A를
# 가드 아닌 import로 충족). SUPPLY_*는 supply_flow(외국인/기관 수급)와 충돌 → OVERHEAD_SUPPLY_*.
OVERHEAD_SUPPLY_HEAVY = "OVERHEAD_SUPPLY_HEAVY"    # 현재가 위 두꺼운 매물벽 가까움(상승 저항 가설↑)
OVERHEAD_SUPPLY_LIGHT = "OVERHEAD_SUPPLY_LIGHT"    # 위에 매물 있으나 얇거나 멂
OVERHEAD_SUPPLY_CLEAR = "OVERHEAD_SUPPLY_CLEAR"    # 현재가 위 유의 매물 없음(clear sky·돌파 유리 가설)
OVERHEAD_SUPPLY_TAGS: tuple[str, ...] = (
    OVERHEAD_SUPPLY_HEAVY,
    OVERHEAD_SUPPLY_LIGHT,
    OVERHEAD_SUPPLY_CLEAR,
)

_MAX_BINS = 600  # 병리적 tiny bin 방지 상한(저ATR·고가주에서 bin 폭자동 확대)


@dataclass(frozen=True)
class OverheadSupplyParams:
    """매물대 임계 — 이론 prior 초기값(shadow 성과로 조정, prior-first·0.49 함정 회피)."""

    lookback_days: int = 120          # VAP 윈도우(최근 거래일) — 중기 매물 형성
    min_bars: int = 60                # 미만이면 None(히스토그램 표본 부족, honest)
    bin_atr_mult: float = 0.5         # bin 폭 = atr * 이 배수(변동성 적응)
    min_price_bin_pct: float = 0.005  # bin 폭 하한 = price * 이 % (atr 저값/호가단위 가드)
    prominence_mult: float = 1.5      # peak = **overhead 영역** 평균 bin volume * 이 배수 이상
    heavy_strength: float = 0.15      # nearest zone strength(zone vol/total vol) ≥ → HEAVY 후보
    heavy_dist_atr: float = 1.0       # nearest zone 거리 ≤ 이 ATR → 가까움 → HEAVY
    min_zone_sessions: int = 3        # HEAVY는 zone에 기여한 봉(세션) ≥ 이 수 (단일 spike 가드, Codex)
    value_area_fraction: float = 0.70  # Value Area = 총거래량의 이 비율(시장프로파일 표준 70%, E1 §3)

    def __post_init__(self) -> None:
        for name in (
            "bin_atr_mult",
            "min_price_bin_pct",
            "prominence_mult",
            "heavy_strength",
            "heavy_dist_atr",
        ):
            v = getattr(self, name)
            if isinstance(v, bool) or not isinstance(v, (int, float)):
                raise ValueError(f"OverheadSupplyParams.{name} must be a number, got {v!r}")
            if not math.isfinite(float(v)) or float(v) <= 0.0:
                raise ValueError(f"OverheadSupplyParams.{name} must be finite > 0, got {v!r}")
        # strength는 [0,1] 비율 → heavy_strength>1이면 HEAVY 영원히 불가(config 실수 fail-loud, Codex).
        if not (0.0 < float(self.heavy_strength) <= 1.0):
            raise ValueError(
                f"OverheadSupplyParams.heavy_strength must be in (0, 1], got {self.heavy_strength!r}"
            )
        # Value Area 비율은 (0,1) 개구간 — 0/1이면 확장 루프가 무의미(전체 or 단일 bin), fail-loud.
        if (
            isinstance(self.value_area_fraction, bool)
            or not isinstance(self.value_area_fraction, (int, float))
            or not (0.0 < float(self.value_area_fraction) < 1.0)
        ):
            raise ValueError(
                f"OverheadSupplyParams.value_area_fraction must be in (0, 1), "
                f"got {self.value_area_fraction!r}"
            )
        if self.min_bars < 1 or self.lookback_days < self.min_bars:
            raise ValueError(
                f"lookback_days({self.lookback_days}) must be >= min_bars({self.min_bars}) >= 1"
            )
        if (
            isinstance(self.min_zone_sessions, bool)
            or not isinstance(self.min_zone_sessions, int)
            or self.min_zone_sessions < 1
        ):
            raise ValueError(
                f"OverheadSupplyParams.min_zone_sessions must be int >= 1, got {self.min_zone_sessions!r}"
            )


@dataclass(frozen=True)
class OverheadSupplyResult:
    """현재가 위 가장 가까운 매물 zone + 버킷 분류."""

    bucket: str                   # OVERHEAD_SUPPLY_HEAVY / LIGHT / CLEAR
    zone_lo: float | None         # nearest overhead supply zone 하단(CLEAR면 None)
    zone_hi: float | None         # 상단(CLEAR면 None)
    zone_strength: float | None   # zone 거래량 / 윈도우 총거래량 ∈ (0,1] (CLEAR면 None)
    dist_atr: float | None        # (zone_lo - price) / atr — 천장까지 거리(ATR 단위, CLEAR면 None)


@dataclass(frozen=True)
class ValueAreaResult:
    """정식 Value Area (시장 프로파일 POC/VAH/VAL, E1 §3). 전 윈도우 imputed-VAP 분포 기준.

    POC = 최대 거래량 bin 중심가, VAH/VAL = Value Area(총거래량의 value_area_fraction) 상/하단 가격.
    overhead_supply(현재가 위 nearest 매물벽)와 별개 축 = 전체 분포의 '가치 영역'(정적 S/R). 셋 다
    가격 스칼라(finite>0)·look-ahead-safe(완료봉 히스토그램)."""

    poc: float                    # Point of Control = 최대 거래량 bin 중심가
    vah: float                    # Value Area High = VA 최상단 bin 상단 가격
    val: float                    # Value Area Low = VA 최하단 bin 하단 가격


def _clear() -> OverheadSupplyResult:
    """현재가 위 유의 매물 없음(clear sky) — zone 메타는 None(날조 금지)."""
    return OverheadSupplyResult(
        bucket=OVERHEAD_SUPPLY_CLEAR, zone_lo=None, zone_hi=None, zone_strength=None, dist_atr=None
    )


@dataclass(frozen=True)
class _VapHistogram:
    """daily-OHLCV imputed volume-at-price 히스토그램 (compute_overhead_supply·compute_value_area
    공유 SSOT — 이원화 방지). range_lo + i*bin_width = bin i 하단 가격."""

    range_lo: float
    bin_width: float
    n_bins: int
    vols: list[float]         # bin 별 imputed 거래량(주식수 가중)
    total_vol: float          # sum(vols) > 0


def _build_vap_histogram(
    bars: Sequence[DailyBarLike], *, price: float, atr: float, params: OverheadSupplyParams,
) -> _VapHistogram | None:
    """완료 일봉 window → imputed VAP 히스토그램(각 봉 volume을 [low,high]에 균등 분배).

    compute_overhead_supply·compute_value_area 가 공유하는 단일 소스(원칙 3: 소스 분기 이원화 방지).
    불충분/손상/비유한 price·atr/무범위/총거래량 0 → None(honest). 반환 히스토그램은 두 소비자가 동일
    binning 을 본다. 종전 compute_overhead_supply 인라인 로직을 그대로 추출(거동 무변경)."""
    window = list(bars[-params.lookback_days :])
    if len(window) < params.min_bars or not bars_finite_valid(window):
        return None
    if not (math.isfinite(price) and price > 0.0 and math.isfinite(atr) and atr > 0.0):
        return None

    range_lo = min(b.low for b in window)
    range_hi = max(b.high for b in window)
    if not (range_hi > range_lo):
        return None  # degenerate: 윈도우 가격 무범위(전 봉 동일가)

    bin_width = max(atr * params.bin_atr_mult, price * params.min_price_bin_pct)
    if not (bin_width > 0.0):
        return None
    n_bins = int((range_hi - range_lo) / bin_width) + 1
    if n_bins > _MAX_BINS:
        n_bins = _MAX_BINS
        bin_width = (range_hi - range_lo) / n_bins
    if n_bins < 1:
        return None

    def _bin_index(pr: float) -> int:
        return min(max(int((pr - range_lo) / bin_width), 0), n_bins - 1)

    vols = [0.0] * n_bins
    for b in window:
        if b.high <= b.low:  # 단일가 봉 → 전량 한 bin(div-by-zero 회피)
            vols[_bin_index(b.close)] += b.volume
            continue
        span = b.high - b.low
        for i in range(_bin_index(b.low), _bin_index(b.high) + 1):
            bin_lo = range_lo + i * bin_width
            overlap = min(b.high, bin_lo + bin_width) - max(b.low, bin_lo)
            if overlap > 0.0:
                vols[i] += b.volume * (overlap / span)

    total_vol = sum(vols)
    if not (total_vol > 0.0):
        return None
    return _VapHistogram(
        range_lo=range_lo, bin_width=bin_width, n_bins=n_bins, vols=vols, total_vol=total_vol
    )


def compute_overhead_supply(
    bars: Sequence[DailyBarLike],
    *,
    price: float,
    atr: float,
    params: OverheadSupplyParams | None = None,
) -> OverheadSupplyResult | None:
    """완료 일봉(oldest first)에서 현재가 위 매물대(daily-OHLCV imputed VAP) 추정.

    불충분(봉 부족)·손상(bars_finite_valid 실패)·비유한 price/atr·가격 무범위 → None(honest, 날조 금지).
    현재가 위 유의 매물 peak 없음 → CLEAR(zone 메타 None). 있으면 nearest overhead zone + HEAVY/LIGHT.

    look-ahead: ``bars``는 결정 시점까지의 완료 일봉만(호출부 책임). 각 봉 volume을 그 봉 [low,high]에
    균등 분배해 가격 bin에 누적(intra-bar 분포 미관측 → maximum-entropy 근사).
    """
    p = params or OverheadSupplyParams()
    window = list(bars[-p.lookback_days :])
    hist = _build_vap_histogram(bars, price=price, atr=atr, params=p)
    if hist is None:
        return None
    range_lo = hist.range_lo
    bin_width = hist.bin_width
    n_bins = hist.n_bins
    vols = hist.vols
    total_vol = hist.total_vol

    def _bin_index(pr: float) -> int:
        return min(max(int((pr - range_lo) / bin_width), 0), n_bins - 1)

    # overhead = 현재가 위 bin만(bin 하단 >= price). 현재가 걸친 straddle bin은 제외(천장만).
    overhead_idx = [i for i in range(n_bins) if (range_lo + i * bin_width) >= price]
    if not overhead_idx:
        return _clear()  # 현재가가 윈도우 전체 위 = 머리 위 매물 0 (신고가류)
    overhead_mean = sum(vols[i] for i in overhead_idx) / len(overhead_idx)
    if not (overhead_mean > 0.0):
        return _clear()

    # nearest(가장 낮은 = 현재가에 가장 가까운) prominence-peak overhead bin. ⚠️ local-max 좌측 비교는
    # overhead 영역 안에서만(첫 overhead bin은 현재가 아래 bin과 비교 안 함) — 현재가 바로 아래 대량거래가
    # 바로 위 매물벽을 가려 false CLEAR 만드는 버그 차단(Codex MAJOR). half 병합 좌측이 price 경계인 것과 정합.
    floor_i = overhead_idx[0]
    threshold = overhead_mean * p.prominence_mult
    peak_i = next(
        (i for i in overhead_idx if vols[i] >= threshold and _is_local_max(vols, i, n_bins, floor_i)),
        None,
    )
    if peak_i is None:
        return _clear()  # 위에 거래량 있으나 두드러진 벽 없음 = 얇게 퍼짐 → clear

    # zone 경계 = peak에서 좌우로 half-prominence 이상 인접 bin 병합(좌측은 overhead 안에서만).
    half = vols[peak_i] * 0.5
    lo_i = peak_i
    while lo_i - 1 >= floor_i and vols[lo_i - 1] >= half:
        lo_i -= 1
    hi_i = peak_i
    while hi_i + 1 < n_bins and vols[hi_i + 1] >= half:
        hi_i += 1

    zone_lo = range_lo + lo_i * bin_width
    zone_hi = range_lo + (hi_i + 1) * bin_width
    strength = sum(vols[lo_i : hi_i + 1]) / total_vol
    dist_atr = (zone_lo - price) / atr
    # 단일 spike 가드(Codex MEDIUM): zone에 **실제 거래량을 분배한** 봉(세션) 수가 적으면 단일 이상
    # 거래일 가능성 → HEAVY 격하. ⚠️ 경계만 닿는 봉(overlap 0, 예: b.high==zone_lo)은 제외 = 히스토그램
    # 분배 기준과 동일(Codex: high>=zone_lo 같은 touch는 거래량 0인데 세션으로 셈 → false HEAVY).
    def _contributes_to_zone(b: DailyBarLike) -> bool:
        if b.high <= b.low:  # 단일가 봉: 배분된 bin이 zone[lo_i..hi_i] 안인가
            return lo_i <= _bin_index(b.close) <= hi_i
        return min(b.high, zone_hi) - max(b.low, zone_lo) > 0.0

    zone_sessions = sum(1 for b in window if _contributes_to_zone(b))

    is_heavy = (
        strength >= p.heavy_strength
        and dist_atr <= p.heavy_dist_atr
        and zone_sessions >= p.min_zone_sessions
    )
    bucket = OVERHEAD_SUPPLY_HEAVY if is_heavy else OVERHEAD_SUPPLY_LIGHT
    return OverheadSupplyResult(
        bucket=bucket, zone_lo=zone_lo, zone_hi=zone_hi, zone_strength=strength, dist_atr=dist_atr
    )


def _is_local_max(vols: list[float], i: int, n: int, floor_i: int) -> bool:
    """bin i가 좌우 이웃 이상 — 단, 좌측은 overhead 영역(>= floor_i) 안에서만 비교한다(첫 overhead
    bin은 현재가 아래 bin과 비교 안 함, Codex MAJOR). 단일 spike도 local-max지만 prominence 임계 +
    min_zone_sessions가 가드."""
    left_ok = i <= floor_i or vols[i] >= vols[i - 1]
    right_ok = i == n - 1 or vols[i] >= vols[i + 1]
    return left_ok and right_ok


def _poc_index(vols: list[float], range_lo: float, bin_width: float, n_bins: int) -> int:
    """POC = 최대 거래량 bin. 동률이면 **range 중앙에 가장 가까운** bin(TPO 규칙, E1 §3 Step C).

    range 중앙 = 히스토그램 [range_lo, range_hi] 중점. bin i 중심 = range_lo + (i+0.5)*bin_width.
    거리 동률이면 낮은 인덱스(결정론)."""
    max_vol = max(vols)
    center = range_lo + n_bins * bin_width / 2.0  # range_hi ≈ range_lo + n_bins*bin_width
    best_i = -1
    best_dist = math.inf
    for i in range(n_bins):
        if vols[i] < max_vol:
            continue
        bin_center = range_lo + (i + 0.5) * bin_width
        dist = abs(bin_center - center)
        if dist < best_dist:
            best_dist = dist
            best_i = i
    return best_i


def compute_value_area(
    bars: Sequence[DailyBarLike],
    *,
    price: float,
    atr: float,
    params: OverheadSupplyParams | None = None,
) -> ValueAreaResult | None:
    """완료 일봉 imputed-VAP 분포의 정식 Value Area(POC/VAH/VAL) — 시장 프로파일 (E1 §3).

    overhead_supply와 **같은 히스토그램**(_build_vap_histogram SSOT)을 소비하되 '전체 분포의 가치 영역'을
    산출한다(현재가 위 nearest 매물벽과 별개 정적 S/R 축). look-ahead-safe(완료봉만). 불충분/손상/무범위
    → None(honest, 날조 금지).

    알고리즘(E1 §3 Step C·D verbatim):
    ①POC = 최대 거래량 bin(동률→range 중앙 근접) ②running = vol[POC] ③target = total * fraction(70%)
    ④running < target 동안: POC 위 2-bin 합 vs 아래 2-bin 합 비교 → 더 큰 쪽 편입(경계면 남은 쪽) →
    running 갱신 ⑤VAH = VA 최상단 bin 상단 가격, VAL = VA 최하단 bin 하단 가격.
    """
    p = params or OverheadSupplyParams()
    hist = _build_vap_histogram(bars, price=price, atr=atr, params=p)
    if hist is None:
        return None
    range_lo, bin_width, n_bins, vols, total_vol = (
        hist.range_lo, hist.bin_width, hist.n_bins, hist.vols, hist.total_vol
    )

    poc_i = _poc_index(vols, range_lo, bin_width, n_bins)
    if poc_i < 0:
        return None  # 방어(total_vol>0 이면 max_vol>0 이라 도달 불가지만 명시)

    target = total_vol * p.value_area_fraction
    lo_i = hi_i = poc_i
    running = vols[poc_i]

    # 위/아래로 2-bin 묶음씩 확장, 더 큰 쪽 편입(E1 §3 Step D). 한쪽이 소진되면 남은 쪽만 확장.
    while running < target and (lo_i > 0 or hi_i < n_bins - 1):
        up = vols[hi_i + 1] + (vols[hi_i + 2] if hi_i + 2 < n_bins else 0.0) if hi_i < n_bins - 1 else -1.0
        down = vols[lo_i - 1] + (vols[lo_i - 2] if lo_i - 2 >= 0 else 0.0) if lo_i > 0 else -1.0
        if up < 0.0 and down < 0.0:
            break  # 양쪽 소진(방어 — while 조건이 이미 차단)
        if up >= down:  # 동률·상방 우선(결정론). 남은 상방 1~2 bin 편입
            step = min(2, n_bins - 1 - hi_i)
            for _ in range(step):
                hi_i += 1
                running += vols[hi_i]
        else:
            step = min(2, lo_i)
            for _ in range(step):
                lo_i -= 1
                running += vols[lo_i]

    poc_price = range_lo + (poc_i + 0.5) * bin_width
    vah = range_lo + (hi_i + 1) * bin_width   # VA 최상단 bin 상단
    val = range_lo + lo_i * bin_width         # VA 최하단 bin 하단
    if not (math.isfinite(poc_price) and poc_price > 0.0
            and math.isfinite(vah) and vah > 0.0
            and math.isfinite(val) and val > 0.0):
        return None
    return ValueAreaResult(poc=poc_price, vah=vah, val=val)
