"""W6-b — 종목 **상대 방향 등급**(월말 횡단면) 생산자 + 2팔 forward 정산기.

W6 조사(``C:/tmp/w6_direction``)는 "이 종목이 앞으로 오르는가"를 지수 축에서 물으면 보유 피처로
기저율을 못 이긴다는 것(KOSPI/KOSDAQ x h=1/5/21 전부 BSS <= 0)과, **같은 날 또래 대비 상대
순위**에는 월 rank-IC 가 실재한다는 것을 함께 보여줬다. W6 quant 적대검수(``C:/tmp/w6_review``)는
그 크기가 부풀려졌음을 특정했다 — 정직축(KR 보통주·CA 제외)에서 IC 0.0955(NW t 9.2)이지만
**롱온리 비용 후 초과수익은 -0.016%p(t -0.08)** 였고(그 IC 의 상당분이 ``vol_20`` 역변동성
정렬 아티팩트), 단순수익 5분위는 Q5 < Q3 였다. 즉 "동결 계약(rank-IC t>=2)을 12배 통과하면서
실현 알파는 0" 인 구간이 실재한다.

그래서 이 모듈의 계약은 **두 팔을 동시에** 요구한다(검수 F19 수리):

1. rank-IC(Spearman · +21거래일 · ``NEXT_OPEN_TO_CLOSE`` · 관측단위 MONTH)
2. **비용 후 초과 단순수익** — 상위 분위(Q5) 등가중 vs **같은 날 유니버스 등가중**, 왕복 비용은
   저장소 SSOT(:data:`trade.shared.quant.cost_model.DEFAULT_ROUND_TRIP_PCT`)를 회전율에 곱해 뺀다.

둘 다 최소 관측 24개월을 채우고 |t| >= 2 로 양(+)일 때만 ``PASS`` 다. 하나라도 미달이면 등급은
계속 표시·측정 전용이고 **가중은 0** 이다(랭킹·사이징·진입 무영향). MDD·최대 연속손실·최악월·
skew 는 표본이 얼마든 **항상** 함께 낸다(검수 지적 ⑦ — 평균만 보고 판단하지 않게).

## 무엇을 내지 않는가 (어휘 계약)

이 축은 0~1 스케일의 숫자 예보를 내지 않는다. 산출은 ``Q1``~``Q5`` 등급(같은 날 횡단면 분위)과
``S1``~``S5`` 규모 구간뿐이고, "오른다" 류 단정 어휘도 발행 payload 어디에도 넣지 않는다(회귀 락
= ``tests/unit/test_stock_direction_grade.py`` 의 어휘 감사 — 모듈의 **문자열 리터럴**과 실제 산출
JSON 을 둘 다 훑는다). 이유는 검수 결론 그대로다: 5분위 단조는 로그-상대 지표의 아티팩트였고
단순수익 축에서는 사라졌다 — 그런 축을 숫자 예보로 포장하면 없는 정밀도를 발행하는 것이다.

## 피처 (사전 등록 · 결과를 보고 바꾸지 않는다)

검수의 단일 피처 IC 표(``review_tables.json`` → ``table_E``)에서 증분 정보가 확인된 축만 남겼다:
``mom_63``(IC -0.0617 · t -5.8) · ``mom_21``(-0.0512 · -5.2) · ``rev_5``(-0.0309 · -3.8). 전부
부호가 음(-)이라 이 조합은 **역행(단기 반전) prior** 이지 추세 추종이 아니다 — 가중을 -1 로 고정해
그 사실을 코드에 명시한다. ``vol_20``(단독 IC 0.0915)은 **직접 투입하지 않는다**: 그 축은 저변동
종목을 위로 정렬해 로그-상대 지표를 부풀리고 단순수익에서는 사라진다(검수 table_F). 같은 이유로
``log_turnover``·``amihud``(유동성 축)도 넣지 않는다.

피처 목록·정규화(±3 winsorized 횡단면 z)·가중·유니버스 임계는 :class:`StockDirectionGradeContract`
에 상수로 동결되고 **관측 원장의 매 행에 같이 실린다**. 바꾸려면 ``revision`` 을 올려야 하고, 그
순간 새 축이라 관측이 처음부터 다시 쌓인다(사후 지표 갈아타기 원천 차단 — ``candidate_grade_
forward`` 와 같은 규율).

## 가격축 = 저장소 SSOT (연구 스크립트의 아카이브를 쓰지 않는다)

조사 스크립트는 로컬 아카이브의 원주가를 "수정주가"라 주석했다(거짓). 프로덕션인 이 모듈은
per-date 일봉 캐시(:class:`trade.observe.providers.krx_ohlcv_cache.MarketOhlcvCache`)의
``history_fetch`` 만 쓴다 — 조정기준이 확정적으로 섞인 series 와 KR 일일제한(±31%) 초과 갭
series 를 그 판독기가 이미 omit 하므로, 이 모듈은 **두 번째 CA 임계를 만들지 않는다**. 검수 지시의
``|Δlog| > 0.27`` 대칭 컷은 채택하지 않았다: ``log(0.70) = -0.357`` 이라 그 컷은 **합법 하한가
(-30%)를 전부 CA 로 오판**하고 상한가(+30% = +0.262)는 통과시켜, 2026-08-04 에 이미 수리된
"패자만 표본에서 사라지는 방향성 편향"(``krx_ohlcv_cache._KR_DAILY_LIMIT_UP_RATIO`` 주석)을
되살린다. 대신 등급별 탈락 수를 정산 리포트에 항상 실어 탈락의 방향성이 보이게 한다.

## 유니버스 = KR 보통주 (ETF/ETN/펀드/리츠/우선주 제외)

멤버십 SSOT = KIS 종목 마스터 파생 밸류 스냅샷(``kis_value_master.json`` — 그룹코드 ``ST`` 만
남긴 파싱 결과라 ETF/ETN/펀드/리츠가 이미 빠져 있다). 그 위에 **보통주 코드 규약**(6자리 숫자 ·
끝자리 ``0``)으로 우선주를 뺀다 — 실측 2026-09-05 스냅샷 2,716행 중 끝자리 5/7/9/K/L 이 114행
(``하이트진로2우B``·``유한양행우`` 등)이고 이들은 같은 기업의 다른 주식이라 횡단면에 두면 같은
사건이 두 번 관측된다. 거래 자격 임계는 **측정 유니버스 SSOT**(:data:`trade.observe.providers.
krx_universe.KR_MEASUREMENT_MIN_MARKET_CAP_KRW` / ``..._TURNOVER_KRW``)를 그대로 쓴다(조사가 쓴
"20일 중앙 거래대금 3억"은 이 저장소의 임계가 아니라 스크립트 상수였다 — 재사용하지 않는다).

**as-of 정직성**: 밸류 마스터는 **오늘자 멤버십**이다. 관측일 당일에 등록된 행은 PIT 지만,
캐시에 남아 있는 과거 월말을 소급 등록하면 그 시점에 상장돼 있다가 사라진 종목이 빠진다
(생존편향). 그래서 관측마다 ``membership_basis`` 를 ``PIT_AT_OBSERVATION`` /
``BACKFILLED_SNAPSHOT`` 으로 각인하고 리포트가 그 수를 그대로 낸다 — 소급분이 섞인 표본에서
나온 수치를 PIT 표본처럼 읽지 않게 하는 것이 목적이다.

## 원장이 먼저다 (리포트는 파생)

관측(관측일·심볼·등급·규모 구간·revision·피처 지문)은 append-only JSONL 에 **한 관측일 = 한 줄**로
쌓인다(:func:`trade.shared.paths.stock_direction_grade_ledger_path`). 일봉 캐시는 보존 창이 있어
오래된 날짜가 사라질 수 있는데 리포트만 두면 그때 이미 잰 관측이 조용히 증발한다. 정산은 지평이
도래한 관측만 계산하고 나머지는 ``PENDING`` 으로 남긴다.

가중 0 · 주문 무접촉 · 네트워크 0(캐시 판독 전용).
"""
from __future__ import annotations

