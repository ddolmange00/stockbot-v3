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

## 계산은 커널이 소유한다 (W6-g — KR/US 자매 단일 SSOT)

관측 격자·look-ahead 잠금·winsorized z·분위 경계·정산·2팔 통계·종합 판정은 이 파일이 아니라
:mod:`trade.shared.quant.direction_grade` 가 소유한다. 미장 자매(``us_trade.learn.measurement.
us_stock_direction_grade``)는 계층 경계상 ``trade.learn`` 을 import 할 수 없어서, 커널로 올리지
않으면 같은 계약을 **두 벌 구현**하게 되고 그 순간 "두 시장을 같은 계약으로 잰다"가 거짓이 된다.
이 파일에 남은 것은 **KR 축**뿐이다: 보통주 코드 규약 · KIS 밸류 마스터 멤버십 · 원화 임계와
공식 체결대금 계보 · KST 15:30 결정 시각 · 상수 왕복 비용 · 원장/리포트 I/O.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.learning.direction_grade import (
    ARM_NET_EXCESS,
    ARM_NOT_SIGNIFICANT,
    ARM_RANK_IC,
    ARM_SIGNIFICANT_NEGATIVE,
    ARM_SIGNIFICANT_POSITIVE,
    ARM_UNDETECTABLE,
    BASIS_NEXT_OPEN_TO_CLOSE,
    BLANK_SHORT_CALENDAR,
    BLANK_TOO_FEW_ELIGIBLE,
    CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT,
    DROP_BAD_PRICE,
    DROP_CORPORATE_ACTION,
    DROP_MALFORMED_LEDGER_ROW,
    EXCLUDE_BELOW_UNIVERSE_FLOOR,
    EXCLUDE_NO_LOOKBACK_BAR,
    EXCLUDE_NO_MARKET_CAP,
    EXCLUDE_NO_OBSERVATION_BAR,
    EXCLUDE_NOT_COMMON_STOCK,
    GRADE_LABELS,
    MEMBERSHIP_BACKFILLED,
    MEMBERSHIP_PIT,
    PENDING_ENTRY_OPEN_AFTER_EXIT,
    PENDING_HORIZON_NOT_ARRIVED,
    PENDING_NO_ENTRY_OPEN,
    PENDING_OBSERVATION_OFF_CALENDAR,
    SIZE_LABELS,
    STATUS_MEASURED,
    STATUS_PENDING,
    VERDICT_FAIL,
    VERDICT_PASS,
    VERDICT_UNDETECTABLE,
    ArmResult,
    DirectionGradeContract,
    DirectionGradeError,
    GradeLedgerRow,
    GradeVerdict,
    ObservationSettlement,
    PriceLookup,
    bucket_labels,
    build_cross_section,
    cross_section_fingerprint,
    grade_verdict,
    iid_t,
    membership_basis,
    month_end_observation_dates,
    net_excess_arm,
    newey_west_t,
    rank_ic_arm,
    settle_cross_section,
    winsorized_zscores,
)
from stockbot.learning.direction_grade import (
    decision_moment_utc as _decision_moment_utc,
)
from stockbot.learning.measurement.core_screen_forward import measure_symbol_forward
from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE
from stockbot.markets.kr.cost_model import DEFAULT_ROUND_TRIP_PCT
from stockbot.markets.kr.sources.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    TURNOVER_SOURCE_BAR,
    TURNOVER_SOURCE_OFFICIAL,
    passes_kr_universe,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import (
    stock_direction_grade_ledger_path,
    stock_direction_grade_report_path,
)
from stockbot.shared.utils.atomic_json import append_jsonl, read_jsonl, write_json

STOCK_DIRECTION_GRADE_SCHEMA = "stock_direction_grade.v1"
STOCK_DIRECTION_GRADE_REPORT_SCHEMA = "stock_direction_grade_forward.v1"

_KST = ZoneInfo("Asia/Seoul")

#: 계약 위반 예외 — 커널과 **같은 클래스**다(별도 계층을 만들면 호출자가 둘 다 잡아야 한다).
StockDirectionGradeError = DirectionGradeError

