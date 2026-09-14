"""종목 **상대 방향 등급**(월말 횡단면)의 시장중립 커널 — KR/US 자매가 공유하는 단일 계산부.

W6-b 가 KR 판(``trade.learn.measurement.stock_direction_grade``)을 먼저 세웠고, W6-g 가 미장
자매(``us_trade.learn.measurement.us_stock_direction_grade``)를 붙이면서 **계산을 두 벌 쓰는 길**이
열렸다. US 실행 계층은 계층 경계상 ``trade.learn`` 을 import 할 수 없으므로(``tests/unit/
test_us_layer_boundary.py``) 그대로 두면 look-ahead 잠금·분위 경계·2팔 통계가 시장마다 따로
구현된다 — 그 순간 "KR 과 US 를 같은 계약으로 잰다"는 전제가 무너진다(같은 이름, 다른 계산).

그래서 **시장이 바꾸지 않는 것 전부**를 여기로 올린다:

* 관측 격자(닫힌 달의 마지막 거래일) · 결정 시각 → look-ahead 잠금(:func:`first_open_after`)
* 횡단면 정규화(±limit winsorized z) · 등개수 분위 경계 · 점수 합성
* 관측 1건 정산(진입 = 결정 이후 첫 시가 · 종료 = +horizon 거래일 종가) · 회전율 · 비용 후 초과
* 2팔 축적 통계(Newey-West / iid t · 규모별 rank-IC · 꼬리 위험) · 종합 판정

시장이 바꾸는 것은 **주입**으로만 들어온다: 멤버십 규약(보통주 판정) · 가격 판독기 · 시총/거래대금
소스와 그 계보 라벨 · 유니버스 임계 · 정규장 개장/마감 시각 · **왕복 비용**(KR 은 상수, US 는
주당 정액 TAF 때문에 가격의 함수다 — :func:`settle_cross_section` 의 ``cost_pct_fn``).

## 어휘 계약 (KR 판에서 그대로 승계)

이 축은 0~1 스케일의 숫자 예보를 내지 않는다. 산출은 ``Q1``~``Q5`` 등급과 ``S1``~``S5`` 규모
구간뿐이고 단정 어휘를 payload 에 넣지 않는다. 회귀 락은 KR/US 모듈과 **이 파일**의 문자열
리터럴을 함께 훑는다(``tests/unit/test_stock_direction_grade.py`` ·
``tests/unit/test_us_stock_direction_grade.py``).

가중 0 · 주문 무접촉 · 네트워크 0(순수 계산 — 주입된 콜러블만 I/O 를 만진다).
"""
from __future__ import annotations

import hashlib
import json
import math
import statistics
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
from datetime import time as dtime
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.learning.information_coefficient import spearman_ic
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.quant.risk_metrics import max_drawdown, returns_to_equity

#: 등급 라벨(같은 날 횡단면 분위 · Q5 = 점수 상위 20%). 순서가 곧 계약이다.
GRADE_LABELS: tuple[str, ...] = ("Q1", "Q2", "Q3", "Q4", "Q5")
#: 규모 구간(같은 날 시가총액 분위 · S5 = 대형). 등급과 **별 축**이다(병기용).
SIZE_LABELS: tuple[str, ...] = ("S1", "S2", "S3", "S4", "S5")

#: 기준가격 — 결정 이후 첫 시가 진입 → 지평일 종가. 동결 계약이라 다른 값을 허용하지 않는다.
#: 값은 ``core_screen_forward.BASIS_NEXT_OPEN_TO_CLOSE`` ·
#: ``us_core_screen_forward.BASIS_NEXT_OPEN_TO_CLOSE`` 와 동일하며 등가 락이 회귀 테스트에 있다.
BASIS_NEXT_OPEN_TO_CLOSE = "NEXT_OPEN_TO_CLOSE"

#: 관측 상태(같은 이유로 두 시장 어휘와 동일 문자열).
STATUS_MEASURED = "MEASURED"
STATUS_PENDING = "PENDING"

#: 2팔 중 2번째의 대조군 — 같은 날 자격 유니버스 등가중.
CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT = "SAME_DATE_UNIVERSE_EQUAL_WEIGHT"

#: 멤버십 계보 — 관측일 당일 마스터(PIT) vs 오늘자 마스터로 소급 등록(생존편향 의심).
MEMBERSHIP_PIT = "PIT_AT_OBSERVATION"
MEMBERSHIP_BACKFILLED = "BACKFILLED_SNAPSHOT"

# ── 관측 제외 사유(조용한 소멸 금지) ────────────────────────────────────────────────
EXCLUDE_NOT_COMMON_STOCK = "not_common_stock_code"
EXCLUDE_NO_OBSERVATION_BAR = "no_observation_bar"
EXCLUDE_NO_LOOKBACK_BAR = "no_lookback_bar"
EXCLUDE_NO_MARKET_CAP = "no_market_cap"
EXCLUDE_BELOW_UNIVERSE_FLOOR = "below_measurement_universe_floor"
#: 판독기/소비자 가드가 조정기준 불연속·무이력으로 창을 통째로 비운 경우. 값 = KR
#: ``core_screen_forward`` 어휘와 동일(같은 말 = 같은 뜻 — 두 시장의 탈락 표를 나란히 읽기 위해).
DROP_CORPORATE_ACTION = "corporate_action_gap_or_no_history"
DROP_BAD_PRICE = "non_positive_price"
DROP_NO_ENTRY_BAR = "no_entry_bar"
DROP_NO_EXIT_BAR = "no_exit_bar"
DROP_NO_NEXT_OPEN = "no_next_open_bar"

#: 관측 자체를 등록하지 못한 사유.
BLANK_SHORT_CALENDAR = "관측일 이전 거래일이 캐시에 부족하다 — 피처 창 미충족"
BLANK_TOO_FEW_ELIGIBLE = "자격 종목이 최소 횡단면 크기 미만 — 분위를 만들지 않는다"

#: 정산 미도래·불가 사유.
PENDING_HORIZON_NOT_ARRIVED = "horizon_not_arrived"
PENDING_ENTRY_OPEN_AFTER_EXIT = "entry_open_not_before_exit"
PENDING_NO_ENTRY_OPEN = "entry_open_not_arrived"
PENDING_OBSERVATION_OFF_CALENDAR = "observation_date_not_in_calendar"