import hashlib
import json
import math
import statistics
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from trade.learn.measurement.candidate_grade_forward import first_open_after
from trade.learn.measurement.core_screen_forward import (
    BASIS_NEXT_OPEN_TO_CLOSE,
    DROP_BAD_PRICE,
    DROP_CORPORATE_ACTION,
    STATUS_MEASURED,
    STATUS_PENDING,
    PriceLookup,
    measure_symbol_forward,
)
from trade.observe.providers.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    TURNOVER_SOURCE_BAR,
    TURNOVER_SOURCE_OFFICIAL,
    passes_kr_universe,
)
from trade.shared.market_session import KR_SESSION_COMPLETE
from trade.shared.paths import (
    stock_direction_grade_ledger_path,
    stock_direction_grade_report_path,
)
from trade.shared.quant.cost_model import DEFAULT_ROUND_TRIP_PCT
from trade.shared.quant.information_coefficient import spearman_ic
from trade.shared.quant.risk_metrics import max_drawdown, returns_to_equity
from trade.shared.utils.atomic_json import append_jsonl, read_jsonl, write_json

STOCK_DIRECTION_GRADE_SCHEMA = "stock_direction_grade.v1"
STOCK_DIRECTION_GRADE_REPORT_SCHEMA = "stock_direction_grade_forward.v1"

_KST = ZoneInfo("Asia/Seoul")

#: 등급 라벨(같은 날 횡단면 분위 · Q5 = 점수 상위 20%). 순서가 곧 계약이다.
GRADE_LABELS: tuple[str, ...] = ("Q1", "Q2", "Q3", "Q4", "Q5")
#: 규모 구간(같은 날 시가총액 분위 · S5 = 대형). 등급과 **별 축**이다(병기용).
SIZE_LABELS: tuple[str, ...] = ("S1", "S2", "S3", "S4", "S5")

#: 2팔 중 2번째의 대조군. ``candidate_schema.CONTROL_SAME_SCAN_PEERS``(같은 스캔의 태그 없는
#: 후보)를 쓰지 않는 이유: 이 축에는 스캔 파일이 없고 모집단이 **그 날 자격을 만족한 유니버스
#: 전체**다. 라벨을 빌려 쓰면 계산과 이름이 어긋난다(라벨 = 계산 규율).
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


