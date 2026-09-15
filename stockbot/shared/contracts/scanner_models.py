"""Discovery funnel pipeline data models (BarData → Scout → Classified → Scored → Ranked).

Shared base-layer DTOs (engine/shared/contracts): the scan funnel produces these and the
downstream stages (signals/ranking/boundary/measurement) consume them.
"""
from __future__ import annotations

from dataclasses import dataclass, field

from stockbot.shared.contracts.bar_integrity import BarIntegrity
from stockbot.shared.contracts.candidate_schema import CandidateGrade
from stockbot.shared.contracts.daily_bar import DailyBar


@dataclass
class BarData:
    """Per-symbol market data enriched with computed indicators."""
    symbol: str
    trading_date: str
    open: float
    high: float
    low: float
    close: float
    volume: int
    market_cap_krw: float
    avg_volume_20: float  # 20-day avg daily volume
    atr_14: float  # 14-day Average True Range
    rvol: float  # relative volume = volume / avg_volume_20

    prior_high: float | None = None
    prior_low: float | None = None
    # 전일 종가. 갭은 open-vs-prior_close로 판정해야 하며 prior range midpoint 대체는 금지한다.
    prior_close: float | None = None
    vwap: float | None = None
    premarket_high: float | None = None
    premarket_low: float | None = None
    # 공식 거래대금(KRX 거래대금 컬럼). None/NaN = 미제공 → universe_filter 가 closexvolume fallback.
    turnover_krw: float | None = None
    # 소속 보드(KOSPI|KOSDAQ) — KR universe 페치가 보드별 분리라 페치 시점에 사실값으로 스탬프(krx_bar_
    # provider). candidate_writer 가 CandidateItem.board 로 전파 → 트레이더가 board별 시장 레짐 라우팅(안 B).
    # additive-optional(비-KR/테스트 bar → None = 하위호환). trade-inert(진입 게이트 아님·소프트 사이징 축).
    board: str | None = None
    # W3-T2 봉 무결성(관측 전용). provider 가 그 종목의 완료 일봉 시계열을 만들 때 **기대 세션 대비
    # 결번**을 계량해 붙인다 — ATR14/RVOL20 이 비연속 창에서 계산됐는지를 소비자가 알 수 있게 하는
    # 사실값이다. additive-optional(비-KR·테스트 bar → None = 하위호환) · **trade-inert**: 진입 게이트
    # 아니고 점수도 바꾸지 않는다(차단 승격은 후속 T4 소관).
    bar_integrity: BarIntegrity | None = None


@dataclass
class ScoutResult:
    """Symbol that passed cheap scout threshold.

    scout_score는 Stage-1 랭킹의 유일한 근거(candidate_ranker) → 비유한 값이 들어오면 정렬이
    조용히 깨지므로 생성 시점에 fail-loud 검증(boundary 닫기, Codex LOW-4). run_scout는 항상
    유한값을 내지만 소스에서 불변식을 강제해 추정 배선 사고를 차단(원칙 A).
    """
    symbol: str
    bar: BarData
    scout_score: float  # 0-100
    rvol_score: float
    level_proximity_score: float

    def __post_init__(self) -> None:
        import math

        for name in ("scout_score", "rvol_score", "level_proximity_score"):
            v = getattr(self, name)
            if not (isinstance(v, (int, float)) and math.isfinite(v)):
                raise ValueError(f"ScoutResult.{name} must be finite, got {v!r}")


@dataclass
class ClassifiedCandidate:
    """Scout result with assigned candidate types.

    ``completed_daily_history`` carries chronological (oldest-first) COMPLETED daily
    bars for this symbol, attached by the orchestrator only for scout-passed symbols
    (rate-limit conscious) when a daily-history provider is wired.

    ``daily_history_attempted`` records whether a daily-history provider was wired and
    *tried* to supply history for this symbol — independent of whether it succeeded.
    This keeps three states distinct (a high-recall funnel must never let missing data
    masquerade as "no pattern"):
      * provider NOT wired        → attempted=False, history=None → daily engines not
        routed (behavior unchanged from before A-0).
      * provider wired, no history → attempted=True, history=None → daily engines ARE
        routed and emit an honest ``*_NOT_EVALUATED:NO_DAILY_HISTORY`` vote.
      * provider wired, history present → detector runs; too-short/invalid history makes
        the detector return ``None`` → ``*_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY`` vote.
    """
    scout: ScoutResult
    candidate_types: list[str]
    completed_daily_history: tuple[DailyBar, ...] | None = None
    daily_history_attempted: bool = False


@dataclass
class SpecialistVote:
    """One specialist engine's assessment."""
    engine_name: str
    family_scores: dict[str, float]  # only families this engine covers
    votes: list[str]
    key_levels: dict[str, float]
    activation_conditions: list[str]
    risk_flags: list[str]
    allowed_playbooks: list[str]
    # S1(flow/04 day/swing): per-signal raw 측정값(정규화 X·self-normalize 금지). snapshot 측정 채널이
    # 수집(랭킹 무영향 = _merge_specialist_votes 미소비·byte-identity). 키=신호명·값=raw(부호 보존).
    raw_factors: dict[str, float] = field(default_factory=dict)


@dataclass
class ScoredCandidate:
    """ClassifiedCandidate after specialist engines have run."""
    classified: ClassifiedCandidate
    specialist_votes: list[SpecialistVote]


@dataclass
class RankedCandidate:
    """Final ranked candidate ready for CandidateFile serialization."""
    scored: ScoredCandidate
    rank: int
    context_score: float
    intraday_potential_score: float
    swing_context_score: float
    engine_votes: list[str]
    key_levels: dict[str, float]
    activation_conditions: list[str]
    risk_flags: list[str]
    allowed_playbooks: list[str]
    # playbook -> 그 playbook을 emit한 vote(들)의 레벨(thesis 짝, audit 2026-06-10 M1).
    playbook_levels: dict[str, dict[str, float]] = field(default_factory=dict)
    # 2단 전략 라벨(S3 SL1a): 랭커가 derive_scan_strategy/derive_entry_strategy_v0 로 도출해 stamp →
    # candidate_writer 가 CandidateItem 으로 전파. trade-inert 표시 메타(랭킹 무영향)·optional(default 부재).
    scan_strategy: str | None = None
    scan_strategies: tuple[str, ...] = ()
    entry_strategy: str | None = None
    # 후보 결정론 등급(DK-18 S7(b)): 랭커가 산출해 stamp → candidate_writer 가 CandidateItem 으로
    # 전파(scan_strategy 선례와 동형 경로). **랭킹·사이징·진입 무소비**(측정 없는 가중 금지) —
    # 표시·forward 측정 등재 전용. additive-optional(None = 미산출·구 경로 byte-동일).
    candidate_grade: CandidateGrade | None = None
    # STR-17 플레이북 채점: 랭커가 산출해 stamp → candidate_writer 가 CandidateItem 으로 전파.
    # ``playbook_score`` 0~100(None = 채점 가능한 playbook 부재 = 결측) · ``score_breakdown`` =
    # 축별 근거(``ranking.playbook_score.PlaybookScore.to_dict``). 값은 **primitive** 로만 둔다 —
    # shared/contracts 가 strategies 계층을 import 하지 않게(의존 방향 단방향).
    playbook_score: float | None = None
    score_breakdown: dict | None = None
