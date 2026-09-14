"""US scout v1 — currency-neutral signals + cross-sectional demeaned-rank combine (U3).

Signals (완료 일봉 + 스캔시점 스냅샷만 — look-ahead: bars are ALREADY cut to completed
sessions by us_gates before this module sees them):

  momentum_12_1   risk-adjusted 12-1 momentum (Kakushadze-Serur 2018 eq.269: mean daily
                  return / daily return std over the t-252..t-21 formation window, the
                  academic 12-1 skip-month convention). US 1급 팩터 (research §4).
  rvol_20         last completed day's volume / prior-20-day average volume (EOD only).
  high_52w_prox   last close / 252-day high (1.0 = at the high). 52w-high leadership axis.
  vol_126         126-day daily-return std (LOWER is better — low-volatility anomaly,
                  Ang 2006 · Baker-Bradley-Wurgler 2011). Rank is inverted.
  completed_return_pct  last completed session close-to-close return (EOD continuation only).
  atr_pct_14      completed-session Wilder ATR14 as a % of the last close (typical daily RANGE).
                  Injected by the caller (us_scan already computes ATR14 for the candidate
                  contract) so the value is computed once. Feeds the intraday PRIOR only.

Combine = per-signal cross-sectional percentile (0-100) → weighted mean over AVAILABLE
signals only. ABSENT signal = neutral omission (excluded from numerator AND denominator)
— never a penalty, so short-history symbols are not structurally buried
(selection-conditioned-bias rule, KR raw_factors 주입 규약과 동형).

Weights are ORDINAL literature priors mapped 강=2.0 / 중=1.0 / 보조=0.5 (research §4 표 —
정밀 수치 날조 금지). Shadow cohort net-R가 사후 보정한다 (prior-first).

Intraday PRIOR (U-A, 2026-09-05): ``intraday_score`` is a completed-daily **일중 잠재력 proxy**
(rvol_20 · atr_pct_14 · |completed_return_pct| 의 횡단면 percentile 단순평균, 결측은
neutral omission + coverage shrink). 그 유일한 소비처는 **분봉 예산 배분**
(``us_scan._intraday_shortlist``) 이며, 랭킹에는 들어가지 않는다 — ``FAMILY_WEIGHTS["intraday"]
= 0.0`` 이고 애초에 ``family_pctiles`` 에도 넣지 않는다(coverage 분모 불변 = context/swing/event
byte-identical). 실제 분봉 증거가 도착하면 ``us_scan._enrich_intraday_results`` 가 이 값을
당일 실측 랭크로 **덮어쓴다** — prior 는 사실 주장이 아니라 "누구에게 분봉을 받을지"의 사전순위다.
가중이 균등한 이유는 세 축의 상대 기여를 측정한 표본이 아직 없기 때문이다(UNMEASURED_PRIOR);
추정 가중을 env 로 노출하면 측정 없는 숫자에 운영 권위를 주게 되므로 노출하지 않는다.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field
from itertools import pairwise

from stockbot.shared.contracts.daily_bar import DailyBar

# ── ordinal prior weights (research §4: trend 강 · low-vol 강 · volume/level 중 · 보조) ──
FAMILY_WEIGHTS: dict[str, float] = {
    "trend": 2.0,       # momentum 12-1 — US 강(+) 1급 (Jegadeesh-Titman)
    "risk": 2.0,        # low-volatility — US 강(+) (Ang 2006)
    "volume": 1.0,      # RVOL activity — scout 계열 중
    "level": 1.0,       # 52w-high proximity — S/R·leadership 계열 중
    "sector_rs": 1.0,   # sector relative-strength — 섹터-로테이션 모멘텀 중 (Asness-Moskowitz-
    #                     Pedersen 2013). CONTEXT 축(종목 절대신호와 직교) → 대형주 편향 완화:
    #                     강섹터의 소형주가 약섹터의 대형주보다 위로. U3c. prior-first: ordinal 중=1.0,
    #                     shadow cohort net-R가 사후 보정 (day/swing 공통 context).
    "eod_continuation": 0.5,  # 완료봉 수익률 — EOD 보조축(당일 gap으로 해석 금지)
    "liquidity": 0.5,   # ADV — 보조 (질서 유지·알파 주장 아님)
    # 일중 잠재력 prior 는 **랭킹 가중 0**(U-A). 여기 0.0 으로 등재해 두는 이유는, 누군가 이
    # family 를 fams 에 접어 넣더라도 _weighted_mean 이 분자·분모 양쪽에 0 을 더해 context/
    # swing/event 점수를 바꿀 수 없게 못박기 위함이다. 소비처는 분봉 예산 배분 하나뿐이다.
    "intraday": 0.0,
}

_MOMENTUM_WINDOW = 252   # 12 months of sessions
_MOMENTUM_SKIP = 21      # skip most recent month (reversal contamination)
_LOWVOL_WINDOW = 126
_RVOL_BASELINE = 20


@dataclass(frozen=True)
class UsScoutThresholds:
    """Candidate-type assignment thresholds (env-sourced in the runner; raw-value units)."""

    trend_pctile: float = 70.0     # momentum percentile → SWING_TREND
    high_prox: float = 0.95        # 52w proximity (raw ratio) → SWING_BREAKOUT
    eod_rvol: float = 2.0          # 완료 세션 RVOL EOD event corroboration
    eod_return_pct: float = 2.0    # 완료 세션 close-to-close continuation
    corporate_action_abs_return_pct: float = 40.0  # split/reverse-split 의심 컷(관찰 제외)


@dataclass(frozen=True)
class UsSignalSet:
    """Raw per-symbol signal values. None = signal ABSENT (insufficient history) —
    neutral, never penalized."""

    symbol: str
    momentum_12_1: float | None
    rvol_20: float | None
    high_52w_prox: float | None
    vol_126: float | None
    completed_return_pct: float | None
    corporate_action_suspected: bool = False
    # 완료봉 Wilder ATR14 / 마지막 종가 × 100 (일중 RANGE 능력). completed_return_pct 와 같이
    # 호출자가 주입한다 — us_scan 이 후보 계약용으로 이미 ATR14 를 계산하므로 중복 계산 0.
    atr_pct_14: float | None = None


def compute_signals(
    symbol: str,
    bars: tuple[DailyBar, ...],
    *,
    completed_return_pct: float | None,
    corporate_action_suspected: bool = False,
    atr_pct_14: float | None = None,
) -> UsSignalSet:
    """Pure signal math over COMPLETED bars (ascending). Honest-None on short history."""
    closes = [b.close for b in bars]
    momentum: float | None = None
    if len(closes) >= _MOMENTUM_WINDOW:
        window = closes[-_MOMENTUM_WINDOW: -_MOMENTUM_SKIP]
        rets = _daily_returns(window)
        sd = _std(rets)
        if rets and sd > 0:
            momentum = _mean(rets) / sd
    rvol: float | None = None
    if len(bars) >= _RVOL_BASELINE + 1:
        base = [b.volume for b in bars[-(_RVOL_BASELINE + 1): -1]]
        avg = _mean(base)
        if avg > 0:
            rvol = bars[-1].volume / avg
    prox: float | None = None
    if len(bars) >= _MOMENTUM_WINDOW:
        high_52w = max(b.high for b in bars[-_MOMENTUM_WINDOW:])
        if high_52w > 0:
            prox = closes[-1] / high_52w
    vol126: float | None = None
    if len(closes) >= _LOWVOL_WINDOW + 1:
        rets = _daily_returns(closes[-(_LOWVOL_WINDOW + 1):])
        sd = _std(rets)
        if sd > 0:
            vol126 = sd
    return UsSignalSet(
        symbol=symbol,
        momentum_12_1=momentum,
        rvol_20=rvol,
        high_52w_prox=prox,
        vol_126=vol126,
        completed_return_pct=completed_return_pct,
        corporate_action_suspected=corporate_action_suspected,
        atr_pct_14=atr_pct_14,
    )


def _daily_returns(closes: list[float]) -> list[float]:
    return [
        (b / a) - 1.0
        for a, b in pairwise(closes)
        if a > 0 and math.isfinite(a) and math.isfinite(b)
    ]


def _mean(xs: list[float]) -> float:
    return sum(xs) / len(xs) if xs else 0.0


def _std(xs: list[float]) -> float:
    if len(xs) < 2:
        return 0.0
    m = _mean(xs)
    return math.sqrt(sum((x - m) ** 2 for x in xs) / (len(xs) - 1))


def percentile_ranks(values: list[float | None]) -> list[float | None]:
    """Cross-sectional percentile (0-100) per value; None passes through (absent stays
    absent). Single-member cross-section = 50.0 (no information, neutral). Ties share
    the average rank (stable, order-independent)."""
    present = sorted(
        (v, i) for i, v in enumerate(values) if v is not None and math.isfinite(v)
    )
    out: list[float | None] = [None] * len(values)
    n = len(present)
    if n == 0:
        return out
    if n == 1:
        out[present[0][1]] = 50.0
        return out
    # average-rank ties
    idx = 0
    while idx < n:
        j = idx
        while j + 1 < n and present[j + 1][0] == present[idx][0]:
            j += 1
        avg_rank = (idx + j) / 2.0
        pct = avg_rank / (n - 1) * 100.0
        for k in range(idx, j + 1):
            out[present[k][1]] = pct
        idx = j + 1
    return out


@dataclass(frozen=True)
class UsScoutResult:
    """Scored + typed symbol (only typed symbols become candidates — a setup story is
    what makes a universe row a candidate)."""

    symbol: str
    context_score: float
    # 완료봉 일중 잠재력 prior(분봉 예산 배분 전용, 랭킹 가중 0) → 분봉 증거 도착 시 실측 랭크로 대체
    intraday_score: float
    swing_score: float
    event_score: float
    candidate_types: tuple[str, ...]
    family_pctiles: dict = field(default_factory=dict)  # family -> 0-100 (absent omitted)
    votes: tuple = ()                                    # provenance dicts (opaque contract)
    signals: UsSignalSet | None = None
    evidence_health: str = "MISSING"
    risk_flags: tuple[str, ...] = ()


def score_cross_section(
    signal_sets: list[UsSignalSet],
    adv_usd: dict[str, float],
    *,
    thresholds: UsScoutThresholds,
    sector_rs_pctiles: dict[str, float] | None = None,
) -> list[UsScoutResult]:
    """Percentile-rank every signal cross-sectionally, combine with ordinal-prior weights,
    and assign candidate types. Returns ALL scored symbols (caller filters typed + top-N).

    ``sector_rs_pctiles`` (symbol → 0-100, U3c) is the symbol's SECTOR's relative-strength
    percentile — ALREADY a cross-sectional percentile (computed over sectors by the sector-RS
    lookup), so it is folded into the family mix DIRECTLY, never re-ranked. Absent symbol =
    neutral omission (the sector_rs family simply drops from that symbol's weighted mean), so a
    scan with no sector provider scores byte-identically to before (backward-compatible)."""
    syms = [s.symbol for s in signal_sets]
    srs_pctiles = sector_rs_pctiles or {}
    pct_by_family: dict[str, list[float | None]] = {
        "trend": percentile_ranks([s.momentum_12_1 for s in signal_sets]),
        "volume": percentile_ranks([s.rvol_20 for s in signal_sets]),
        "level": percentile_ranks([s.high_52w_prox for s in signal_sets]),
        # low-vol anomaly: LOWER stdev = better -> invert the raw value before ranking
        "risk": percentile_ranks(
            [None if s.vol_126 is None else -s.vol_126 for s in signal_sets]
        ),
        "eod_continuation": percentile_ranks(
            [s.completed_return_pct for s in signal_sets]
        ),
        "liquidity": percentile_ranks([adv_usd.get(sym) for sym in syms]),
    }
    # ── 일중 잠재력 prior 축(U-A) — fams 에는 넣지 않는다(coverage 분모 불변 = 랭킹 무변경) ──
    # range = 완료봉 ATR14/종가. impulse = 완료봉 수익률의 **절대값**(방향이 아니라 에너지 —
    # 하락 갭도 당일 분봉을 볼 이유다). corporate-action 의심 종목의 수익률은 분할 아티팩트일
    # 수 있으므로 impulse 에서 뺀다(_derive_types 의 EVENT_DRIVEN 컷과 같은 판정).
    range_ranks = percentile_ranks([s.atr_pct_14 for s in signal_sets])
    impulse_ranks = percentile_ranks([
        None
        if (s.completed_return_pct is None or s.corporate_action_suspected)
        else abs(s.completed_return_pct)
        for s in signal_sets
    ])
    results: list[UsScoutResult] = []
    for i, sset in enumerate(signal_sets):
        fams = {
            fam: ranks[i]
            for fam, ranks in pct_by_family.items()
            if ranks[i] is not None
        }
        srs = srs_pctiles.get(sset.symbol)
        if srs is not None:  # already 0-100 (sector-level percentile) — direct, not re-ranked
            fams["sector_rs"] = srs
        expected_context = 7 if sector_rs_pctiles is not None else 6
        context_coverage = len(fams) / expected_context
        context = _shrink_toward_neutral(
            _weighted_mean(fams, FAMILY_WEIGHTS), context_coverage
        )
        # 완료봉으로 당일 intraday edge를 **주장**할 수는 없다. 하지만 "누구에게 분봉을 받을지"는
        # 완료봉만으로도 사전순위를 매길 수 있고, 그것이 없던 것이 US DAY 슬리브 공백의 근본이었다
        # (2026-09-05 실측: 고정 50.0 → 분봉 대상이 context_score 순 = risk/trend 가중 8 중 4 →
        # **저변동 상위**가 분봉을 받아 gap≥2%·rvol≥2 임계 도달 0/36). 아래는 그 사전순위이며,
        # 실제 분봉 증거가 오면 us_scan 이 당일 실측 랭크로 덮어쓴다.
        intraday_parts = [
            value
            for value in (fams.get("volume"), range_ranks[i], impulse_ranks[i])
            if value is not None
        ]
        intraday = _shrink_toward_neutral(
            sum(intraday_parts) / len(intraday_parts) if intraday_parts else 50.0,
            len(intraday_parts) / 3.0,
        )
        swing_fams = {
            f: v for f, v in fams.items() if f in ("trend", "level", "risk", "sector_rs")
        }
        expected_swing = 4 if sector_rs_pctiles is not None else 3
        swing = _shrink_toward_neutral(_weighted_mean(
            {f: v for f, v in fams.items() if f in ("trend", "level", "risk", "sector_rs")},
            FAMILY_WEIGHTS,
        ), len(swing_fams) / expected_swing)
        event_fams = {
            f: v for f, v in fams.items() if f in ("volume", "eod_continuation")
        }
        event = _shrink_toward_neutral(
            _weighted_mean(event_fams, FAMILY_WEIGHTS), len(event_fams) / 2.0
        )
        types = _derive_types(sset, fams, thresholds)
        votes = tuple(
            {"engine": eng, "family": fam, "pctile": round(fams[fam], 2), "raw": raw}
            for eng, fam, raw in (
                ("US_MOMENTUM_12_1", "trend", sset.momentum_12_1),
                ("US_COMPLETED_RVOL_20", "volume", sset.rvol_20),
                ("US_52W_HIGH_PROX", "level", sset.high_52w_prox),
                ("US_LOW_VOL_126", "risk", sset.vol_126),
                (
                    "US_COMPLETED_RETURN",
                    "eod_continuation",
                    sset.completed_return_pct,
                ),
            )
            if fam in fams and raw is not None
        )
        if srs is not None:  # sector-RS provenance (family already folded into context/swing)
            votes = (
                *votes,
                {"engine": "US_SECTOR_RS", "family": "sector_rs",
                 "pctile": round(srs, 2), "raw": None},
            )
        results.append(
            UsScoutResult(
                symbol=sset.symbol,
                context_score=context,
                intraday_score=intraday,
                swing_score=swing,
                event_score=event,
                candidate_types=types,
                family_pctiles=fams,
                votes=votes,
                signals=sset,
                evidence_health=(
                    "COMPLETE" if context_coverage == 1.0
                    else "PARTIAL" if context_coverage > 0.0 else "MISSING"
                ),
                risk_flags=(
                    ("corporate_action_suspected",)
                    if sset.corporate_action_suspected else ()
                ),
            )
        )
    return results


def _weighted_mean(fams: dict, weights: dict) -> float:
    """Weighted mean over AVAILABLE families only (absent = neutral omission). No
    families available = 50.0 (no evidence either way — honest neutral, not zero)."""
    num = 0.0
    den = 0.0
    for fam, pct in fams.items():
        w = weights.get(fam, 0.0)
        num += w * pct
        den += w
    return num / den if den > 0 else 50.0


def _shrink_toward_neutral(score: float, coverage: float) -> float:
    bounded = min(1.0, max(0.0, coverage))
    return 50.0 + (score - 50.0) * bounded


def _derive_types(
    sset: UsSignalSet, fams: dict, thresholds: UsScoutThresholds
) -> tuple[str, ...]:
    """Candidate-type assignment (schema CANDIDATE_TYPES vocabulary). A symbol with no
    type has no setup story and does NOT become a candidate (funnel semantics)."""
    types: list[str] = []
    trend_pct = fams.get("trend")
    if trend_pct is not None and trend_pct >= thresholds.trend_pctile:
        types.append("SWING_TREND")
    # 52w-high proximity alone is degenerate (a dead-flat series sits "near its high" by
    # construction) — require above-median momentum confluence, the KR 52W_HIGH_LEADER /
    # V2 신고가∧RS pattern (신고가 without relative strength is not leadership).
    if (
        sset.high_52w_prox is not None
        and sset.high_52w_prox >= thresholds.high_prox
        and trend_pct is not None
        and trend_pct >= 50.0
    ):
        types.append("SWING_BREAKOUT")
    # 완료봉 RVOL/수익률은 당일 gap이나 intraday momentum이 아니다. 두 EOD 사실이 함께 강할 때만
    # EVENT_DRIVEN 관찰 후보로 남기며, 실제 US-S01/S04 시드는 별도 당일 capability 전까지 비활성이다.
    if (
        not sset.corporate_action_suspected
        and sset.rvol_20 is not None
        and sset.rvol_20 >= thresholds.eod_rvol
        and sset.completed_return_pct is not None
        and sset.completed_return_pct >= thresholds.eod_return_pct
    ):
        types.append("EVENT_DRIVEN")
    return tuple(types)