class StockDirectionGradeError(ValueError):
    """등급 축 계약 위반. 조용한 강등 대신 fail-loud."""


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 사전 등록 계약
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class StockDirectionGradeContract:
    """결과를 보기 전에 고정하는 계약. 이 dict 가 관측 원장의 매 행에 같이 실린다.

    ``features`` = ``(이름, 되돌아보는 거래일 수, 가중)``. 값은 ``log(종가_t / 종가_{t-n})`` 이고
    가중이 음(-)인 것은 검수 단일 피처 IC 표의 부호를 그대로 옮긴 것이다(추세 추종 아님).
    """

    revision: str = "sdg.r1"
    features: tuple[tuple[str, int, float], ...] = (
        ("mom_63", 63, -1.0),
        ("mom_21", 21, -1.0),
        ("rev_5", 5, -1.0),
    )
    winsor_z_limit: float = 3.0
    grade_buckets: int = 5
    size_buckets: int = 5
    min_cross_section: int = 50
    min_market_cap_krw: float = KR_MEASUREMENT_MIN_MARKET_CAP_KRW
    min_turnover_krw: float = KR_MEASUREMENT_MIN_TURNOVER_KRW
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
    round_trip_cost_pct: float = DEFAULT_ROUND_TRIP_PCT
    #: 랭킹·사이징·진입에 들어가는 몫. 두 팔을 통과해도 자동으로 올라가지 않는다(owner 판정).
    weight: float = 0.0

    def __post_init__(self) -> None:
        if not self.features:
            raise StockDirectionGradeError("features must not be empty")
        names = [name for name, _lookback, _weight in self.features]
        if len(set(names)) != len(names):
            raise StockDirectionGradeError(f"duplicate feature name in {names}")
        for name, lookback, weight in self.features:
            if lookback < 1:
                raise StockDirectionGradeError(f"{name}: lookback must be >= 1")
            if not (math.isfinite(weight) and weight != 0.0):
                raise StockDirectionGradeError(f"{name}: weight must be finite and non-zero")
        if self.grade_buckets != len(GRADE_LABELS) or self.size_buckets != len(SIZE_LABELS):
            raise StockDirectionGradeError("bucket count must match the label vocabulary")
        if self.min_cross_section < self.grade_buckets:
            raise StockDirectionGradeError("min_cross_section must cover every bucket")
        if self.basis != BASIS_NEXT_OPEN_TO_CLOSE:
            raise StockDirectionGradeError(f"basis must stay {BASIS_NEXT_OPEN_TO_CLOSE} (동결 계약)")
        if self.net_excess_bucket not in GRADE_LABELS:
            raise StockDirectionGradeError(f"unknown bucket {self.net_excess_bucket!r}")
        if self.weight != 0.0:
            raise StockDirectionGradeError(
                "weight must stay 0 — 측정 전 가중 부여 금지(가중은 owner 판정으로만 움직인다)"
            )

    @property
    def max_lookback(self) -> int:
        return max(lookback for _name, lookback, _weight in self.features)

    @property
    def feature_names(self) -> tuple[str, ...]:
        return tuple(name for name, _lookback, _weight in self.features)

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
            "min_market_cap_krw": self.min_market_cap_krw,
            "min_turnover_krw": self.min_turnover_krw,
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
            "round_trip_cost_pct": self.round_trip_cost_pct,
            "weight": self.weight,
        }


CONTRACT = StockDirectionGradeContract()


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 관측 격자 · 순수 통계
# ══════════════════════════════════════════════════════════════════════════════════════


def month_end_observation_dates(calendar: Sequence[str]) -> tuple[str, ...]:
    """캐시된 거래일 목록 → **닫힌 달의 마지막 거래일**(KST 월말 거래일) 목록.

    거래일 문자열은 이미 거래소 로컬(KST) 날짜라 UTC 라벨링 오류가 개입할 자리가 없다(조사
    스크립트가 UTC epoch 로 달을 라벨링해 격자가 어긋났던 지점). 마지막 달은 **아직 닫히지
    않았으므로 제외**한다 — 진행 중인 달의 중간 거래일을 월말로 등록하면 격자가 오염된다.
    """
    last_of_month: dict[str, str] = {}
    for date in sorted(calendar):
        if len(date) != 8 or not date.isdigit():
            raise StockDirectionGradeError(f"calendar date must be YYYYMMDD, got {date!r}")
        last_of_month[date[:6]] = date
    months = sorted(last_of_month)
    return tuple(last_of_month[month] for month in months[:-1])


def decision_moment_utc(observation_date: str) -> str:
    """관측일의 **결정 시각**(그 날 일봉이 확정되는 15:30 KST)을 UTC ISO 로.

    이 시각이 look-ahead 잠금의 입력이다(:func:`candidate_grade_forward.first_open_after` 재사용):
    그날 시가는 이미 지나갔으므로 진입가는 **다음 거래일 시가**가 된다.
    """
    day = datetime.strptime(observation_date, "%Y%m%d").date()
    return datetime.combine(day, KR_SESSION_COMPLETE, tzinfo=_KST).astimezone(UTC).isoformat()


def is_kr_common_stock(symbol: str) -> bool:
    """KR **보통주** 종목코드 규약(6자리 숫자 · 끝자리 0). 우선주(5/7/9/K/L)는 False.

    ETF/ETN/펀드/리츠는 여기까지 오지 않는다 — 멤버십 소스인 KIS 마스터 파싱이 그룹코드 ``ST``
    만 남기기 때문이다(``kis_sector_master.parse_master_mst``). 이 함수는 그 위에서 **같은 기업의
    다른 주식**(우선주)만 걸러낸다.
    """
    return len(symbol) == 6 and symbol.isdigit() and symbol.endswith("0")


