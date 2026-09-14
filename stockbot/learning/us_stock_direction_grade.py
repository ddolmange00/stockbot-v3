"""W6-g — 미장 종목 **상대 방향 등급**(월말 횡단면) 생산자 + 2팔 forward 정산기.

KR 자매(``trade.learn.measurement.stock_direction_grade``, 계약 ``sdg.r1``)의 미장 판이다.
계산은 이 파일이 소유하지 않는다 — 관측 격자·look-ahead 잠금·winsorized z·분위 경계·정산·
2팔 통계·종합 판정은 전부 커널(:mod:`trade.shared.quant.direction_grade`)에 있고 두 시장이
**같은 코드**를 돈다. 그래야 "국장과 미장을 같은 계약으로 잰 결과"라는 말이 참이 된다.

이 파일이 소유하는 것 = **미장 축 6개**뿐이다.

1. **멤버십** — ``us_universe_master.json``(NASDAQ 심볼 디렉터리 파생 · ETF/테스트/워런트·유닛·
   권리는 ``nasdaq_universe._classify_symbol`` 이 이미 제외). 그 위에서 **클래스 주식**(``BRK.A``
   같은 dot 형 26종, 실측 2026-09-05 유니버스 6,170 중)을 뺀다 — 같은 기업의 다른 주식이라
   횡단면에 두면 같은 사건이 두 번 관측된다(KR 우선주 규약과 같은 이유·같은 처리).
2. **가격축** — 전유니버스 일봉 원장(:class:`us_trade.observe.providers.us_ohlcv_history_store.
   UsMarketOhlcvStore`). 심볼별 ``history_fetch`` 는 **쓰지 않는다**: 그 판독기는 호출마다 창
   전체 날짜 파일을 디스크에서 다시 열어 실측 심볼당 16.7~22.9초였고(W6-f 실측, 실원장 10년
   창), 6,000 심볼 관측 1회가 30시간을 넘긴다. 대신 ``bar_series`` 로 **날짜 파일을 한 번씩만**
   열어 패널을 만들고(:class:`UsPricePanel`) 그 패널이 커널의 ``price_lookup`` 계약을 만족한다.
3. **조정기준(CA) 가드 — 소비자 측** — US 원장 판독기는 KR 캐시와 달리 갭 omit 가드가 **없다**
   (``us_ohlcv_history_store.history_fetch`` 도크스트링 명시: "가드는 소비자가 갖는다"). 그래서
   패널이 :func:`us_trade.strategy.us_core_screen.has_corporate_action_jump` (|Δlog| ≥ 0.4)를
   창에 적용하고, 걸리면 **창 전체를 빈 tuple** 로 돌려준다 = 커널의 ``DROP_CORPORATE_ACTION``.
   KR 판독기(``_has_corporate_action_gap``)와 같은 "부분 구간을 살리지 않는다" 규약이고, 임계만
   시장 SSOT 를 따른다(KR 은 일일제한 ±31%, US 는 제한폭이 없어 0.4).
4. **시총·거래대금** — 시총은 NASDAQ screener 디스크 스냅샷(``nasdaq_screener.json``)이고
   **오늘자 한 장**이라 과거 관측일에는 PIT 가 아니다(``membership_basis`` 가 그 사실을 각인).
   거래대금은 원장 ``종가 x 거래량`` 근사다 — 미장 공식 체결대금 소스가 이 저장소에 없다
   (``us_gates.check_us_liquidity`` 와 같은 사실·같은 근사, 계보 라벨 =
   :data:`TURNOVER_SOURCE_US_BAR`).
5. **유니버스 임계** — 거래대금 하한은 저장소의 미장 유동성 SSOT 기본값(``US_SCAN_MIN_ADV_USD``
   = 1e7 USD)을 **동결**해 쓴다(계약은 env 를 읽지 않는다 — 계약이 흔들리면 관측이 흔들린다).
   시총 하한은 ``usdg.r2`` 에서 **3억 USD** 로 들어왔다(``usdg.r1`` 은 0 = 하한 없음). owner 결정
   "미장은 시총 범위를 좀 크게 잡아야 수익 먹을 기회가 커질거같아"(2026-09-06)를 계약으로 옮긴
   것이고, **범위는 넓게 유지**한다 — 스몰캡 이상 전부가 들어오고 잘려 나가는 것은 마이크로/
   나노캡뿐이다(그 구간은 screener 시총 스냅샷의 품질과 실체결 가능성이 함께 낮다). 값 자체는
   미장 시총 임계 SSOT 가 이 저장소에 여전히 없어서 **등록된 prior**(``UNMEASURED_PRIOR``)로
   둔다: KR ``sdg.r1`` 의 300억원(≈2,200만 USD)보다 크지만 미장 유동성 단위가 다르고 거래대금
   하한 1e7 USD 와 같은 자릿수라 정합한다. 시총은 그 위에서 규모 구간(S1~S5)에도 쓰이고, 값이
   없는 종목(screener 가 ``0.00`` 으로 내는 SPAC·백지수표 등)은 ``no_market_cap`` 으로 탈락한다.
6. **비용축이 상수가 아니다** — FINRA TAF 가 주당 정액이라 왕복 비용이 가격의 함수다
   (:meth:`trade.shared.quant.us_cost_model.UsCostModel.round_trip_pct` 는 ``price`` 필수).
   그래서 계약은 비용 **상수** 대신 **모델과 대표가 규약**을 동결하고, 관측마다 실제 쓴 값을
   정산 행에 남긴다(``round_trip_cost_pct``). 대표가 = 상위 분위 바스켓의 **진입 시가 중앙값**
   (평균이 아니라 중앙값 — 한 종목의 고가/저가가 바스켓 비용을 혼자 정하지 않게).

## 계약 (결과를 보기 **전** 고정 — 현행 ``usdg.r2``)

피처 3축(``mom_63``/``mom_21``/``rev_5``, 가중 -1 = 역행 prior)·정규화·분위·지평·기준가·대조군·
최소 관측 24·|t| ≥ 2 는 KR ``sdg.r1`` 과 **같은 값**이다. 미장 데이터를 보고 고른 것이 아니라
KR 축을 그대로 옮긴 prior 이며, 그래서 두 시장의 결과가 비교 가능하다.

### revision 이력

| revision | 바뀐 것 | 사유 |
|---|---|---|
| ``usdg.r1`` | 시총 하한 0(하한 없음) | 미장 시총 임계 SSOT 부재 — 지어내지 않음 |
| ``usdg.r2`` | 시총 하한 **3e8 USD** | owner 결정(2026-09-06, §5) — 마이크로/나노캡 제외, 범위는 스몰캡 이상 전부 유지 |

**revision 은 관측을 갈라놓는다.** 등록 원장은 append-only 라 r1 행이 그대로 남고(삭제하지
않는다 — 지운 표본은 검증할 수 없다), 정산 리포트는 **현행 revision 행만** 집계하며 다른
revision 행은 :data:`UsStockDirectionGradeReport.superseded_revision_rows` 로 **수만** 낸다.
두 revision 의 관측을 한 표본으로 합치면 서로 다른 유니버스에서 나온 IC 를 같은 시계열로
세는 것이라 t 값이 위조된다. 계약이 흔들리면 관측이 흔들리므로 임계를 또 만지려면 revision 을
다시 올려야 하고, 그 순간 표본은 다시 0 부터 쌓인다(:data:`FROZEN_UNIVERSE_FLOORS` 가 같은
revision 라벨로 다른 임계를 쓰는 것을 생성 시점에 막는다).

## 정직 라벨 — 이 원장은 전건 ``BACKFILLED_SNAPSHOT`` 이다

일봉 원장은 2026-08~09 에 10년치를 소급 수집한 것이고(W6-f), 유니버스·시총은 **오늘의 스냅샷**
이다. 상장폐지·티커 변경 종목은 과거 날짜에도 없다 = **생존편향**. 소급 등록분은 관측마다
``membership_basis = BACKFILLED_SNAPSHOT`` 로 각인되고 리포트 판정이 그 수를 그대로 낸다.
또한 원장의 252 심볼은 조정기준 봉합면 방어로 2024-08-22 이전 구간이 통째로 결측이다(W6-f
fail-closed) — 그 구간의 관측에서 그 심볼들은 ``no_lookback_bar``/``corporate_action_gap_or_
no_history`` 로 빠진다(조용한 소멸이 아니라 사유 있는 탈락).

## 무엇을 내지 않는가 (어휘 계약)

0~1 스케일의 숫자 예보를 내지 않는다. 산출은 ``Q1``~``Q5`` 등급과 ``S1``~``S5`` 규모 구간뿐이고
단정 어휘를 payload 에 넣지 않는다(회귀 락 = ``tests/unit/test_us_stock_direction_grade.py`` 의
어휘 감사 — 이 모듈과 커널의 문자열 리터럴, 그리고 실제 산출 JSON 을 함께 훑는다).

가중 0 · 주문 무접촉 · 네트워크 0(디스크 판독 전용).
"""
from __future__ import annotations