#: 원장 행 자체가 계약을 못 지킨 경우(구 스키마·손상) — 값을 지어내지 않고 탈락시킨다.
DROP_MALFORMED_LEDGER_ROW = "malformed_ledger_row"

#: 팔 판정.
ARM_UNDETECTABLE = "UNDETECTABLE_AT_THIS_N"
ARM_NOT_SIGNIFICANT = "NOT_SIGNIFICANT"
ARM_SIGNIFICANT_POSITIVE = "SIGNIFICANT_POSITIVE"
ARM_SIGNIFICANT_NEGATIVE = "SIGNIFICANT_NEGATIVE"

#: 종합 판정.
VERDICT_UNDETECTABLE = ARM_UNDETECTABLE
VERDICT_PASS = "PASS"
VERDICT_FAIL = "FAIL"

ARM_RANK_IC = "rank_ic"
ARM_NET_EXCESS = "net_excess_simple_return"


class DirectionGradeError(ValueError):
    """등급 축 계약 위반. 조용한 강등 대신 fail-loud."""


#: 한 종목의 지평 측정 — ``(symbol, 관측일, 진입 시가일, 종료일) -> (수익, 탈락사유)``.
#: 값이 None 이면 사유가 비어 있지 않아야 한다(조용한 소멸 금지).
SymbolForwardMeasure = Callable[[str, str, str, str], tuple[float | None, tuple[str, ...]]]
#: 창 판독 — ``(start, end, symbol) -> 일봉`` (KR ``history_fetch`` 대칭 시그니처).
PriceLookup = Callable[[str, str, str], Sequence[DailyBar]]
#: 관측일·심볼·관측봉 → ``(거래대금, 시가총액, 거래대금 계보)``. 통화 축은 시장 소관이다.
ValueLookup = Callable[[str, str, DailyBar], tuple[float, float, str]]


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 관측 격자 · look-ahead 잠금
# ══════════════════════════════════════════════════════════════════════════════════════


def month_end_observation_dates(calendar: Sequence[str]) -> tuple[str, ...]:
    """거래일 목록 → **닫힌 달의 마지막 거래일** 목록(거래소 로컬 날짜 기준).

    거래일 문자열은 이미 거래소 로컬 날짜라 UTC 라벨링 오류가 개입할 자리가 없다. 마지막 달은
    **아직 닫히지 않았으므로 제외**한다 — 진행 중인 달의 중간 거래일을 월말로 등록하면 격자가
    오염된다.
    """
    last_of_month: dict[str, str] = {}
    for date in sorted(calendar):
        if len(date) != 8 or not date.isdigit():
            raise DirectionGradeError(f"calendar date must be YYYYMMDD, got {date!r}")
        last_of_month[date[:6]] = date
    months = sorted(last_of_month)
    return tuple(last_of_month[month] for month in months[:-1])


def decision_moment_utc(observation_date: str, *, session_complete: dtime, tz: ZoneInfo) -> str:
    """관측일의 **결정 시각**(그 날 일봉이 확정되는 시각)을 UTC ISO 로.

    이 시각이 look-ahead 잠금의 입력이다: 그날 시가는 이미 지나갔으므로 진입가는 **다음 거래일
    시가**가 된다. ``session_complete`` 는 시장 SSOT(KR 15:30 KST · US 16:00 ET)에서 주입한다.
    """
    day = datetime.strptime(observation_date, "%Y%m%d").date()
    return datetime.combine(day, session_complete, tzinfo=tz).astimezone(UTC).isoformat()


