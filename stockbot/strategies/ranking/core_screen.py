"""SC-2 — core(장기 편입) 후보 **횡단면 스크린** producer (순수·무네트워크·무시각의존).

## 무엇을 만드나

전 유니버스(≈2,700종)를 **산업(중분류) 안에서** 밸류·수익성·중간 모멘텀 percentile 로 재고,
설계 §KP ② 가중으로 합쳐 한 줄로 세운 :class:`~trade.shared.contracts.core_screen.CoreScreenSnapshot`.
입력은 이미 조립된 :class:`ScreenInput` 이라 이 모듈은 파일도 네트워크도 만지지 않는다
(조립·영속은 ``scripts/run_core_screen.py``).

## 🔴 경계 — 이 점수는 어디에도 주입되지 않는다 (§G · owner 지시)

**표시·후보 발굴 전용이다.** 단타 스캔의 랭킹(``candidate_ranker``)·``family_scores``·
``raw_factors`` 어디에도 이 점수를 넣지 않는다. forward edge 가 측정되기 전에 주입하면 검증되지
않은 신호가 진입 판정을 흔든다(SC 트랙 경계: "신 factor 는 forward 측정 전 표시·분석 전용").
데스크의 편입 게이트(``CompanyAnalysis`` → ``portfolio_admission_jobs``)도 우회하지 않는다 —
이 스크린은 "누구를 **깊게 볼지**"의 입력이고, 편입 결정은 분석과 대표님 클릭이 한다.

기계 강제 = ``tests/unit/test_core_screen.py`` 의 주입-금지 잠금(스캔 랭킹 모듈이 이 모듈을
import 하지 않는다).

## 설계 §KP ② 대비 — 무엇이 근사인가 (정직 표기)

======================  ===========================  ==========================================
설계 §KP ② 축            1층(이 모듈) 구현             차이
======================  ===========================  ==========================================
퀄리티 0.35 (GP/A·QMJ)   **ROE · OP/P 프록시**         매출총이익·총자산이 1층 데이터에 없다.
                                                     정본 GP/A 는 §5 2층(SC-3)이 상위 N 에 대해
                                                     계산한다(QMJ 결합은 여전히 미구현).
밸류 0.35 (E/P·CF/P·     E/P · S/P · B/P               CF/P 부재(현금흐름표 = DART). B/P 는
S/P·B/P)                                             ROE 역산 추정치(``derive_value_metrics``).
모멘텀 0.20 (KR 12-7)    12-7 중간 모멘텀               같음. Jang 2017·Shin 2017 — KR 에서
                                                     12-1 보다 12-7 이 우월하다는 근거.
투자(자산성장 역) 0.10    **부재**                      자산 시계열이 1층에 없다 → 가중에서 빠지고
                                                     ``missing_design_axes`` 로 각인된다.
======================  ===========================  ==========================================

그래서 실제 가중 합은 **0.90** 이고(``design_weight_covered``), 소비자는 이 점수가 설계의 90%만
반영한 근사임을 파일에서 직접 읽을 수 있다.

## 하지 않은 것 두 가지 (의도된 부재)

* **팩터 기대치 40% 감쇠(McLean-Pontiff)를 여기서 곱하지 않는다.** 그 감쇠는 *기대수익률*을
  사이징에 넣을 때의 규율인데, 이 산출물은 **percentile 가중평균(0~100 순위)** 이라 단조 변환에
  불변이다 — 모든 점수에 0.6 을 곱해도 순위가 같다. 감쇠가 붙어야 할 자리는 이 점수가 기대수익으로
  번역되는 지점이고, 그 배선은 존재하지 않는다(위 경계).
* **유동성·시총 하한을 두지 않는다(2026-08-04 재판정 — 인용 정정).** §KP ② 의 논지는 "소형주를
  **포함**하는 것이 소액 계좌의 구조적 우위(한국 팩터 수용한계의 ~1/3000, Kim&Park 2019)"이지
  **체결 하한의 면제가 아니다** — 근거를 하한 미도입의 정당화로 쓰면 인용 오용이다. 미도입의 실제
  근거는 **현 자본 규모**다: 종목당 편입액이 ~80만원 수준이라 일 거래대금 중앙값 0.5억원 종목에서도
  참여율이 1.6% 로 시장충격이 무시 가능하다. **자본이 10배가 되면 이 판정은 재검토 대상**이다
  (참여율 16% = 명백한 충격). 그때까지는 하한 대신 :attr:`ScreenInput.median_turnover_krw` 를 값으로
  싣고 얇은 종목에 :data:`~trade.shared.contracts.core_screen.FLAG_THIN_LIQUIDITY` 를 붙여 화면이
  보게 한다(숨김 아님). 실제 체결 가능성 판정은 분석·집행(트랜치)이 맡는다.

## 밸류 축의 정보 중복 — 알고 쓰는 근사 (F7/F8)

* **B/P 는 독립 정보가 없다.** ``derive_value_metrics`` 는 자기자본을 ``연환산순이익/(ROE/100)`` 로
  역산하므로 항등식 ``B/P ≡ E/P ÷ (ROE/100)`` 가 성립한다 — 즉 B/P 축은 E/P 와 ROE 의 함수이고,
  밸류 family 안에서 **E/P 를 한 번 더 세는 효과**를 낸다.
* **OP/P 는 자리만 퀄리티다.** 분모가 시가총액인 가격 yield 라 거동은 밸류에 가깝다.
* 그래서 family 가중(밸류0.35·퀄리티0.35·모멘텀0.20)이 말하는 것과 **실제 노출**이 다르다:
  가격 yield 58% · 가격무관 퀄리티(ROE) 19% · 모멘텀 22%(설계 의도 39/39/22 대비). 이 값은
  :func:`effective_axis_exposure` 가 계산해 스냅샷에 각인하고 화면이 그대로 읽는다.
* **1층의 축 구성은 그대로 둔다** — 정본화(GP/A·CF/P·지배주주 장부가·TTM)는 전 유니버스가 아니라
  **상위 N 만** DART 로 다시 재는 2층(SC-3, 이 파일 §5 :func:`build_deep_screen`)이 맡는다. 1층을
  통째로 정본화하려면 종목당 DART 2콜 × 2,700종목이라 콜 예산 밖이고, 애초에 1층의 역할은
  "누구를 깊게 볼지"를 고르는 것이다.

## 2층(SC-3)과의 관계

1층 스냅샷은 **그대로 남는다**. 2층은 별도 스냅샷(``core_screen_deep``)으로 나가고, 화면은 두
층을 병합해 "정본화 전후"를 나란히 보여준다. 그래서 이 모듈의 태그(``annualization_tail`` 등)는
지워지지 않고, 2층이 그것을 **해소했다는 사실**이 따로 표시된다.
"""
from __future__ import annotations

import statistics
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import datetime

from stockbot.market_data.market_regime import _percentile_rank

