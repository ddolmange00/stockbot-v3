"""DK-18 S9(d) — 후보 등급 A/B/C · 역행 리더 태그의 **forward 정산기**.

S7(b)(커밋 53e4c05b)는 후보 파일에 등급(``candidate_grade``)과 역행 강도 태그
(``COUNTER_TREND_LEADER``/``LAGGARD``)를 실으면서 **판정 계약을 데이터와 함께 동결**했다
(:class:`trade.shared.contracts.candidate_schema.GradeMeasurementContract` — metric
``rank_ic_spearman`` · horizon ``21`` 거래일 · basis ``NEXT_OPEN_TO_CLOSE`` · 관측단위 ``MONTH``
· 최소 관측 ``12`` · ``|t| >= 2``). 정산기가 없으면 그 등급은 영원히 ``UNMEASURED_PRIOR`` 이고
가중은 영원히 0 이다 — 이 모듈이 그 계약을 **그대로** 이행한다.

## 계약을 파일에서 읽는다 (사후 지표 갈아타기 원천 차단)

지평·기준가·지표를 이 모듈이 정하지 않는다. **후보 파일에 동결된 계약을 읽어** 그것으로 잰다
(한 파일 안에서 계약이 갈리면 판정하지 않고 사유를 남긴다). 참고용 지평
(:data:`REFERENCE_HORIZONS`)은 primary 와 함께 내되 ``is_primary=False`` 로 구분한다 — 결과를
보고 유리한 지평을 primary 로 승격하는 일이 구조적으로 불가능해야 한다.

## look-ahead 잠금 — 진입가는 "결정 시각 이후에 처음 열리는 세션의 시가"다

후보 파일은 ``created_at_utc`` 로 **결정 시각**을 정확히 들고 있다. 그래서 SC-2 스크린 forward
(``core_screen_forward``)가 "등재일 다음 거래일 시가"로 근사할 수밖에 없었던 자리를 여기서는
정확히 잠근다: :func:`first_open_after` 가 **결정 시각보다 개장(09:00 KST)이 늦은 첫 거래일**을
고른다. 09:13 KST 에 쓰인 프리마켓 파일은 그날 시가를 이미 지나쳤으므로 다음 거래일 시가가
진입가다(그날 시가로 재면 낼 수 없었던 주문을 낸 셈이 된다). 캐시에 아직 없는 날짜는
``PENDING`` 이다 — 미도래 지평·미완료봉을 부분 표본으로 결론내지 않는다.

``CLOSE_TO_CLOSE`` 도 함께 내지만 이것은 **신호 자체의 힘**을 보는 참고 기준이다(스캔이 그 종가를
보고 만들어진 경우 실행 불가능한 가격 — ``core_screen_forward`` 와 같은 규약·같은 경고).

## 역행 리더 대조군 = "같은 스캔의 태그 없는 후보"다 (시장 지수가 아니다)

``COUNTER_TREND_LEADER`` 의 상대수익은 **같은 파일의 태그 없는 후보 평균** 대비다
(``control = SAME_SCAN_NON_TAGGED_PEERS``). 지수 시계열 소스가 이 저장소에 없으므로 "시장 대비"
라고 이름 붙이지 않는다(없는 정밀도를 만들지 않는다 — 원칙 D). 이 규약은
``reject_tracker.tag_edge_report`` 의 within-accepted 대조와 같은 계열이며, 대조군이 "스캔을
통과한 또래"이지 "안 뽑힌 유니버스"가 아니라는 한계도 그대로 물려받는다.

## 재계산 파생물

리포트는 후보 파일 + 일봉 캐시에서 **전량 재생**된다(원장이 아니다) — 매 실행에서 통째로 다시
쓰는 것이 안전하고 부분 상태가 없다. 판정의 고정성은 파일에 동결된 계약이 보증한다.
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import datetime, time
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from trade.learn.measurement.core_screen_forward import (
    ALL_BASES,
    STATUS_MEASURED,
    STATUS_PENDING,
    PriceLookup,
    TradingCalendarSource,
    measure_symbol_forward,
    spearman_rank_ic,
)
from trade.shared.contracts.candidate_schema import (
    CONTROL_SAME_SCAN_PEERS,
    GRADES,
    CandidateFile,
    GradeMeasurementContract,
    parse_candidate_file,
)
from trade.shared.market_session import KR_CONTINUOUS_OPEN
from trade.shared.paths import candidate_grade_forward_path, candidates_dir
from trade.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    JsonStateRead,
    read_json_or_none,
    read_json_state,
    write_json,
)
from trade.strategy.signals.enrich.momentum import (
    TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
)

CANDIDATE_GRADE_FORWARD_SCHEMA = "candidate_grade_forward.v1"

_KST = ZoneInfo("Asia/Seoul")

# 등급 → 순위 점수(높을수록 좋은 prior). rank-IC 는 **순위** 상관이라 값의 간격은 무의미하고
# 순서만 쓰인다 — 그래도 리포트에 실어 둬야 "어느 부호가 등급 순방향인지"가 사후에 흔들리지 않는다.
GRADE_SCORES: dict[str, float] = {"A": 3.0, "B": 2.0, "C": 1.0}

# 역행 강도 축(S7(b)) — 리더/래거드를 같은 방식으로 재고 방향은 부호로 읽는다.
COUNTER_TREND_TAGS: tuple[str, ...] = (TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD)
# 대조군 정의(라벨 = 실제 계산과 일치). 지수 대비가 아니다. SSOT = 계약과 같은 자리인
# ``candidate_schema.CONTROL_SAME_SCAN_PEERS``(S11-f 승격 — 미장 생산자가 계층 경계로 learn 을
# import 하지 못해 리터럴 사본이 생기던 것을 원천 제거). 여기서는 re-export 만 한다(``__all__``).

# 참고 지평(secondary). primary 는 **파일에 동결된 계약**이 정한다 — 여기 값은 primary 가 될 수 없다.
REFERENCE_HORIZONS: tuple[int, ...] = (5, 63)

# 파일 단위 미판정 사유(조용한 소멸 금지).
SKIP_UNREADABLE = "unreadable"
BLANK_NO_GRADED_CANDIDATE = "등급이 실린 후보가 없다(S7(b) 이전 파일)"
BLANK_CONTRACT_CONFLICT = "등급 판정 계약이 한 파일 안에서 갈린다 — 판정하지 않는다"

# 종목 단위 탈락 사유는 ``core_screen_forward`` 의 어휘를 그대로 쓴다(같은 말 = 같은 뜻).
DROP_DUPLICATE_SYMBOL = "duplicate_symbol"

# 지평 미측정 사유.
PENDING_HORIZON_NOT_ARRIVED = "horizon_not_arrived"
PENDING_ENTRY_OPEN_AFTER_EXIT = "entry_open_not_before_exit"

# 축적 판정 상태.
VERDICT_INSUFFICIENT_SAMPLE = "INSUFFICIENT_SAMPLE"
VERDICT_MEASURED = "MEASURED"
CONCLUSION_NONE = "NO_CONCLUSION_YET"
CONCLUSION_NOT_SIGNIFICANT = "NOT_SIGNIFICANT"
CONCLUSION_POSITIVE = "SIGNIFICANT_POSITIVE"
CONCLUSION_NEGATIVE = "SIGNIFICANT_NEGATIVE"


class CandidateGradeForwardError(ValueError):
    """등급 forward 계약 위반. 조용한 강등 대신 fail-loud."""


def _round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


def _compact(trading_date: str) -> str:
    """``YYYY-MM-DD`` → 일봉 캐시 날짜 키 ``YYYYMMDD``."""
    return trading_date.replace("-", "")


def first_open_after(
    decision_at_utc: str,
    calendar: Sequence[str],
    *,
    session_open: time = KR_CONTINUOUS_OPEN,
    tz: ZoneInfo = _KST,
) -> str:
    """결정 시각 **이후에 개장하는** 첫 거래일(YYYYMMDD). 없으면 ``""``.

    look-ahead 잠금의 심장이다: 진입가로 쓰는 시가는 결정 시각에 **아직 찍히지 않은** 값이어야
    한다. 개장 동시호가는 09:00 에 체결되므로 판정은 ``개장시각 > 결정시각`` 하나로 족하다
    (08:50 결정 → 그날 시가 진입 가능 · 09:13 결정 → 다음 거래일 시가).
    """
    moment = datetime.fromisoformat(decision_at_utc)
    if moment.tzinfo is None:
        raise CandidateGradeForwardError(
            f"created_at_utc must be tz-aware, got naive {decision_at_utc!r}"
        )
    local = moment.astimezone(tz)
    for date in calendar:
        opened = datetime.combine(
            datetime.strptime(date, "%Y%m%d").date(), session_open, tzinfo=tz
        )
        if opened > local:
            return date
    return ""


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 집계 단위
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class GradeCohort:
    """한 (등급 × 기준가격)의 집계. ``n`` = **실제로 잰** 종목 수(등급 부여 수가 아니다)."""

    grade: str
    basis: str
    n: int
    listed: int
    mean_return: float | None
    median_return: float | None
    hit_rate: float | None
    dropped: Mapping[str, int]

    def __post_init__(self) -> None:
        if self.grade not in GRADES:
            raise CandidateGradeForwardError(f"unknown grade {self.grade!r}")
        if self.basis not in ALL_BASES:
            raise CandidateGradeForwardError(f"unknown basis {self.basis!r}")
        if self.n < 0 or self.listed < 0 or self.n > self.listed:
            raise CandidateGradeForwardError("require 0 <= n <= listed")

    def to_dict(self) -> dict[str, Any]:
        return {
            "grade": self.grade,
            "basis": self.basis,
            "n": self.n,
            "listed": self.listed,
            "mean_return": _round_or_none(self.mean_return, 6),
            "median_return": _round_or_none(self.median_return, 6),
            "hit_rate": _round_or_none(self.hit_rate, 4),
            "dropped": dict(sorted(self.dropped.items())),
        }


@dataclass(frozen=True)
class TagContrast:
    """역행 강도 태그 vs **같은 스캔의 태그 없는 후보**. 지수 대비가 아니다(라벨=계산)."""

    tag: str
    basis: str
    control: str
    tagged_n: int
    tagged_listed: int
    tagged_mean: float | None
    tagged_median: float | None
    peer_n: int
    peer_mean: float | None
    peer_median: float | None
    relative_mean: float | None
    relative_median: float | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "tag": self.tag,
            "basis": self.basis,
            "control": self.control,
            "tagged_n": self.tagged_n,
            "tagged_listed": self.tagged_listed,
            "tagged_mean": _round_or_none(self.tagged_mean, 6),
            "tagged_median": _round_or_none(self.tagged_median, 6),
            "peer_n": self.peer_n,
            "peer_mean": _round_or_none(self.peer_mean, 6),
            "peer_median": _round_or_none(self.peer_median, 6),
            "relative_mean": _round_or_none(self.relative_mean, 6),
            "relative_median": _round_or_none(self.relative_median, 6),
        }


@dataclass(frozen=True)
class GradeHorizon:
    """한 지평의 판정. ``PENDING`` 이면 집계는 비고 사유만 남는다."""

    horizon_days: int
    is_primary: bool
    status: str
    exit_date: str = ""
    pending_reason: str = ""
    rank_ic: Mapping[str, float | None] | None = None
    cohorts: tuple[GradeCohort, ...] = ()
    tag_contrasts: tuple[TagContrast, ...] = ()

    def __post_init__(self) -> None:
        if self.horizon_days < 1:
            raise CandidateGradeForwardError("horizon_days must be >= 1")
        if self.status not in (STATUS_MEASURED, STATUS_PENDING):
            raise CandidateGradeForwardError(f"unknown status {self.status!r}")
        if self.status == STATUS_PENDING and not self.pending_reason:
            raise CandidateGradeForwardError("PENDING must carry a reason")
        if self.status == STATUS_MEASURED and not self.exit_date:
            raise CandidateGradeForwardError("MEASURED must carry an exit_date")

    def ic(self, basis: str) -> float | None:
        return (self.rank_ic or {}).get(basis)

    def to_dict(self) -> dict[str, Any]:
        return {
            "horizon_days": self.horizon_days,
            "is_primary": self.is_primary,
            "status": self.status,
            "exit_date": self.exit_date,
            "pending_reason": self.pending_reason,
            "rank_ic": {
                basis: _round_or_none(value, 6)
                for basis, value in sorted((self.rank_ic or {}).items())
            },
            "cohorts": [c.to_dict() for c in self.cohorts],
            "tag_contrasts": [t.to_dict() for t in self.tag_contrasts],
        }


@dataclass(frozen=True)
class ScanEvaluation:
    """한 스캔 파일(= 한 관측)의 전 지평 판정 + 그 스캔의 등급 구성."""

    market: str
    scan_mode: str
    trading_date: str
    decision_at_utc: str
    source_file: str
    contract: GradeMeasurementContract
    entry_date: str = ""
    entry_open_date: str = ""
    candidate_count: int = 0
    graded_count: int = 0
    grade_counts: Mapping[str, int] | None = None
    tag_counts: Mapping[str, int] | None = None
    horizons: tuple[GradeHorizon, ...] = ()
    blank_reason: str = ""

    def to_dict(self) -> dict[str, Any]:
        return {
            "market": self.market,
            "scan_mode": self.scan_mode,
            "trading_date": self.trading_date,
            "decision_at_utc": self.decision_at_utc,
            "source_file": self.source_file,
            "contract": self.contract.to_dict(),
            "entry_date": self.entry_date,
            "entry_open_date": self.entry_open_date,
            "candidate_count": self.candidate_count,
            "graded_count": self.graded_count,
            "grade_counts": dict(sorted((self.grade_counts or {}).items())),
            "tag_counts": dict(sorted((self.tag_counts or {}).items())),
            "blank_reason": self.blank_reason,
            "horizons": [h.to_dict() for h in self.horizons],
        }


@dataclass(frozen=True)
class GradeVerdict:
    """축적 판정 — **계약이 정한 표본에 닿기 전에는 어떤 방향도 결론이 아니다**.

    관측 단위는 월(``observation_unit``)이다: 겹치는 21거래일 창은 서로 독립이 아니므로 한 달에
    스캔을 수십 번 돌려도 관측 1개로 센다(같은 달의 IC 는 평균해 하나로 만든다).
    """

    status: str
    conclusion: str
    reason: str
    metric: str
    basis: str
    horizon_days: int
    required_observations: int
    min_abs_t: float
    observed_months: tuple[str, ...]
    monthly_rank_ic: tuple[tuple[str, float], ...]
    mean_rank_ic: float | None
    t_stat: float | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "status": self.status,
            "conclusion": self.conclusion,
            "reason": self.reason,
            "metric": self.metric,
            "basis": self.basis,
            "horizon_days": self.horizon_days,
            "required_observations": self.required_observations,
            "min_abs_t": self.min_abs_t,
            "observed_observations": len(self.observed_months),
            "observed_months": list(self.observed_months),
            "monthly_rank_ic": [[month, round(value, 6)] for month, value in self.monthly_rank_ic],
            "mean_rank_ic": _round_or_none(self.mean_rank_ic, 6),
            "t_stat": _round_or_none(self.t_stat, 4),
        }


@dataclass(frozen=True)
class GradeForwardReport:
    """전 스캔 파일 판정 묶음 + 축적 판정. 후보 파일 + 일봉 캐시에서 전량 재생되는 파생물."""

    market: str
    generated_at_utc: str
    price_source: str
    price_basis_counts: Mapping[str, int]
    calendar_last_date: str
    contract: GradeMeasurementContract
    verdict: GradeVerdict
    evaluations: tuple[ScanEvaluation, ...] = ()
    skipped: tuple[tuple[str, str], ...] = ()

    def to_dict(self) -> dict[str, Any]:
        measured = sum(
            1 for e in self.evaluations for h in e.horizons if h.status == STATUS_MEASURED
        )
        return {
            "schema": CANDIDATE_GRADE_FORWARD_SCHEMA,
            "market": self.market,
            "generated_at_utc": self.generated_at_utc,
            "price_source": self.price_source,
            "price_basis_counts": dict(sorted(self.price_basis_counts.items())),
            "calendar_last_date": self.calendar_last_date,
            "contract": self.contract.to_dict(),
            "grade_scores": dict(GRADE_SCORES),
            "counter_trend_tags": list(COUNTER_TREND_TAGS),
            "control": CONTROL_SAME_SCAN_PEERS,
            "scan_count": len(self.evaluations),
            "measured_horizon_count": measured,
            "verdict": self.verdict.to_dict(),
            "skipped": [{"file": name, "reason": reason} for name, reason in self.skipped],
            "evaluations": [e.to_dict() for e in self.evaluations],
        }


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 판정
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class GradedCandidate:
    """정산 대상 1행 — 후보 파일에서 필요한 사실만(등급·태그·순위)."""

    symbol: str
    rank: int
    grade: str
    tags: frozenset[str]


def graded_rows(document: CandidateFile) -> tuple[tuple[GradedCandidate, ...], dict[str, int]]:
    """등급이 실린 후보만 (행, 탈락 사유 수). 같은 심볼 중복은 상위 rank 만 남기고 센다."""
    rows: list[GradedCandidate] = []
    dropped: dict[str, int] = {}
    seen: set[str] = set()
    for item in sorted(document.candidates, key=lambda c: c.rank):
        grade = getattr(item.candidate_grade, "grade", None)
        if grade is None:
            continue
        if item.symbol in seen:
            dropped[DROP_DUPLICATE_SYMBOL] = dropped.get(DROP_DUPLICATE_SYMBOL, 0) + 1
            continue
        seen.add(item.symbol)
        rows.append(
            GradedCandidate(
                symbol=item.symbol,
                rank=item.rank,
                grade=grade,
                tags=frozenset(item.engine_votes),
            )
        )
    return tuple(rows), dropped


def file_contract(document: CandidateFile) -> GradeMeasurementContract | None:
    """파일에 동결된 판정 계약. 등급 행이 없거나(0개) 계약이 갈리면(2개 이상) None.

    두 경우를 호출부가 구분해야 한다 — 등급 행 수를 먼저 보고 사유를 정한다(등급 없는 구파일을
    "계약 충돌"이라 말하면 사유 자체가 거짓이 된다).
    """
    contracts = {
        item.candidate_grade.measurement_contract
        for item in document.candidates
        if item.candidate_grade is not None
    }
    if len(contracts) != 1:
        return None
    return contracts.pop()


def _stats(values: Sequence[float]) -> tuple[float | None, float | None, float | None]:
    """(평균, 중앙값, 상승비율). 유한값이 없으면 전부 None — 0 으로 위장하지 않는다."""
    finite = [v for v in values if math.isfinite(v)]
    if not finite:
        return None, None, None
    return (
        sum(finite) / len(finite),
        float(statistics.median(finite)),
        sum(1 for v in finite if v > 0) / len(finite),
    )


def _measure_rows(
    rows: Sequence[GradedCandidate],
    *,
    entry_date: str,
    next_date: str,
    exit_date: str,
    price_lookup: PriceLookup,
) -> tuple[dict[str, dict[str, float]], dict[str, dict[str, int]]]:
    """(basis → {symbol: 수익}, basis → {사유: 수}). 측정 자체는 SC-2 프리미티브 재사용."""
    returns: dict[str, dict[str, float]] = {basis: {} for basis in ALL_BASES}
    dropped: dict[str, dict[str, int]] = {basis: {} for basis in ALL_BASES}
    for row in rows:
        measure = measure_symbol_forward(
            row.symbol,
            entry_date=entry_date,
            next_date=next_date,
            exit_date=exit_date,
            price_lookup=price_lookup,
        )
        for basis in ALL_BASES:
            if basis in measure.returns:
                returns[basis][row.symbol] = measure.returns[basis]
        for reason in measure.reasons:
            scoped_basis, _, scoped_reason = reason.partition(":")
            if scoped_basis in ALL_BASES and scoped_reason:
                counts = dropped[scoped_basis]
                counts[scoped_reason] = counts.get(scoped_reason, 0) + 1
            else:
                for basis in ALL_BASES:
                    dropped[basis][reason] = dropped[basis].get(reason, 0) + 1
    return returns, dropped


def _cohorts(
    rows: Sequence[GradedCandidate],
    returns: Mapping[str, Mapping[str, float]],
    dropped: Mapping[str, Mapping[str, int]],
) -> tuple[GradeCohort, ...]:
    """등급별 집계. 등급이 3개뿐이라 SC-2 의 5분위 자리를 **등급 3분할**이 그대로 대신한다
    (없는 분위를 만들지 않는다) — 단조성은 A>B>C 평균·중앙값으로 읽는다."""
    out: list[GradeCohort] = []
    for grade in sorted(GRADES):
        members = [row for row in rows if row.grade == grade]
        if not members:
            continue
        for basis in ALL_BASES:
            measured = [returns[basis][r.symbol] for r in members if r.symbol in returns[basis]]
            mean, median, hit = _stats(measured)
            out.append(
                GradeCohort(
                    grade=grade,
                    basis=basis,
                    n=len(measured),
                    listed=len(members),
                    mean_return=mean,
                    median_return=median,
                    hit_rate=hit,
                    # 사유 카운트는 **파일 단위 집계**다(등급별로 다시 쪼개면 같은 탈락을 두 번
                    # 세게 된다). 등급 셀에는 그 셀에서 실제로 빠진 수가 있을 때만 싣는다.
                    dropped=(
                        dict(dropped[basis]) if len(measured) < len(members) else {}
                    ),
                )
            )
    return tuple(out)


def _tag_contrasts(
    rows: Sequence[GradedCandidate],
    returns: Mapping[str, Mapping[str, float]],
) -> tuple[TagContrast, ...]:
    out: list[TagContrast] = []
    for tag in COUNTER_TREND_TAGS:
        tagged = [row for row in rows if tag in row.tags]
        if not tagged:
            continue
        peers = [row for row in rows if tag not in row.tags]
        for basis in ALL_BASES:
            measured = returns[basis]
            tagged_values = [measured[r.symbol] for r in tagged if r.symbol in measured]
            peer_values = [measured[r.symbol] for r in peers if r.symbol in measured]
            tagged_mean, tagged_median, _ = _stats(tagged_values)
            peer_mean, peer_median, _ = _stats(peer_values)
            out.append(
                TagContrast(
                    tag=tag,
                    basis=basis,
                    control=CONTROL_SAME_SCAN_PEERS,
                    tagged_n=len(tagged_values),
                    tagged_listed=len(tagged),
                    tagged_mean=tagged_mean,
                    tagged_median=tagged_median,
                    peer_n=len(peer_values),
                    peer_mean=peer_mean,
                    peer_median=peer_median,
                    relative_mean=(
                        None
                        if tagged_mean is None or peer_mean is None
                        else tagged_mean - peer_mean
                    ),
                    relative_median=(
                        None
                        if tagged_median is None or peer_median is None
                        else tagged_median - peer_median
                    ),
                )
            )
    return tuple(out)


def _blank(base: ScanEvaluation, reason: str, *, entry_date: str = "") -> ScanEvaluation:
    """판정 불가 평가 — 구성 사실(등급 수·태그 수)은 보존하고 사유만 붙인다."""
    return ScanEvaluation(
        market=base.market,
        scan_mode=base.scan_mode,
        trading_date=base.trading_date,
        decision_at_utc=base.decision_at_utc,
        source_file=base.source_file,
        contract=base.contract,
        entry_date=entry_date,
        candidate_count=base.candidate_count,
        graded_count=base.graded_count,
        grade_counts=base.grade_counts,
        tag_counts=base.tag_counts,
        blank_reason=reason,
    )


def evaluate_scan_file(
    document: CandidateFile,
    *,
    source_file: str,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    reference_horizons: Sequence[int] = REFERENCE_HORIZONS,
) -> ScanEvaluation:
    """한 스캔 파일의 전 지평 판정. 계약은 **파일에서** 읽고 미도래 지평은 ``PENDING``."""
    contract = file_contract(document)
    rows, base_dropped = graded_rows(document)
    grade_counts: dict[str, int] = {}
    for row in rows:
        grade_counts[row.grade] = grade_counts.get(row.grade, 0) + 1
    tag_counts = {tag: sum(1 for row in rows if tag in row.tags) for tag in COUNTER_TREND_TAGS}
    base = ScanEvaluation(
        market=document.market,
        scan_mode=document.scan_mode,
        trading_date=document.trading_date,
        decision_at_utc=document.created_at_utc,
        source_file=source_file,
        contract=contract or GradeMeasurementContract(),
        candidate_count=len(document.candidates),
        graded_count=len(rows),
        grade_counts=grade_counts,
        tag_counts=tag_counts,
    )
    # 순서가 의미다: 등급 행이 0 이면 "계약 없음"이지 "계약 충돌"이 아니다(S7(b) 이전 파일이
    # 충돌로 오분류되면 판정 불가 사유가 통째로 거짓이 된다 — 실측 2026-09-05 probe 36건).
    if not rows:
        return _blank(base, BLANK_NO_GRADED_CANDIDATE)
    if contract is None:
        return _blank(base, BLANK_CONTRACT_CONFLICT)

    entry_date = _compact(document.trading_date)
    dates = list(calendar)
    if entry_date not in dates:
        return _blank(
            base,
            f"스캔 거래일 {document.trading_date} 가 일봉 캐시 거래일 목록에 없다 — 판정 불가",
        )
    entry_index = dates.index(entry_date)
    # 진입 시가는 **결정 시각 이후**의 첫 개장에서만 고른다(look-ahead 잠금). 탐색 시작을
    # 스캔 거래일로 두어 그 이전 세션이 후보로 들어올 여지 자체를 없앤다.
    open_date = first_open_after(document.created_at_utc, dates[entry_index:])
    if not open_date:
        return _blank(
            base,
            "결정 시각 이후 개장한 거래일이 캐시에 아직 없다 — 진입 시가 미도래",
            entry_date=entry_date,
        )

    plan: list[tuple[int, bool]] = [(contract.horizon_days, True)]
    plan.extend(
        (horizon, False) for horizon in sorted(reference_horizons)
        if horizon != contract.horizon_days
    )
    horizons: list[GradeHorizon] = []
    for horizon, is_primary in plan:
        exit_index = entry_index + horizon
        if exit_index >= len(dates):
            missing = exit_index - (len(dates) - 1)
            horizons.append(
                GradeHorizon(
                    horizon_days=horizon,
                    is_primary=is_primary,
                    status=STATUS_PENDING,
                    pending_reason=(
                        f"{PENDING_HORIZON_NOT_ARRIVED}: +{horizon}거래일 미도래 — 캐시 마지막 "
                        f"거래일 {dates[-1]} 이후 {missing}거래일 더 필요"
                    ),
                )
            )
            continue
        exit_date = dates[exit_index]
        if open_date >= exit_date:
            horizons.append(
                GradeHorizon(
                    horizon_days=horizon,
                    is_primary=is_primary,
                    status=STATUS_PENDING,
                    pending_reason=(
                        f"{PENDING_ENTRY_OPEN_AFTER_EXIT}: 진입 시가일 {open_date} 이 종료일 "
                        f"{exit_date} 보다 앞서지 않아 이 지평은 잴 수 없다"
                    ),
                )
            )
            continue
        returns, dropped = _measure_rows(
            rows,
            entry_date=entry_date,
            next_date=open_date,
            exit_date=exit_date,
            price_lookup=price_lookup,
        )
        for basis in ALL_BASES:
            for reason, count in base_dropped.items():
                dropped[basis][reason] = dropped[basis].get(reason, 0) + count
        rank_ic: dict[str, float | None] = {}
        for basis in ALL_BASES:
            paired = [row for row in rows if row.symbol in returns[basis]]
            rank_ic[basis] = spearman_rank_ic(
                [GRADE_SCORES[row.grade] for row in paired],
                [returns[basis][row.symbol] for row in paired],
            )
        horizons.append(
            GradeHorizon(
                horizon_days=horizon,
                is_primary=is_primary,
                status=STATUS_MEASURED,
                exit_date=exit_date,
                rank_ic=rank_ic,
                cohorts=_cohorts(rows, returns, dropped),
                tag_contrasts=_tag_contrasts(rows, returns),
            )
        )
    return ScanEvaluation(
        market=document.market,
        scan_mode=document.scan_mode,
        trading_date=document.trading_date,
        decision_at_utc=document.created_at_utc,
        source_file=source_file,
        contract=contract,
        entry_date=entry_date,
        entry_open_date=open_date,
        candidate_count=len(document.candidates),
        graded_count=len(rows),
        grade_counts=grade_counts,
        tag_counts=tag_counts,
        horizons=tuple(horizons),
    )


def summarize_verdict(
    evaluations: Sequence[ScanEvaluation], *, contract: GradeMeasurementContract
) -> GradeVerdict:
    """계약대로 축적 판정 — 월 1관측 · ``min_observations`` 미만은 ``INSUFFICIENT_SAMPLE``."""
    per_month: dict[str, list[float]] = {}
    for evaluation in evaluations:
        month = evaluation.trading_date[:7]
        if len(month) < 7:
            continue
        for horizon in evaluation.horizons:
            if not horizon.is_primary or horizon.status != STATUS_MEASURED:
                continue
            value = horizon.ic(contract.basis)
            if value is None:
                continue
            per_month.setdefault(month, []).append(value)
    monthly = tuple(
        (month, sum(values) / len(values)) for month, values in sorted(per_month.items())
    )
    months = tuple(month for month, _ in monthly)
    values = [value for _, value in monthly]
    mean_ic = sum(values) / len(values) if values else None
    t_stat: float | None = None
    if len(values) >= 2:
        sd = statistics.stdev(values)
        if sd > 0:
            t_stat = (mean_ic or 0.0) / (sd / math.sqrt(len(values)))
    if len(months) < contract.min_observations:
        return GradeVerdict(
            status=VERDICT_INSUFFICIENT_SAMPLE,
            conclusion=CONCLUSION_NONE,
            reason=(
                f"월 독립관측 {len(months)}/{contract.min_observations} — 계약이 정한 표본에 "
                "닿기 전에는 등급의 방향을 말하지 않는다(가중 0 유지)"
            ),
            metric=contract.metric,
            basis=contract.basis,
            horizon_days=contract.horizon_days,
            required_observations=contract.min_observations,
            min_abs_t=contract.min_abs_t,
            observed_months=months,
            monthly_rank_ic=monthly,
            mean_rank_ic=mean_ic,
            t_stat=t_stat,
        )
    if t_stat is None:
        conclusion, reason = CONCLUSION_NONE, "월별 IC 분산이 0 이라 t 를 정의할 수 없다"
    elif abs(t_stat) < contract.min_abs_t:
        conclusion, reason = (
            CONCLUSION_NOT_SIGNIFICANT,
            f"|t| {abs(t_stat):.2f} < {contract.min_abs_t} — 방향 무결론",
        )
    else:
        conclusion = CONCLUSION_POSITIVE if t_stat > 0 else CONCLUSION_NEGATIVE
        reason = f"|t| {abs(t_stat):.2f} >= {contract.min_abs_t}"
    return GradeVerdict(
        status=VERDICT_MEASURED,
        conclusion=conclusion,
        reason=reason,
        metric=contract.metric,
        basis=contract.basis,
        horizon_days=contract.horizon_days,
        required_observations=contract.min_observations,
        min_abs_t=contract.min_abs_t,
        observed_months=months,
        monthly_rank_ic=monthly,
        mean_rank_ic=mean_ic,
        t_stat=t_stat,
    )


def build_grade_forward_report(
    documents: Sequence[tuple[str, CandidateFile]],
    *,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    generated_at_utc: str,
    market: str = "KR",
    price_source: str = "",
    price_basis_counts: Mapping[str, int] | None = None,
    reference_horizons: Sequence[int] = REFERENCE_HORIZONS,
    skipped: Sequence[tuple[str, str]] = (),
) -> GradeForwardReport:
    """(파일명, 후보 파일) 목록 → 리포트 1건(스캔 거래일·결정 시각 오름차순)."""
    ordered = sorted(documents, key=lambda pair: (pair[1].trading_date, pair[1].created_at_utc))
    evaluations = tuple(
        evaluate_scan_file(
            document,
            source_file=name,
            calendar=calendar,
            price_lookup=price_lookup,
            reference_horizons=reference_horizons,
        )
        for name, document in ordered
    )
    graded = [item for item in evaluations if item.graded_count]
    # 리포트 헤더의 계약 = **가장 최근 등급 파일의 계약**(축적 판정도 이 계약으로 잰다).
    contract = graded[-1].contract if graded else GradeMeasurementContract()
    return GradeForwardReport(
        market=market,
        generated_at_utc=generated_at_utc,
        price_source=price_source,
        price_basis_counts=dict(price_basis_counts or {}),
        calendar_last_date=calendar[-1] if calendar else "",
        contract=contract,
        verdict=summarize_verdict(evaluations, contract=contract),
        evaluations=evaluations,
        skipped=tuple(skipped),
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 영속 · 조립
# ══════════════════════════════════════════════════════════════════════════════════════


def save_grade_forward_report(
    report: GradeForwardReport, *, learning_dir: str | Path | None = None
) -> Path:
    path = candidate_grade_forward_path(learning_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, report.to_dict())
    return path


def read_grade_forward_report(path: str | Path) -> dict[str, Any] | None:
    """판독(표시 소비자용) — 부재·손상·스키마 불일치는 None. 파생 집계라 재구성하지 않는다."""
    raw = read_json_state(Path(path))
    if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
        return None
    if not isinstance(raw, dict) or raw.get("schema") != CANDIDATE_GRADE_FORWARD_SCHEMA:
        return None
    return raw


def load_candidate_documents(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> tuple[list[tuple[str, CandidateFile]], list[tuple[str, str]]]:
    """후보 디렉토리 전량 판독 → (문서, 판독불가 사유). 손상은 조용히 버리지 않고 센다."""
    documents: list[tuple[str, CandidateFile]] = []
    skipped: list[tuple[str, str]] = []
    root = candidates_dir(observe_dir)
    if not root.exists():
        return documents, skipped
    for path in sorted(root.glob(f"{market}_*.json")):
        try:
            raw = read_json_or_none(path)
        except JSON_STATE_READ_ERRORS:
            skipped.append((path.name, SKIP_UNREADABLE))
            continue
        if not isinstance(raw, dict):
            skipped.append((path.name, SKIP_UNREADABLE))
            continue
        try:
            documents.append((path.name, parse_candidate_file(raw)))
        except ValueError as exc:
            skipped.append((path.name, f"{SKIP_UNREADABLE}: {type(exc).__name__}"))
    return documents, skipped


@dataclass(frozen=True)
class GradeForwardRebuild:
    """전량 재생 결과 — 리포트 + 기록 경로."""

    report: GradeForwardReport
    path: Path

    @property
    def measured_horizons(self) -> int:
        return sum(
            1 for e in self.report.evaluations for h in e.horizons if h.status == STATUS_MEASURED
        )

    @property
    def pending_horizons(self) -> int:
        return sum(
            1 for e in self.report.evaluations for h in e.horizons if h.status != STATUS_MEASURED
        )


def rebuild_grade_forward_report(
    *,
    cache: TradingCalendarSource,
    calendar: Sequence[str],
    generated_at_utc: str,
    observe_dir: str | Path | None = None,
    learning_dir: str | Path | None = None,
    market: str = "KR",
    price_source: str = "market_ohlcv_history",
    reference_horizons: Sequence[int] = REFERENCE_HORIZONS,
) -> GradeForwardRebuild:
    """디스크의 전 후보 파일을 다시 읽어 등급 forward 리포트를 통째로 재생하고 영속한다.

    가장 오래된 스캔 거래일이 캘린더 밖으로 밀려나면 이미 판정된 결과가 다음 실행에서 사라지므로
    (측정 증발) 그 날짜까지 덮도록 캐시를 더 올린다 — ``core_screen_forward`` 와 같은 규율.
    """
    documents, skipped = load_candidate_documents(observe_dir, market=market)
    forward_calendar = list(calendar)
    if documents:
        oldest = min(_compact(document.trading_date) for _name, document in documents)
        if forward_calendar and oldest < forward_calendar[0]:
            forward_calendar = cache.load_cached_trading_days(since=oldest)
    basis_counts: Mapping[str, int] = {}
    counter = getattr(cache, "price_basis_counts", None)
    if callable(counter):
        basis_counts = counter(forward_calendar)
    report = build_grade_forward_report(
        documents,
        calendar=forward_calendar,
        price_lookup=cache.history_fetch,
        generated_at_utc=generated_at_utc,
        market=market,
        price_source=price_source,
        price_basis_counts=basis_counts,
        reference_horizons=reference_horizons,
        skipped=skipped,
    )
    path = save_grade_forward_report(report, learning_dir=learning_dir)
    return GradeForwardRebuild(report=report, path=path)


def settle_candidate_grade_forward(
    *,
    generated_at_utc: str,
    state_dir: str | Path | None = None,
    observe_dir: str | Path | None = None,
    learning_dir: str | Path | None = None,
    market: str = "KR",
    calendar_limit: int = 150,
) -> GradeForwardRebuild:
    """운영 조립 지점(워커 슬롯) — 일봉 캐시를 붙여 :func:`rebuild_grade_forward_report` 실행.

    네트워크 0·자격증명 0: 소스는 이미 축적된 per-date 일봉 캐시(``market_ohlcv_history``)와
    후보 파일뿐이다. 캐시 파일 포맷 판독은 :class:`MarketOhlcvCache` 가 소유한다(재구현 금지).
    """
    from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache
    from trade.observe.providers.krx_rs_provider import _submarkets
    from trade.shared.paths import market_ohlcv_cache_dir

    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(state_dir), _submarkets(market), prefix=market
    )
    # 캘린더 폭은 메모리와 직결된다(날짜 파일 1개 ≈ 1MB 규모의 전시장 봉). 후보 파일은 retention
    # 창 안에만 있으므로 최근 150거래일이면 최장 지평(+63)까지 덮고, 그보다 오래된 스캔이 남아
    # 있으면 :func:`rebuild_grade_forward_report` 가 그 날짜까지 캘린더를 넓힌다.
    calendar = cache.load_cached_trading_days(limit=calendar_limit)
    return rebuild_grade_forward_report(
        cache=cache,
        calendar=calendar,
        generated_at_utc=generated_at_utc,
        observe_dir=observe_dir,
        learning_dir=learning_dir,
        market=market,
    )


__all__ = [
    "BLANK_CONTRACT_CONFLICT",
    "BLANK_NO_GRADED_CANDIDATE",
    "CANDIDATE_GRADE_FORWARD_SCHEMA",
    "CONCLUSION_NEGATIVE",
    "CONCLUSION_NONE",
    "CONCLUSION_NOT_SIGNIFICANT",
    "CONCLUSION_POSITIVE",
    "CONTROL_SAME_SCAN_PEERS",
    "COUNTER_TREND_TAGS",
    "DROP_DUPLICATE_SYMBOL",
    "GRADE_SCORES",
    "PENDING_ENTRY_OPEN_AFTER_EXIT",
    "PENDING_HORIZON_NOT_ARRIVED",
    "REFERENCE_HORIZONS",
    "VERDICT_INSUFFICIENT_SAMPLE",
    "VERDICT_MEASURED",
    "CandidateGradeForwardError",
    "GradeCohort",
    "GradeForwardRebuild",
    "GradeForwardReport",
    "GradeHorizon",
    "GradeVerdict",
    "GradedCandidate",
    "ScanEvaluation",
    "TagContrast",
    "build_grade_forward_report",
    "evaluate_scan_file",
    "file_contract",
    "first_open_after",
    "graded_rows",
    "load_candidate_documents",
    "read_grade_forward_report",
    "rebuild_grade_forward_report",
    "save_grade_forward_report",
    "settle_candidate_grade_forward",
    "summarize_verdict",
]