def first_open_after(
    decision_at_utc: str,
    calendar: Sequence[str],
    *,
    session_open: dtime,
    tz: ZoneInfo,
) -> str:
    """결정 시각 **이후에 개장하는** 첫 거래일(YYYYMMDD). 없으면 ``""``.

    look-ahead 잠금의 심장이다: 진입가로 쓰는 시가는 결정 시각에 **아직 찍히지 않은** 값이어야
    한다. 개장 체결은 ``session_open`` 에 일어나므로 판정은 ``개장시각 > 결정시각`` 하나로 족하다.
    시장별 개장시각·타임존은 호출자가 SSOT 에서 주입한다(KR 09:00 KST · US 09:30 ET) — 한 규약을
    두 시장에 쓰면 진입일이 통째로 밀린다.
    """
    moment = datetime.fromisoformat(decision_at_utc)
    if moment.tzinfo is None:
        raise DirectionGradeError(
            f"decision moment must be tz-aware, got naive {decision_at_utc!r}"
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
# 2. 순수 통계
# ══════════════════════════════════════════════════════════════════════════════════════


def winsorized_zscores(values: Sequence[float], *, limit: float) -> list[float]:
    """횡단면 z(평균/표준편차)를 ±``limit`` 로 자른 값. 분산 0 이면 전부 0.0(사실).

    자르는 이유: 월간 수익 분포는 꼬리가 두꺼워 한두 종목이 z 를 통째로 끌고 간다. 자르지 않으면
    그 종목이 등급 경계를 혼자 정한다.
    """
    if not values:
        return []
    if len(values) == 1:
        return [0.0]
    mean = statistics.fmean(values)
    sd = statistics.stdev(values)
    if not (math.isfinite(sd) and sd > 0.0):
        return [0.0] * len(values)
    return [max(-limit, min(limit, (value - mean) / sd)) for value in values]


def bucket_labels(
    values: Sequence[float], symbols: Sequence[str], labels: Sequence[str]
) -> dict[str, str]:
    """값 오름차순 등개수 분위 → ``{symbol: label}``. 마지막 라벨이 최상위 분위다.

    동률은 ``(값, 심볼)`` 로 결정론적으로 갈린다 — 같은 입력이 항상 같은 등급을 낸다(재현성).
    경계는 ``round(k * n / buckets)`` 로 **그 날 안에서만** 정한다(pooled 임계 금지 — 전 기간
    분포로 임계를 잡으면 오늘의 등급이 미래 분포를 안 셈이 된다).
    """
    if len(values) != len(symbols):
        raise DirectionGradeError("values/symbols length mismatch")
    n = len(values)
    buckets = len(labels)
    if n < buckets:
        raise DirectionGradeError(f"need >= {buckets} rows to bucket, got {n}")
    order = sorted(range(n), key=lambda i: (values[i], symbols[i]))
    edges = [round(k * n / buckets) for k in range(buckets + 1)]
    out: dict[str, str] = {}
    for k in range(buckets):
        for position in order[edges[k]: edges[k + 1]]:
            out[symbols[position]] = labels[k]
    return out


def newey_west_t(values: Sequence[float], *, lag: int) -> float | None:
    """평균의 Newey-West(Bartlett) t 통계. 표본<2 또는 분산<=0 이면 None(0 으로 위장 금지).

    월말 관측 + 21거래일 지평이라 창이 사실상 겹치지 않지만, 겹침이 조금이라도 있으면 iid t 가
    부풀려지므로 유의성 판정은 이 추정량으로 한다(iid t 는 참고로 함께 낸다).
    """
    xs = [float(value) for value in values]
    n = len(xs)
    if n < 2 or lag < 0:
        return None
    mean = statistics.fmean(xs)
    errors = [x - mean for x in xs]
    variance = sum(e * e for e in errors) / n
    for k in range(1, min(lag, n - 1) + 1):
        gamma = sum(errors[i + k] * errors[i] for i in range(n - k)) / n
        variance += 2.0 * (1.0 - k / (lag + 1.0)) * gamma
    if not (math.isfinite(variance) and variance > 0.0):
        return None
    return mean / math.sqrt(variance / n)


def iid_t(values: Sequence[float]) -> float | None:
    """평균의 iid t 통계(참고축). 표본<2 또는 표준편차 0 이면 None."""
    xs = [float(value) for value in values]
    if len(xs) < 2:
        return None
    sd = statistics.stdev(xs)
    if not (math.isfinite(sd) and sd > 0.0):
        return None
    return statistics.fmean(xs) / (sd / math.sqrt(len(xs)))


def round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


def sample_skew(values: Sequence[float]) -> float | None:
    """분포 비대칭(모집단 3차 적률/표준편차^3). 표본<3 또는 분산 0 이면 None."""
    xs = [float(value) for value in values]
    n = len(xs)
    if n < 3:
        return None
    mean = statistics.fmean(xs)
    variance = sum((x - mean) ** 2 for x in xs) / n
    if not (math.isfinite(variance) and variance > 0.0):
        return None
    third = sum((x - mean) ** 3 for x in xs) / n
    return third / variance ** 1.5


def max_consecutive_negative(values: Sequence[float]) -> int:
    worst = 0
    run = 0
    for value in values:
        run = run + 1 if value < 0 else 0
        worst = max(worst, run)
    return worst


def max_drawdown_pct(returns: Sequence[float]) -> float | None:
    """단순수익 시계열의 최대 낙폭(%). -100% 이하 구간이 있으면 None(곡선 정의 불가)."""
    if not returns:
        return None
    if any(value <= -1.0 for value in returns):
        return None
    curve = returns_to_equity(returns, include_start=True)
    return -100.0 * max_drawdown(curve)


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 사전 등록 계약(시장중립 뼈대)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class DirectionGradeContract:
    """결과를 보기 전에 고정하는 계약의 **시장중립 뼈대**. 이 dict 가 관측 원장의 매 행에 실린다.

    ``features`` = ``(이름, 되돌아보는 거래일 수, 가중)``. 값은 ``log(종가_t / 종가_{t-n})`` 이다.

    통화가 붙는 항목(유니버스 임계·왕복 비용)은 여기 없다 — 시장 서브클래스가
    :meth:`universe_terms` / :meth:`cost_terms` 로 **원장이 이미 쓰던 자리에** 끼워 넣는다
    (키 순서가 곧 기존 원장·리포트와의 계약이다).
    """

    revision: str = ""
    features: tuple[tuple[str, int, float], ...] = ()
    winsor_z_limit: float = 3.0
    grade_buckets: int = 5
    size_buckets: int = 5
    min_cross_section: int = 50
    metric: str = "rank_ic_spearman"
    horizon_days: int = 21
    basis: str = BASIS_NEXT_OPEN_TO_CLOSE
    observation_unit: str = "MONTH"
    min_observations: int = 24
    min_abs_t: float = 2.0
    significance_estimator: str = "newey_west_bartlett"
    newey_west_lag: int = 3
    net_excess_bucket: str = "Q5"
    net_excess_control: str = CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT
    #: 랭킹·사이징·진입에 들어가는 몫. 두 팔을 통과해도 자동으로 올라가지 않는다(owner 판정).
    weight: float = 0.0

    def __post_init__(self) -> None:
        if not self.revision:
            raise DirectionGradeError("revision must not be empty")
        if not self.features:
            raise DirectionGradeError("features must not be empty")
        names = [name for name, _lookback, _weight in self.features]
        if len(set(names)) != len(names):
            raise DirectionGradeError(f"duplicate feature name in {names}")
        for name, lookback, weight in self.features:
            if lookback < 1:
                raise DirectionGradeError(f"{name}: lookback must be >= 1")
            if not (math.isfinite(weight) and weight != 0.0):
                raise DirectionGradeError(f"{name}: weight must be finite and non-zero")
        if self.grade_buckets != len(GRADE_LABELS) or self.size_buckets != len(SIZE_LABELS):
            raise DirectionGradeError("bucket count must match the label vocabulary")
        if self.min_cross_section < self.grade_buckets:
            raise DirectionGradeError("min_cross_section must cover every bucket")
        if self.basis != BASIS_NEXT_OPEN_TO_CLOSE:
            raise DirectionGradeError(f"basis must stay {BASIS_NEXT_OPEN_TO_CLOSE} (동결 계약)")
        if self.net_excess_bucket not in GRADE_LABELS:
            raise DirectionGradeError(f"unknown bucket {self.net_excess_bucket!r}")
        if self.weight != 0.0:
            raise DirectionGradeError(
                "weight must stay 0 — 측정 전 가중 부여 금지(가중은 owner 판정으로만 움직인다)"
            )

    @property
    def max_lookback(self) -> int:
        return max(lookback for _name, lookback, _weight in self.features)

    @property
    def feature_names(self) -> tuple[str, ...]:
        return tuple(name for name, _lookback, _weight in self.features)

    def universe_terms(self) -> dict[str, Any]:
        """유니버스 임계(통화 축) — ``min_cross_section`` 과 ``metric`` 사이에 실린다."""
        return {}

    def cost_terms(self) -> dict[str, Any]:
        """왕복 비용 축 — ``net_excess_control`` 과 ``weight`` 사이에 실린다."""
        return {}

    def to_dict(self) -> dict[str, Any]:
        return {
            "revision": self.revision,
            "features": [
                {"name": name, "lookback_sessions": lookback, "weight": weight}
                for name, lookback, weight in self.features
            ],
            "winsor_z_limit": self.winsor_z_limit,
            "grade_buckets": self.grade_buckets,
            "size_buckets": self.size_buckets,
            "min_cross_section": self.min_cross_section,
            **self.universe_terms(),
            "metric": self.metric,
            "horizon_days": self.horizon_days,
            "basis": self.basis,
            "observation_unit": self.observation_unit,
            "min_observations": self.min_observations,
            "min_abs_t": self.min_abs_t,
            "significance_estimator": self.significance_estimator,
            "newey_west_lag": self.newey_west_lag,
            "net_excess_bucket": self.net_excess_bucket,
            "net_excess_control": self.net_excess_control,
            **self.cost_terms(),
            "weight": self.weight,
        }


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 횡단면 생산(순수)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class CrossSectionRow:
    """한 종목·한 관측일의 등급 행(통화 중립 — 통화 라벨은 시장 모듈이 붙인다)."""

    symbol: str
    score: float
    grade: str
    size_bucket: str
    market_cap: float
    turnover: float
    turnover_source: str
    features: Mapping[str, float]

    def __post_init__(self) -> None:
        if self.grade not in GRADE_LABELS:
            raise DirectionGradeError(f"unknown grade {self.grade!r}")
        if self.size_bucket not in SIZE_LABELS:
            raise DirectionGradeError(f"unknown size bucket {self.size_bucket!r}")


@dataclass(frozen=True)
class CrossSection:
    """한 관측일의 등급 횡단면 + 왜 빠졌는지. 비어 있으면 사유가 있다."""

    rows: tuple[CrossSectionRow, ...] = ()
    excluded: Mapping[str, int] = field(default_factory=dict)
    blank_reason: str = ""


def cross_section_fingerprint(rows: Sequence[CrossSectionRow]) -> str:
    """등급 배정의 지문 — 같은 revision·같은 관측일이 같은 결과였는지 사후 대조용."""
    payload = json.dumps(
        [[row.symbol, row.grade, row.size_bucket, round(row.score, 6)] for row in rows],
        ensure_ascii=False,
        sort_keys=True,
    )
    return "sha256:" + hashlib.sha256(payload.encode("utf-8")).hexdigest()


def membership_basis(membership_as_of: str, observation_date: str) -> str:
    return MEMBERSHIP_PIT if membership_as_of == observation_date else MEMBERSHIP_BACKFILLED


def build_cross_section(
    observation_date: str,
    *,
    calendar: Sequence[str],
    symbols: Sequence[str],
    price_lookup: PriceLookup,
    values: ValueLookup,
    eligible: Callable[[float, float], bool],
    is_common_stock: Callable[[str], bool],
    contract: DirectionGradeContract,
) -> CrossSection:
    """한 관측일의 등급 횡단면(순수 — I/O 는 주입된 콜러블뿐).

    look-ahead 잠금: 피처 창은 ``[calendar[i - max_lookback], observation_date]`` 이고 그 구간 밖의
    봉은 **요청조차 하지 않는다**. 되돌아보는 지점은 심볼의 자체 배열 인덱스가 아니라 **거래일
    캘린더 날짜**로 잡는다 — 거래정지로 봉이 빠진 종목이 자기 배열로 63칸 되돌아가면 남들보다 더
    먼 과거를 보게 되고, 그 창 차이가 곧 점수 차이가 된다.

    ``price_lookup`` 이 빈 시퀀스를 돌려주면 이력 없음 **또는** 조정기준 불연속(판독기/소비자
    가드가 창을 통째로 비운 경우)이라 :data:`DROP_CORPORATE_ACTION` 으로 탈락시킨다.
    """
    dates = list(calendar)
    if observation_date not in dates:
        raise DirectionGradeError(
            f"observation date {observation_date} not in calendar — "
            "캐시 밖 날짜로 등급을 만들지 않는다"
        )
    index = dates.index(observation_date)
    if index < contract.max_lookback:
        return CrossSection(blank_reason=BLANK_SHORT_CALENDAR)

    window_start = dates[index - contract.max_lookback]
    lookback_dates = {name: dates[index - lookback] for name, lookback, _w in contract.features}
    excluded: dict[str, int] = {}

    def drop(reason: str) -> None:
        excluded[reason] = excluded.get(reason, 0) + 1

    kept: list[str] = []
    raw_features: dict[str, list[float]] = {name: [] for name in contract.feature_names}
    caps: list[float] = []
    turnovers: list[float] = []
    sources: list[str] = []
    for symbol in sorted(symbols):
        if not is_common_stock(symbol):
            drop(EXCLUDE_NOT_COMMON_STOCK)
            continue
        bars = price_lookup(window_start, observation_date, symbol)
        if not bars:
            drop(DROP_CORPORATE_ACTION)
            continue
        by_date = {bar.date: bar for bar in bars}
        observation_bar = by_date.get(observation_date)
        if observation_bar is None:
            drop(EXCLUDE_NO_OBSERVATION_BAR)
            continue
        if observation_bar.close <= 0:
            drop(DROP_BAD_PRICE)
            continue
        feature_values: dict[str, float] = {}
        rejected = False
        for name, _lookback, _weight in contract.features:
            past = by_date.get(lookback_dates[name])
            if past is None:
                drop(EXCLUDE_NO_LOOKBACK_BAR)
                rejected = True
                break
            if past.close <= 0:
                drop(DROP_BAD_PRICE)
                rejected = True
                break
            feature_values[name] = math.log(observation_bar.close / past.close)
        if rejected:
            continue
        turnover, cap, source = values(observation_date, symbol, observation_bar)
        if not (math.isfinite(cap) and cap > 0.0):
            drop(EXCLUDE_NO_MARKET_CAP)
            continue
        if not eligible(cap, turnover):
            drop(EXCLUDE_BELOW_UNIVERSE_FLOOR)
            continue
        kept.append(symbol)
        for name in contract.feature_names:
            raw_features[name].append(feature_values[name])
        caps.append(float(cap))
        turnovers.append(float(turnover))
        sources.append(source)

    if len(kept) < contract.min_cross_section:
        return CrossSection(
            excluded=excluded,
            blank_reason=(
                f"{BLANK_TOO_FEW_ELIGIBLE} (자격 {len(kept)} < {contract.min_cross_section})"
            ),
        )

    zscores = {
        name: winsorized_zscores(raw_features[name], limit=contract.winsor_z_limit)
        for name in contract.feature_names
    }
    weight_sum = sum(abs(weight) for _name, _lookback, weight in contract.features)
    scores = [
        sum(weight * zscores[name][i] for name, _lookback, weight in contract.features) / weight_sum
        for i in range(len(kept))
    ]
    grades = bucket_labels(scores, kept, GRADE_LABELS)
    sizes = bucket_labels(caps, kept, SIZE_LABELS)
    rows = tuple(
        CrossSectionRow(
            symbol=symbol,
            score=scores[i],
            grade=grades[symbol],
            size_bucket=sizes[symbol],
            market_cap=caps[i],
            turnover=turnovers[i],
            turnover_source=sources[i],
            features={name: raw_features[name][i] for name in contract.feature_names},
        )
        for i, symbol in enumerate(kept)
    )
    return CrossSection(rows=rows, excluded=excluded)


def measure_forward_next_open_to_close(
    bars: Sequence[DailyBar], *, entry_date: str, next_date: str, exit_date: str
) -> tuple[float | None, tuple[str, ...]]:
    """``NEXT_OPEN_TO_CLOSE`` forward 수익 + 탈락 사유(값이 없으면 사유가 반드시 있다).

    KR :func:`trade.learn.measurement.core_screen_forward.measure_symbol_forward` 의
    ``NEXT_OPEN_TO_CLOSE`` 팔과 **같은 분기·같은 어휘**다(등가 락 =
    ``tests/unit/test_us_stock_direction_grade.py``). KR 은 다기준 프리미티브를 계속 쓰고 US 는
    이 함수를 쓴다 — 계층 경계 때문에 US 가 그 모듈을 import 할 수 없기 때문이고, 두 구현이
    갈리지 않게 잠그는 것이 그 등가 테스트의 일이다.

    빈 시퀀스 = 이력 없음 **또는** 조정기준 불연속(판독기/소비자 가드가 창을 통째로 비운 경우).
    """
    if not bars:
        return None, (DROP_CORPORATE_ACTION,)
    by_date: dict[str, DailyBar] = {}
    for bar in bars:
        by_date.setdefault(bar.date, bar)
    entry_bar = by_date.get(entry_date)
    if entry_bar is None:
        return None, (DROP_NO_ENTRY_BAR,)
    if entry_bar.close <= 0:
        return None, (DROP_BAD_PRICE,)
    exit_bar = by_date.get(exit_date)
    if exit_bar is None:
        return None, (DROP_NO_EXIT_BAR,)
    if exit_bar.close <= 0:
        return None, (DROP_BAD_PRICE,)
    next_bar = by_date.get(next_date) if next_date else None
    if next_bar is None:
        return None, (f"{BASIS_NEXT_OPEN_TO_CLOSE}:{DROP_NO_NEXT_OPEN}",)
    if next_bar.open <= 0:
        return None, (f"{BASIS_NEXT_OPEN_TO_CLOSE}:{DROP_BAD_PRICE}",)
    return exit_bar.close / next_bar.open - 1.0, ()


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 정산(2팔)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class GradeLedgerRow:
    """원장에서 되읽은 관측 1건(정산 입력). 계약은 **행이 들고 있는 것**을 쓴다."""

    observation_date: str
    decision_at_utc: str
    revision: str
    membership_basis: str
    contract: Mapping[str, Any]
    rows: tuple[Mapping[str, Any], ...]
    blank_reason: str = ""

    @property
    def horizon_days(self) -> int:
        return int(self.contract["horizon_days"])

    @property
    def basis(self) -> str:
        return str(self.contract["basis"])

    @property
    def top_bucket(self) -> str:
        return str(self.contract["net_excess_bucket"])


@dataclass(frozen=True)
class ObservationSettlement:
    """한 관측일의 정산. ``PENDING`` 이면 수치 대신 사유만 남는다."""

    observation_date: str
    status: str
    membership_basis: str
    entry_open_date: str = ""
    exit_date: str = ""
    pending_reason: str = ""
    measured_n: int = 0
    listed_n: int = 0
    dropped: Mapping[str, int] = field(default_factory=dict)
    dropped_by_grade: Mapping[str, int] = field(default_factory=dict)
    rank_ic: float | None = None
    rank_ic_by_size: Mapping[str, float | None] = field(default_factory=dict)
    grade_mean_return: Mapping[str, float | None] = field(default_factory=dict)
    top_bucket_gross: float | None = None
    top_bucket_net: float | None = None
    universe_equal_weight: float | None = None
    net_excess: float | None = None
    turnover_fraction: float | None = None
    round_trip_cost_pct: float | None = None

    def __post_init__(self) -> None:
        if self.status not in (STATUS_MEASURED, STATUS_PENDING):
            raise DirectionGradeError(f"unknown status {self.status!r}")
        if self.status == STATUS_PENDING and not self.pending_reason:
            raise DirectionGradeError("PENDING must carry a reason")

    def to_dict(self, *, include_cost: bool = False) -> dict[str, Any]:
        """정산 1행 → payload.

        ``include_cost`` 는 비용이 **관측마다 달라지는 시장**(US — 주당 정액 수수료가 있어 왕복
        비용이 바스켓 가격의 함수)만 켠다. 상수 비용 시장(KR)에서 켜면 계약 dict 의 같은 값이
        관측마다 반복되고 기존 리포트 형태와 어긋난다.
        """
        payload: dict[str, Any] = {
            "observation_date": self.observation_date,
            "status": self.status,
            "membership_basis": self.membership_basis,
            "entry_open_date": self.entry_open_date,
            "exit_date": self.exit_date,
            "pending_reason": self.pending_reason,
            "measured_n": self.measured_n,
            "listed_n": self.listed_n,
            "dropped": dict(sorted(self.dropped.items())),
            "dropped_by_grade": dict(sorted(self.dropped_by_grade.items())),
            "rank_ic": round_or_none(self.rank_ic, 6),
            "rank_ic_by_size": {
                bucket: round_or_none(value, 6)
                for bucket, value in sorted(self.rank_ic_by_size.items())
            },
            "grade_mean_return": {
                grade: round_or_none(value, 6)
                for grade, value in sorted(self.grade_mean_return.items())
            },
            "top_bucket_gross": round_or_none(self.top_bucket_gross, 6),
            "top_bucket_net": round_or_none(self.top_bucket_net, 6),
            "universe_equal_weight": round_or_none(self.universe_equal_weight, 6),
            "net_excess": round_or_none(self.net_excess, 6),
            "turnover_fraction": round_or_none(self.turnover_fraction, 4),
        }
        if include_cost:
            payload["round_trip_cost_pct"] = round_or_none(self.round_trip_cost_pct, 6)
        return payload


def settle_cross_section(
    ledger_row: GradeLedgerRow,
    *,
    calendar: Sequence[str],
    measure: SymbolForwardMeasure,
    previous_top_bucket: frozenset[str] | None,
    cost_pct_fn: Callable[[Sequence[str], str], float],
    session_open: dtime,
    tz: ZoneInfo,
) -> tuple[ObservationSettlement, frozenset[str] | None]:
    """관측 1건 정산 + 다음 관측이 쓸 상위 분위 명단(회전율 계산용).

    진입가는 **결정 시각 이후 처음 열리는 세션의 시가**다(:func:`first_open_after` — look-ahead
    잠금 SSOT). 종료일은 ``관측일 + horizon`` 거래일의 종가다. ``cost_pct_fn(상위분위 명단,
    진입 시가일)`` 이 왕복 비용(%)을 낸다 — KR 은 상수를 돌려주고 US 는 바스켓 대표가의 함수다.
    """
    date = ledger_row.observation_date
    dates = list(calendar)
    if date not in dates:
        return (
            ObservationSettlement(
                observation_date=date,
                status=STATUS_PENDING,
                membership_basis=ledger_row.membership_basis,
                pending_reason=(
                    f"{PENDING_OBSERVATION_OFF_CALENDAR}: 관측일 {date} 가 현재 일봉 캐시 창에 없다"
                ),
                listed_n=len(ledger_row.rows),
            ),
            previous_top_bucket,
        )
    index = dates.index(date)
    open_date = first_open_after(
        ledger_row.decision_at_utc, dates[index:], session_open=session_open, tz=tz
    )
    if not open_date:
        return (
            ObservationSettlement(
                observation_date=date,
                status=STATUS_PENDING,
                membership_basis=ledger_row.membership_basis,
                pending_reason=f"{PENDING_NO_ENTRY_OPEN}: 결정 시각 이후 개장한 거래일이 캐시에 없다",
                listed_n=len(ledger_row.rows),
            ),
            previous_top_bucket,
        )
    exit_index = index + ledger_row.horizon_days
    if exit_index >= len(dates):
        missing = exit_index - (len(dates) - 1)
        return (
            ObservationSettlement(
                observation_date=date,
                status=STATUS_PENDING,
                membership_basis=ledger_row.membership_basis,
                entry_open_date=open_date,
                pending_reason=(
                    f"{PENDING_HORIZON_NOT_ARRIVED}: +{ledger_row.horizon_days}거래일 미도래 — "
                    f"캐시 마지막 거래일 {dates[-1]} 이후 {missing}거래일 더 필요"
                ),
                listed_n=len(ledger_row.rows),
            ),
            previous_top_bucket,
        )
    exit_date = dates[exit_index]
    if open_date >= exit_date:
        return (
            ObservationSettlement(
                observation_date=date,
                status=STATUS_PENDING,
                membership_basis=ledger_row.membership_basis,
                entry_open_date=open_date,
                exit_date=exit_date,
                pending_reason=(
                    f"{PENDING_ENTRY_OPEN_AFTER_EXIT}: 진입 시가일 {open_date} 이 종료일 "
                    f"{exit_date} 보다 앞서지 않는다"
                ),
                listed_n=len(ledger_row.rows),
            ),
            previous_top_bucket,
        )

    returns: dict[str, float] = {}
    dropped: dict[str, int] = {}
    dropped_by_grade: dict[str, int] = {}
    grade_of: dict[str, str] = {}
    size_of: dict[str, str] = {}
    score_of: dict[str, float] = {}
    for row in ledger_row.rows:
        symbol = str(row.get("symbol") or "")
        grade = str(row.get("grade") or "")
        score = row.get("score")
        # 점수 결손을 0 으로 대체하지 않는다 — 0 은 "중립 점수"라는 없는 사실이 되고 그대로
        # rank-IC 에 들어간다(원장 손상은 탈락 사유로 남긴다).
        if (
            not symbol
            or grade not in GRADE_LABELS
            or not isinstance(score, (int, float))
            or isinstance(score, bool)
            or not math.isfinite(float(score))
        ):
            dropped[DROP_MALFORMED_LEDGER_ROW] = dropped.get(DROP_MALFORMED_LEDGER_ROW, 0) + 1
            continue
        grade_of[symbol] = grade
        size_of[symbol] = str(row.get("size_bucket") or "")
        score_of[symbol] = float(score)
        value, reasons = measure(symbol, date, open_date, exit_date)
        if value is None:
            for reason in reasons or ("unmeasured",):
                dropped[reason] = dropped.get(reason, 0) + 1
            dropped_by_grade[grade] = dropped_by_grade.get(grade, 0) + 1
            continue
        returns[symbol] = value

    if len(returns) < 2:
        return (
            ObservationSettlement(
                observation_date=date,
                status=STATUS_PENDING,
                membership_basis=ledger_row.membership_basis,
                entry_open_date=open_date,
                exit_date=exit_date,
                pending_reason=(
                    f"측정된 종목이 {len(returns)}개뿐이다 — 이 관측일은 횡단면을 이루지 못한다"
                ),
                listed_n=len(ledger_row.rows),
                dropped=dropped,
                dropped_by_grade=dropped_by_grade,
            ),
            previous_top_bucket,
        )

    measured = sorted(returns)
    rank_ic = spearman_ic([score_of[s] for s in measured], [returns[s] for s in measured])
    rank_ic_by_size: dict[str, float | None] = {}
    for bucket in SIZE_LABELS:
        members = [s for s in measured if size_of.get(s) == bucket]
        rank_ic_by_size[bucket] = (
            spearman_ic([score_of[s] for s in members], [returns[s] for s in members])
            if len(members) >= 3
            else None
        )
    grade_mean: dict[str, float | None] = {}
    for label in GRADE_LABELS:
        members = [returns[s] for s in measured if grade_of[s] == label]
        grade_mean[label] = statistics.fmean(members) if members else None

    top_bucket = ledger_row.top_bucket
    top_names = frozenset(s for s in measured if grade_of[s] == top_bucket)
    top_gross = statistics.fmean([returns[s] for s in top_names]) if top_names else None
    universe_ew = statistics.fmean([returns[s] for s in measured])
    turnover_fraction: float | None = None
    top_net: float | None = None
    net_excess: float | None = None
    cost_pct: float | None = None
    if top_gross is not None and top_names:
        if previous_top_bucket is None:
            turnover_fraction = 1.0  # 첫 관측은 전량 신규 매수다(회전율을 0 으로 깎지 않는다)
        else:
            turnover_fraction = 1.0 - len(top_names & previous_top_bucket) / len(top_names)
        cost_pct = cost_pct_fn(sorted(top_names), open_date)
        if not (math.isfinite(cost_pct) and cost_pct >= 0.0):
            raise DirectionGradeError(
                f"round-trip cost must be a finite non-negative percent, got {cost_pct!r}"
            )
        top_net = top_gross - turnover_fraction * (cost_pct / 100.0)
        net_excess = top_net - universe_ew

    settlement = ObservationSettlement(
        observation_date=date,
        status=STATUS_MEASURED,
        membership_basis=ledger_row.membership_basis,
        entry_open_date=open_date,
        exit_date=exit_date,
        measured_n=len(measured),
        listed_n=len(ledger_row.rows),
        dropped=dropped,
        dropped_by_grade=dropped_by_grade,
        rank_ic=rank_ic,
        rank_ic_by_size=rank_ic_by_size,
        grade_mean_return=grade_mean,
        top_bucket_gross=top_gross,
        top_bucket_net=top_net,
        universe_equal_weight=universe_ew,
        net_excess=net_excess,
        turnover_fraction=turnover_fraction,
        round_trip_cost_pct=cost_pct,
    )
    return settlement, (top_names or previous_top_bucket)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 2팔 축적 · 종합 판정
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class ArmResult:
    """한 팔의 축적 판정. ``conclusion`` 은 표본이 계약 하한을 넘은 뒤에만 유의성을 말한다."""

    arm: str
    n_observations: int
    required_observations: int
    mean: float | None
    t_iid: float | None
    t_newey_west: float | None
    positive_pct: float | None
    conclusion: str
    detail: Mapping[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "arm": self.arm,
            "n_observations": self.n_observations,
            "required_observations": self.required_observations,
            "mean": round_or_none(self.mean, 6),
            "t_iid": round_or_none(self.t_iid, 3),
            "t_newey_west": round_or_none(self.t_newey_west, 3),
            "positive_pct": round_or_none(self.positive_pct, 4),
            "conclusion": self.conclusion,
            "detail": dict(sorted(self.detail.items())),
        }


def conclude(
    values: Sequence[float], *, contract: DirectionGradeContract
) -> tuple[float | None, float | None, float | None, float | None, str]:
    """(mean, t_iid, t_nw, positive_pct, conclusion) — 판정은 NW t 로만 한다."""
    if not values:
        return None, None, None, None, ARM_UNDETECTABLE
    mean = statistics.fmean(values)
    t_iid_value = iid_t(values)
    t_nw = newey_west_t(values, lag=contract.newey_west_lag)
    positive = sum(1 for value in values if value > 0) / len(values)
    if len(values) < contract.min_observations:
        return mean, t_iid_value, t_nw, positive, ARM_UNDETECTABLE
    if t_nw is None or abs(t_nw) < contract.min_abs_t:
        return mean, t_iid_value, t_nw, positive, ARM_NOT_SIGNIFICANT
    conclusion = ARM_SIGNIFICANT_POSITIVE if t_nw > 0 else ARM_SIGNIFICANT_NEGATIVE
    return mean, t_iid_value, t_nw, positive, conclusion


def rank_ic_arm(
    settlements: Sequence[ObservationSettlement], *, contract: DirectionGradeContract
) -> ArmResult:
    values = [s.rank_ic for s in settlements if s.rank_ic is not None]
    mean, t_iid_value, t_nw, positive, conclusion = conclude(values, contract=contract)
    by_size: dict[str, Any] = {}
    for bucket in SIZE_LABELS:
        bucket_values = [
            s.rank_ic_by_size.get(bucket)
            for s in settlements
            if s.rank_ic_by_size.get(bucket) is not None
        ]
        clean = [value for value in bucket_values if value is not None]
        by_size[bucket] = {
            "n_observations": len(clean),
            "mean": round_or_none(statistics.fmean(clean) if clean else None, 6),
            "t_newey_west": round_or_none(
                newey_west_t(clean, lag=contract.newey_west_lag) if clean else None, 3
            ),
        }
    return ArmResult(
        arm=ARM_RANK_IC,
        n_observations=len(values),
        required_observations=contract.min_observations,
        mean=mean,
        t_iid=t_iid_value,
        t_newey_west=t_nw,
        positive_pct=positive,
        conclusion=conclusion,
        detail={
            "metric": contract.metric,
            "basis": contract.basis,
            "horizon_days": contract.horizon_days,
            "by_size_bucket": by_size,
            "grade_mean_return": {
                label: round_or_none(
                    statistics.fmean(
                        [
                            s.grade_mean_return[label]
                            for s in settlements
                            if s.grade_mean_return.get(label) is not None
                        ]
                    )
                    if any(s.grade_mean_return.get(label) is not None for s in settlements)
                    else None,
                    6,
                )
                for label in GRADE_LABELS
            },
        },
    )


def net_excess_arm(
    settlements: Sequence[ObservationSettlement],
    *,
    contract: DirectionGradeContract,
    cost_detail: Mapping[str, Any],
) -> ArmResult:
    """비용 후 초과 단순수익 팔. ``cost_detail`` = 시장별 비용 축 서술(상수 vs 가격 함수)."""
    rows = [s for s in settlements if s.net_excess is not None and s.top_bucket_net is not None]
    values = [s.net_excess for s in rows if s.net_excess is not None]
    net_series = [s.top_bucket_net for s in rows if s.top_bucket_net is not None]
    mean, t_iid_value, t_nw, positive, conclusion = conclude(values, contract=contract)
    turnovers = [s.turnover_fraction for s in rows if s.turnover_fraction is not None]
    universe = [s.universe_equal_weight for s in rows if s.universe_equal_weight is not None]
    gross = [s.top_bucket_gross for s in rows if s.top_bucket_gross is not None]
    # 표본이 얼마든 항상 동봉한다(평균만 보고 판단하지 않게 — W6 검수 지적 ⑦).
    detail: dict[str, Any] = {
        "bucket": contract.net_excess_bucket,
        "control": contract.net_excess_control,
        **dict(cost_detail),
        "mean_turnover_fraction": round_or_none(
            statistics.fmean(turnovers) if turnovers else None, 4
        ),
        "mean_gross_pct": round_or_none(
            100.0 * statistics.fmean(gross) if gross else None, 4
        ),
        "mean_net_pct": round_or_none(
            100.0 * statistics.fmean(net_series) if net_series else None, 4
        ),
        "mean_control_pct": round_or_none(
            100.0 * statistics.fmean(universe) if universe else None, 4
        ),
        "net_max_drawdown_pct": round_or_none(max_drawdown_pct(net_series), 3),
        "net_max_consecutive_negative": max_consecutive_negative(net_series),
        "net_worst_observation_pct": round_or_none(
            100.0 * min(net_series) if net_series else None, 4
        ),
        "net_skew": round_or_none(sample_skew(net_series), 3),
    }
    return ArmResult(
        arm=ARM_NET_EXCESS,
        n_observations=len(values),
        required_observations=contract.min_observations,
        mean=mean,
        t_iid=t_iid_value,
        t_newey_west=t_nw,
        positive_pct=positive,
        conclusion=conclusion,
        detail=detail,
    )


@dataclass(frozen=True)
class GradeVerdict:
    """두 팔의 종합. ``PASS`` 여도 가중은 0 이다(승격은 owner 판정)."""

    status: str
    reason: str
    observed_observations: int
    required_observations: int
    backfilled_observations: int

    def to_dict(self) -> dict[str, Any]:
        return {
            "status": self.status,
            "reason": self.reason,
            "observed_observations": self.observed_observations,
            "required_observations": self.required_observations,
            "backfilled_observations": self.backfilled_observations,
        }


def grade_verdict(
    arms: Sequence[ArmResult],
    *,
    settlements: Sequence[ObservationSettlement],
    contract: DirectionGradeContract,
) -> GradeVerdict:
    measured = [s for s in settlements if s.status == STATUS_MEASURED]
    backfilled = sum(1 for s in measured if s.membership_basis == MEMBERSHIP_BACKFILLED)
    observed = min((arm.n_observations for arm in arms), default=0)
    if any(arm.conclusion == ARM_UNDETECTABLE for arm in arms):
        return GradeVerdict(
            status=VERDICT_UNDETECTABLE,
            reason=(
                f"관측 {observed}/{contract.min_observations} — 이 표본 크기에서는 어느 방향도 "
                "판정하지 않는다"
            ),
            observed_observations=observed,
            required_observations=contract.min_observations,
            backfilled_observations=backfilled,
        )
    failing = [arm.arm for arm in arms if arm.conclusion != ARM_SIGNIFICANT_POSITIVE]
    if failing:
        return GradeVerdict(
            status=VERDICT_FAIL,
            reason=f"두 팔 동시 통과 실패 — 미통과 팔: {', '.join(sorted(failing))}",
            observed_observations=observed,
            required_observations=contract.min_observations,
            backfilled_observations=backfilled,
        )
    return GradeVerdict(
        status=VERDICT_PASS,
        reason="두 팔 동시 통과 — 가중 승격은 별도 owner 판정",
        observed_observations=observed,
        required_observations=contract.min_observations,
        backfilled_observations=backfilled,
    )


__all__ = [
    "ARM_NET_EXCESS",
    "ARM_NOT_SIGNIFICANT",
    "ARM_RANK_IC",
    "ARM_SIGNIFICANT_NEGATIVE",
    "ARM_SIGNIFICANT_POSITIVE",
    "ARM_UNDETECTABLE",
    "BASIS_NEXT_OPEN_TO_CLOSE",
    "BLANK_SHORT_CALENDAR",
    "BLANK_TOO_FEW_ELIGIBLE",
    "CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT",
    "DROP_BAD_PRICE",
    "DROP_CORPORATE_ACTION",
    "DROP_MALFORMED_LEDGER_ROW",
    "DROP_NO_ENTRY_BAR",
    "DROP_NO_EXIT_BAR",
    "DROP_NO_NEXT_OPEN",
    "EXCLUDE_BELOW_UNIVERSE_FLOOR",
    "EXCLUDE_NOT_COMMON_STOCK",
    "EXCLUDE_NO_LOOKBACK_BAR",
    "EXCLUDE_NO_MARKET_CAP",
    "EXCLUDE_NO_OBSERVATION_BAR",
    "GRADE_LABELS",
    "MEMBERSHIP_BACKFILLED",
    "MEMBERSHIP_PIT",
    "PENDING_ENTRY_OPEN_AFTER_EXIT",
    "PENDING_HORIZON_NOT_ARRIVED",
    "PENDING_NO_ENTRY_OPEN",
    "PENDING_OBSERVATION_OFF_CALENDAR",
    "SIZE_LABELS",
    "STATUS_MEASURED",
    "STATUS_PENDING",
    "VERDICT_FAIL",
    "VERDICT_PASS",
    "VERDICT_UNDETECTABLE",
    "ArmResult",
    "CrossSection",
    "CrossSectionRow",
    "DirectionGradeContract",
    "DirectionGradeError",
    "GradeLedgerRow",
    "GradeVerdict",
    "ObservationSettlement",
    "PriceLookup",
    "SymbolForwardMeasure",
    "ValueLookup",
    "bucket_labels",
    "build_cross_section",
    "conclude",
    "cross_section_fingerprint",
    "decision_moment_utc",
    "first_open_after",
    "grade_verdict",
    "iid_t",
    "max_consecutive_negative",
    "max_drawdown_pct",
    "measure_forward_next_open_to_close",
    "membership_basis",
    "month_end_observation_dates",
    "net_excess_arm",
    "newey_west_t",
    "rank_ic_arm",
    "round_or_none",
    "sample_skew",
    "settle_cross_section",
    "winsorized_zscores",
]