# 2층은 수집기가 만든 정본 재무 dataclass 를 그대로 받는다(같은 필드를 다시 정의하지 않는다 —
# ``signals/enrich/fundamentals`` 가 ``observe.providers.kis_fundamentals`` 를 쓰는 것과 같은 형태).
from stockbot.markets.kr.sources.dart_deep_financials import DeepFinancials
from stockbot.shared.contracts.core_screen import (
    ALL_AXES,
    ALL_EXPOSURES,
    ALL_FAMILIES,
    AXIS_BOOK_TO_PRICE,
    AXIS_EARNINGS_YIELD,
    AXIS_MOMENTUM,
    AXIS_OPERATING_YIELD,
    AXIS_ROE,
    AXIS_SALES_YIELD,
    BASIS_MARKET,
    BASIS_SECTOR,
    EXPOSURE_MOMENTUM,
    EXPOSURE_PRICE_YIELD,
    EXPOSURE_QUALITY_NON_PRICE,
    FAMILY_MOMENTUM,
    FAMILY_QUALITY,
    FAMILY_VALUE,
    FLAG_ANNUALIZATION_TAIL,
    FLAG_CONSOLIDATED_SCALE,
    FLAG_STALE_FISCAL,
    FLAG_THIN_LIQUIDITY,
    MOMENTUM_AXES,
    QUALITY_AXES,
    VALUE_AXES,
    CoreScreenExclusion,
    CoreScreenRow,
    CoreScreenSnapshot,
)
from stockbot.shared.contracts.core_screen_deep import (
    BASIS_L1_MARKET,
    BASIS_L1_REUSED,
    BASIS_L1_SECTOR,
    BASIS_L2_SET,
    DEEP_ALL_AXES,
    DEEP_ALL_FAMILIES,
    DEEP_AXIS_ASSET_GROWTH_INVERSE,
    DEEP_AXIS_BOOK_TO_PRICE,
    DEEP_AXIS_CASH_FLOW_YIELD,
    DEEP_AXIS_EARNINGS_YIELD,
    DEEP_AXIS_GROSS_PROFIT_TO_ASSETS,
    DEEP_AXIS_MOMENTUM,
    DEEP_AXIS_SALES_YIELD,
    DEEP_FAMILY_INVESTMENT,
    DEEP_FAMILY_MOMENTUM,
    DEEP_FAMILY_QUALITY,
    DEEP_FAMILY_VALUE,
    DEEP_FLAG_ANNUALIZATION_CORRECTED,
    DEEP_FLAG_BOOK_VALUE_CANONICAL,
    DEEP_FLAG_MINORITY_HEAVY,
    DEEP_FLAG_SEPARATE_STATEMENT,
    DEEP_FLAG_STALE_FISCAL,
    DEEP_FLAG_TTM_UNAVAILABLE,
    DEEP_INVESTMENT_AXES,
    DEEP_MOMENTUM_AXES,
    DEEP_QUALITY_AXES,
    DEEP_VALUE_AXES,
    CoreScreenDeepFailure,
    CoreScreenDeepRow,
    CoreScreenDeepSnapshot,
    DeepFinancialProvenance,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.ranking.factor_normalize import combine_profile, normalize_batch

# 업종 미부여 코드(KIS 마스터) — 이 코드는 산업이 아니라 "분류 없음"이라 한 그룹으로 묶으면
# 서로 무관한 종목 247개가 가짜 산업이 된다(실측 2026-08-04). 전시장 basis 로 보낸다.
UNCLASSIFIED_SECTOR_CODE = "0000"

# 설계 §KP ② 가중 중 1층에서 계산 불가라 빠진 축(스냅샷에 그대로 각인된다).
MISSING_DESIGN_AXES: tuple[str, ...] = ("investment_asset_growth_0.10",)

SNAPSHOT_NOTES: tuple[str, ...] = (
    "표시·발굴 전용 — 단타 스캔 랭킹/family_scores/raw_factors 주입 0(forward 측정 전).",
    "퀄리티는 ROE·OP/P 프록시다(§KP ② 정본 GP/A+QMJ 는 DART 보강 = SC-3).",
    "B/P ≡ E/P ÷ (ROE/100) — 자기자본 역산이라 독립 정보가 없고 밸류 안에서 E/P 를 이중 계상한다.",
    "OP/P 는 퀄리티 family 에 있지만 분모가 시총인 가격 yield 다(거동은 밸류).",
    "그래서 실효 노출 = 가격yield 58% · 가격무관 퀄리티(ROE) 19% · 모멘텀 22%"
    "(설계 의도 39/39/22) — effective_axis_exposure 필드가 정본.",
    "모멘텀 = 12-7 중간모멘텀(KR 전용 근거 Jang 2017·Shin 2017).",
    "복합점수는 percentile 가중평균이지 기대수익률이 아니다(감쇠는 사이징 단계 규율).",
    "유동성·시총 하한 없음 — 근거는 현 자본 규모(종목당 ~80만원·참여율 1.6%)이며 자본 10배 시 "
    "재판정 대상. 얇은 종목은 thin_liquidity 태그로 표시.",
    "재무 기준일은 행마다 다르다(fiscal_period_end·months_accumulated) — 분기 실적 연환산은 "
    "annualization_tail 태그로 구분.",
)

# 실효 노출(F7/F8) 계산에 쓰는 축 분류 — "어느 family 에 있나"가 아니라 "무엇의 함수인가"로 나눈다.
_PRICE_YIELD_AXES: frozenset[str] = frozenset(
    {AXIS_EARNINGS_YIELD, AXIS_SALES_YIELD, AXIS_BOOK_TO_PRICE, AXIS_OPERATING_YIELD}
)
_NON_PRICE_QUALITY_AXES: frozenset[str] = frozenset({AXIS_ROE})

# family → 축 묶음(계약 상수 재사용 — 이름 이원화 금지).
_FAMILY_AXES: Mapping[str, tuple[str, ...]] = {
    FAMILY_VALUE: VALUE_AXES,
    FAMILY_QUALITY: QUALITY_AXES,
    FAMILY_MOMENTUM: MOMENTUM_AXES,
}

# combine_profile 의 coverage 게이트를 실질 무효화하는 값. family 내부는 "축 하나만 있어도 낸다"가
# 계약이고(결측 축은 그 축만 제외), 등재 여부는 아래 ``min_families`` 가 **명시적으로** 판정한다 —
# 커버리지 실수(float 임계로 family 수를 암묵 인코딩)를 만들지 않기 위해 게이트를 한 곳에만 둔다.
_ANY_AXIS_COVERAGE = 1e-9


@dataclass(frozen=True)
class CoreScreenParams:
    """스크린 파라미터 — 전부 이름 있는 값(매직넘버 금지)."""

    momentum_start_days: int = 252   # 12개월 거래일 — 모멘텀 윈도우 시작(t-252)
    momentum_end_days: int = 147     # 7개월 거래일 — 모멘텀 윈도우 끝(t-147, 최근 7개월 제외)
    momentum_anchor_tolerance_days: int = 5   # 윈도우 양끝 봉 허용 지연(휴장·거래정지 흡수)
    momentum_min_bars: int = 80      # 윈도우 내 최소 완료봉(106거래일 중 — 미만이면 계산 거부)
    liquidity_window_days: int = 60  # 중앙값 거래대금 관측 창(최근 60거래일)
    liquidity_min_bars: int = 30     # 그 창의 최소 봉 수
    min_sector_group: int = 10       # 산업내 percentile 최소 표본(미만 → 전시장 basis)
    min_market_obs: int = 30         # 전시장 percentile 최소 표본(factor_normalize 관례)
    min_families: int = 2            # 등재 최소 family 수(밸류·퀄리티·모멘텀 중)
    top_n: int = 50                  # 상위 표시 개수(스냅샷은 전 종목을 담고 이건 접두부 길이)
    # ── 표시 태그 임계(값을 지우지 않고 "의심하라"고 표시만 한다) ──────────────────
    annualization_tail_yield: float = 0.33   # 분기 실적 연환산 E/P 가 이 이상(PER<3) = 외삽 꼬리
    annualization_tail_months: int = 3       # 그 판정을 적용할 누적 개월(1분기)
    consolidated_scale_sales_yield: float = 5.0  # S/P 가 이 이상 = 연결매출·지주 스케일 의심
    stale_fiscal_days: int = 275             # 재무 기준일이 가격일보다 이만큼 과거면 stale(≈3분기)
    thin_liquidity_krw: float = 1e8          # 일 거래대금 중앙값 1억원 미만 = 체결 난이도 표시
    weights: Mapping[str, float] = field(
        default_factory=lambda: {
            FAMILY_VALUE: 0.35,      # §KP ② 밸류
            FAMILY_QUALITY: 0.35,    # §KP ② 퀄리티(여기서는 프록시)
            FAMILY_MOMENTUM: 0.20,   # §KP ② 모멘텀
        }
    )

    def __post_init__(self) -> None:
        if self.momentum_start_days <= self.momentum_end_days:
            raise ValueError("momentum_start_days must exceed momentum_end_days")
        if self.momentum_end_days < 0 or self.momentum_anchor_tolerance_days < 0:
            raise ValueError("momentum_end_days/anchor tolerance must be >= 0")
        if self.momentum_min_bars < 2:
            raise ValueError("momentum_min_bars must be >= 2")
        if 2 * self.momentum_anchor_tolerance_days >= self.momentum_window_bars:
            # 허용지연이 창의 절반을 넘으면 양끝 앵커가 서로를 지나쳐 창이 뒤집힌다.
            raise ValueError("momentum_anchor_tolerance_days must stay under half the window")
        if self.liquidity_window_days < 1 or self.liquidity_min_bars < 1:
            raise ValueError("liquidity window/min bars must be >= 1")
        if self.min_sector_group < 2 or self.min_market_obs < 2:
            raise ValueError("min_sector_group/min_market_obs must be >= 2")
        if not 1 <= self.min_families <= len(ALL_FAMILIES):
            raise ValueError(f"min_families must be within [1, {len(ALL_FAMILIES)}]")
        if self.top_n < 1:
            raise ValueError("top_n must be >= 1")
        if set(self.weights) != set(ALL_FAMILIES):
            raise ValueError(f"weights keys must be exactly {list(ALL_FAMILIES)}")
        if any(w <= 0 for w in self.weights.values()):
            raise ValueError("weights must all be > 0")
        if not 1 <= self.annualization_tail_months <= 12:
            raise ValueError("annualization_tail_months must be within [1, 12]")
        if self.annualization_tail_yield <= 0 or self.consolidated_scale_sales_yield <= 0:
            raise ValueError("tag thresholds must be > 0")
        if self.stale_fiscal_days < 1 or self.thin_liquidity_krw < 0:
            raise ValueError("stale_fiscal_days must be >= 1 and thin_liquidity_krw >= 0")

    @property
    def momentum_window_bars(self) -> int:
        """모멘텀 윈도우가 덮는 거래일 수(양끝 포함) — 데이터 요구량 판정에 쓴다."""
        return self.momentum_start_days - self.momentum_end_days + 1

    @property
    def required_trading_days(self) -> int:
        """스크린 1회에 필요한 최소 완료 거래일 수(앵커 t-252 를 잡으려면 253일)."""
        return self.momentum_start_days + 1


@dataclass(frozen=True)
class ScreenInput:
    """한 종목의 스크린 입력 사실 — 밸류 스냅샷 + 업종 + 가격 파생을 조립한 결과.

    값이 없으면 ``None`` 이고 그 사유는 :attr:`blank_reasons` 에 남는다(0 으로 채우지 않는다).
    ``fiscal_period_end``·``months_accumulated`` 는 밸류 축의 **vintage**(어느 시점 재무를 몇 개월치
    연환산했나)라 반드시 함께 흘러야 한다 — 없으면 "1분기×4"와 "연간 확정"이 화면에서 같아 보인다.
    """

    symbol: str
    name: str
    board: str
    sector: str
    sector_code: str
    market_cap_100m: int | None = None
    earnings_yield: float | None = None
    sales_yield: float | None = None
    book_to_price: float | None = None
    roe_pct: float | None = None
    operating_yield: float | None = None
    momentum_12_7: float | None = None
    median_turnover_krw: float | None = None
    close: float | None = None
    close_date: str = ""
    fiscal_period_end: str = ""
    months_accumulated: int | None = None
    blank_reasons: tuple[str, ...] = ()

    def axis_values(self) -> dict[str, float | None]:
        return {
            AXIS_EARNINGS_YIELD: self.earnings_yield,
            AXIS_SALES_YIELD: self.sales_yield,
            AXIS_BOOK_TO_PRICE: self.book_to_price,
            AXIS_ROE: self.roe_pct,
            AXIS_OPERATING_YIELD: self.operating_yield,
            AXIS_MOMENTUM: self.momentum_12_7,
        }


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 가격 파생 (순수 — 완료봉만 받는다)
# ══════════════════════════════════════════════════════════════════════════════════════


def intermediate_momentum(
    bars: Sequence[DailyBar],
    *,
    start_deadline: str,
    end_floor: str,
    min_bars: int,
) -> float | None:
    """12-7 중간 모멘텀 = ``close(윈도우 끝) / close(윈도우 시작) - 1``. 불충분하면 None.

    ``bars`` 는 **모멘텀 윈도우 [t-252, t-147] 로 이미 잘린** 완료봉(오래된→최신)이다. 호출자가
    시장 거래일 캘린더로 그 구간을 잡고, 구간 안에서 그 종목이 실제 거래한 봉만 넘어온다.

    왜 **위치 인덱스가 아니라 날짜 앵커**인가: 종목마다 거래정지·단기 상폐유예로 결측일이 달라
    "뒤에서 252번째 봉"은 종목마다 다른 날짜를 가리킨다 — 같은 cross-section 에 서로 다른 기간의
    수익률이 섞이면 순위가 기간 차이를 재는 것이 된다. 그래서 캘린더 날짜로 창을 고정하고, 양끝
    봉이 그 앵커에서 ``tolerance`` 거래일 이상 밀리면(``start_deadline``·``end_floor``) **계산을
    거부**한다(가까운 아무 봉으로 대체하지 않는다).

    가격은 미수정(unadjusted) 벌크 캐시라 corporate action 이 낀 구간은 애초에 호출자
    (``MarketOhlcvCache.history_fetch``)가 통째로 비워 보낸다 — 이 함수는 그 빈 시퀀스를 None 으로
    돌려주며, 분할 보정 흉내를 내지 않는다.
    """
    if len(bars) < min_bars:
        return None
    first, last = bars[0], bars[-1]
    if first.date > start_deadline or last.date < end_floor:
        return None
    if first.close <= 0 or last.close <= 0:
        return None
    return last.close / first.close - 1.0


def median_turnover_krw(bars: Sequence[DailyBar], *, min_bars: int) -> float | None:
    """최근 창의 **일 거래대금 중앙값**(종가×거래량, 원). 표본 부족 → None.

    per-date 벌크 캐시에는 공식 거래대금 컬럼이 없어 ``close × volume`` 근사다(공식 체결대금은
    Σ 체결가×수량이라 장중 변동만큼 차이가 난다). 중앙값을 쓰는 이유 = 하루짜리 이벤트 거래대금이
    평균을 들어올려 "유동성 있다"고 오도하는 것을 막기 위함이다. 이 값은 **게이트가 아니라 표시
    항목**이다(모듈 docstring 의 '하지 않은 것' 참조).
    """
    values = [
        bar.close * bar.volume
        for bar in bars
        if bar.close > 0 and bar.volume >= 0
    ]
    if len(values) < min_bars:
        return None
    return float(statistics.median(values))


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 실효 노출 · vintage · 표시 태그 (값을 바꾸지 않고 "어떻게 읽어야 하나"를 붙인다)
# ══════════════════════════════════════════════════════════════════════════════════════


def effective_axis_exposure(weights: Mapping[str, float]) -> dict[str, float]:
    """family 가중 → **실제 노출**(가격yield / 가격무관 퀄리티 / 모멘텀) 비중.

    family 이름은 설계의 의도를 말하지만 축의 실체는 다르다(모듈 docstring §밸류 축의 정보 중복):
    OP/P 는 퀄리티 family 에 있어도 분모가 시총인 가격 yield 다. family 가중을 그 family 의 축 수로
    나눠 축 단위 가중을 만든 뒤, 축의 **성격**으로 다시 묶는다. 합은 1.0 이다.
    """
    total = sum(w for w in weights.values() if w > 0)
    if total <= 0:
        return dict.fromkeys(ALL_EXPOSURES, 0.0)
    buckets = dict.fromkeys(ALL_EXPOSURES, 0.0)
    for family, axes in _FAMILY_AXES.items():
        weight = weights.get(family, 0.0)
        if weight <= 0 or not axes:
            continue
        per_axis = weight / len(axes)
        for axis in axes:
            if axis in _PRICE_YIELD_AXES:
                buckets[EXPOSURE_PRICE_YIELD] += per_axis
            elif axis in _NON_PRICE_QUALITY_AXES:
                buckets[EXPOSURE_QUALITY_NON_PRICE] += per_axis
            else:
                buckets[EXPOSURE_MOMENTUM] += per_axis
    return {key: value / total for key, value in buckets.items()}


def _days_between(earlier: str, later: str) -> int | None:
    """``YYYYMMDD`` 두 날짜의 일수 차(later-earlier). 형식이 아니면 None(추정 금지)."""
    try:
        start = datetime.strptime(earlier, "%Y%m%d")
        end = datetime.strptime(later, "%Y%m%d")
    except ValueError:
        return None
    return (end - start).days


def row_flags(row: ScreenInput, *, price_asof: str, params: CoreScreenParams) -> tuple[str, ...]:
    """이 행의 값을 **의심할 이유** 태그. 값을 지우거나 순위를 바꾸지 않는다(표시 전용).

    ①``annualization_tail`` — 1분기 실적을 4배 한 E/P 가 극단(PER<3)이면 연환산 외삽의 꼬리다
    (일회성 이익·계절성이 그대로 12개월로 곱해진 상태). ②``consolidated_scale_suspect`` — S/P 가
    비정상적으로 크면 연결매출 대비 시총이 작은 지주·유통 구조일 가능성이 높다(매출의 대부분이
    지배주주 몫이 아님). ③``stale_fiscal_vintage`` — 재무 기준일이 가격일보다 크게 과거.
    ④``thin_liquidity`` — 일 거래대금 중앙값이 얇음. ①~③ 의 정본 해소는 §5 2층(:func:`build_deep_screen`)
    이 상위 N 에 대해 수행하고, 그 결과는 별도 스냅샷에 실린다(이 태그는 지우지 않는다 — 신구 병기).
    """
    flags: list[str] = []
    earnings = row.earnings_yield
    if (
        row.months_accumulated is not None
        and row.months_accumulated <= params.annualization_tail_months
        and earnings is not None
        and earnings >= params.annualization_tail_yield
    ):
        flags.append(FLAG_ANNUALIZATION_TAIL)
    if row.sales_yield is not None and row.sales_yield >= params.consolidated_scale_sales_yield:
        flags.append(FLAG_CONSOLIDATED_SCALE)
    if row.fiscal_period_end and price_asof:
        age = _days_between(row.fiscal_period_end, price_asof)
        if age is not None and age >= params.stale_fiscal_days:
            flags.append(FLAG_STALE_FISCAL)
    if (
        row.median_turnover_krw is not None
        and row.median_turnover_krw < params.thin_liquidity_krw
    ):
        flags.append(FLAG_THIN_LIQUIDITY)
    return tuple(flags)


def _vintage_label(fiscal_period_end: str) -> str:
    """``20260331`` → ``2026Q1`` · ``20251231`` → ``2025FY``. 판독 불가는 ``unknown``.

    화면이 "이 cross-section 에 몇 분기가 섞였나"를 한눈에 읽게 하는 축약이다(원값은 행에 그대로 있다).
    """
    if len(fiscal_period_end) != 8 or not fiscal_period_end.isdigit():
        return "unknown"
    year, month = fiscal_period_end[:4], int(fiscal_period_end[4:6])
    if month == 12:
        return f"{year}FY"
    if month in (3, 6, 9):
        return f"{year}Q{month // 3}"
    return f"{year}M{month:02d}"


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 횡단면 percentile
# ══════════════════════════════════════════════════════════════════════════════════════


def _sector_key(row: ScreenInput) -> str:
    """산업 그룹 키. 미부여(``0000``·빈값)는 그룹을 만들지 않는다(빈 문자열 = 전시장 basis)."""
    code = (row.sector_code or "").strip()
    if not code or code == UNCLASSIFIED_SECTOR_CODE:
        return ""
    return code


def _axis_percentiles(
    rows: Mapping[str, ScreenInput], params: CoreScreenParams
) -> tuple[dict[str, dict[str, float | None]], dict[str, str], dict[str, int], dict[str, list[str]]]:
    """축별 percentile + 행별 basis·산업 표본수·축 폴백 사유.

    두 단계다. ①산업 표본이 충분한 그룹은 **그 안에서** 잰다(같은 산업의 PER 끼리 비교해야
    의미가 있다). ②표본이 모자라거나(그룹 <``min_sector_group``) 업종이 없거나, 그 축의 산업내
    분포가 변별 불가(전원 동률·결측 과다)면 **전시장**으로 폴백하고 그 사실을 행에 기록한다.
    """
    symbols = sorted(rows)
    groups: dict[str, list[str]] = {}
    for symbol in symbols:
        groups.setdefault(_sector_key(rows[symbol]), []).append(symbol)

    basis: dict[str, str] = {}
    group_size: dict[str, int] = {}
    for key, members in groups.items():
        eligible = bool(key) and len(members) >= params.min_sector_group
        for symbol in members:
            basis[symbol] = BASIS_SECTOR if eligible else BASIS_MARKET
            group_size[symbol] = len(members) if key else 0

    percentiles: dict[str, dict[str, float | None]] = {}
    fallbacks: dict[str, list[str]] = {symbol: [] for symbol in symbols}
    for axis in ALL_AXES:
        values = {symbol: rows[symbol].axis_values()[axis] for symbol in symbols}
        market_scores = normalize_batch(values, min_obs=params.min_market_obs)
        axis_scores: dict[str, float | None] = {}
        for key, members in groups.items():
            eligible = bool(key) and len(members) >= params.min_sector_group
            sector_scores = (
                normalize_batch(
                    {symbol: values[symbol] for symbol in members},
                    min_obs=params.min_sector_group,
                )
                if eligible
                else {}
            )
            for symbol in members:
                score = sector_scores.get(symbol)
                if score is None and eligible and values[symbol] is not None:
                    # 산업내 분포가 이 축에서 변별 불가(표본 부족·동률) → 전시장으로만 폴백.
                    score = market_scores.get(symbol)
                    if score is not None:
                        fallbacks[symbol].append(f"axis_market_fallback:{axis}")
                elif not eligible:
                    score = market_scores.get(symbol)
                axis_scores[symbol] = score
        percentiles[axis] = axis_scores
    return percentiles, basis, group_size, fallbacks


def _family_scores(
    percentiles: Mapping[str, Mapping[str, float | None]], symbols: Sequence[str]
) -> dict[str, dict[str, float | None]]:
    """family 별 점수 = 그 family 축들의 **동일가중 평균**(결측 축은 재정규화로 제외).

    동일가중은 설계 관례(``factor_normalize`` §4 equal-within-family)이고, 축 하나만 있어도 낸다 —
    등재 판정은 family 수 게이트가 따로 한다.
    """
    out: dict[str, dict[str, float | None]] = {}
    for family, axes in _FAMILY_AXES.items():
        out[family] = combine_profile(
            {axis: {s: percentiles[axis].get(s) for s in symbols} for axis in axes},
            dict.fromkeys(axes, 1.0),
            min_coverage=_ANY_AXIS_COVERAGE,
        )
    return out


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 스냅샷 조립
# ══════════════════════════════════════════════════════════════════════════════════════


def build_core_screen(
    inputs: Iterable[ScreenInput],
    *,
    market: str,
    trading_date: str,
    generated_at_utc: str,
    price_asof: str,
    momentum_window: tuple[str, str],
    value_asof: str = "",
    sector_asof: str = "",
    params: CoreScreenParams | None = None,
) -> CoreScreenSnapshot:
    """조립된 종목 사실 → 랭킹된 :class:`CoreScreenSnapshot` (순수).

    등재 조건은 하나다: **family 가 ``min_families`` 개 이상 살아 있을 것**. 못 넘긴 종목은 사라지지
    않고 ``exclusions`` 에 사유와 함께 남는다(어느 family 가 왜 비었는지 = 다음 슬라이스의 작업
    목록이다).
    """
    p = params or CoreScreenParams()
    materialized = list(inputs)
    rows = {row.symbol: row for row in materialized}
    if len(rows) != len(materialized):
        # 같은 종목이 두 번 들어오면 어느 쪽 사실이 이겼는지 알 수 없다 — 조용히 덮지 않는다.
        raise ValueError("duplicate symbols in inputs")
    symbols = sorted(rows)

    percentiles, basis, group_size, fallbacks = _axis_percentiles(rows, p)
    families = _family_scores(percentiles, symbols)
    composite = combine_profile(
        {family: families[family] for family in ALL_FAMILIES},
        dict(p.weights),
        min_coverage=_ANY_AXIS_COVERAGE,
    )

    ranked: list[CoreScreenRow] = []
    exclusions: list[CoreScreenExclusion] = []
    for symbol in symbols:
        source = rows[symbol]
        family_scores = {family: families[family].get(symbol) for family in ALL_FAMILIES}
        available = [f for f, v in family_scores.items() if v is not None]
        score = composite.get(symbol)
        if len(available) < p.min_families or score is None:
            reasons = [
                f"insufficient_families:{len(available)}<{p.min_families}",
                *(f"family_missing:{f}" for f in ALL_FAMILIES if family_scores[f] is None),
                *source.blank_reasons,
            ]
            exclusions.append(
                CoreScreenExclusion(symbol=symbol, name=source.name, reasons=tuple(reasons))
            )
            continue
        ranked.append(
            CoreScreenRow(
                symbol=symbol,
                name=source.name,
                board=source.board,
                sector=source.sector,
                sector_code=source.sector_code,
                percentile_basis=basis[symbol],
                sector_group_size=group_size[symbol],
                composite_score=score,
                family_scores=family_scores,
                axis_percentiles={a: percentiles[a].get(symbol) for a in ALL_AXES},
                axis_values=source.axis_values(),
                market_cap_100m=source.market_cap_100m,
                median_turnover_krw=source.median_turnover_krw,
                close=source.close,
                close_date=source.close_date,
                fiscal_period_end=source.fiscal_period_end,
                months_accumulated=source.months_accumulated,
                flags=row_flags(source, price_asof=price_asof, params=p),
                blank_reasons=(*source.blank_reasons, *fallbacks[symbol]),
            )
        )
    # 동점은 종목코드 오름차순 — 같은 입력이면 같은 순서(결정론).
    ranked.sort(key=lambda row: (-row.composite_score, row.symbol))

    vintage_counts: dict[str, int] = {}
    for row in ranked:
        label = _vintage_label(row.fiscal_period_end)
        vintage_counts[label] = vintage_counts.get(label, 0) + 1

    notes = list(SNAPSHOT_NOTES)
    if value_asof and price_asof and value_asof > price_asof:
        # forward 측정의 진입 기준은 ``price_asof`` 종가인데 재무 스냅샷이 그 뒤에 취득됐다면,
        # 그 사이(≤ 며칠)에 공시된 실적이 순위에 들어갔을 수 있다 — 스크린을 **오늘 쓰는 데는**
        # 문제가 없지만 그날을 등재일로 잰 forward 수치에는 그만큼의 정보 우위가 섞인다.
        # 숨기지 않고 파일에 각인해 측정 소비자가 감안하게 한다.
        notes.append(
            f"재무 as-of({value_asof})가 가격 as-of({price_asof})보다 늦다 — "
            "이 등재일의 forward 수치는 그 간격만큼 재무 정보 우위를 포함할 수 있다."
        )

    return CoreScreenSnapshot(
        market=market,
        trading_date=trading_date,
        generated_at_utc=generated_at_utc,
        price_asof=price_asof,
        value_asof=value_asof,
        sector_asof=sector_asof,
        momentum_window=momentum_window,
        weights=dict(p.weights),
        missing_design_axes=MISSING_DESIGN_AXES,
        universe_count=len(rows),
        top_n=min(p.top_n, len(ranked)),
        effective_axis_exposure=effective_axis_exposure(p.weights),
        fiscal_vintage_counts=vintage_counts,
        rows=tuple(ranked),
        exclusions=tuple(exclusions),
        notes=tuple(notes),
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 2층 심화(SC-3) — DART 정본 재무로 상위 N 을 다시 잰다
# ══════════════════════════════════════════════════════════════════════════════════════
#
# 여기부터는 **1층 스냅샷 + 상위 N 의 DART 정본 재무**를 받아 설계 §KP ② 가중 1.00 전부로 다시
# 세우는 순수 함수다(네트워크 0 — 수집은 ``stockbot.markets.kr.sources.dart_deep_financials``).
# 1층과 같은 파일에 두는 이유: 축 이름·모집단 규칙·family 결합을 **한 곳에서** 소유하기 위해서다
# (두 파일로 나누면 percentile 규칙이 곧 갈라진다).

# 2층 축 → 대응하는 1층 축. 여기 있는 축은 **1층 분포에 삽입**해서 percentile 을 잰다.
_DEEP_TO_LAYER1_AXIS: Mapping[str, str] = {
    DEEP_AXIS_EARNINGS_YIELD: AXIS_EARNINGS_YIELD,
    DEEP_AXIS_SALES_YIELD: AXIS_SALES_YIELD,
    DEEP_AXIS_BOOK_TO_PRICE: AXIS_BOOK_TO_PRICE,
    DEEP_AXIS_MOMENTUM: AXIS_MOMENTUM,
}

_DEEP_FAMILY_AXES: Mapping[str, tuple[str, ...]] = {
    DEEP_FAMILY_VALUE: DEEP_VALUE_AXES,
    DEEP_FAMILY_QUALITY: DEEP_QUALITY_AXES,
    DEEP_FAMILY_MOMENTUM: DEEP_MOMENTUM_AXES,
    DEEP_FAMILY_INVESTMENT: DEEP_INVESTMENT_AXES,
}

DEEP_SNAPSHOT_NOTES: tuple[str, ...] = (
    "2층 = 1층 상위 N 만 DART 정식 재무로 다시 잰 값이다. 1층 스냅샷은 그대로 남고 화면이 둘을 "
    "병합해 정본화 전후를 나란히 보여준다.",
    "TTM = 당기 누적 + 직전 사업연도 - 전년 동기 누적(분기 실적 ×4 외삽 제거).",
    "B/P 는 지배주주지분(EquityAttributableToOwnersOfParent) 실측이다 — 1층의 ROE 역산 추정이 아니다.",
    "퀄리티 = GP/A(매출총이익/총자산) 단독이다. 설계 §KP ② 의 QMJ 결합은 안전성·성장성 축의 "
    "시계열 표본이 더 필요해 이 슬라이스에 넣지 않았다(가중은 GP/A 가 전부 받는다).",
    "percentile 모집단: 1층에도 있는 축(E/P·S/P·B/P·모멘텀)은 **1층 전 단면 분포에 삽입**해 재고, "
    "1층에 없는 축(GP/A·CF/P·자산성장)만 2층 집합 안에서 잰다 — 행마다 axis_basis 로 각인한다.",
    "삽입의 한계: 1층 분포는 ×4 연환산 값들로 만들어졌고 삽입값은 TTM 이라 분포 성격이 다르다. "
    "외삽으로 부풀었던 종목일수록 percentile 이 내려가며, 그것이 이 층이 노린 교정이다.",
    "복합점수는 percentile 가중평균(0~100)이지 기대수익률이 아니다. 단타 스캔 랭킹 주입 0.",
)


@dataclass(frozen=True)
class DeepScreenParams:
    """2층 파라미터 — 설계 §KP ② 가중을 **전부** 배분한다(1층의 0.90 대비 1.00)."""

    min_families: int = 2          # 등재 최소 family 수(밸류·퀄리티·모멘텀·투자 중)
    min_deep_obs: int = 10         # 2층 집합 내 percentile 최소 표본(미만 → 그 축 None)
    min_sector_population: int = 10  # 1층 산업내 분포 삽입 최소 표본(1층 min_sector_group 동형)
    annualization_delta: float = 0.30   # TTM 이 1층 연환산과 이만큼 다르면 교정 태그
    minority_ratio_floor: float = 0.80  # 지배주주 귀속 순이익 비율 하한(미만 = 표시 태그)
    stale_receipt_days: int = 275       # 최신 공시 접수일이 이만큼 과거면 stale 태그(≈3분기)
    weights: Mapping[str, float] = field(
        default_factory=lambda: {
            DEEP_FAMILY_VALUE: 0.35,       # §KP ② 밸류(E/P·CF/P·S/P·B/P 전부 정본)
            DEEP_FAMILY_QUALITY: 0.35,     # §KP ② 퀄리티(GP/A)
            DEEP_FAMILY_MOMENTUM: 0.20,    # §KP ② 모멘텀(1층 12-7 승계)
            DEEP_FAMILY_INVESTMENT: 0.10,  # §KP ② 투자(자산성장 역)
        }
    )

    def __post_init__(self) -> None:
        if not 1 <= self.min_families <= len(DEEP_ALL_FAMILIES):
            raise ValueError(f"min_families must be within [1, {len(DEEP_ALL_FAMILIES)}]")
        if self.min_deep_obs < 2 or self.min_sector_population < 2:
            raise ValueError("min_deep_obs/min_sector_population must be >= 2")
        if self.annualization_delta <= 0:
            raise ValueError("annualization_delta must be > 0")
        if not 0.0 < self.minority_ratio_floor <= 1.0:
            raise ValueError("minority_ratio_floor must be within (0, 1]")
        if self.stale_receipt_days < 1:
            raise ValueError("stale_receipt_days must be >= 1")
        if set(self.weights) != set(DEEP_ALL_FAMILIES):
            raise ValueError(f"weights keys must be exactly {list(DEEP_ALL_FAMILIES)}")
        if any(weight <= 0 for weight in self.weights.values()):
            raise ValueError("weights must all be > 0")


def _ratio(numerator: float | None, denominator: float | None) -> float | None:
    """분자/분모 — 분모가 없거나 0 이하면 None(0 나눗셈·부호 뒤집힘을 값으로 만들지 않는다)."""
    if numerator is None or denominator is None or denominator <= 0:
        return None
    return numerator / denominator


def deep_axis_values(
    facts: DeepFinancials, *, market_cap_100m: int | None
) -> tuple[dict[str, float | None], list[str]]:
    """정본 재무 → 2층 축 원값 + 결측 사유. 시가총액은 1층 마스터 값(억원)을 그대로 쓴다.

    가격 yield 4종의 분모는 **시가총액(원)** 이라 1층과 단위가 같다 — 그래야 1층 분포에 삽입해도
    의미가 성립한다. GP/A 만 분모가 총자산이라 가격과 무관하다(그래서 퀄리티 축이다).
    """
    reasons: list[str] = []
    market_cap_krw = (
        float(market_cap_100m) * 1e8
        if market_cap_100m is not None and market_cap_100m > 0
        else None
    )
    if market_cap_krw is None:
        reasons.append("market_cap_missing")
    values: dict[str, float | None] = {
        DEEP_AXIS_EARNINGS_YIELD: _ratio(facts.ttm_net_income_controlling, market_cap_krw),
        DEEP_AXIS_CASH_FLOW_YIELD: _ratio(facts.ttm_operating_cash_flow, market_cap_krw),
        DEEP_AXIS_SALES_YIELD: _ratio(facts.ttm_revenue, market_cap_krw),
        DEEP_AXIS_BOOK_TO_PRICE: _ratio(facts.controlling_equity, market_cap_krw),
        DEEP_AXIS_GROSS_PROFIT_TO_ASSETS: _ratio(facts.ttm_gross_profit, facts.total_assets),
        DEEP_AXIS_MOMENTUM: None,  # 1층 값 승계(호출자가 채운다)
        DEEP_AXIS_ASSET_GROWTH_INVERSE: (
            None if facts.asset_growth is None else -facts.asset_growth
        ),
    }
    for axis, value in values.items():
        if value is None and axis != DEEP_AXIS_MOMENTUM:
            reasons.append(f"{axis}_unavailable")
    return values, reasons


@dataclass(frozen=True)
class _AxisPopulations:
    """1층 스냅샷에서 뽑아 둔 축별 분포(전시장 · 산업별). 삽입 percentile 의 모집단이다."""

    market: Mapping[str, list[float]]
    sector: Mapping[tuple[str, str], list[float]]

    @classmethod
    def of(cls, snapshot: CoreScreenSnapshot) -> _AxisPopulations:
        market: dict[str, list[float]] = {axis: [] for axis in ALL_AXES}
        sector: dict[tuple[str, str], list[float]] = {}
        for row in snapshot.rows:
            code = (row.sector_code or "").strip()
            for axis in ALL_AXES:
                value = row.axis_values.get(axis)
                if value is None:
                    continue
                market[axis].append(float(value))
                if code and code != UNCLASSIFIED_SECTOR_CODE:
                    sector.setdefault((code, axis), []).append(float(value))
        return cls(market=market, sector=sector)


def _insert_percentile(
    value: float,
    populations: _AxisPopulations,
    *,
    layer1_axis: str,
    sector_code: str,
    prefer_sector: bool,
    min_sector_population: int,
) -> tuple[float | None, str, int]:
    """2층 값을 1층 분포에 **삽입**한 mid-rank percentile + 쓴 모집단 라벨·표본 수.

    산업내 표본이 모자라면 전시장으로 내려간다(1층의 폴백 규칙과 같은 임계). 두 모집단이 모두
    비면 None 이고 그 사실이 라벨 없이 전달된다(0 으로 위장하지 않는다).
    """
    code = (sector_code or "").strip()
    if prefer_sector and code and code != UNCLASSIFIED_SECTOR_CODE:
        group = populations.sector.get((code, layer1_axis), [])
        if len(group) >= min_sector_population:
            return _percentile_rank(group, value), BASIS_L1_SECTOR, len(group)
    market = populations.market.get(layer1_axis, [])
    if not market:
        return None, "", 0
    return _percentile_rank(market, value), BASIS_L1_MARKET, len(market)


def deep_row_flags(
    facts: DeepFinancials,
    *,
    layer1_earnings_yield: float | None,
    deep_earnings_yield: float | None,
    deep_book_to_price: float | None,
    price_asof: str,
    params: DeepScreenParams,
) -> tuple[str, ...]:
    """이 행에서 2층이 **무엇을 바꿨고 무엇이 아직 의심스러운지**. 순위를 바꾸지 않는다(표시 전용)."""
    flags: list[str] = []
    if (
        layer1_earnings_yield is not None
        and deep_earnings_yield is not None
        and abs(layer1_earnings_yield) > 0
        and abs(deep_earnings_yield - layer1_earnings_yield)
        >= params.annualization_delta * abs(layer1_earnings_yield)
    ):
        flags.append(DEEP_FLAG_ANNUALIZATION_CORRECTED)
    if deep_book_to_price is not None:
        flags.append(DEEP_FLAG_BOOK_VALUE_CANONICAL)
    ratio = facts.controlling_interest_ratio
    if ratio is not None and ratio < params.minority_ratio_floor:
        flags.append(DEEP_FLAG_MINORITY_HEAVY)
    if not facts.ttm_method:
        flags.append(DEEP_FLAG_TTM_UNAVAILABLE)
    if facts.statement_scope == "OFS":
        flags.append(DEEP_FLAG_SEPARATE_STATEMENT)
    receipt = facts.receipt_date
    if receipt and price_asof:
        age = _days_between(receipt, price_asof)
        if age is not None and age >= params.stale_receipt_days:
            flags.append(DEEP_FLAG_STALE_FISCAL)
    return tuple(flags)


def build_deep_screen(
    layer1: CoreScreenSnapshot,
    financials: Iterable[DeepFinancials],
    *,
    trading_date: str,
    generated_at_utc: str,
    requested_symbols: Sequence[str],
    budget_calls_used: int = 0,
    budget_call_cap: int = 0,
    partial: bool = False,
    partial_reason: str = "",
    params: DeepScreenParams | None = None,
) -> CoreScreenDeepSnapshot:
    """1층 스냅샷 + 정본 재무 → 랭킹된 :class:`CoreScreenDeepSnapshot` (순수).

    등재 조건은 1층과 같은 형태다: **family 가 ``min_families`` 개 이상 살아 있을 것**. 못 넘긴
    종목은 사라지지 않고 ``failures`` 에 사유와 함께 남는다(수집 실패도, 계정 결손도 전부).
    """
    p = params or DeepScreenParams()
    layer1_rows = {row.symbol: row for row in layer1.rows}
    layer1_rank = {row.symbol: index for index, row in enumerate(layer1.rows, start=1)}
    populations = _AxisPopulations.of(layer1)

    collected = list(financials)
    axis_values: dict[str, dict[str, float | None]] = {}
    axis_basis: dict[str, dict[str, str]] = {}
    axis_population: dict[str, dict[str, int]] = {}
    row_reasons: dict[str, list[str]] = {}
    failures: list[CoreScreenDeepFailure] = []

    for facts in collected:
        symbol = facts.symbol
        layer1_row = layer1_rows.get(symbol)
        if layer1_row is None:
            failures.append(
                CoreScreenDeepFailure(
                    symbol=symbol, name="", reasons=("not_ranked_in_layer1_snapshot",)
                )
            )
            continue
        values, reasons = deep_axis_values(facts, market_cap_100m=layer1_row.market_cap_100m)
        values[DEEP_AXIS_MOMENTUM] = layer1_row.axis_values.get(AXIS_MOMENTUM)
        reasons = [*facts.blank_reasons, *reasons]
        axis_values[symbol] = values
        axis_basis[symbol] = dict.fromkeys(DEEP_ALL_AXES, "")
        axis_population[symbol] = dict.fromkeys(DEEP_ALL_AXES, 0)
        row_reasons[symbol] = reasons

    symbols = sorted(axis_values)
    percentiles: dict[str, dict[str, float | None]] = {
        axis: dict.fromkeys(symbols, None) for axis in DEEP_ALL_AXES
    }

    # ① 1층에도 있는 축 — 1층 분포에 삽입. 모멘텀은 값·percentile 을 그대로 승계한다(같은 계산).
    for symbol in symbols:
        layer1_row = layer1_rows[symbol]
        prefer_sector = layer1_row.percentile_basis == BASIS_SECTOR
        for deep_axis, layer1_axis in _DEEP_TO_LAYER1_AXIS.items():
            value = axis_values[symbol][deep_axis]
            if value is None:
                continue
            if deep_axis == DEEP_AXIS_MOMENTUM:
                percentiles[deep_axis][symbol] = layer1_row.axis_percentiles.get(layer1_axis)
                axis_basis[symbol][deep_axis] = BASIS_L1_REUSED
                axis_population[symbol][deep_axis] = len(
                    populations.market.get(layer1_axis, [])
                )
                continue
            score, basis, size = _insert_percentile(
                float(value),
                populations,
                layer1_axis=layer1_axis,
                sector_code=layer1_row.sector_code,
                prefer_sector=prefer_sector,
                min_sector_population=p.min_sector_population,
            )
            percentiles[deep_axis][symbol] = score
            if basis:
                axis_basis[symbol][deep_axis] = basis
                axis_population[symbol][deep_axis] = size
            else:
                row_reasons[symbol].append(f"layer1_population_empty:{deep_axis}")

    # ② 1층에 없는 축 — 2층 집합 안에서만 잰다(표본 수를 행에 각인해 한계를 그대로 보여준다).
    for deep_axis in DEEP_ALL_AXES:
        if deep_axis in _DEEP_TO_LAYER1_AXIS:
            continue
        batch = {symbol: axis_values[symbol][deep_axis] for symbol in symbols}
        observed = sum(1 for value in batch.values() if value is not None)
        scored = normalize_batch(batch, min_obs=p.min_deep_obs)
        for symbol in symbols:
            percentiles[deep_axis][symbol] = scored.get(symbol)
            if scored.get(symbol) is not None:
                axis_basis[symbol][deep_axis] = BASIS_L2_SET
                axis_population[symbol][deep_axis] = observed
            elif batch[symbol] is not None:
                # 값은 있는데 percentile 이 없다 = ①2층 표본이 모자라거나 ②그 축이 전원 동률이라
                # 변별 불가다. 두 사유는 대응이 다르므로(전자는 대상 확대·후자는 축 재검토)
                # 한 문장으로 뭉치지 않는다.
                row_reasons[symbol].append(
                    f"deep_population_too_small:{deep_axis}:{observed}<{p.min_deep_obs}"
                    if observed < p.min_deep_obs
                    else f"deep_axis_not_discriminating:{deep_axis}:{observed}"
                )

    families = {
        family: combine_profile(
            {axis: {s: percentiles[axis].get(s) for s in symbols} for axis in axes},
            dict.fromkeys(axes, 1.0),
            min_coverage=_ANY_AXIS_COVERAGE,
        )
        for family, axes in _DEEP_FAMILY_AXES.items()
    }
    composite = combine_profile(
        {family: families[family] for family in DEEP_ALL_FAMILIES},
        dict(p.weights),
        min_coverage=_ANY_AXIS_COVERAGE,
    )

    facts_by_symbol = {facts.symbol: facts for facts in collected}
    ranked: list[CoreScreenDeepRow] = []
    for symbol in symbols:
        layer1_row = layer1_rows[symbol]
        facts = facts_by_symbol[symbol]
        family_scores = {family: families[family].get(symbol) for family in DEEP_ALL_FAMILIES}
        available = [f for f, v in family_scores.items() if v is not None]
        score = composite.get(symbol)
        if len(available) < p.min_families or score is None:
            failures.append(
                CoreScreenDeepFailure(
                    symbol=symbol,
                    name=layer1_row.name,
                    reasons=(
                        f"insufficient_families:{len(available)}<{p.min_families}",
                        *(
                            f"family_missing:{f}"
                            for f in DEEP_ALL_FAMILIES
                            if family_scores[f] is None
                        ),
                        *dict.fromkeys(row_reasons[symbol]),
                    ),
                )
            )
            continue
        values = axis_values[symbol]
        ranked.append(
            CoreScreenDeepRow(
                symbol=symbol,
                name=layer1_row.name,
                board=layer1_row.board,
                sector=layer1_row.sector,
                sector_code=layer1_row.sector_code,
                composite_score=score,
                family_scores=family_scores,
                axis_percentiles={a: percentiles[a].get(symbol) for a in DEEP_ALL_AXES},
                axis_values=dict(values),
                axis_basis=dict(axis_basis[symbol]),
                axis_population=dict(axis_population[symbol]),
                fundamentals={
                    "ttm_revenue": facts.ttm_revenue,
                    "ttm_gross_profit": facts.ttm_gross_profit,
                    "ttm_net_income": facts.ttm_net_income,
                    "ttm_net_income_controlling": facts.ttm_net_income_controlling,
                    "ttm_operating_cash_flow": facts.ttm_operating_cash_flow,
                    "total_assets": facts.total_assets,
                    "annual_total_assets": facts.annual_total_assets,
                    "prior_total_assets": facts.prior_total_assets,
                    "controlling_equity": facts.controlling_equity,
                    "total_equity": facts.total_equity,
                },
                provenance=DeepFinancialProvenance(
                    statement_scope=facts.statement_scope,
                    currency=facts.currency,
                    latest_receipt_no=facts.latest_receipt_no,
                    latest_report_code=facts.latest_report_code,
                    latest_period_label=facts.latest_period_label,
                    latest_months_accumulated=facts.latest_months_accumulated,
                    annual_receipt_no=facts.annual_receipt_no,
                    annual_fiscal_year=facts.annual_fiscal_year,
                    ttm_method=facts.ttm_method,
                    account_ids=dict(facts.account_ids),
                ),
                market_cap_100m=layer1_row.market_cap_100m,
                layer1_score=layer1_row.composite_score,
                layer1_rank=layer1_rank.get(symbol),
                layer1_earnings_yield=layer1_row.axis_values.get(AXIS_EARNINGS_YIELD),
                layer1_book_to_price=layer1_row.axis_values.get(AXIS_BOOK_TO_PRICE),
                layer1_sales_yield=layer1_row.axis_values.get(AXIS_SALES_YIELD),
                layer1_flags=tuple(layer1_row.flags),
                controlling_interest_ratio=facts.controlling_interest_ratio,
                asset_growth_pct=(
                    None if facts.asset_growth is None else facts.asset_growth * 100.0
                ),
                flags=deep_row_flags(
                    facts,
                    layer1_earnings_yield=layer1_row.axis_values.get(AXIS_EARNINGS_YIELD),
                    deep_earnings_yield=values[DEEP_AXIS_EARNINGS_YIELD],
                    deep_book_to_price=values[DEEP_AXIS_BOOK_TO_PRICE],
                    price_asof=layer1.price_asof,
                    params=p,
                ),
                blank_reasons=tuple(dict.fromkeys(row_reasons[symbol])),
            )
        )
    ranked.sort(key=lambda row: (-row.composite_score, row.symbol))
    failures.sort(key=lambda failure: failure.symbol)

    return CoreScreenDeepSnapshot(
        market=layer1.market,
        trading_date=trading_date,
        generated_at_utc=generated_at_utc,
        price_asof=layer1.price_asof,
        layer1_trading_date=layer1.trading_date,
        weights=dict(p.weights),
        requested_symbols=tuple(requested_symbols),
        rows=tuple(ranked),
        failures=tuple(failures),
        budget_calls_used=budget_calls_used,
        budget_call_cap=budget_call_cap,
        partial=partial,
        partial_reason=partial_reason,
        notes=DEEP_SNAPSHOT_NOTES,
    )


__all__ = [
    "DEEP_SNAPSHOT_NOTES",
    "MISSING_DESIGN_AXES",
    "SNAPSHOT_NOTES",
    "UNCLASSIFIED_SECTOR_CODE",
    "CoreScreenParams",
    "DeepScreenParams",
    "ScreenInput",
    "build_core_screen",
    "build_deep_screen",
    "deep_axis_values",
    "deep_row_flags",
    "effective_axis_exposure",
    "intermediate_momentum",
    "median_turnover_krw",
    "row_flags",
]