def winsorized_zscores(values: Sequence[float], *, limit: float) -> list[float]:
    """횡단면 z(평균/표준편차)를 ±``limit`` 로 자른 값. 분산 0 이면 전부 0.0(사실).

    자르는 이유: KR 월간 수익 분포는 꼬리가 두꺼워 한두 종목이 z 를 통째로 끌고 간다. 자르지
    않으면 그 종목이 등급 경계를 혼자 정한다.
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
        raise StockDirectionGradeError("values/symbols length mismatch")
    n = len(values)
    buckets = len(labels)
    if n < buckets:
        raise StockDirectionGradeError(f"need >= {buckets} rows to bucket, got {n}")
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


def _round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


def _sample_skew(values: Sequence[float]) -> float | None:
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


def _max_consecutive_negative(values: Sequence[float]) -> int:
    worst = 0
    run = 0
    for value in values:
        run = run + 1 if value < 0 else 0
        worst = max(worst, run)
    return worst


def _max_drawdown_pct(returns: Sequence[float]) -> float | None:
    """단순수익 시계열의 최대 낙폭(%). -100% 이하 구간이 있으면 None(곡선 정의 불가)."""
    if not returns:
        return None
    if any(value <= -1.0 for value in returns):
        return None
    curve = returns_to_equity(returns, include_start=True)
    return -100.0 * max_drawdown(curve)


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 관측 생산
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class UniverseMember:
    """멤버십 1행(마스터 파생) — 심볼과 소속 시장만. 값은 관측일 캐시에서 온다."""

    symbol: str
    board: str = ""


@dataclass(frozen=True)
class GradeRow:
    """한 종목·한 관측일의 등급 행. 원장에 그대로 실린다."""

    symbol: str
    score: float
    grade: str
    size_bucket: str
    market_cap_krw: float
    turnover_krw: float
    turnover_source: str
    features: Mapping[str, float]

    def __post_init__(self) -> None:
        if self.grade not in GRADE_LABELS:
            raise StockDirectionGradeError(f"unknown grade {self.grade!r}")
        if self.size_bucket not in SIZE_LABELS:
            raise StockDirectionGradeError(f"unknown size bucket {self.size_bucket!r}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "score": round(self.score, 6),
            "grade": self.grade,
            "size_bucket": self.size_bucket,
            "market_cap_krw": self.market_cap_krw,
            "turnover_krw": self.turnover_krw,
            "turnover_source": self.turnover_source,
            "features": {name: round(value, 6) for name, value in sorted(self.features.items())},
        }


@dataclass(frozen=True)
class Observation:
    """한 관측일(월말 거래일)의 전 등급 행 + 왜 빠졌는지. 원장 한 줄 = 이 객체 하나."""

    observation_date: str
    decision_at_utc: str
    contract: StockDirectionGradeContract
    membership_as_of: str
    membership_basis: str
    universe_master_rows: int
    cache_symbol_count: int = 0
    rows: tuple[GradeRow, ...] = ()
    excluded: Mapping[str, int] = field(default_factory=dict)
    blank_reason: str = ""

    def __post_init__(self) -> None:
        if self.membership_basis not in (MEMBERSHIP_PIT, MEMBERSHIP_BACKFILLED):
            raise StockDirectionGradeError(f"unknown membership basis {self.membership_basis!r}")
        if not self.rows and not self.blank_reason:
            raise StockDirectionGradeError("빈 관측은 사유를 들고 있어야 한다")

    @property
    def fingerprint(self) -> str:
        """등급 배정의 지문 — 같은 revision·같은 관측일이 같은 결과였는지 사후 대조용."""
        payload = json.dumps(
            [[row.symbol, row.grade, row.size_bucket, round(row.score, 6)] for row in self.rows],
            ensure_ascii=False,
            sort_keys=True,
        )
        return "sha256:" + hashlib.sha256(payload.encode("utf-8")).hexdigest()

    def grade_counts(self) -> dict[str, int]:
        return {label: sum(1 for row in self.rows if row.grade == label) for label in GRADE_LABELS}

    def to_record(self, *, registered_at_utc: str) -> dict[str, Any]:
        return {
            "schema": STOCK_DIRECTION_GRADE_SCHEMA,
            "revision": self.contract.revision,
            "observation_date": self.observation_date,
            "decision_at_utc": self.decision_at_utc,
            "registered_at_utc": registered_at_utc,
            "membership_as_of": self.membership_as_of,
            "membership_basis": self.membership_basis,
            "contract": self.contract.to_dict(),
            "universe": {
                "master_rows": self.universe_master_rows,
                "cache_symbol_count": self.cache_symbol_count,
                "eligible": len(self.rows),
                "excluded": dict(sorted(self.excluded.items())),
                "grade_counts": self.grade_counts(),
            },
            "fingerprint": self.fingerprint,
            "blank_reason": self.blank_reason,
            "rows": [row.to_dict() for row in self.rows],
        }


def _membership_basis(membership_as_of: str, observation_date: str) -> str:
    return MEMBERSHIP_PIT if membership_as_of == observation_date else MEMBERSHIP_BACKFILLED


def build_observation(
    observation_date: str,
    *,
    calendar: Sequence[str],
    universe: Sequence[UniverseMember],
    price_lookup: PriceLookup,
    official_values: Callable[[str, str], tuple[float, float]],
    membership_as_of: str,
    cache_symbol_count: int = 0,
    contract: StockDirectionGradeContract = CONTRACT,
) -> Observation:
    """한 월말 거래일의 등급 횡단면(순수 — I/O 는 주입된 두 콜러블뿐).

    look-ahead 잠금: 피처 창은 ``[calendar[i - max_lookback], observation_date]`` 이고 그 구간 밖의
    봉은 **요청조차 하지 않는다**. 되돌아보는 지점은 심볼의 자체 배열 인덱스가 아니라 **거래일
    캘린더 날짜**로 잡는다 — 거래정지로 봉이 빠진 종목이 자기 배열로 63칸 되돌아가면 남들보다 더
    먼 과거를 보게 되고, 그 창 차이가 곧 점수 차이가 된다.
    """
    dates = list(calendar)
    if observation_date not in dates:
        raise StockDirectionGradeError(
            f"observation date {observation_date} not in calendar — 캐시 밖 날짜로 등급을 만들지 않는다"
        )
    base = {
        "observation_date": observation_date,
        "decision_at_utc": decision_moment_utc(observation_date),
        "contract": contract,
        "membership_as_of": membership_as_of,
        "membership_basis": _membership_basis(membership_as_of, observation_date),
        "universe_master_rows": len(universe),
        "cache_symbol_count": cache_symbol_count,
    }
    index = dates.index(observation_date)
    if index < contract.max_lookback:
        return Observation(**base, blank_reason=BLANK_SHORT_CALENDAR)

    window_start = dates[index - contract.max_lookback]
    lookback_dates = {name: dates[index - lookback] for name, lookback, _w in contract.features}
    excluded: dict[str, int] = {}

    def drop(reason: str) -> None:
        excluded[reason] = excluded.get(reason, 0) + 1

    symbols: list[str] = []
    raw_features: dict[str, list[float]] = {name: [] for name in contract.feature_names}
    caps: list[float] = []
    turnovers: list[float] = []
    sources: list[str] = []
    for member in sorted(universe, key=lambda m: m.symbol):
        symbol = member.symbol
        if not is_kr_common_stock(symbol):
            drop(EXCLUDE_NOT_COMMON_STOCK)
            continue
        bars = price_lookup(window_start, observation_date, symbol)
        if not bars:
            # 빈 시퀀스 = 이력 없음 또는 조정기준 혼합/CA 갭(판독기가 통째로 비운다).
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
        values: dict[str, float] = {}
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
            values[name] = math.log(observation_bar.close / past.close)
        if rejected:
            continue
        turnover, cap = official_values(observation_date, symbol)
        source = TURNOVER_SOURCE_OFFICIAL
        if not (math.isfinite(turnover) and turnover > 0.0):
            # 공식 체결대금이 없는 날짜(구 소스)는 종가x거래량 근사로 채우되 계보를 각인한다
            # (krx_universe 정직성 ① 과 같은 규약 — 근사는 상향 편향이 있다).
            turnover = observation_bar.close * observation_bar.volume
            source = TURNOVER_SOURCE_BAR
        if not (math.isfinite(cap) and cap > 0.0):
            drop(EXCLUDE_NO_MARKET_CAP)
            continue
        if not passes_kr_universe(
            market_cap_krw=cap,
            turnover_krw=turnover,
            min_market_cap=contract.min_market_cap_krw,
            min_turnover=contract.min_turnover_krw,
        ):
            drop(EXCLUDE_BELOW_UNIVERSE_FLOOR)
            continue
        symbols.append(symbol)
        for name in contract.feature_names:
            raw_features[name].append(values[name])
        caps.append(float(cap))
        turnovers.append(float(turnover))
        sources.append(source)

    if len(symbols) < contract.min_cross_section:
        return Observation(
            **base,
            excluded=excluded,
            blank_reason=(
                f"{BLANK_TOO_FEW_ELIGIBLE} (자격 {len(symbols)} < {contract.min_cross_section})"
            ),
        )

    zscores = {
        name: winsorized_zscores(raw_features[name], limit=contract.winsor_z_limit)
        for name in contract.feature_names
    }
    weight_sum = sum(abs(weight) for _name, _lookback, weight in contract.features)
    scores = [
        sum(weight * zscores[name][i] for name, _lookback, weight in contract.features) / weight_sum
        for i in range(len(symbols))
    ]
    grades = bucket_labels(scores, symbols, GRADE_LABELS)
    sizes = bucket_labels(caps, symbols, SIZE_LABELS)
    rows = tuple(
        GradeRow(
            symbol=symbol,
            score=scores[i],
            grade=grades[symbol],
            size_bucket=sizes[symbol],
            market_cap_krw=caps[i],
            turnover_krw=turnovers[i],
            turnover_source=sources[i],
            features={name: raw_features[name][i] for name in contract.feature_names},
        )
        for i, symbol in enumerate(symbols)
    )
    return Observation(**base, rows=rows, excluded=excluded)


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 등록 원장(append-only)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class LedgerRow:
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


def registered_observation_dates(ledger_path: str | Path, *, revision: str) -> set[str]:
    """원장에 이미 있는 (해당 revision) 관측일 집합 — 재등록 방지."""
    return {
        str(record.get("observation_date"))
        for record in read_jsonl(ledger_path)
        if isinstance(record, dict) and record.get("revision") == revision
    }


def register_observation(
    observation: Observation, *, ledger_path: str | Path, registered_at_utc: str
) -> bool:
    """관측 1건을 원장에 append. 빈 관측(사유만 있는 것)은 **등록하지 않는다**.

    같은 (관측일, revision) 이 이미 있으면 아무것도 하지 않는다 — 원장은 append-only 라 덮어쓰기가
    없고, 재등록은 같은 관측을 두 번 세게 만든다(표본 위조).
    """
    if not observation.rows:
        return False
    if observation.observation_date in registered_observation_dates(
        ledger_path, revision=observation.contract.revision
    ):
        return False
    append_jsonl(ledger_path, observation.to_record(registered_at_utc=registered_at_utc))
    return True


def load_ledger(ledger_path: str | Path, *, revision: str | None = None) -> tuple[LedgerRow, ...]:
    """원장 판독 → 관측일 오름차순 :class:`LedgerRow`. 구/타 revision 은 걸러낸다."""
    out: list[LedgerRow] = []
    for record in read_jsonl(ledger_path):
        if not isinstance(record, dict):
            continue
        if record.get("schema") != STOCK_DIRECTION_GRADE_SCHEMA:
            continue
        if revision is not None and record.get("revision") != revision:
            continue
        contract = record.get("contract")
        rows = record.get("rows")
        if not isinstance(contract, dict) or not isinstance(rows, list):
            continue
        out.append(
            LedgerRow(
                observation_date=str(record.get("observation_date") or ""),
                decision_at_utc=str(record.get("decision_at_utc") or ""),
                revision=str(record.get("revision") or ""),
                membership_basis=str(record.get("membership_basis") or ""),
                contract=contract,
                rows=tuple(row for row in rows if isinstance(row, dict)),
                blank_reason=str(record.get("blank_reason") or ""),
            )
        )
    return tuple(sorted(out, key=lambda row: row.observation_date))


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 정산(2팔)
# ══════════════════════════════════════════════════════════════════════════════════════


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

    def __post_init__(self) -> None:
        if self.status not in (STATUS_MEASURED, STATUS_PENDING):
            raise StockDirectionGradeError(f"unknown status {self.status!r}")
        if self.status == STATUS_PENDING and not self.pending_reason:
            raise StockDirectionGradeError("PENDING must carry a reason")

    def to_dict(self) -> dict[str, Any]:
        return {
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
            "rank_ic": _round_or_none(self.rank_ic, 6),
            "rank_ic_by_size": {
                bucket: _round_or_none(value, 6)
                for bucket, value in sorted(self.rank_ic_by_size.items())
            },
            "grade_mean_return": {
                grade: _round_or_none(value, 6)
                for grade, value in sorted(self.grade_mean_return.items())
            },
            "top_bucket_gross": _round_or_none(self.top_bucket_gross, 6),
            "top_bucket_net": _round_or_none(self.top_bucket_net, 6),
            "universe_equal_weight": _round_or_none(self.universe_equal_weight, 6),
            "net_excess": _round_or_none(self.net_excess, 6),
            "turnover_fraction": _round_or_none(self.turnover_fraction, 4),
        }


def settle_observation(
    ledger_row: LedgerRow,
    *,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    previous_top_bucket: frozenset[str] | None,
    cost_round_trip_pct: float,
) -> tuple[ObservationSettlement, frozenset[str] | None]:
    """관측 1건 정산 + 다음 관측이 쓸 상위 분위 명단(회전율 계산용).

    진입가는 **결정 시각 이후 처음 열리는 세션의 시가**다(:func:`first_open_after` 재사용 —
    look-ahead 잠금 SSOT). 종료일은 ``관측일 + horizon`` 거래일의 종가다.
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
    open_date = first_open_after(ledger_row.decision_at_utc, dates[index:])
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

    basis = ledger_row.basis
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
        measure = measure_symbol_forward(
            symbol,
            entry_date=date,
            next_date=open_date,
            exit_date=exit_date,
            price_lookup=price_lookup,
        )
        value = measure.returns.get(basis)
        if value is None:
            for reason in measure.reasons or ("unmeasured",):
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
    if top_gross is not None and top_names:
        if previous_top_bucket is None:
            turnover_fraction = 1.0  # 첫 관측은 전량 신규 매수다(회전율을 0 으로 깎지 않는다)
        else:
            turnover_fraction = 1.0 - len(top_names & previous_top_bucket) / len(top_names)
        top_net = top_gross - turnover_fraction * (cost_round_trip_pct / 100.0)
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
    )
    return settlement, (top_names or previous_top_bucket)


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
            "mean": _round_or_none(self.mean, 6),
            "t_iid": _round_or_none(self.t_iid, 3),
            "t_newey_west": _round_or_none(self.t_newey_west, 3),
            "positive_pct": _round_or_none(self.positive_pct, 4),
            "conclusion": self.conclusion,
            "detail": dict(sorted(self.detail.items())),
        }