import statistics
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Protocol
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
    build_cross_section,
    cross_section_fingerprint,
    grade_verdict,
    measure_forward_next_open_to_close,
    membership_basis,
    month_end_observation_dates,
    net_excess_arm,
    rank_ic_arm,
    settle_cross_section,
)
from stockbot.learning.direction_grade import (
    decision_moment_utc as _decision_moment_utc,
)
from stockbot.markets.us.calendar.us_session import US_REGULAR_CLOSE, US_REGULAR_OPEN
from stockbot.markets.us.us_cost_model import DEFAULT_US_COST, UsCostModel
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import (
    us_stock_direction_grade_ledger_path,
    us_stock_direction_grade_report_path,
)
from stockbot.shared.utils.atomic_json import append_jsonl, read_jsonl, write_json
from stockbot.strategies.us_core_screen import has_corporate_action_jump

US_STOCK_DIRECTION_GRADE_SCHEMA = "us_stock_direction_grade.v1"
US_STOCK_DIRECTION_GRADE_REPORT_SCHEMA = "us_stock_direction_grade_forward.v1"

_ET = ZoneInfo("America/New_York")

#: 계약 위반 예외 — 커널과 같은 클래스다(호출자가 두 예외를 잡지 않게).
UsStockDirectionGradeError = DirectionGradeError

#: 거래대금 계보 — 미장 공식 체결대금 소스가 이 저장소에 없어 원장 종가x거래량 근사다.
#: (``us_gates.check_us_liquidity`` 와 같은 사실. 근사에는 상향 편향이 있다.)
TURNOVER_SOURCE_US_BAR = "us_bar_close_x_volume"

#: 시총 계보 — NASDAQ screener 디스크 스냅샷(오늘자 한 장, 과거 관측일에는 PIT 아님).
MARKET_CAP_SOURCE_SCREENER_SNAPSHOT = "nasdaq_screener_snapshot"

#: 측정 유니버스 거래대금 하한(USD) — 미장 유동성 SSOT ``US_SCAN_MIN_ADV_USD`` 의 기본값을
#: 계약에 **동결**한 값이다(계약은 env 를 읽지 않는다). 관측일 하루의 종가x거래량과 비교하며,
#: 이는 KR 이 관측일 하루의 공식 체결대금과 비교하는 것과 같은 규약이다.
US_MEASUREMENT_MIN_TURNOVER_USD = 10_000_000.0

#: 측정 유니버스 시총 하한(USD) — 현행 ``usdg.r2`` = **3e8**(마이크로/나노캡 제외). owner 결정
#: (2026-09-06 "미장은 시총 범위를 좀 크게 잡아야 수익 먹을 기회가 커질거같아")을 계약으로 옮긴
#: ``UNMEASURED_PRIOR`` 다 — 미장 시총 임계 SSOT 는 여전히 없고, 이 값은 측정 결과가 아니라
#: 등록된 전제다(모듈 도크스트링 §5). 시총은 그 위에서 규모 구간에도 쓰이고 값이 없으면 탈락한다.
US_MEASUREMENT_MIN_MARKET_CAP_USD = 300_000_000.0

#: 구 계약 ``usdg.r1`` 의 시총 하한(하한 없음). 값은 **판독 전용**이다 — 원장에 남아 있는 r1
#: 관측을 재구성할 때만 쓰고, 새 관측은 현행 revision 으로만 등록된다.
US_MEASUREMENT_MIN_MARKET_CAP_USD_R1 = 0.0

