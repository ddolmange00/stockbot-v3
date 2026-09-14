"""Factor normalization & profile combination — day/swing 스코어링 S2 (flow/04).

횡단면(cross-sectional) mid-rank 정규화 + profile 가중 결합 **순수 함수**. S1 `raw_factors`(snapshot
측정 채널)를 입력으로, S3 ranker가 day_profile/swing_profile(§4 equal-within-family·부호/카테고리)로 결합해
intraday/swing score(0~100)를 산출하는 substrate다. 순수·trade-inert(랭킹 정렬은 scout_score 유지).

설계 §3 결정: ①정규화 SSOT = batch 단일(specialist self-normalize 금지) ②mid-rank(market_regime 재사용·
동률 중간보정·monotone 변환[log1p/winsorize] 불변 = rank robust) ③finite-only·**N≥30 honest-None**(rs_rating
선례)·zero-dispersion→None ④N/A는 0으로 안 채움 = available-weight 재정규화 ⑤음수 penalty는 양수 weight 금지
(S3 composite 후 bounded subtraction). qlib/alphalens rank-then-weighted-sum 패턴(검증 9/9).
"""
from __future__ import annotations

from collections.abc import Mapping
from math import isfinite

from stockbot.market_data.market_regime import _percentile_rank

DEFAULT_MIN_OBS = 30        # 횡단면 분포 최소 표본(미만 → 무랭크·honest-None, rs_rating min_symbols 동형)
DEFAULT_MIN_COVERAGE = 0.60  # available weight / 총 weight 하한(미만 → None; N/A를 0으로 날조하지 않음)


def normalize_batch(
    values: Mapping[str, float | None], *, min_obs: int = DEFAULT_MIN_OBS
) -> dict[str, float | None]:
    """횡단면 mid-rank percentile(0~100). 입력 = {symbol: raw factor 값 | None}.

    - finite-only: None·비유한(NaN/inf)·bool → None 보존(날조 금지).
    - 표본(finite 수) < min_obs → 전부 None(분포 무의미·honest, rs_rating 선례).
    - zero-dispersion(max==min) → 전부 None(변별 불가).
    - mid-rank는 동률을 중간 보정([market_regime._percentile_rank] 재사용). rank는 monotone 변환
      (log1p·winsorize)에 불변이라 별도 winsorize 불필요(rank robust).
    - 결정론: 같은 batch 입력 → 같은 출력(batch-size 의존은 cross-sectional rank의 본질).
    """
    finite = {
        s: float(v)
        for s, v in values.items()
        if v is not None and isinstance(v, (int, float)) and not isinstance(v, bool) and isfinite(v)
    }
    if len(finite) < min_obs:
        return dict.fromkeys(values, None)
    series = list(finite.values())
    if max(series) == min(series):  # zero-dispersion → 변별 불가
        return dict.fromkeys(values, None)
    return {s: (_percentile_rank(series, finite[s]) if s in finite else None) for s in values}


def combine_profile(
    per_factor: Mapping[str, Mapping[str, float | None]],
    weights: Mapping[str, float],
    *, min_coverage: float = DEFAULT_MIN_COVERAGE,
) -> dict[str, float | None]:
    """후보별 available factor 가중평균(0~100). 입력 = {factor: {symbol: normalized 0~100 | None}}.

    - available factor(None 아닌)의 weight만으로 가중평균 + **available-weight 재정규화**(N/A를 0으로
      채우지 않음 = 결측이 점수를 끌어내리지 않음, qlib/alphalens 패턴).
    - coverage = available weight / 총 양수 weight. coverage < min_coverage → None(honest; score 필드는
      S3가 float 보장 — None은 측정 표면화용, 설계 §3 None 계약).
    - weights는 **양수만** 유효(음수 penalty는 S3 composite 후 bounded subtraction·§3). w<=0 무시.
    """
    total_w = sum(w for w in weights.values() if w > 0)
    symbols: set[str] = set()
    for d in per_factor.values():
        symbols.update(d.keys())
    out: dict[str, float | None] = {}
    for sym in sorted(symbols):  # 결정론(canonical symbol 순)
        num = 0.0
        avail_w = 0.0
        for f, w in weights.items():
            if w <= 0:
                continue
            v = per_factor.get(f, {}).get(sym)
            if v is not None:
                num += w * v
                avail_w += w
        if total_w <= 0 or (avail_w / total_w) < min_coverage:
            out[sym] = None
        else:
            out[sym] = num / avail_w
    return out