def _conclude(
    values: Sequence[float], *, contract: StockDirectionGradeContract
) -> tuple[float | None, float | None, float | None, float | None, str]:
    """(mean, t_iid, t_nw, positive_pct, conclusion) — 판정은 NW t 로만 한다."""
    if not values:
        return None, None, None, None, ARM_UNDETECTABLE
    mean = statistics.fmean(values)
    t_iid = iid_t(values)
    t_nw = newey_west_t(values, lag=contract.newey_west_lag)
    positive = sum(1 for value in values if value > 0) / len(values)
    if len(values) < contract.min_observations:
        return mean, t_iid, t_nw, positive, ARM_UNDETECTABLE
    if t_nw is None or abs(t_nw) < contract.min_abs_t:
        return mean, t_iid, t_nw, positive, ARM_NOT_SIGNIFICANT
    conclusion = ARM_SIGNIFICANT_POSITIVE if t_nw > 0 else ARM_SIGNIFICANT_NEGATIVE
    return mean, t_iid, t_nw, positive, conclusion


def _rank_ic_arm(
    settlements: Sequence[ObservationSettlement], *, contract: StockDirectionGradeContract
) -> ArmResult:
    values = [s.rank_ic for s in settlements if s.rank_ic is not None]
    mean, t_iid_value, t_nw, positive, conclusion = _conclude(values, contract=contract)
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
            "mean": _round_or_none(statistics.fmean(clean) if clean else None, 6),
            "t_newey_west": _round_or_none(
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
                label: _round_or_none(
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


def _net_excess_arm(
    settlements: Sequence[ObservationSettlement], *, contract: StockDirectionGradeContract
) -> ArmResult:
    rows = [s for s in settlements if s.net_excess is not None and s.top_bucket_net is not None]
    values = [s.net_excess for s in rows if s.net_excess is not None]
    net_series = [s.top_bucket_net for s in rows if s.top_bucket_net is not None]
    mean, t_iid_value, t_nw, positive, conclusion = _conclude(values, contract=contract)
    turnovers = [s.turnover_fraction for s in rows if s.turnover_fraction is not None]
    universe = [s.universe_equal_weight for s in rows if s.universe_equal_weight is not None]
    gross = [s.top_bucket_gross for s in rows if s.top_bucket_gross is not None]
    # 표본이 얼마든 항상 동봉한다(평균만 보고 판단하지 않게 — 검수 지적 ⑦).
    detail: dict[str, Any] = {
        "bucket": contract.net_excess_bucket,
        "control": contract.net_excess_control,
        "round_trip_cost_pct": contract.round_trip_cost_pct,
        "mean_turnover_fraction": _round_or_none(
            statistics.fmean(turnovers) if turnovers else None, 4
        ),
        "mean_gross_pct": _round_or_none(
            100.0 * statistics.fmean(gross) if gross else None, 4
        ),
        "mean_net_pct": _round_or_none(
            100.0 * statistics.fmean(net_series) if net_series else None, 4
        ),
        "mean_control_pct": _round_or_none(
            100.0 * statistics.fmean(universe) if universe else None, 4
        ),
        "net_max_drawdown_pct": _round_or_none(_max_drawdown_pct(net_series), 3),
        "net_max_consecutive_negative": _max_consecutive_negative(net_series),
        "net_worst_observation_pct": _round_or_none(
            100.0 * min(net_series) if net_series else None, 4
        ),
        "net_skew": _round_or_none(_sample_skew(net_series), 3),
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


def _verdict(
    arms: Sequence[ArmResult],
    *,
    settlements: Sequence[ObservationSettlement],
    contract: StockDirectionGradeContract,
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


@dataclass(frozen=True)
class StockDirectionGradeReport:
    """원장에서 전량 재생되는 정산 리포트(원장이 아니다 — 매 실행에서 통째로 다시 쓴다)."""

    generated_at_utc: str
    market: str
    contract: StockDirectionGradeContract
    settlements: tuple[ObservationSettlement, ...]
    arms: tuple[ArmResult, ...]
    verdict: GradeVerdict
    ledger_rows: int = 0

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": STOCK_DIRECTION_GRADE_REPORT_SCHEMA,
            "generated_at_utc": self.generated_at_utc,
            "market": self.market,
            "contract": self.contract.to_dict(),
            "ledger_rows": self.ledger_rows,
            "measured_observations": sum(
                1 for s in self.settlements if s.status == STATUS_MEASURED
            ),
            "pending_observations": sum(
                1 for s in self.settlements if s.status == STATUS_PENDING
            ),
            "arms": [arm.to_dict() for arm in self.arms],
            "verdict": self.verdict.to_dict(),
            "observations": [s.to_dict() for s in self.settlements],
        }


def build_report(
    ledger_rows: Sequence[LedgerRow],
    *,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    generated_at_utc: str,
    market: str = "KR",
    contract: StockDirectionGradeContract = CONTRACT,
) -> StockDirectionGradeReport:
    """원장 전량 → 관측별 정산 + 2팔 축적 + 종합 판정."""
    settlements: list[ObservationSettlement] = []
    previous_top: frozenset[str] | None = None
    for row in sorted(ledger_rows, key=lambda r: r.observation_date):
        settlement, previous_top = settle_observation(
            row,
            calendar=calendar,
            price_lookup=price_lookup,
            previous_top_bucket=previous_top,
            cost_round_trip_pct=float(
                row.contract.get("round_trip_cost_pct", contract.round_trip_cost_pct)
            ),
        )
        settlements.append(settlement)
    measured = [s for s in settlements if s.status == STATUS_MEASURED]
    arms = (
        _rank_ic_arm(measured, contract=contract),
        _net_excess_arm(measured, contract=contract),
    )
    return StockDirectionGradeReport(
        generated_at_utc=generated_at_utc,
        market=market,
        contract=contract,
        settlements=tuple(settlements),
        arms=arms,
        verdict=_verdict(arms, settlements=settlements, contract=contract),
        ledger_rows=len(ledger_rows),
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. I/O 진입점(워커 슬롯이 부르는 한 함수)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class GradeRebuild:
    """실행 결과 — 새로 등록한 관측 수 · 리포트 · 기록 경로."""

    report: StockDirectionGradeReport
    report_path: Path
    ledger_path: Path
    registered: tuple[str, ...] = ()
    skipped: Mapping[str, str] = field(default_factory=dict)

    @property
    def measured_observations(self) -> int:
        return sum(1 for s in self.report.settlements if s.status == STATUS_MEASURED)

    @property
    def pending_observations(self) -> int:
        return sum(1 for s in self.report.settlements if s.status == STATUS_PENDING)


def settle_stock_direction_grade(
    *,
    generated_at_utc: str,
    state_dir: str | Path | None = None,
    learning_dir: str | Path | None = None,
    contract: StockDirectionGradeContract = CONTRACT,
) -> GradeRebuild:
    """월말 관측 등록(미등록분) + 원장 전량 정산 → 리포트 기록. 네트워크 0 · 주문 0.

    캐시에 남아 있는 과거 월말은 **소급 등록**된다(등급 산출은 관측일 이하 봉만 쓰므로 결정론적
    으로 재현된다). 다만 멤버십은 오늘자 마스터라 소급분에 생존편향이 있고, 그 사실은 관측마다
    ``membership_basis`` 로 각인돼 리포트 판정에 함께 실린다.
    """
    from trade.observe.providers.kis_sector_master import load_value_master_cache
    from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache
    from trade.shared.paths import kis_value_master_cache_path, market_ohlcv_cache_dir

    ledger_path = Path(stock_direction_grade_ledger_path(learning_dir))
    report_path = Path(stock_direction_grade_report_path(learning_dir))
    cache = MarketOhlcvCache(market_ohlcv_cache_dir(state_dir), ("KR",), prefix="KR")
    calendar = cache.load_cached_trading_days()
    snapshot = load_value_master_cache(kis_value_master_cache_path(state_dir))

    registered: list[str] = []
    skipped: dict[str, str] = {}
    if snapshot is None:
        skipped["*"] = "KIS 밸류 마스터 부재 — 멤버십 없이 등급을 만들지 않는다"
    else:
        universe = tuple(
            UniverseMember(symbol=code, board=row.market)
            for code, row in snapshot.rows.items()
            if row.market in ("KOSPI", "KOSDAQ")
        )
        already = registered_observation_dates(ledger_path, revision=contract.revision)
        for observation_date in month_end_observation_dates(calendar):
            if observation_date in already:
                continue
            envelope = cache.envelope(observation_date)
            observation = build_observation(
                observation_date,
                calendar=calendar,
                universe=universe,
                price_lookup=cache.history_fetch,
                official_values=cache.official_values,
                membership_as_of=snapshot.asof,
                cache_symbol_count=0 if envelope is None else envelope.symbol_count,
                contract=contract,
            )
            if register_observation(
                observation, ledger_path=ledger_path, registered_at_utc=generated_at_utc
            ):
                registered.append(observation_date)
            else:
                skipped[observation_date] = observation.blank_reason or "이미 등록된 관측"

    report = build_report(
        load_ledger(ledger_path, revision=contract.revision),
        calendar=calendar,
        price_lookup=cache.history_fetch,
        generated_at_utc=generated_at_utc,
        contract=contract,
    )
    write_json(report_path, report.to_dict())
    return GradeRebuild(
        report=report,
        report_path=report_path,
        ledger_path=ledger_path,
        registered=tuple(registered),
        skipped=skipped,
    )


def read_report(path: str | Path) -> dict[str, Any] | None:
    """표시 소비자용 판독 — 부재·손상·다른 schema 는 None(빈 상태로 위장하지 않는다)."""
    from trade.shared.utils.atomic_json import JsonStateRead, read_json_state

    raw = read_json_state(Path(path))
    if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
        return None
    if not isinstance(raw, dict) or raw.get("schema") != STOCK_DIRECTION_GRADE_REPORT_SCHEMA:
        return None
    return raw


__all__ = [
    "ARM_NET_EXCESS",
    "ARM_NOT_SIGNIFICANT",
    "ARM_RANK_IC",
    "ARM_SIGNIFICANT_NEGATIVE",
    "ARM_SIGNIFICANT_POSITIVE",
    "ARM_UNDETECTABLE",
    "CONTRACT",
    "CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT",
    "GRADE_LABELS",
    "MEMBERSHIP_BACKFILLED",
    "MEMBERSHIP_PIT",
    "SIZE_LABELS",
    "STOCK_DIRECTION_GRADE_REPORT_SCHEMA",
    "STOCK_DIRECTION_GRADE_SCHEMA",
    "VERDICT_FAIL",
    "VERDICT_PASS",
    "VERDICT_UNDETECTABLE",
    "ArmResult",
    "GradeRebuild",
    "GradeRow",
    "GradeVerdict",
    "LedgerRow",
    "Observation",
    "ObservationSettlement",
    "StockDirectionGradeContract",
    "StockDirectionGradeError",
    "StockDirectionGradeReport",
    "UniverseMember",
    "bucket_labels",
    "build_observation",
    "build_report",
    "decision_moment_utc",
    "is_kr_common_stock",
    "load_ledger",
    "month_end_observation_dates",
    "newey_west_t",
    "read_report",
    "register_observation",
    "registered_observation_dates",
    "settle_observation",
    "settle_stock_direction_grade",
    "winsorized_zscores",
]