#: revision 별 **동결 유니버스 임계** ``(시총 하한, 거래대금 하한)``. 같은 revision 라벨로 다른
#: 임계를 쓰면 원장 행이 거짓말을 하므로(행은 revision 으로만 구분된다) 계약 생성 시점에 막는다.
#: 여기 없는 revision(테스트용 임시 라벨)은 검사하지 않는다 — 실제 원장 라벨만 잠근다.
FROZEN_UNIVERSE_FLOORS: dict[str, tuple[float, float]] = {
    "usdg.r1": (US_MEASUREMENT_MIN_MARKET_CAP_USD_R1, US_MEASUREMENT_MIN_TURNOVER_USD),
    "usdg.r2": (US_MEASUREMENT_MIN_MARKET_CAP_USD, US_MEASUREMENT_MIN_TURNOVER_USD),
}

#: 현행 계약 revision — 새 관측이 등록되는 라벨.
US_STOCK_DIRECTION_GRADE_REVISION = "usdg.r2"

#: 왕복 비용 대표가 규약 — 상위 분위 바스켓의 진입 시가 **중앙값**.
COST_PRICE_TOP_BUCKET_MEDIAN_ENTRY_OPEN = "TOP_BUCKET_MEDIAN_ENTRY_OPEN"

#: 대표가를 구할 수 없을 때(진입일 시가가 한 종목도 없을 때) 쓰는 대체 가격(USD).
#: TAF 는 주당 정액이라 가격이 낮을수록 비용이 **커지므로** 이 값은 보수(과대비용) 방향이다.
#: 실제로는 진입 시가가 없으면 그 종목이 이미 측정에서 빠지므로 도달하지 않는 경로다.
COST_PRICE_FALLBACK_USD = 1.0


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 사전 등록 계약(US 축)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class UsStockDirectionGradeContract(DirectionGradeContract):
    """결과를 보기 전에 고정하는 미장 계약. 시장중립 뼈대 = :class:`DirectionGradeContract`.

    피처·정규화·분위·지평·기준가·대조군·표본 하한은 KR ``sdg.r1`` 과 같은 값이다(미장 데이터를
    보고 고른 것이 아니라 KR 축을 옮긴 prior — 그래서 두 시장이 비교 가능하다).

    US 가 더하는 축: 달러 유니버스 임계 2종과 **비용 모델**(상수가 아니다 — 주당 정액 TAF 때문에
    가격의 함수라, 계약은 모델 요율과 대표가 규약을 동결한다).

    기본값은 **현행 revision**(``usdg.r2`` — 시총 하한 3e8 USD)이다. 원장에 남아 있는 구
    ``usdg.r1`` 관측을 재구성하려면 ``revision``·``min_market_cap_usd`` 를 함께 그 값으로 주면
    되고(:data:`FROZEN_UNIVERSE_FLOORS` 가 짝이 맞는지 검사한다), 한쪽만 바꾸면 생성이 거부된다.
    """

    revision: str = US_STOCK_DIRECTION_GRADE_REVISION
    features: tuple[tuple[str, int, float], ...] = (
        ("mom_63", 63, -1.0),
        ("mom_21", 21, -1.0),
        ("rev_5", 5, -1.0),
    )
    min_market_cap_usd: float = US_MEASUREMENT_MIN_MARKET_CAP_USD
    min_turnover_usd: float = US_MEASUREMENT_MIN_TURNOVER_USD
    cost_model: UsCostModel = DEFAULT_US_COST
    cost_price_basis: str = COST_PRICE_TOP_BUCKET_MEDIAN_ENTRY_OPEN
    #: 두 다리 모두 시장가 가정 — 기준가가 ``다음 시가 진입 → 지평일 종가`` 라 둘 다 시장 체결이다.
    #: KR 상수(``DEFAULT_ROUND_TRIP_PCT``)도 같은 가정으로 만들어졌다(양쪽 market leg).
    cost_market_entry: bool = True
    cost_market_exit: bool = True

    def __post_init__(self) -> None:
        super().__post_init__()
        if self.cost_price_basis != COST_PRICE_TOP_BUCKET_MEDIAN_ENTRY_OPEN:
            raise UsStockDirectionGradeError(
                f"cost price basis must stay {COST_PRICE_TOP_BUCKET_MEDIAN_ENTRY_OPEN} (동결 계약)"
            )
        if self.min_turnover_usd < 0.0 or self.min_market_cap_usd < 0.0:
            raise UsStockDirectionGradeError("universe floors must be >= 0")
        frozen = FROZEN_UNIVERSE_FLOORS.get(self.revision)
        if frozen is not None and (self.min_market_cap_usd, self.min_turnover_usd) != frozen:
            raise UsStockDirectionGradeError(
                f"{self.revision} 의 동결 유니버스 임계는 {frozen} 인데 "
                f"{(self.min_market_cap_usd, self.min_turnover_usd)} 로 만들려 했다 — 같은 "
                "revision 라벨로 다른 임계를 쓰면 원장 행이 거짓말을 한다(revision 을 올려라)"
            )

    def universe_terms(self) -> dict[str, Any]:
        return {
            "min_market_cap_usd": self.min_market_cap_usd,
            "min_turnover_usd": self.min_turnover_usd,
        }

    def cost_terms(self) -> dict[str, Any]:
        return {
            "round_trip_cost_model": "stockbot.markets.us.us_cost_model.UsCostModel",
            "round_trip_cost_price_basis": self.cost_price_basis,
            "round_trip_cost_market_entry": self.cost_market_entry,
            "round_trip_cost_market_exit": self.cost_market_exit,
            "commission_rate_pct": self.cost_model.commission_rate_pct,
            "sec_fee_rate_pct": self.cost_model.sec_fee_rate_pct,
            "taf_per_share_usd": self.cost_model.taf_per_share_usd,
            "slippage_bps": self.cost_model.slippage_bps,
        }

    def round_trip_cost_pct(self, price: float) -> float:
        """대표가 ``price`` 에서의 왕복 비용(%). KR 계약의 상수 자리에 대응하는 **함수**다."""
        return self.cost_model.round_trip_pct(
            price=price,
            market_entry=self.cost_market_entry,
            market_exit=self.cost_market_exit,
        )