#: 원장·리포트에 실리는 어휘는 전부 커널 소유다. 여기서는 re-export 만 한다(리터럴 사본 금지) —
#: 위 import 목록이 곧 "이 축이 쓰는 어휘 전량"이고, ``__all__`` 이 표면 계약을 고정한다.


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 사전 등록 계약(KR 축)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class StockDirectionGradeContract(DirectionGradeContract):
    """결과를 보기 전에 고정하는 KR 계약. 시장중립 뼈대 = :class:`DirectionGradeContract`.

    ``features`` = ``(이름, 되돌아보는 거래일 수, 가중)``. 값은 ``log(종가_t / 종가_{t-n})`` 이고
    가중이 음(-)인 것은 검수 단일 피처 IC 표의 부호를 그대로 옮긴 것이다(추세 추종 아님).

    KR 이 더하는 축 3개: 원화 유니버스 임계 2종(측정 유니버스 SSOT 재사용)과 **상수** 왕복 비용
    (저장소 SSOT :data:`trade.shared.quant.cost_model.DEFAULT_ROUND_TRIP_PCT`). 미장은 주당 정액
    수수료 때문에 이 자리가 상수가 아니라 가격의 함수다 — 그래서 통화 축은 커널에 없다.
    """

    revision: str = "sdg.r1"
    features: tuple[tuple[str, int, float], ...] = (
        ("mom_63", 63, -1.0),
        ("mom_21", 21, -1.0),
        ("rev_5", 5, -1.0),
    )
    min_market_cap_krw: float = KR_MEASUREMENT_MIN_MARKET_CAP_KRW
    min_turnover_krw: float = KR_MEASUREMENT_MIN_TURNOVER_KRW
    round_trip_cost_pct: float = DEFAULT_ROUND_TRIP_PCT

    def universe_terms(self) -> dict[str, Any]:
        return {
            "min_market_cap_krw": self.min_market_cap_krw,
            "min_turnover_krw": self.min_turnover_krw,
        }

    def cost_terms(self) -> dict[str, Any]:
        return {"round_trip_cost_pct": self.round_trip_cost_pct}


CONTRACT = StockDirectionGradeContract()


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. KR 축 프리미티브
# ══════════════════════════════════════════════════════════════════════════════════════


def decision_moment_utc(observation_date: str) -> str:
    """관측일의 **결정 시각**(그 날 일봉이 확정되는 15:30 KST)을 UTC ISO 로.

    이 시각이 look-ahead 잠금의 입력이다(커널 ``first_open_after``): 그날 시가는 이미 지나갔으므로
    진입가는 **다음 거래일 시가**가 된다.
    """
    return _decision_moment_utc(observation_date, session_complete=KR_SESSION_COMPLETE, tz=_KST)


