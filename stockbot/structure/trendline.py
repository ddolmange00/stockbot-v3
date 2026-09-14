"""빗각(대각) 추세선 지지·저항 레벨 (멀티TF 레벨 맵 L-8 · B1).

설계 = flow_V2/levels/README.md (B1·trendline). trade/levels 에 수평 레벨만 있고 **빗각 producer 가
0건**이라(swing/fibonacci/level_confluence/ma/overhead_supply/weekly 전부 수평), 급등일-되돌림·
채널 지지 같은 대각 구조를 좌표로 못 냈다. 이 모듈이 동측 swing 피벗 쌍으로 직선을 세워 유효한
지지/저항 추세선을 처음으로 산출한다.

알고리즘(오픈소스 prior 종합 — pytrendline·neurotrader888/TrendLineAutomation·GregoryMorse/trendln):
  ① 피벗 = ``_swings.detect_swings`` 재사용(신규 피벗 탐지기 신설 금지 — SSOT 재사용, §7-8③).
  ② 동측 피벗 쌍(지지 = swing-low 쌍·저항 = swing-high 쌍)으로 후보 직선 O(P²) 생성(윈도우 내
     스윙 수가 적어 허용).
  ③ 유효선 = 터치 ≥ ``min_touches``(피벗/봉의 저·고가가 선의 ``tol`` 이내) ∧ 무관통(선 반대편으로
     **종가**가 tol 넘어 이탈한 봉 비율 ≤ ``max_penetration_frac``). ``tol`` = ``touch_tol_atr_mult``
     x ATR14(Grok prior 0.06 x avg-range 와 등가 차원 — ATR 기반 채택·env 노출).
  ④ 점수 = touches / mean_distance x recency(마지막 터치가 최근일수록 가중) — side 당 상위 1선만
     채택(노이즈 억제).
  ⑤ **as-of 투영**: 선의 오늘 값(= 완료봉 다음 인덱스 x=n 에서의 선 값) = 레벨 가격. 피벗·터치·
     관통 판정은 **완료봉만**(look-ahead 금지), 오직 기하 연장(투영)만 오늘로.

방출: 현재가 아래 유효 지지선 = support·위 유효 저항선 = resistance(수평 producer 와 동형 계약).
기울기·터치수·나이(마지막 터치 이후 봉수)는 진단 메타(레벨 스칼라만 KeyLevels 로 흐름).

honest-None: 유효하지 않은 price/atr·손상 일봉·봉수 부족 → 전체 None(NOT_EVALUATED). 봉/스윙은
있으나 유효선 0 → ``TrendlineResult(support=None, resistance=None)``(ABSENT, 날조 아님).
look-ahead-safe: detect_swings 확정 스윙만(trailing active leg 제외) + ATR/현재가 완료봉 파생 +
터치/관통 span 은 완료봉 [anchor, n-1] 만(투영 대상 x=n 은 데이터 미참조).

scanner-side·trade-inert·family={}. 레벨은 어댑터가 **네임스페이스 키**(trendline_support/
trendline_resistance)로 방출 — L-6 멀티TF 병합기(build_level_map)가 소비할 원료이며, plain S/R·
activation·무효화 veto 무접촉(검수 F1 격리·weekly/ma/fib 선례 동형).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.structure.producers._swings import detect_swings

# engine_votes 태그(import 가능 상수 — cohort 측정축, 랭킹 inert).
TRENDLINE_LEVEL_PRESENT = "TRENDLINE_LEVEL_PRESENT"  # 지지/저항 추세선 중 하나 이상 산출
TRENDLINE_LEVEL_ABSENT = "TRENDLINE_LEVEL_ABSENT"    # 봉/스윙 있으나 유효 추세선 없음
TRENDLINE_LEVEL_TAGS: tuple[str, ...] = (TRENDLINE_LEVEL_PRESENT, TRENDLINE_LEVEL_ABSENT)

# mean_distance 정규화(ATR 배수)의 하한 — 완전 일치(dist=0) 시 score 발산을 막는 결정론 floor.
_MIN_DIST_FLOOR_ATR = 0.02


@dataclass(frozen=True)
class TrendlineParams:
    """빗각 추세선 임계 — 문헌/오픈소스 prior 초기값(shadow 성과로 조정·prior-first·원칙 G).

    env 노출(로더 경계에서 주입·shadow forward 보정): ``touch_tol_atr_mult`` = TRENDLINE_TOUCH_TOL_ATR_MULT ·
    ``lookback_bars`` = TRENDLINE_LOOKBACK_BARS. 두 값이 SSOT 이며 드리프트 가드 테스트가 핀한다
    (LevelMapParams 선례 동형 — 스캐너 경로는 Settings 미전파라 현재 default SSOT; 트레이더 로더
    경계가 생기면 그때 배선). min_touches/max_penetration_frac 은 구조 prior(env 미노출)."""

    touch_tol_atr_mult: float = 0.25   # TRENDLINE_TOUCH_TOL_ATR_MULT — 터치 판정 tol = 이 x ATR14
    lookback_bars: int = 120           # TRENDLINE_LOOKBACK_BARS — 추세선 탐색 윈도우(최근 N 완료봉)
    min_touches: int = 3               # 유효선 최소 터치 수(anchor 2 + 확인 1 — 3점 규칙)
    max_penetration_frac: float = 0.1  # 종가가 선 반대편 tol 넘어 이탈한 봉 비율 상한(무관통 게이트)
    min_bars: int = 20                 # 이 미만이면 추세선 정의 불가 → honest-None

    def __post_init__(self) -> None:
        for name in ("lookback_bars", "min_touches", "min_bars"):
            v = getattr(self, name)
            if isinstance(v, bool) or not isinstance(v, int) or v < 1:
                raise ValueError(f"TrendlineParams.{name} must be int >= 1, got {v!r}")
        if self.min_touches < 2:  # anchor 쌍만으로는 선 확인 불가(3점 규칙 최소 2)
            raise ValueError(f"TrendlineParams.min_touches must be >= 2, got {self.min_touches}")
        for name in ("touch_tol_atr_mult", "max_penetration_frac"):
            v = getattr(self, name)
            if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or v <= 0:
                raise ValueError(f"TrendlineParams.{name} must be finite > 0, got {v!r}")
        if self.max_penetration_frac > 1.0:
            raise ValueError(
                f"TrendlineParams.max_penetration_frac must be <= 1.0, got {self.max_penetration_frac}")


@dataclass(frozen=True)
class TrendlineFit:
    """유효 추세선 1개의 진단 메타(as-of 투영 레벨 + 기하)."""

    value: float        # as-of(x=n) 투영 레벨 가격(원)
    slope: float        # 봉당 기울기(원/봉·양수=상승선)
    touches: int        # tol 이내 터치 봉 수(span [anchor, n-1])
    age_bars: int       # 마지막 터치 이후 경과 봉수(0=최근봉이 터치)
    score: float        # touches / mean_dist x recency(선택 근거)


@dataclass(frozen=True)
class TrendlineResult:
    """현재가 기준 유효 지지/저항 추세선(원). 없으면 해당 필드 None(스칼라·수평 producer 동형).

    ``support_fit``/``resistance_fit`` 은 진단 메타(테스트·후속 소비 — KeyLevels 로는 안 흐름)."""

    support: float | None
    resistance: float | None
    support_fit: TrendlineFit | None = None
    resistance_fit: TrendlineFit | None = None


def _finite_pos(x: float | None) -> bool:
    return (
        x is not None
        and isinstance(x, (int, float))
        and not isinstance(x, bool)
        and math.isfinite(x)
        and x > 0
    )


def _best_fit(
    bars: Sequence[DailyBarLike],
    pivots: list[tuple[int, float]],
    *,
    side: str,
    tol: float,
    atr: float,
    n: int,
    price: float,
    p: TrendlineParams,
) -> TrendlineFit | None:
    """동측 피벗 쌍(``pivots`` = [(idx, price)…])으로 후보 직선 O(P²) 평가 → 최고 점수 유효선 1개.

    side='support' → 봉 저가 터치·종가 하향 이탈 관통. side='resistance' → 봉 고가 터치·종가 상향
    이탈 관통. 유효 = touches ≥ min_touches ∧ 관통비율 ≤ max_penetration_frac ∧ **방향 정합**(지지선의
    as-of 투영 < 현재가·저항선 > 현재가 — 이미 관통된 선은 후보에서 제외해야 최고 점수 선택이 유효한
    지지/저항으로 수렴). 점수 = touches / mean_dist(ATR 정규화·floor) x recency(마지막 터치 최근성).
    없으면 None. 결정론(정렬 tie-break)."""
    best: TrendlineFit | None = None
    best_key: tuple[float, int, float, int] | None = None
    is_support = side == "support"
    for a in range(len(pivots)):
        idx_a, price_a = pivots[a]
        for b in range(a + 1, len(pivots)):
            idx_b, price_b = pivots[b]
            if idx_b == idx_a:  # 방어(동일 인덱스 쌍 불가·slope div0)
                continue
            slope = (price_b - price_a) / (idx_b - idx_a)
            touches = 0
            penetrations = 0
            dist_sum = 0.0
            last_touch_idx = -1
            span = range(idx_a, n)  # 완료봉 [anchor, n-1] (n=len(window)=완료봉 수)
            for k in span:
                line = price_a + slope * (k - idx_a)
                if line <= 0:
                    continue
                extreme = bars[k].low if is_support else bars[k].high
                d = abs(extreme - line)
                if d <= tol:
                    touches += 1
                    dist_sum += d
                    if k > last_touch_idx:
                        last_touch_idx = k
                close = bars[k].close
                pen = (close < line - tol) if is_support else (close > line + tol)
                if pen:
                    penetrations += 1
            span_len = n - idx_a
            if touches < p.min_touches or span_len <= 0:
                continue
            if penetrations / span_len > p.max_penetration_frac:
                continue
            value = price_a + slope * (n - idx_a)  # as-of(오늘·x=n) 투영
            if not _finite_pos(value):
                continue
            # 방향 정합: 지지선은 현재가 아래·저항선은 현재가 위여야 유효 후보(관통된 선 제외).
            if (is_support and value >= price) or (not is_support and value <= price):
                continue
            mean_dist_norm = max((dist_sum / touches) / atr, _MIN_DIST_FLOOR_ATR)
            recency = (last_touch_idx + 1) / n  # ∈ (0, 1] — 마지막 터치 최근일수록 ↑
            score = touches / mean_dist_norm * recency
            age_bars = (n - 1) - last_touch_idx
            fit = TrendlineFit(
                value=value, slope=slope, touches=touches, age_bars=age_bars, score=score
            )
            # 결정론 선택: 점수 내림 → 동률은 최근 터치(age 작은) → slope 내림 → anchor idx 내림(최근
            # 쌍) 순 tie-break. 완전 결정론(부동소수 동률도 유일 승자).
            key = (score, -age_bars, slope, idx_a)
            if best_key is None or key > best_key:
                best = fit
                best_key = key
    return best


def compute_trendlines(
    daily_bars: Sequence[DailyBarLike],
    *,
    price: float,
    atr: float,
    params: TrendlineParams | None = None,
) -> TrendlineResult | None:
    """완료 일봉(oldest first)에서 빗각 지지/저항 추세선 산출(순수·결정론·look-ahead-safe).

    None(전체 = NOT_EVALUATED): 유효하지 않은 price/atr·손상 일봉·봉수 < min_bars.
    ``TrendlineResult(None, None)``(= ABSENT): 봉/스윙 있으나 유효선 0(honest — 날조 아님).
    부분(한쪽만): 현재가 아래 유효 지지선 없음 → support=None, 위 유효 저항선 없음 → resistance=None.
    """
    p = params or TrendlineParams()
    if not (_finite_pos(price) and _finite_pos(atr)):
        return None
    if not bars_finite_valid(daily_bars):
        return None

    window = daily_bars[-p.lookback_bars:] if len(daily_bars) > p.lookback_bars else daily_bars
    n = len(window)
    if n < p.min_bars:  # 추세선 정의 불가 → honest-None
        return None

    swings = detect_swings(window)
    lows = [(s.idx, s.price) for s in swings if s.kind == "L"]
    highs = [(s.idx, s.price) for s in swings if s.kind == "H"]
    tol = p.touch_tol_atr_mult * atr

    # _best_fit 이 방향 정합(support<price·resistance>price)을 선택 단계에서 이미 강제 → 반환 fit 은
    # 곧바로 유효 지지/저항(이미 관통된 선은 후보서 배제됨). 없으면 honest-None(ABSENT).
    support_fit = _best_fit(window, lows, side="support", tol=tol, atr=atr, n=n, price=price, p=p)
    resistance_fit = _best_fit(
        window, highs, side="resistance", tol=tol, atr=atr, n=n, price=price, p=p
    )
    return TrendlineResult(
        support=support_fit.value if support_fit is not None else None,
        resistance=resistance_fit.value if resistance_fit is not None else None,
        support_fit=support_fit,
        resistance_fit=resistance_fit,
    )