CONTRACT = UsStockDirectionGradeContract()


def contract_from_ledger_terms(terms: Mapping[str, Any]) -> UsStockDirectionGradeContract:
    """원장 행이 들고 있는 계약 dict → 비용 계산에 필요한 계약 객체.

    정산은 **그 행이 등록될 때의 계약**으로 해야 한다(문서 상단 계약을 사후에 적용하면 그게 곧
    사후 선택이다). 필드가 없으면 현재 계약값으로 채우지 않고 :class:`UsStockDirectionGradeError`
    를 낸다 — 구 스키마 행을 새 요율로 조용히 정산하지 않는다.

    revision 과 유니버스 임계는 **셋이 다 있을 때만** 함께 복원한다(하나만 옮기면
    :data:`FROZEN_UNIVERSE_FLOORS` 짝이 깨져 생성이 거부된다). 그래서 구 ``usdg.r1`` 행으로
    만든 계약 객체는 자기가 r1 이라고 말한다 — 재구성물이 현행 라벨을 달고 다니지 않게.
    """
    required = (
        "round_trip_cost_price_basis",
        "round_trip_cost_market_entry",
        "round_trip_cost_market_exit",
        "commission_rate_pct",
        "sec_fee_rate_pct",
        "taf_per_share_usd",
        "slippage_bps",
    )
    missing = [key for key in required if key not in terms]
    if missing:
        raise UsStockDirectionGradeError(
            f"ledger contract is missing the frozen cost axis {missing} — 구 계약 행을 현재 "
            "요율로 정산하지 않는다"
        )
    identity: dict[str, Any] = {}
    if all(key in terms for key in ("revision", "min_market_cap_usd", "min_turnover_usd")):
        identity = {
            "revision": str(terms["revision"]),
            "min_market_cap_usd": float(terms["min_market_cap_usd"]),
            "min_turnover_usd": float(terms["min_turnover_usd"]),
        }
    return UsStockDirectionGradeContract(
        cost_model=UsCostModel(
            commission_rate_pct=float(terms["commission_rate_pct"]),
            sec_fee_rate_pct=float(terms["sec_fee_rate_pct"]),
            taf_per_share_usd=float(terms["taf_per_share_usd"]),
            slippage_bps=float(terms["slippage_bps"]),
        ),
        cost_price_basis=str(terms["round_trip_cost_price_basis"]),
        cost_market_entry=bool(terms["round_trip_cost_market_entry"]),
        cost_market_exit=bool(terms["round_trip_cost_market_exit"]),
        **identity,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. US 축 프리미티브
# ══════════════════════════════════════════════════════════════════════════════════════


def decision_moment_utc(observation_date: str) -> str:
    """관측일의 **결정 시각**(그 날 일봉이 확정되는 16:00 ET 정규장 종료)을 UTC ISO 로.

    DST 는 ``ZoneInfo`` 가 흡수한다(고정 offset 금지). 이 시각이 look-ahead 잠금의 입력이라
    진입가는 **다음 거래일 09:30 ET 시가**가 된다.
    """
    return _decision_moment_utc(observation_date, session_complete=US_REGULAR_CLOSE, tz=_ET)


def is_us_common_stock(symbol: str) -> bool:
    """미장 **보통주 단일 클래스** 심볼인가(대문자 알파벳만). ``BRK.A`` 류 클래스 주식은 False.

    ETF/테스트/워런트·유닛·권리는 여기까지 오지 않는다 — 멤버십 소스인
    ``nasdaq_universe._classify_symbol`` 이 이미 제외한다. 이 함수는 그 위에서 **같은 기업의 다른
    주식**(클래스 주식 = dot 형)만 걸러낸다(KR 우선주 규약의 미장 대응). 실측 2026-09-05 유니버스
    6,170 중 dot 형 26종이고 나머지 6,144 는 전부 순수 대문자 알파벳이다.
    """
    return bool(symbol) and symbol.isascii() and symbol.isalpha() and symbol.isupper()


@dataclass(frozen=True)
class UsPricePanel:
    """심볼별 일봉 패널 + 조정기준 가드. 커널 ``price_lookup`` 계약을 만족한다.

    ``bars`` 는 :meth:`UsMarketOhlcvStore.bar_series` 산출(날짜 파일을 한 번씩만 연 결과)이고,
    :meth:`lookup` 이 요청 창으로 잘라 돌려준다. 잘라낸 창에 조정기준 불연속 의심 점프가 있으면
    **창 전체**를 빈 tuple 로 돌려준다(부분 구간을 살리면 같은 횡단면에 서로 다른 기간의 수익률이
    섞인다 — ``has_corporate_action_jump`` 도크스트링과 같은 판단).
    """

    bars: Mapping[str, tuple[DailyBar, ...]]

    def lookup(self, start: str, end: str, symbol: str) -> tuple[DailyBar, ...]:
        window = tuple(
            bar for bar in self.bars.get(symbol, ()) if start <= bar.date <= end
        )
        if not window:
            return ()
        if has_corporate_action_jump([(bar.date, bar.close) for bar in window]):
            return ()
        return window

    def open_price(self, date: str, symbol: str) -> float | None:
        """그 날짜의 시가(없거나 비양수면 None). 비용 대표가 산출 전용."""
        for bar in self.bars.get(symbol, ()):
            if bar.date == date:
                return bar.open if bar.open > 0 else None
        return None


#: 창 패널 생산자 — ``(symbols, start, end) -> UsPricePanel``. 테스트는 디스크 없이 주입한다.
PanelFactory = Callable[[Sequence[str], str, str], UsPricePanel]


class BarSeriesSource(Protocol):
    """벌크 판독 계약 — :class:`UsMarketOhlcvStore` 가 만족하는 유일한 메서드."""

    def bar_series(
        self,
        symbols: Sequence[str],
        *,
        start: str | None = ...,
        end: str | None = ...,
    ) -> dict[str, tuple[DailyBar, ...]]: ...


def store_panel_factory(store: BarSeriesSource) -> PanelFactory:
    """일봉 원장 → 패널 생산자(``bar_series`` 벌크 판독 1회 = 날짜 파일을 한 번씩만 연다).

    심볼별 ``history_fetch`` 를 부르지 않는 이유는 모듈 도크스트링 §2 그대로다(실측 심볼당
    16.7~22.9초 → 6,000 심볼이면 관측 1회에 30시간 이상).
    """

    def factory(symbols: Sequence[str], start: str, end: str) -> UsPricePanel:
        return UsPricePanel(bars=store.bar_series(symbols, start=start, end=end))

    return factory


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 관측 생산
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class UsUniverseMember:
    """멤버십 1행(마스터 파생) — 심볼과 상장 거래소만. 값은 원장·screener 에서 온다."""

    symbol: str
    exchange: str = ""


@dataclass(frozen=True)
class UsGradeRow:
    """한 종목·한 관측일의 등급 행. 원장에 그대로 실린다(통화 라벨은 USD)."""

    symbol: str
    score: float
    grade: str
    size_bucket: str
    market_cap_usd: float
    turnover_usd: float
    turnover_source: str
    features: Mapping[str, float]

    def __post_init__(self) -> None:
        if self.grade not in GRADE_LABELS:
            raise UsStockDirectionGradeError(f"unknown grade {self.grade!r}")
        if self.size_bucket not in SIZE_LABELS:
            raise UsStockDirectionGradeError(f"unknown size bucket {self.size_bucket!r}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "score": round(self.score, 6),
            "grade": self.grade,
            "size_bucket": self.size_bucket,
            "market_cap_usd": self.market_cap_usd,
            "turnover_usd": self.turnover_usd,
            "turnover_source": self.turnover_source,
            "features": {name: round(value, 6) for name, value in sorted(self.features.items())},
        }


@dataclass(frozen=True)
class UsObservation:
    """한 관측일(ET 월말 거래일)의 전 등급 행 + 왜 빠졌는지. 원장 한 줄 = 이 객체 하나."""

    observation_date: str
    decision_at_utc: str
    contract: UsStockDirectionGradeContract
    membership_as_of: str
    membership_basis: str
    market_cap_as_of: str
    universe_master_rows: int
    #: 관측일에 **원장이 실제로 갖고 있던** 유니버스 심볼 수(패널에서 센다). 0 을 기본으로
    #: 흘리지 않는다 — 빈 관측(창 미충족)만 0 이고 그 행은 blank_reason 을 들고 있다.
    ledger_symbol_count: int = 0
    rows: tuple[UsGradeRow, ...] = ()
    excluded: Mapping[str, int] = field(default_factory=dict)
    blank_reason: str = ""

    def __post_init__(self) -> None:
        if self.membership_basis not in (MEMBERSHIP_PIT, MEMBERSHIP_BACKFILLED):
            raise UsStockDirectionGradeError(
                f"unknown membership basis {self.membership_basis!r}"
            )
        if not self.rows and not self.blank_reason:
            raise UsStockDirectionGradeError("빈 관측은 사유를 들고 있어야 한다")

    @property
    def fingerprint(self) -> str:
        """등급 배정의 지문 — 같은 revision·같은 관측일이 같은 결과였는지 사후 대조용."""
        return cross_section_fingerprint(self.rows)

    def grade_counts(self) -> dict[str, int]:
        return {label: sum(1 for row in self.rows if row.grade == label) for label in GRADE_LABELS}

    def to_record(self, *, registered_at_utc: str) -> dict[str, Any]:
        return {
            "schema": US_STOCK_DIRECTION_GRADE_SCHEMA,
            "revision": self.contract.revision,
            "market": "US",
            "observation_date": self.observation_date,
            "decision_at_utc": self.decision_at_utc,
            "registered_at_utc": registered_at_utc,
            "membership_as_of": self.membership_as_of,
            "membership_basis": self.membership_basis,
            "market_cap_as_of": self.market_cap_as_of,
            "market_cap_source": MARKET_CAP_SOURCE_SCREENER_SNAPSHOT,
            "contract": self.contract.to_dict(),
            "universe": {
                "master_rows": self.universe_master_rows,
                "ledger_symbol_count": self.ledger_symbol_count,
                "eligible": len(self.rows),
                "excluded": dict(sorted(self.excluded.items())),
                "grade_counts": self.grade_counts(),
            },
            "fingerprint": self.fingerprint,
            "blank_reason": self.blank_reason,
            "rows": [row.to_dict() for row in self.rows],
        }


def build_us_observation(
    observation_date: str,
    *,
    calendar: Sequence[str],
    universe: Sequence[UsUniverseMember],
    panel_factory: PanelFactory,
    market_cap_usd: Mapping[str, float],
    membership_as_of: str,
    market_cap_as_of: str,
    contract: UsStockDirectionGradeContract = CONTRACT,
) -> UsObservation:
    """한 월말 거래일의 등급 횡단면(US 축을 커널에 주입한다 — 계산은 커널 소유).

    패널은 **창 하나**로 한 번만 만든다(``[관측일-max_lookback, 관측일]``): 커널은 심볼마다
    ``price_lookup`` 을 부르지만 그 호출은 이미 메모리에 있는 패널을 자르는 것뿐이다.
    """
    dates = list(calendar)
    if observation_date not in dates:
        raise UsStockDirectionGradeError(
            f"observation date {observation_date} not in calendar — "
            "원장 밖 날짜로 등급을 만들지 않는다"
        )
    index = dates.index(observation_date)
    symbols = [member.symbol for member in universe]
    if index < contract.max_lookback:
        return UsObservation(
            observation_date=observation_date,
            decision_at_utc=decision_moment_utc(observation_date),
            contract=contract,
            membership_as_of=membership_as_of,
            membership_basis=membership_basis(membership_as_of, observation_date),
            market_cap_as_of=market_cap_as_of,
            universe_master_rows=len(universe),
            blank_reason=BLANK_SHORT_CALENDAR,
        )
    window_start = dates[index - contract.max_lookback]
    panel = panel_factory(
        [symbol for symbol in symbols if is_us_common_stock(symbol)],
        window_start,
        observation_date,
    )

    def values(_date: str, symbol: str, observation_bar: DailyBar) -> tuple[float, float, str]:
        # 미장 공식 체결대금 소스 부재 → 원장 종가x거래량 근사(계보 각인).
        turnover = observation_bar.close * observation_bar.volume
        cap = float(market_cap_usd.get(symbol, 0.0))
        return turnover, cap, TURNOVER_SOURCE_US_BAR

    def eligible(cap: float, turnover: float) -> bool:
        return cap >= contract.min_market_cap_usd and turnover >= contract.min_turnover_usd

    section = build_cross_section(
        observation_date,
        calendar=calendar,
        symbols=symbols,
        price_lookup=panel.lookup,
        values=values,
        eligible=eligible,
        is_common_stock=is_us_common_stock,
        contract=contract,
    )
    return UsObservation(
        observation_date=observation_date,
        decision_at_utc=decision_moment_utc(observation_date),
        contract=contract,
        membership_as_of=membership_as_of,
        membership_basis=membership_basis(membership_as_of, observation_date),
        market_cap_as_of=market_cap_as_of,
        universe_master_rows=len(universe),
        ledger_symbol_count=sum(
            1
            for bars in panel.bars.values()
            if any(bar.date == observation_date for bar in bars)
        ),
        rows=tuple(
            UsGradeRow(
                symbol=row.symbol,
                score=row.score,
                grade=row.grade,
                size_bucket=row.size_bucket,
                market_cap_usd=row.market_cap,
                turnover_usd=row.turnover,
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
UsLedgerRow = GradeLedgerRow


def registered_observation_dates(ledger_path: str | Path, *, revision: str) -> set[str]:
    """원장에 이미 있는 (해당 revision) 관측일 집합 — 재등록 방지."""
    return {
        str(record.get("observation_date"))
        for record in read_jsonl(ledger_path)
        if isinstance(record, dict) and record.get("revision") == revision
    }


def register_observation(
    observation: UsObservation, *, ledger_path: str | Path, registered_at_utc: str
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


def load_ledger(ledger_path: str | Path, *, revision: str | None = None) -> tuple[UsLedgerRow, ...]:
    """원장 판독 → 관측일 오름차순 :class:`UsLedgerRow`. 구/타 revision 은 걸러낸다."""
    out: list[UsLedgerRow] = []
    for record in read_jsonl(ledger_path):
        if not isinstance(record, dict):
            continue
        if record.get("schema") != US_STOCK_DIRECTION_GRADE_SCHEMA:
            continue
        if revision is not None and record.get("revision") != revision:
            continue
        contract = record.get("contract")
        rows = record.get("rows")
        if not isinstance(contract, dict) or not isinstance(rows, list):
            continue
        out.append(
            UsLedgerRow(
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
# 5. 정산(2팔) — 계산은 커널, 주입은 US
# ══════════════════════════════════════════════════════════════════════════════════════


def settle_us_observation(
    ledger_row: UsLedgerRow,
    *,
    calendar: Sequence[str],
    panel: UsPricePanel,
    previous_top_bucket: frozenset[str] | None,
    contract: UsStockDirectionGradeContract,
) -> tuple[ObservationSettlement, frozenset[str] | None]:
    """관측 1건 정산 + 다음 관측이 쓸 상위 분위 명단(회전율 계산용).

    US 가 주입하는 것: CA 가드가 걸린 패널 판독 · 커널 forward 측정기 · **가격의 함수**인 왕복
    비용(상위 분위 진입 시가 중앙값) · 09:30 ET 개장 규약. 나머지는 커널이 한다.

    ``contract`` 는 **그 원장 행이 들고 있던 계약**이어야 한다(:func:`contract_from_ledger_terms`)
    — 지금 문서 상단 계약의 요율로 옛 관측을 정산하면 그게 사후 선택이다.
    """
    if ledger_row.basis != BASIS_NEXT_OPEN_TO_CLOSE:
        raise UsStockDirectionGradeError(
            f"ledger basis {ledger_row.basis!r} is not the frozen {BASIS_NEXT_OPEN_TO_CLOSE}"
        )

    def measure(
        symbol: str, entry_date: str, next_date: str, exit_date: str
    ) -> tuple[float | None, tuple[str, ...]]:
        return measure_forward_next_open_to_close(
            panel.lookup(entry_date, exit_date, symbol),
            entry_date=entry_date,
            next_date=next_date,
            exit_date=exit_date,
        )

    def cost_pct(top_symbols: Sequence[str], entry_open_date: str) -> float:
        opens = [
            price
            for price in (panel.open_price(entry_open_date, symbol) for symbol in top_symbols)
            if price is not None
        ]
        price = statistics.median(opens) if opens else COST_PRICE_FALLBACK_USD
        return contract.round_trip_cost_pct(price)

    return settle_cross_section(
        ledger_row,
        calendar=calendar,
        measure=measure,
        previous_top_bucket=previous_top_bucket,
        cost_pct_fn=cost_pct,
        session_open=US_REGULAR_OPEN,
        tz=_ET,
    )


@dataclass(frozen=True)
class UsStockDirectionGradeReport:
    """원장에서 전량 재생되는 정산 리포트(원장이 아니다 — 매 실행에서 통째로 다시 쓴다).

    ``ledger_rows`` 는 **현행 revision 행 수**이고, 다른 revision 행은 정산·2팔·판정 어디에도
    들어가지 않는다(:attr:`superseded_revision_rows` 로 수만 낸다). 원장이 append-only 라 구
    revision 관측은 파일에 남아 있고, 그것을 지우는 대신 **세어서 보이게** 한다 — 표본이 왜
    N 인지가 리포트만 보고 설명돼야 한다.
    """

    generated_at_utc: str
    market: str
    contract: UsStockDirectionGradeContract
    settlements: tuple[ObservationSettlement, ...]
    arms: tuple[ArmResult, ...]
    verdict: GradeVerdict
    ledger_rows: int = 0
    #: 현행 revision 이 아니어서 이번 정산에서 제외된 원장 행 수(구 계약 관측 · 판독 불가 행 포함).
    superseded_revision_rows: int = 0

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": US_STOCK_DIRECTION_GRADE_REPORT_SCHEMA,
            "generated_at_utc": self.generated_at_utc,
            "market": self.market,
            "contract": self.contract.to_dict(),
            "ledger_rows": self.ledger_rows,
            "superseded_revision_rows": self.superseded_revision_rows,
            "measured_observations": sum(
                1 for s in self.settlements if s.status == STATUS_MEASURED
            ),
            "pending_observations": sum(
                1 for s in self.settlements if s.status == STATUS_PENDING
            ),
            "backfilled_observations": sum(
                1
                for s in self.settlements
                if s.status == STATUS_MEASURED and s.membership_basis == MEMBERSHIP_BACKFILLED
            ),
            "arms": [arm.to_dict() for arm in self.arms],
            "verdict": self.verdict.to_dict(),
            # 비용이 관측마다 다른 시장이라 실제 쓴 값을 관측 행에 남긴다(계약은 모델만 동결).
            "observations": [s.to_dict(include_cost=True) for s in self.settlements],
        }


def build_us_report(
    ledger_rows: Sequence[UsLedgerRow],
    *,
    calendar: Sequence[str],
    panel_for: Callable[[UsLedgerRow, str, str], UsPricePanel],
    generated_at_utc: str,
    contract: UsStockDirectionGradeContract = CONTRACT,
) -> UsStockDirectionGradeReport:
    """원장 전량 → 관측별 정산 + 2팔 축적 + 종합 판정.

    ``panel_for(원장행, 창 시작, 창 끝)`` 이 정산 창의 패널을 만든다 — 관측마다 창이 다르고
    (관측일~지평일) 그 창만 읽으면 되기 때문이다(전 기간 패널은 메모리에 올라가지 않는다).

    **revision 분리는 여기서 강제된다.** 입력은 원장 전량이고, 이 함수가 ``contract.revision`` 과
    같은 행만 정산한다. 다른 revision 행(구 계약 관측)은 수만 세어 ``superseded_revision_rows``
    로 낸다 — 유니버스가 다른 관측을 한 시계열로 이으면 2팔의 NW t 가 위조되기 때문이고, 그래도
    원장에서 지우지 않는 이유는 지운 표본은 나중에 검증할 수 없기 때문이다.
    """
    settlements: list[ObservationSettlement] = []
    previous_top: frozenset[str] | None = None
    dates = list(calendar)
    current_rows = [row for row in ledger_rows if row.revision == contract.revision]
    superseded = len(ledger_rows) - len(current_rows)
    for row in sorted(current_rows, key=lambda r: r.observation_date):
        if row.observation_date in dates:
            index = dates.index(row.observation_date)
            exit_index = min(index + row.horizon_days, len(dates) - 1)
            window_end = dates[exit_index]
        else:
            window_end = row.observation_date
        panel = panel_for(row, row.observation_date, window_end)
        settlement, previous_top = settle_us_observation(
            row,
            calendar=calendar,
            panel=panel,
            previous_top_bucket=previous_top,
            contract=contract_from_ledger_terms(row.contract),
        )
        settlements.append(settlement)
    measured = [s for s in settlements if s.status == STATUS_MEASURED]
    # 비용이 관측마다 다른 시장이라 **실제로 뺀 값의 평균**을 팔 detail 에 함께 낸다 —
    # 계약의 요율만 보고 "0.6% 였겠지"라고 추정하지 않게(항상 동봉 규율).
    realized = [
        s.round_trip_cost_pct for s in measured if s.round_trip_cost_pct is not None
    ]
    cost_detail = dict(contract.cost_terms())
    cost_detail["mean_realized_round_trip_cost_pct"] = (
        round(statistics.fmean(realized), 6) if realized else None
    )
    arms = (
        rank_ic_arm(measured, contract=contract),
        net_excess_arm(measured, contract=contract, cost_detail=cost_detail),
    )
    return UsStockDirectionGradeReport(
        generated_at_utc=generated_at_utc,
        market="US",
        contract=contract,
        settlements=tuple(settlements),
        arms=arms,
        verdict=grade_verdict(arms, settlements=settlements, contract=contract),
        ledger_rows=len(current_rows),
        superseded_revision_rows=superseded,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. I/O 진입점(워커 슬롯이 부르는 한 함수)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class UsGradeRebuild:
    """실행 결과 — 새로 등록한 관측 · 리포트 · 기록 경로."""

    report: UsStockDirectionGradeReport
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


def load_us_membership(universe_master_path: str | Path) -> tuple[tuple[UsUniverseMember, ...], str]:
    """``us_universe_master.json`` → (멤버십, as-of YYYYMMDD). 부재/손상은 빈 목록 + 빈 as-of.

    ``scripts/run_us_core_screen._load_universe`` 와 같은 판독 규약이다(네트워크 0 · 같은 파일).
    """
    from stockbot.shared.utils.atomic_json import read_json_or_none

    raw = read_json_or_none(Path(universe_master_path))
    if not isinstance(raw, dict):
        return (), ""
    rows = raw.get("symbols")
    if not isinstance(rows, list):
        return (), ""
    members: dict[str, UsUniverseMember] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if not symbol:
            continue
        members[symbol] = UsUniverseMember(
            symbol=symbol, exchange=str(row.get("exchange") or "")
        )
    return tuple(members[key] for key in sorted(members)), str(raw.get("source_date") or "")


def load_us_market_caps(screener_path: str | Path) -> tuple[dict[str, float], str]:
    """``nasdaq_screener.json`` 디스크 스냅샷 → ({symbol: 시총 USD}, fetched_date). 네트워크 0.

    값이 없거나 비양수인 행(SPAC·백지수표 등 ``0.00``)은 **넣지 않는다** — 없는 시총을 0 으로
    넣으면 규모 구간이 위조된다(그 종목은 ``no_market_cap`` 으로 탈락하는 것이 사실이다).
    """
    from stockbot.markets.us.sources.us_sector_provider import parse_screener_rows
    from stockbot.shared.utils.atomic_json import read_json_or_none

    raw = read_json_or_none(Path(screener_path))
    if not isinstance(raw, dict) or not isinstance(raw.get("rows"), list):
        return {}, ""
    parsed = parse_screener_rows(raw["rows"])
    caps = {
        symbol: float(row.market_cap_usd)
        for symbol, row in parsed.items()
        if row.market_cap_usd is not None and row.market_cap_usd > 0.0
    }
    return caps, str(raw.get("fetched_date") or "")


def settle_us_stock_direction_grade(
    *,
    generated_at_utc: str,
    state_dir: str | Path,
    learning_dir: str | Path,
    observe_dir: str | Path,
    kr_state_dir: str | Path | None = None,
    contract: UsStockDirectionGradeContract = CONTRACT,
    max_new_observations: int | None = None,
) -> UsGradeRebuild:
    """월말 관측 등록(미등록분) + 원장 전량 정산 → 리포트 기록. 네트워크 0 · 주문 0.

    ``max_new_observations`` = 한 실행이 새로 등록할 관측 수 상한(워커 슬롯이 한 틱을 오래 잡지
    않게 — None 이면 전량). 원장은 append-only 라 나눠 등록해도 결과가 같다.

    유니버스 마스터는 **KR state 루트**에 산다(``data/state/us_universe_master.json`` — 분석
    워커가 일 1회 갱신하는 검색용 마스터가 그 자리다). 그래서 ``kr_state_dir`` 를 따로 받는다.
    """
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
    from stockbot.shared.paths import us_market_ohlcv_cache_dir, us_universe_master_cache_path

    ledger_path = Path(us_stock_direction_grade_ledger_path(learning_dir))
    report_path = Path(us_stock_direction_grade_report_path(learning_dir))
    store = UsMarketOhlcvStore(us_market_ohlcv_cache_dir(state_dir))
    calendar = store.load_cached_trading_days()
    factory = store_panel_factory(store)

    universe, membership_as_of = load_us_membership(
        us_universe_master_cache_path(kr_state_dir)
    )
    caps, cap_as_of = load_us_market_caps(
        Path(observe_dir) / "universe" / "nasdaq_screener.json"
    )

    registered: list[str] = []
    skipped: dict[str, str] = {}
    if not universe:
        skipped["*"] = "US 유니버스 마스터 부재/손상 — 멤버십 없이 등급을 만들지 않는다"
    elif not caps:
        skipped["*"] = "NASDAQ screener 시총 스냅샷 부재/손상 — 규모 구간을 만들 수 없다"
    else:
        already = registered_observation_dates(ledger_path, revision=contract.revision)
        for observation_date in month_end_observation_dates(calendar):
            if observation_date in already:
                continue
            if max_new_observations is not None and len(registered) >= max_new_observations:
                skipped[observation_date] = "이번 실행의 등록 상한 도달 — 다음 실행에서 이어받는다"
                continue
            observation = build_us_observation(
                observation_date,
                calendar=calendar,
                universe=universe,
                panel_factory=factory,
                market_cap_usd=caps,
                membership_as_of=membership_as_of,
                market_cap_as_of=cap_as_of,
                contract=contract,
            )
            if register_observation(
                observation, ledger_path=ledger_path, registered_at_utc=generated_at_utc
            ):
                registered.append(observation_date)
            else:
                skipped[observation_date] = observation.blank_reason or "이미 등록된 관측"

    def panel_for(row: UsLedgerRow, start: str, end: str) -> UsPricePanel:
        return factory([str(item.get("symbol") or "") for item in row.rows], start, end)

    # 원장 **전량**을 넘긴다 — revision 분리는 build_us_report 가 하고, 걸러낸 행 수를 리포트가
    # 낸다(여기서 미리 거르면 구 revision 행이 몇 개인지 아무도 모르게 된다).
    report = build_us_report(
        load_ledger(ledger_path),
        calendar=calendar,
        panel_for=panel_for,
        generated_at_utc=generated_at_utc,
        contract=contract,
    )
    write_json(report_path, report.to_dict())
    return UsGradeRebuild(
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
    if not isinstance(raw, dict) or raw.get("schema") != US_STOCK_DIRECTION_GRADE_REPORT_SCHEMA:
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
    "COST_PRICE_TOP_BUCKET_MEDIAN_ENTRY_OPEN",
    "DROP_BAD_PRICE",
    "DROP_CORPORATE_ACTION",
    "DROP_MALFORMED_LEDGER_ROW",
    "EXCLUDE_BELOW_UNIVERSE_FLOOR",
    "EXCLUDE_NOT_COMMON_STOCK",
    "EXCLUDE_NO_LOOKBACK_BAR",
    "EXCLUDE_NO_MARKET_CAP",
    "EXCLUDE_NO_OBSERVATION_BAR",
    "FROZEN_UNIVERSE_FLOORS",
    "GRADE_LABELS",
    "MARKET_CAP_SOURCE_SCREENER_SNAPSHOT",
    "MEMBERSHIP_BACKFILLED",
    "MEMBERSHIP_PIT",
    "PENDING_ENTRY_OPEN_AFTER_EXIT",
    "PENDING_HORIZON_NOT_ARRIVED",
    "PENDING_NO_ENTRY_OPEN",
    "PENDING_OBSERVATION_OFF_CALENDAR",
    "SIZE_LABELS",
    "STATUS_MEASURED",
    "STATUS_PENDING",
    "TURNOVER_SOURCE_US_BAR",
    "US_MEASUREMENT_MIN_MARKET_CAP_USD",
    "US_MEASUREMENT_MIN_MARKET_CAP_USD_R1",
    "US_MEASUREMENT_MIN_TURNOVER_USD",
    "US_STOCK_DIRECTION_GRADE_REPORT_SCHEMA",
    "US_STOCK_DIRECTION_GRADE_REVISION",
    "US_STOCK_DIRECTION_GRADE_SCHEMA",
    "VERDICT_FAIL",
    "VERDICT_PASS",
    "VERDICT_UNDETECTABLE",
    "ArmResult",
    "GradeVerdict",
    "ObservationSettlement",
    "PanelFactory",
    "UsGradeRebuild",
    "UsGradeRow",
    "UsLedgerRow",
    "UsObservation",
    "UsPricePanel",
    "UsStockDirectionGradeContract",
    "UsStockDirectionGradeError",
    "UsStockDirectionGradeReport",
    "UsUniverseMember",
    "build_us_observation",
    "build_us_report",
    "contract_from_ledger_terms",
    "decision_moment_utc",
    "is_us_common_stock",
    "load_ledger",
    "load_us_market_caps",
    "load_us_membership",
    "month_end_observation_dates",
    "read_report",
    "register_observation",
    "registered_observation_dates",
    "settle_us_observation",
    "settle_us_stock_direction_grade",
    "store_panel_factory",
]
