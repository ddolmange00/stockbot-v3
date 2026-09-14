"""reject_tracker data models (Phase 1-B P0).

2층 분리(시점이 다르므로):
- RejectRecord  = reject 시점 캡처(gate chain·baseline·context). forward 미래값 없음.
- RejectVerdict = forward window 경과 후 계산(window max·verdict·verdict_source).

단일 reject_reason 금지: gate 통과/차단을 전부 기록하되, 차단 이후 게이트는
NOT_EVALUATED(펀넬 short-circuit)로 정직하게 남긴다 — "downstream에서도 죽었을지"는
모르므로 recoverable 분석은 이 구분 위에서만 가능.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field
from enum import StrEnum


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def resolve_turnover_krw(
    official_krw: float | None, close: float, volume: float
) -> float | None:
    """size-aware 왕복비용의 유동성 denominator(거래대금) 단일 해석 — 모든 verdict 경로(reject scan
    capture / universe baseline / tag)가 **동일 basis**로 산출하도록 통일(원칙 D).

    공식 거래대금(official_krw=KRX 거래대금 컬럼) 우선 → 무효(None/NaN/≤0)면 close*volume proxy →
    그것도 무효면 None(flat fallback, 무날조). reject/universe/tag 비용 basis 불일치 제거(Codex MAJOR).
    """
    if official_krw is not None and _finite(official_krw) and official_krw > 0:
        return float(official_krw)
    cv = close * volume
    return cv if _finite(cv) and cv > 0 else None


class Gate(StrEnum):
    """펀넬에서 reject가 발생할 수 있는 단계(아키텍처 funnel 순서).

    is_hard = 객관적 거래불가(완화 불가) vs soft(랭킹/태그, 완화 가능).
    hard/soft 칼분리 구현 자체는 P1이지만, 측정 좌표계는 P0에서 분류를 들고 있어야
    'hard에서 죽음 vs soft에서 죽음'을 리포트가 분리할 수 있다.
    """

    UNIVERSE_FILTER = "universe_filter"   # 시총/거래대금/가격밴드 — hard
    DATA_QUALITY = "data_quality"         # STALE/CORRUPT — hard
    LIQUIDITY_FILTER = "liquidity_filter"  # 거래대금 하한 — hard
    SPREAD_FILTER = "spread_filter"       # 스프레드 과대 — hard
    SCOUT_SCORE = "scout_score"           # RVOL+레벨 경량점수 미달 — soft
    STOCK_STATUS = "stock_status"         # 거래정지/관리/정리매매 — hard (거래불가 객관사실)
    CLASSIFIER = "classifier"             # 아키타입 배정 실패 — soft
    SPECIALIST = "specialist"             # 전문엔진 veto/risk — soft
    RANK_QUOTA = "rank_quota"             # 아키타입 top-N quota 탈락 — soft

    @property
    def is_hard(self) -> bool:
        return self in _HARD_GATES

    @property
    def order(self) -> int:
        """펀넬 평가 순서(gate_chain_bits 비트 위치)."""
        return _GATE_ORDER[self]


# 펀넬 평가 순서(상류→하류). gate_chain_bits/hard_filter_bits 비트 위치 고정.
_GATE_ORDER: dict[Gate, int] = {
    Gate.UNIVERSE_FILTER: 0,
    Gate.DATA_QUALITY: 1,
    Gate.LIQUIDITY_FILTER: 2,
    Gate.SPREAD_FILTER: 3,
    Gate.SCOUT_SCORE: 4,
    Gate.CLASSIFIER: 5,
    Gate.SPECIALIST: 6,
    Gate.RANK_QUOTA: 7,
    # STOCK_STATUS는 hard지만 비트 위치 8(append) — scout 통과분에만 KIS status 1콜(rate-limit)
    # 하므로 실행은 SCOUT_SCORE 뒤. 기존 0-7 비트 레이아웃을 보존해 과거 reject jsonl 무손상.
    Gate.STOCK_STATUS: 8,
}
_HARD_GATES: frozenset[Gate] = frozenset(
    {
        Gate.UNIVERSE_FILTER, Gate.DATA_QUALITY, Gate.LIQUIDITY_FILTER,
        Gate.SPREAD_FILTER, Gate.STOCK_STATUS,
    }
)
# 평가 순서대로 정렬된 전체 게이트(orchestrator/리포트 공용 canonical 순서).
GATES_IN_ORDER: tuple[Gate, ...] = tuple(
    sorted(Gate, key=lambda g: _GATE_ORDER[g])
)


class GateResult(StrEnum):
    PASS = "pass"
    BLOCK = "block"
    NOT_EVALUATED = "not_evaluated"  # 펀넬이 상류서 막아 도달 못 함(downstream 불명)


@dataclass(frozen=True)
class GateOutcome:
    """한 게이트의 평가 결과."""

    gate: Gate
    result: GateResult
    detail: str = ""  # 차단 사유 디버그(예: "spread_bps=120 > 80"), 비밀 금지

    def __post_init__(self) -> None:
        if not isinstance(self.gate, Gate):
            raise TypeError(f"gate must be Gate, got {type(self.gate)!r}")
        if not isinstance(self.result, GateResult):
            raise TypeError(f"result must be GateResult, got {type(self.result)!r}")

    def to_dict(self) -> dict:
        return {"gate": self.gate.value, "result": self.result.value, "detail": self.detail}

    @classmethod
    def from_dict(cls, d: dict) -> GateOutcome:
        return cls(
            gate=Gate(d["gate"]),
            result=GateResult(d["result"]),
            detail=d.get("detail", ""),
        )


@dataclass(frozen=True)
class UniverseBaseline:
    """reject가 일어난 스캔 사이클의 universe 기저율 스냅샷.

    rejected MISSED율을 해석하려면 분모가 필요하다:
    그날 universe 전체 중 몇 %가 기회였나 / accepted 중 몇 %가 HIT였나.
    """

    universe_size: int            # 평가된 전체 종목 수
    accepted_count: int           # 후보로 채택된 수
    rejected_count: int           # 거른 수
    # forward 경과 후 채워지는 결과(캡처 시점엔 None — 정직)
    universe_hit_count: int | None = None   # universe 전체 중 기회(미래 +5%↑) 수
    accepted_hit_count: int | None = None   # accepted 중 HIT 수

    def __post_init__(self) -> None:
        for name in ("universe_size", "accepted_count", "rejected_count"):
            v = getattr(self, name)
            if not isinstance(v, int) or v < 0:
                raise ValueError(f"{name} must be int >= 0, got {v!r}")

    def to_dict(self) -> dict:
        return {
            "universe_size": self.universe_size,
            "accepted_count": self.accepted_count,
            "rejected_count": self.rejected_count,
            "universe_hit_count": self.universe_hit_count,
            "accepted_hit_count": self.accepted_hit_count,
        }

    @classmethod
    def from_dict(cls, d: dict) -> UniverseBaseline:
        return cls(
            universe_size=d["universe_size"],
            accepted_count=d["accepted_count"],
            rejected_count=d["rejected_count"],
            universe_hit_count=d.get("universe_hit_count"),
            accepted_hit_count=d.get("accepted_hit_count"),
        )


@dataclass(frozen=True)
class RejectRecord:
    """reject 시점 캡처(forward 미래값 없음).

    archetype/tier_attempted는 분류 이전 게이트에서 죽으면 None(날조 금지).
    """

    symbol: str
    market: str
    reject_time: str              # ISO8601, forward window 기준점(look-ahead 차단)
    scan_id: str
    reference_price: float        # reject_time 시점가 = forward 수익률 기준
    blocked_gate: Gate
    gate_outcomes: tuple[GateOutcome, ...]
    soft_score_snapshot: dict[str, float] = field(default_factory=dict)
    reject_context: dict[str, str] = field(default_factory=dict)
    archetype: str | None = None
    tier_attempted: str | None = None
    universe_baseline: UniverseBaseline | None = None
    # scan-time 거래대금(reject 시점 관측 = look-ahead-safe 유동성). size-aware 왕복비용의
    # participation denominator(round_trip_for). None=구스키마 record/무효 → flat fallback(무날조).
    # ⚠️ forward-day turnover 금지(상승일 거래량↑→비용↓ 사후편향, Codex MAJOR): reject 시점값만.
    turnover_krw: float | None = None

    def __post_init__(self) -> None:
        if not self.symbol:
            raise ValueError("symbol required")
        if not _finite(self.reference_price) or self.reference_price <= 0:
            raise ValueError(f"reference_price must be finite > 0, got {self.reference_price!r}")
        if self.turnover_krw is not None and (
            not _finite(self.turnover_krw) or self.turnover_krw <= 0
        ):
            raise ValueError(
                f"turnover_krw must be None or finite > 0, got {self.turnover_krw!r}"
            )
        if not isinstance(self.blocked_gate, Gate):
            raise TypeError(f"blocked_gate must be Gate, got {type(self.blocked_gate)!r}")
        gates_seen = {o.gate for o in self.gate_outcomes}
        if self.blocked_gate not in gates_seen:
            raise ValueError("blocked_gate must appear in gate_outcomes")
        blocked = [o for o in self.gate_outcomes if o.result is GateResult.BLOCK]
        if len(blocked) != 1 or blocked[0].gate is not self.blocked_gate:
            raise ValueError("exactly one BLOCK outcome, matching blocked_gate")

    @property
    def passed_gates(self) -> tuple[Gate, ...]:
        return tuple(o.gate for o in self.gate_outcomes if o.result is GateResult.PASS)

    def gate_chain_bits(self) -> int:
        """평가된(PASS 또는 BLOCK) 게이트 비트마스크."""
        bits = 0
        for o in self.gate_outcomes:
            if o.result in (GateResult.PASS, GateResult.BLOCK):
                bits |= 1 << o.gate.order
        return bits

    def hard_filter_bits(self) -> int:
        """BLOCK된 hard 게이트 비트마스크(차단된 거래불가 사유)."""
        bits = 0
        for o in self.gate_outcomes:
            if o.result is GateResult.BLOCK and o.gate.is_hard:
                bits |= 1 << o.gate.order
        return bits

    def downstream_evaluated(self) -> bool:
        """차단 게이트 이후 게이트가 실제 평가됐는지.

        False면 'downstream에서도 죽었을지' 불명 → recoverable은 상한일 뿐.
        """
        blocked_order = self.blocked_gate.order
        for o in self.gate_outcomes:
            if o.gate.order > blocked_order and o.result is not GateResult.NOT_EVALUATED:
                return True
        return False

    def to_dict(self) -> dict:
        """jsonl 영속용 직렬화(순수 str/int/float/None/list/dict).

        복원=from_dict. 소비자=Track2 forward verdict 로더(loader.load_reject_records,
        오염 cohort fail-closed 가드)→verdict_runner.
        """
        return {
            "symbol": self.symbol,
            "market": self.market,
            "reject_time": self.reject_time,
            "scan_id": self.scan_id,
            "reference_price": self.reference_price,
            "blocked_gate": self.blocked_gate.value,
            "gate_outcomes": [o.to_dict() for o in self.gate_outcomes],
            "soft_score_snapshot": dict(self.soft_score_snapshot),
            "reject_context": dict(self.reject_context),
            "archetype": self.archetype,
            "tier_attempted": self.tier_attempted,
            "universe_baseline": (
                None if self.universe_baseline is None else self.universe_baseline.to_dict()
            ),
            "turnover_krw": self.turnover_krw,
        }

    @classmethod
    def from_dict(cls, d: dict) -> RejectRecord:
        """jsonl dict → RejectRecord. __post_init__ 불변식 재검증(round-trip 보장).

        깨진/구스키마 dict는 KeyError/ValueError/TypeError를 던진다 — 로더가 잡아
        per-record skip(전체 분석 중단 금지). 오염 cohort 제외는 로더 책임(여기선 순수 복원).
        """
        ub = d.get("universe_baseline")
        return cls(
            symbol=d["symbol"],
            market=d["market"],
            reject_time=d["reject_time"],
            scan_id=d["scan_id"],
            reference_price=d["reference_price"],
            blocked_gate=Gate(d["blocked_gate"]),
            gate_outcomes=tuple(GateOutcome.from_dict(o) for o in d["gate_outcomes"]),
            soft_score_snapshot=dict(d.get("soft_score_snapshot", {})),
            reject_context=dict(d.get("reject_context", {})),
            archetype=d.get("archetype"),
            tier_attempted=d.get("tier_attempted"),
            universe_baseline=UniverseBaseline.from_dict(ub) if ub is not None else None,
            turnover_krw=d.get("turnover_krw"),  # 구record엔 부재 → None → flat fallback(하위호환)
        )


class VerdictSource(StrEnum):
    MINUTE = "minute"      # reject_time 이후 분봉으로 시간버킷 계산
    EOD = "eod"            # 일봉 OHLC 보조 verdict
    DEGRADED = "degraded"  # 분봉 부재 → 시간버킷 비활성, EOD만 또는 UNKNOWN


class Verdict(StrEnum):
    MISSED_OPPORTUNITY = "missed_opportunity"  # 거른 뒤 충분히 상승(놓침)
    GOOD_REJECT = "good_reject"                # 안 오르고 하락(정당)
    NEUTRAL = "neutral"
    UNKNOWN = "unknown"                        # forward 데이터 부재/불충분


@dataclass(frozen=True)
class ForwardWindow:
    """reject_time 이후 한 윈도우의 최대 변동(점-수익률 아님, whipsaw 정직)."""

    minutes: int
    max_upside_pct: float    # reference_price 대비 윈도우 내 최고 상승률(%)
    max_drawdown_pct: float  # reference_price 대비 윈도우 내 최저 저가 상대값(%); 안 떨어지면 양수 가능(클램프 금지)
    bar_count: int           # 윈도우에 실제 들어온 reject_time 이후 봉 수

    def __post_init__(self) -> None:
        if self.minutes <= 0:
            raise ValueError("minutes must be > 0")
        for name in ("max_upside_pct", "max_drawdown_pct"):
            if not _finite(getattr(self, name)):
                raise ValueError(f"{name} must be finite")
        if self.bar_count < 0:
            raise ValueError("bar_count must be >= 0")


@dataclass(frozen=True)
class RejectVerdict:
    """forward window 경과 후 계산된 판정."""

    symbol: str
    reject_time: str
    verdict: Verdict
    verdict_source: VerdictSource
    windows: tuple[ForwardWindow, ...] = ()
    eod_max_upside_pct: float | None = None
    eod_max_drawdown_pct: float | None = None
    # 이 종목의 size-aware 왕복비용(%). judge()가 turnover→round_trip_for로 1회 산출해 각인 →
    # _classify(MISSED 판정)와 did_hit(baseline hit)이 동일 값을 사용(단일 소스, 원칙 D).
    # None = turnover 미상 → is_missed가 flat round_trip_cost_pct로 fallback(무날조).
    cost_pct: float | None = None

    def __post_init__(self) -> None:
        if not isinstance(self.verdict, Verdict):
            raise TypeError("verdict must be Verdict")
        if not isinstance(self.verdict_source, VerdictSource):
            raise TypeError("verdict_source must be VerdictSource")


@dataclass(frozen=True)
class VerdictParams:
    """verdict 임계값(매직넘버 금지 — 호출자가 config로 주입).

    기본값은 V2 기준(논의 확정). 운영 중 조정 가능하도록 분리.
    """

    missed_upside_pct: float = 5.0     # NET upside ≥ 이면 MISSED (round_trip_cost 차감 후)
    good_upside_pct: float = 2.0       # max_upside ≤ 이고
    good_drawdown_pct: float = -3.0    # max_drawdown ≤ 이면 GOOD
    window_minutes: tuple[int, ...] = (5, 15, 30, 60)
    # 왕복 거래비용(% of notional). gross upside에서 차감해 net 기준으로 MISSED 판정 = 정직화.
    # 기본 0.0 = 순수 로직(단위테스트 무변경); 생산 runner가 stockbot.shared.quant.cost_model에서 실비용 주입.
    round_trip_cost_pct: float = 0.0   # FLAT fallback(종목 liquidity 미상 시 사용)
    # ── A2: size-aware(유동성 인지) 측정비용 — 얇은 소형주 slippage를 ~0으로 보던 낙관 제거 ──
    # 측정엔 실주문이 없으니 "대표 포지션 규모"를 가정한다. 종목별 turnover(거래대금=volume*price)가
    # 주어지면 participation = assumed_notional / turnover 에 Bouchaud 제곱근 충격이 적용돼 size-aware
    # slippage가 커진다(소형주↑). sigma/spread는 측정 가정(per-symbol 정교화는 후속). 전부 config 주입
    # (매직넘버 금지·측정 가정 투명).
    assumed_notional_krw: float = 20_000_000.0   # sizer 기본 max_position_pct(20%) x 기준 equity(모의 1억)
    measurement_sigma_daily_bps: float = 200.0   # 대표 KR 일간 변동성(≈2%/day) — 측정 가정
    measurement_spread_bps: float = 10.0         # 유동(≥최상위 tier) 대표 호가 스프레드 — 측정 가정(base)
    # ── A6a: turnover-tiered 대표 스프레드 — 단일 고정 스프레드는 얇은 소형주 비용을 과소측정한다
    # (LIMIT leg에선 half-spread가 size 신호의 유일 축이라 특히 위험·원칙 G 거짓안전). 각 tier =
    # (turnover_upper_krw, spread_bps): turnover < upper 이면 그 spread, 전부 초과(유동)면 base
    # measurement_spread_bps. ⚠️ 보수 가정값(KR L1 실측 전 — KIS L1 probe는 별도 attended 슬라이스).
    # config 주입(매직넘버 금지·원칙 D). thresholds 오름차순 강제(__post_init__).
    spread_tiers_bps: tuple[tuple[float, float], ...] = (
        (5_000_000_000.0, 40.0),     # < 50억 거래대금 (매우 얇음)
        (10_000_000_000.0, 30.0),    # < 100억
        (50_000_000_000.0, 20.0),    # < 500억
    )                                #  ≥ 500억 → measurement_spread_bps (유동 base)
    # turnover 미상(예: 비-KRX intraday/test bar) fallback의 보수 floor: 미상을 '거래 하한 + 최대 tier
    # 스프레드' 얇은 종목으로 간주해 flat round_trip_cost_pct보다 낮게(낙관적으로) 측정하지 않는다
    # (기존 Codex /codex-quant MAJOR: flat이 size-aware 최저보다 낮을 수 있어 비보수적 — A6a로 해소).
    fallback_thin_turnover_krw: float = 5_000_000_000.0   # 거래 universe 하한(50억)

    def __post_init__(self) -> None:
        if not (self.missed_upside_pct > self.good_upside_pct >= 0):
            raise ValueError("missed_upside_pct > good_upside_pct >= 0 required")
        if self.good_drawdown_pct > 0:
            raise ValueError("good_drawdown_pct must be <= 0")
        if not self.window_minutes or any(m <= 0 for m in self.window_minutes):
            raise ValueError("window_minutes must be non-empty positives")
        if not (_finite(self.round_trip_cost_pct) and self.round_trip_cost_pct >= 0):
            raise ValueError("round_trip_cost_pct must be finite >= 0")
        if not (_finite(self.assumed_notional_krw) and self.assumed_notional_krw > 0):
            raise ValueError("assumed_notional_krw must be finite > 0")
        if not (_finite(self.measurement_sigma_daily_bps) and self.measurement_sigma_daily_bps >= 0):
            raise ValueError("measurement_sigma_daily_bps must be finite >= 0")
        if not (_finite(self.measurement_spread_bps) and self.measurement_spread_bps >= 0):
            raise ValueError("measurement_spread_bps must be finite >= 0")
        if not (_finite(self.fallback_thin_turnover_krw) and self.fallback_thin_turnover_krw > 0):
            raise ValueError("fallback_thin_turnover_krw must be finite > 0")
        if not self.spread_tiers_bps:
            # 빈 tier = A6a 얇은-종목 비용 보호가 조용히 꺼짐(모든 turnover가 base 스프레드) —
            # 비활성화는 명시적 결정이어야 한다(deep-review NIT, fail-loud).
            raise ValueError("spread_tiers_bps must be non-empty (A6a thin-name protection)")
        prev_upper = 0.0
        for tier in self.spread_tiers_bps:
            if len(tier) != 2:
                raise ValueError("each spread tier must be (turnover_upper_krw, spread_bps)")
            upper, bps = tier
            if not (_finite(upper) and upper > prev_upper):
                raise ValueError("spread_tiers_bps thresholds must be finite, positive, strictly ascending")
            if not (_finite(bps) and bps >= 0):
                raise ValueError("spread_tiers_bps spread_bps must be finite >= 0")
            prev_upper = upper

    def _spread_bps_for(self, turnover_krw: float) -> float:
        """turnover-tiered 대표 스프레드(bps). 얇을수록 넓다(소형주 비용 과소측정 방지). 전 tier 초과
        (유동)면 ``measurement_spread_bps``(base). A6a — tiers는 오름차순(__post_init__ 강제)이라 첫
        매칭 tier가 가장 좁은 적용 band."""
        for upper, bps in self.spread_tiers_bps:
            if turnover_krw < upper:
                return bps
        return self.measurement_spread_bps

    def _size_aware_pct(self, turnover_krw: float, spread_bps: float) -> float:
        # lazy import: models.py module-top을 stdlib-only로 유지(stockbot.shared.quant는 base 레이어, 순환 없음)
        from stockbot.learning.backtest import size_aware_round_trip_pct
        from stockbot.markets.kr.cost_model import DEFAULT_KR_COST
        return size_aware_round_trip_pct(
            DEFAULT_KR_COST,
            notional=self.assumed_notional_krw,
            adv=turnover_krw,
            sigma_daily_bps=self.measurement_sigma_daily_bps,
            spread_bps=spread_bps,
        )

    def round_trip_for(self, turnover_krw: float | None) -> float:
        """종목별 왕복비용(%). turnover(거래대금)가 유한 양수면 size-aware(유동성 인지)·turnover-tiered
        스프레드(A6a) 비용을, 미상(None/≤0)이면 보수 fallback floor를 반환(무날조).

        size-aware: 대표 포지션(assumed_notional)이 그 종목 turnover에서 차지하는 participation에
        Bouchaud 제곱근 충격 + tiered 호가 스프레드를 적용 → 얇은 소형주일수록 비용↑(낙관 제거).
        turnover↑(유동)일수록 비용↓(monotone — sqrt 항·스프레드 tier 둘 다 단조 감소). 단일 소스
        (원칙 D): 호출자가 ``is_missed(cost_pct=round_trip_for(turnover))``로 주입.

        ⚠️ fallback(turnover 미상, 예: 비-KRX intraday/test bar): 미상을 '거래 하한
        (``fallback_thin_turnover_krw``) + 최대 tier 스프레드' 얇은 종목으로 간주한 size-aware 비용과
        flat ``round_trip_cost_pct`` 중 **큰 값**을 반환 — flat이 size-aware 최저보다 낮을 수 있는
        비보수성(기존 Codex /codex-quant MAJOR)을 A6a로 해소(미상을 낙관적으로 측정하지 않는다).
        """
        if turnover_krw is None or not (_finite(turnover_krw) and turnover_krw > 0):
            widest_spread = self.measurement_spread_bps
            for _, bps in self.spread_tiers_bps:
                widest_spread = max(widest_spread, bps)
            thin_floor = self._size_aware_pct(self.fallback_thin_turnover_krw, widest_spread)
            return max(self.round_trip_cost_pct, thin_floor)
        return self._size_aware_pct(turnover_krw, self._spread_bps_for(turnover_krw))

    def is_missed(self, gross_upside_pct: float, *, cost_pct: float | None = None) -> bool:
        """gross upside(%)가 왕복비용 차감 후에도 MISSED 임계 이상인가 = net-of-cost 정직 판정.

        ``cost_pct`` 미지정 = flat ``round_trip_cost_pct``(기존 동작·하위호환). 호출자가
        ``round_trip_for(turnover)``로 산출한 종목별 size-aware 비용을 ``cost_pct``로 주입한다.
        단일 소스(원칙 D): verdict._classify / baseline.did_hit / tag_verdict 전부 이걸 호출.
        """
        if cost_pct is not None and not (_finite(cost_pct) and cost_pct >= 0):
            raise ValueError(f"cost_pct must be finite >= 0, got {cost_pct!r}")
        cost = self.round_trip_cost_pct if cost_pct is None else cost_pct
        return (gross_upside_pct - cost) >= self.missed_upside_pct