def is_kr_common_stock(symbol: str) -> bool:
    """KR **보통주** 종목코드 규약(6자리 숫자 · 끝자리 0). 우선주(5/7/9/K/L)는 False.

    ETF/ETN/펀드/리츠는 여기까지 오지 않는다 — 멤버십 소스인 KIS 마스터 파싱이 그룹코드 ``ST``
    만 남기기 때문이다(``kis_sector_master.parse_master_mst``). 이 함수는 그 위에서 **같은 기업의
    다른 주식**(우선주)만 걸러낸다.
    """
    return len(symbol) == 6 and symbol.isdigit() and symbol.endswith("0")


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
    """한 종목·한 관측일의 등급 행. 원장에 그대로 실린다(통화 라벨은 KR 원화)."""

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
        return cross_section_fingerprint(self.rows)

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
    """한 월말 거래일의 등급 횡단면(KR 축을 커널에 주입한다 — 계산은 커널 소유).

    KR 이 주입하는 것: 보통주 코드 규약 · 공식 체결대금(없으면 종가x거래량 근사 + 계보 각인) ·
    원화 유니버스 임계. look-ahead 잠금과 분위 경계는 커널이 잠근다.
    """

    def values(_date: str, symbol: str, observation_bar: DailyBar) -> tuple[float, float, str]:
        turnover, cap = official_values(_date, symbol)
        source = TURNOVER_SOURCE_OFFICIAL
        if not (math.isfinite(turnover) and turnover > 0.0):
            # 공식 체결대금이 없는 날짜(구 소스)는 종가x거래량 근사로 채우되 계보를 각인한다
            # (krx_universe 정직성 ① 과 같은 규약 — 근사는 상향 편향이 있다).
            turnover = observation_bar.close * observation_bar.volume
            source = TURNOVER_SOURCE_BAR
        return turnover, cap, source

    def eligible(cap: float, turnover: float) -> bool:
        return passes_kr_universe(
            market_cap_krw=cap,
            turnover_krw=turnover,
            min_market_cap=contract.min_market_cap_krw,
            min_turnover=contract.min_turnover_krw,
        )

    section = build_cross_section(
        observation_date,
        calendar=calendar,
        symbols=[member.symbol for member in universe],
        price_lookup=price_lookup,
        values=values,
        eligible=eligible,
        is_common_stock=is_kr_common_stock,
        contract=contract,
    )
    return Observation(
        observation_date=observation_date,
        decision_at_utc=decision_moment_utc(observation_date),
        contract=contract,
        membership_as_of=membership_as_of,
        membership_basis=membership_basis(membership_as_of, observation_date),
        universe_master_rows=len(universe),
        cache_symbol_count=cache_symbol_count,
        rows=tuple(
            GradeRow(
                symbol=row.symbol,
                score=row.score,
                grade=row.grade,
                size_bucket=row.size_bucket,
                market_cap_krw=row.market_cap,
                turnover_krw=row.turnover,
                turnover_source=row.turnover_source,
                features=row.features,
            )
            for row in section.rows
        ),
        excluded=section.excluded,
        blank_reason=section.blank_reason,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 등록 원장(append-only)
# ══════════════════════════════════════════════════════════════════════════════════════

#: 원장에서 되읽은 관측 1건(정산 입력) — 커널 계약 그대로다.
LedgerRow = GradeLedgerRow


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
# 5. 정산(2팔) — 계산은 커널, 주입은 KR
# ══════════════════════════════════════════════════════════════════════════════════════


def settle_observation(
    ledger_row: LedgerRow,
    *,
    calendar: Sequence[str],
    price_lookup: PriceLookup,
    previous_top_bucket: frozenset[str] | None,
    cost_round_trip_pct: float,
) -> tuple[ObservationSettlement, frozenset[str] | None]:
    """관측 1건 정산 + 다음 관측이 쓸 상위 분위 명단(회전율 계산용).

    KR 이 주입하는 것: 일봉 캐시 판독 기반 측정기(``measure_symbol_forward`` — 측정 계산기
    이원화 금지) · **상수** 왕복 비용 · 09:00 KST 개장 규약. 나머지는 커널이 한다.
    """
    basis = ledger_row.basis

    def measure(
        symbol: str, entry_date: str, next_date: str, exit_date: str
    ) -> tuple[float | None, tuple[str, ...]]:
        result = measure_symbol_forward(
            symbol,
            entry_date=entry_date,
            next_date=next_date,
            exit_date=exit_date,
            price_lookup=price_lookup,
        )
        value = result.returns.get(basis)
        if value is None:
            return None, tuple(result.reasons)
        return value, ()

    return settle_cross_section(
        ledger_row,
        calendar=calendar,
        measure=measure,
        previous_top_bucket=previous_top_bucket,
        cost_pct_fn=lambda _symbols, _open_date: cost_round_trip_pct,
        session_open=KR_CONTINUOUS_OPEN,
        tz=_KST,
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
        rank_ic_arm(measured, contract=contract),
        net_excess_arm(
            measured,
            contract=contract,
            cost_detail={"round_trip_cost_pct": contract.round_trip_cost_pct},
        ),
    )
    return StockDirectionGradeReport(
        generated_at_utc=generated_at_utc,
        market=market,
        contract=contract,
        settlements=tuple(settlements),
        arms=arms,
        verdict=grade_verdict(arms, settlements=settlements, contract=contract),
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
    from stockbot.markets.kr.sources.kis_sector_master import load_value_master_cache
    from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache
    from stockbot.shared.paths import kis_value_master_cache_path, market_ohlcv_cache_dir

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
    from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state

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
    "BASIS_NEXT_OPEN_TO_CLOSE",
    "BLANK_SHORT_CALENDAR",
    "BLANK_TOO_FEW_ELIGIBLE",
    "CONTRACT",
    "CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT",
    "DROP_BAD_PRICE",
    "DROP_CORPORATE_ACTION",
    "DROP_MALFORMED_LEDGER_ROW",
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
    "iid_t",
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
