"""US-1 — 미장 **횡단면 펀더멘털 스크린** producer (순수·무네트워크·무시각의존).

## 무엇을 만드나

미장 유니버스(≈6.2k 종)를 **섹터 안에서** 밸류·퀄리티·중간 모멘텀 percentile 로 재고 한 줄로 세운
:class:`~trade.shared.contracts.core_screen.CoreScreenSnapshot` (``market="US"``). KR 의
``trade.strategy.ranking.core_screen`` 1층에 대응하는 미장 자매이고, 계약은 **같은 파일**을 쓴다
(축 이름표만 시장별로 갈린다 — 계약 docstring §시장 2종).

이 모듈이 생기기 전 미장 랭킹은 **가격·거래대금뿐**이었다(``us_scout``: 모멘텀·RVOL·52주 근접·
저변동성·ADV). 즉 "싼가·번가·튼튼한가"를 한 번도 재지 않았다. 그 축을 SEC 정본 재무로 세운 것이
이 파일이다.

## 축 — KR 1층보다 **정본에 가깝다** (정직 대조)

======================  ==============================  ==========================================
설계 §KP ② 축            US(이 모듈)                      KR 1층 대비
======================  ==============================  ==========================================
밸류 0.35               E/P(TTM 순이익) · B/P(자기자본)   KR 은 분기 ×4 연환산 + ROE 역산 B/P.
                                                        US 는 TTM 실측 + 재무상태표 실측이라
                                                        ``annualization_tail`` 이 구조적으로 없다.
퀄리티 0.35             GP/A · OCF/A                     KR 1층은 ROE·OP/P **프록시**(정본 GP/A 는
                                                        2층에서만). US 는 1층부터 정본이다.
모멘텀 0.20             12-1(skip-month)                 KR 은 12-7(Jang 2017·Shin 2017 — KR 전용
                                                        근거). US 표준은 12-1
                                                        (Jegadeesh-Titman · ``us_scout`` 와 동일 창).
투자(자산성장 역) 0.10   **부재**                         KR 1층과 같음 — 자산 시계열 2기가 이
                                                        슬라이스 수집 범위 밖이라 가중에서 빠지고
                                                        ``missing_design_axes`` 로 각인된다.
======================  ==============================  ==========================================

실제 가중 합은 **0.90**(``design_weight_covered``)이고, **설계 노출**은 가격yield 38.9% ·
가격무관 퀄리티 38.9% · 모멘텀 22.2% 다 — KR 1층(58/19/22)과 달리 설계 의도(39/39/22)에 사실상
일치한다. 이유는 US 퀄리티 두 축(GP/A·OCF/A)의 분모가 **총자산**이라 가격과 무관하기 때문이다.

단 그것은 "모든 축이 살아 있을 때"의 값이다. 실제 단면은 축이 결측되므로(원장 축적 전에는 모멘텀이
전량 결측) 스냅샷은 ``realized_axis_exposure``(등재 행들의 실제 기여 가중)와 ``family_row_counts``
를 **함께** 싣는다 — 설계값만 실으면 모멘텀 0% 인 단면을 화면이 22% 로 읽는다(감사 A4).

## 🔴 경계 — 단타/스윙 진입 경로에는 주입되지 않는다 (§G)

``us_scout``/``us_scan`` 의 랭킹·family_pctiles·candidate 파일 어디에도 이 점수를 넣지 않는다
(forward edge 측정 전 주입 금지 — KR §SC-2 경계와 동일). 기계 강제 =
``tests/unit/test_us_core_screen.py`` 의 주입-금지 잠금(스캔 4모듈의 import 그래프).

**소비자 1곳 신설(W7 · owner 승인 2026-09-05 "장부 신설 승인")**: 미장 CORE 슬리브의 월 1회
리밸런스(``us_trade/manage/us_core_rebalance.py``)가 이 스냅샷의 상위 N 을 등가중으로 담는다.
그것은 위 금지의 예외가 아니라 **다른 축**이다 — CORE 는 스캔·시나리오·1R 사다리를 거치지 않는
별도 장부(``us_core_book.json``·스탑 없음)이고, 이 모듈은 여전히 그 레인에 아무것도 주입하지
않는다(레인이 스냅샷을 **읽어 간다**). 이 모듈은 계속 순수·무네트워크·무쓰기이며 CORE 레인을
import 하지 않는다(방향 = manage → strategy 단방향).

## 상수의 출처 (미측정 출발점 명시)

family 가중(0.35/0.35/0.20)·percentile 최소 표본(섹터 10·전시장 30)·모멘텀 최소 봉수는 전부 KR
1층 값을 그대로 가져온 **미측정 출발점**이다. 미장 표본으로 잰 값이 아니므로 forward 등록부
(``us_trade.learn.us_core_screen_forward``)가 쌓은 뒤 보정한다. 이 사실은 스냅샷 ``notes`` 에
그대로 실린다 — 화면이 "튜닝된 값"으로 오독하지 않도록.

## 왜 KR 모듈을 import 하지 않나

``us_trade`` 는 커널(``trade.shared``)만 소비하고 KR 코어(``trade.strategy``)는 import 금지다
(``tests/unit/test_us_layer_boundary.py`` 가 AST 로 강제 — $ 가격이 KR 원 호가/세금 산식에 오염되는
함정 차단). 그래서 percentile 결합기(``factor_normalize``)와 모멘텀 계산은 이 파일이 **미장 판으로
직접** 갖는다. 대신 percentile 순위 자체는 미장 스캔이 이미 쓰는
:func:`us_trade.observe.us_scout.percentile_ranks` 를 재사용해 한 시장 안에서 순위 규칙이 갈리지
않게 한다(스카우트 점수와 스크린 점수가 다른 방식으로 매겨지면 화면의 두 순위가 서로를 반박한다).
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import datetime

from stockbot.markets.us.sources.sec_facts_store import UsSecFacts
from stockbot.shared.contracts.core_screen import (
    ALL_EXPOSURES,
    BASIS_MARKET,
    BASIS_SECTOR,
    BASIS_SECTOR_WITH_MARKET_FALLBACK,
    EXPOSURE_MOMENTUM,
    EXPOSURE_PRICE_YIELD,
    EXPOSURE_QUALITY_NON_PRICE,
    FAMILY_MOMENTUM,
    FAMILY_VALUE,
    FLAG_BP_EQUITY_NEWER,
    FLAG_STALE_FISCAL,
    FLAG_THIN_LIQUIDITY,
    FLAG_TTM_INCOMPLETE,
    MARKET_US,
    US_ALL_AXES,
    US_ALL_FAMILIES,
    US_AXIS_BOOK_TO_PRICE,
    US_AXIS_EARNINGS_YIELD,
    US_AXIS_GROSS_PROFIT_TO_ASSETS,
    US_AXIS_MOMENTUM,
    US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS,
    US_FAMILY_QUALITY,
    US_MOMENTUM_AXES,
    US_QUALITY_AXES,
    US_VALUE_AXES,
    CoreScreenExclusion,
    CoreScreenRow,
    CoreScreenSnapshot,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.us_scout import percentile_ranks

# 설계 §KP ② 가중 중 이 슬라이스에서 계산 불가라 빠진 축(스냅샷에 그대로 각인된다).
MISSING_DESIGN_AXES: tuple[str, ...] = ("investment_asset_growth_0.10",)

SNAPSHOT_NOTES: tuple[str, ...] = (
    "us_scout/us_scan 랭킹·family_pctiles·candidate 주입 0(forward 측정 전 — 단타/스윙 진입 경로는 "
    "이 점수를 모른다).",
    "소비자 1곳(W7·2026-09-05~) = 미장 CORE 슬리브 월 1회 리밸런스(stockbot/shared/manage/"
    "us_core_rebalance.py → us_core_book.json · shadow 반사실 체결 · 실주문 0). 그 레인은 이 "
    "스냅샷의 상위 N 을 등가중으로 담고, 등재 거래일이 체결일보다 **앞선** 스냅샷만 쓴다"
    "(look-ahead 차단 = us_core_book.UsCoreFill.screen_asof 계약).",
    "재무 = SEC companyfacts 정본 TTM(직전 FY + 당기 누적 - 전년 동기 누적). 분기 ×4 외삽 없음.",
    "퀄리티 = GP/A·OCF/A 정본(분모 = 총자산 → 가격과 무관). KR 1층의 ROE·OP/P 프록시와 다르다.",
    "모멘텀 = 12-1 skip-month(t-252~t-21) — us_scout 와 같은 창. 미장은 가격 제한폭이 없으므로 "
    "대형 갭만으로 기업행동을 단정해 봉이나 모멘텀을 누락시키지 않는다.",
    "설계 노출 = 가격yield 38.9% · 가격무관 퀄리티 38.9% · 모멘텀 22.2%(설계 의도 39/39/22) = "
    "effective_axis_exposure. **이 단면이 실제로 무엇에 노출됐나는 realized_axis_exposure** "
    "(결측 축을 반영한 실현 기여)가 정본이다 — 둘은 결측률만큼 갈린다.",
    "복합점수는 percentile 가중평균(0~100)이지 기대수익률이 아니다.",
    "PIT — 앵커 기간 filing 접수일이 등재 세션보다 늦은 종목은 재무 축을 쓰지 않는다"
    "(financials_filed_after_session 사유로 남는다).",
    "family 가중·표본 하한·모멘텀 최소봉은 KR 1층에서 가져온 **미측정 출발점**이며 "
    "us_core_screen_forward 표본이 쌓인 뒤 보정 대상이다.",
    "유동성 = 최근 60 완료 세션의 일 거래대금(close×volume) 중앙값(USD) — 점수·등재 하한이 "
    "아닌 표시 축이며, 미장 체결 가능성 하드컷은 스캔의 20일 평균 ADV 하한 "
    "(US_SCAN_MIN_ADV_USD)이 계속 소유한다.",
    "섹터 = NASDAQ screener 12분류 라벨(코드 체계가 없어 sector_code 도 같은 라벨이다).",
)

# 실효 노출 계산 — "어느 family 에 있나"가 아니라 "무엇의 함수인가"로 나눈다(KR 동형).
_PRICE_YIELD_AXES: frozenset[str] = frozenset(
    {US_AXIS_EARNINGS_YIELD, US_AXIS_BOOK_TO_PRICE}
)
_NON_PRICE_QUALITY_AXES: frozenset[str] = frozenset(
    {US_AXIS_GROSS_PROFIT_TO_ASSETS, US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS}
)

_FAMILY_AXES: Mapping[str, tuple[str, ...]] = {
    FAMILY_VALUE: US_VALUE_AXES,
    US_FAMILY_QUALITY: US_QUALITY_AXES,
    FAMILY_MOMENTUM: US_MOMENTUM_AXES,
}


@dataclass(frozen=True)
class UsCoreScreenParams:
    """스크린 파라미터 — 전부 이름 있는 값(매직넘버 금지). 출발점 근거는 모듈 docstring §상수."""

    momentum_start_days: int = 252   # 12개월 거래일 — 모멘텀 윈도우 시작(t-252)
    momentum_end_days: int = 21      # 1개월 거래일 — 윈도우 끝(t-21, 최근 1개월 skip)
    momentum_anchor_tolerance_days: int = 5   # 윈도우 양끝 봉 허용 지연(거래정지·결측 흡수)
    momentum_min_bars: int = 175     # 윈도우 내 최소 관측(232 거래일 중 ≈75% — KR 비율 동형)
    liquidity_window_days: int = 60  # 최근 완료 세션의 일 거래대금 중앙값 관측 창(KR 1층 동형)
    liquidity_min_bars: int = 30     # 창의 절반 미만이면 중앙값을 만들지 않는다
    min_sector_group: int = 10       # 섹터내 percentile 최소 표본(미만 → 전시장 basis)
    min_market_obs: int = 30         # 전시장 percentile 최소 표본(KR factor_normalize 관례)
    min_families: int = 2            # 등재 최소 family 수(밸류·퀄리티·모멘텀 중)
    top_n: int = 50                  # 상위 표시 개수(스냅샷은 전 종목을 담고 이건 접두부 길이)
    stale_fiscal_days: int = 275     # 재무 기준일이 가격일보다 이만큼 과거면 stale(≈3분기)
    thin_liquidity_usd: float = 10e6  # 표시 태그 기준. 하드컷 소유자는 us_scan 의 20일 평균 ADV
    # 이 비율을 넘게 모멘텀이 비면 스냅샷 notes 에 실현 노출 경고를 **강제** 각인한다(감사 A4).
    # 0.2 = 등재 5행 중 1행만 모멘텀이 없어도 설계 노출과 실현 노출이 눈에 띄게 갈리는 지점.
    max_momentum_missing_rate: float = 0.2
    weights: Mapping[str, float] = field(
        default_factory=lambda: {
            FAMILY_VALUE: 0.35,        # §KP ② 밸류
            US_FAMILY_QUALITY: 0.35,   # §KP ② 퀄리티(US 는 1층부터 정본 GP/A·OCF/A)
            FAMILY_MOMENTUM: 0.20,     # §KP ② 모멘텀
        }
    )

    def __post_init__(self) -> None:
        if self.momentum_start_days <= self.momentum_end_days:
            raise ValueError("momentum_start_days must exceed momentum_end_days")
        if self.momentum_end_days < 0 or self.momentum_anchor_tolerance_days < 0:
            raise ValueError("momentum_end_days/anchor tolerance must be >= 0")
        if self.momentum_min_bars < 2:
            raise ValueError("momentum_min_bars must be >= 2")
        if self.liquidity_window_days < 1 or self.liquidity_min_bars < 1:
            raise ValueError("liquidity window/min bars must be >= 1")
        if 2 * self.momentum_anchor_tolerance_days >= self.momentum_window_bars:
            raise ValueError("momentum_anchor_tolerance_days must stay under half the window")
        if self.min_sector_group < 2 or self.min_market_obs < 2:
            raise ValueError("min_sector_group/min_market_obs must be >= 2")
        if not 1 <= self.min_families <= len(US_ALL_FAMILIES):
            raise ValueError(f"min_families must be within [1, {len(US_ALL_FAMILIES)}]")
        if self.top_n < 1:
            raise ValueError("top_n must be >= 1")
        if self.stale_fiscal_days < 1:
            raise ValueError("stale_fiscal_days must be >= 1")
        if self.thin_liquidity_usd < 0:
            raise ValueError("thin_liquidity_usd must be >= 0")
        if not 0.0 <= self.max_momentum_missing_rate <= 1.0:
            raise ValueError("max_momentum_missing_rate must be within [0, 1]")
        if set(self.weights) != set(US_ALL_FAMILIES):
            raise ValueError(f"weights keys must be exactly {list(US_ALL_FAMILIES)}")
        if any(w <= 0 for w in self.weights.values()):
            raise ValueError("weights must all be > 0")

    @property
    def momentum_window_bars(self) -> int:
        """모멘텀 윈도우가 덮는 거래일 수(양끝 포함)."""
        return self.momentum_start_days - self.momentum_end_days + 1

    @property
    def required_trading_days(self) -> int:
        """스크린 1회에 필요한 최소 완료 거래일 수(모멘텀·유동성 창 중 긴 쪽)."""
        return max(self.momentum_start_days + 1, self.liquidity_window_days)


@dataclass(frozen=True)
class UsScreenInput:
    """한 종목의 스크린 입력 사실 — SEC 재무 + 섹터/시총 + 가격 파생을 조립한 결과.

    값이 없으면 ``None`` 이고 사유는 :attr:`blank_reasons` 에 남는다(0 으로 채우지 않는다).
    """

    symbol: str
    name: str
    exchange: str
    sector: str
    market_cap_usd: float | None = None
    earnings_yield: float | None = None
    book_to_price: float | None = None
    gross_profit_to_assets: float | None = None
    operating_cash_flow_to_assets: float | None = None
    momentum_12_1: float | None = None
    median_dollar_volume_usd: float | None = None
    close: float | None = None
    close_date: str = ""
    fiscal_period_end: str = ""
    # 재무상태표 as-of(A3) — 손익 앵커(``fiscal_period_end``)와 **다른 시점**일 수 있고, B/P 는
    # 이 시점의 자기자본으로 만들어진다. 행까지 관통시키지 않으면 "언제의 자본인가"가 소멸한다.
    total_equity_asof: str = ""
    shares_asof: str = ""
    ttm_available: bool = False
    ttm_incomplete: bool = False
    blank_reasons: tuple[str, ...] = ()

    def axis_values(self) -> dict[str, float | None]:
        return {
            US_AXIS_EARNINGS_YIELD: self.earnings_yield,
            US_AXIS_BOOK_TO_PRICE: self.book_to_price,
            US_AXIS_GROSS_PROFIT_TO_ASSETS: self.gross_profit_to_assets,
            US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS: self.operating_cash_flow_to_assets,
            US_AXIS_MOMENTUM: self.momentum_12_1,
        }


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 재무 → 축 원값 (순수)
# ══════════════════════════════════════════════════════════════════════════════════════


def _ratio(numerator: float | None, denominator: float | None) -> float | None:
    """분자/분모 — 분모가 없거나 0 이하면 None(0 나눗셈·부호 뒤집힘을 값으로 만들지 않는다)."""
    if numerator is None or denominator is None or denominator <= 0:
        return None
    return numerator / denominator


def us_axis_values_from_facts(
    facts: UsSecFacts | None,
    *,
    market_cap_usd: float | None,
    trading_date: str,
) -> tuple[dict[str, float | None], list[str]]:
    """compact SEC 재무 + 시총 → 재무 축 4종 원값 + 결측 사유(모멘텀은 호출자가 채운다).

    **PIT 게이트**: ``facts.period_filed`` 가 등재 세션(``trading_date``)보다 늦으면 그 종목의
    재무를 **하나도 쓰지 않는다**. 그날 공개되지 않았던 실적으로 순위를 매기면 이 스냅샷을
    기준으로 잰 forward 수익이 통째로 look-ahead 로 오염된다. 접수일을 모르는 경우(구 filing
    ``filed`` 결손)도 같은 취급이다 — "모르면 안 쓴다"가 이 게이트의 기본값이다.
    """
    blank: dict[str, float | None] = {
        US_AXIS_EARNINGS_YIELD: None,
        US_AXIS_BOOK_TO_PRICE: None,
        US_AXIS_GROSS_PROFIT_TO_ASSETS: None,
        US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS: None,
    }
    if facts is None:
        return blank, ["sec_facts_missing"]
    if not facts.period_filed:
        return blank, ["financials_filed_date_unknown", *facts.blank_reasons]
    if facts.period_filed > trading_date:
        return blank, [
            f"financials_filed_after_session:{facts.period_filed}",
            *facts.blank_reasons,
        ]

    reasons: list[str] = list(facts.blank_reasons)
    if market_cap_usd is None:
        reasons.append("market_cap_missing")
    values: dict[str, float | None] = {
        US_AXIS_EARNINGS_YIELD: _ratio(facts.ttm_net_income, market_cap_usd),
        US_AXIS_BOOK_TO_PRICE: _ratio(facts.total_equity, market_cap_usd),
        US_AXIS_GROSS_PROFIT_TO_ASSETS: _ratio(facts.ttm_gross_profit, facts.total_assets),
        US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS: _ratio(
            facts.ttm_operating_cash_flow, facts.total_assets
        ),
    }
    for axis, value in values.items():
        if value is None:
            reasons.append(f"{axis}_unavailable")
    return values, reasons


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 가격 파생 (순수 — 완료 세션 종가만)
# ══════════════════════════════════════════════════════════════════════════════════════


# corporate-action 의심 임계 — **인접 세션 로그수익 |Δ|**. 0.4 = 1세션 +49% / -33%.
#
# 왜 이 가드가 필요한가(2026-08-23 quant 감사 A1): US 원장(``UsMarketOhlcvStore``)은 yfinance
# ``auto_adjust=True`` 봉의 write-through 인데, 그 조정은 **fetch 시점 기준**이다. 원장은 불변이라
# 날짜 파일마다 그날의 조정기준이 굳고, 분할 전에 쓰인 구간과 분할 후에 쓰인 구간을 이어 붙이면
# 그 경계에 분할 배수만큼의 점프가 남는다 — 12개월 창은 정확히 그 봉합을 관통한다. 점프를 그대로
# 두면 "1년에 -75% 하락한 종목"이 모멘텀 최하위로 날조된다.
#
# 임계 근거: KR 캐시는 일일 제한폭(±30%)이라는 **제도적 상한**이 있어 그 초과를 corporate action
# 으로 단정할 수 있지만(``krx_ohlcv_cache._has_corporate_action_gap``), 미장은 제한폭이 없어 같은
# 논리가 성립하지 않는다. 그래서 "정상 거래로도 가능하지만 매우 드문" 구간으로 물러서 0.4 를
# 쓴다 — 2:1 분할(log 0.69)·3:1(1.10)·4:1(1.39)은 전부 잡히고, 실적 서프라이즈성 ±30% 갭은
# 통과한다. 이 값은 미장 표본으로 잰 값이 아니라 **미측정 출발점**이며 원장 축적 후 보정 대상이다.
# 잔여(정직): 임계 미만의 소규모 분할·특별배당 락은 미포착이다.
CORPORATE_ACTION_LOG_RETURN_LIMIT = 0.4


def has_corporate_action_jump(
    series: Sequence[tuple[str, float]],
    *,
    max_abs_log_return: float = CORPORATE_ACTION_LOG_RETURN_LIMIT,
) -> bool:
    """창 안에 조정기준 불연속으로 의심되는 인접 세션 점프가 있나(KR ``_has_corporate_action_gap`` 자매).

    KR 판과 같이 **창 전체를 무효화**하고 점프 이후 구간만 살리지 않는다: 부분 구간을 쓰면 같은
    cross-section 에 서로 다른 기간의 수익률이 섞여 순위가 기간 차이를 재게 된다(그게 날짜 앵커를
    둔 이유와 같은 이유다).
    """
    previous: float | None = None
    for _date, close in series:
        if close <= 0:
            previous = None
            continue
        if previous is not None and abs(math.log(close / previous)) >= max_abs_log_return:
            return True
        previous = close
    return False


def intermediate_momentum(
    series: Sequence[tuple[str, float]],
    *,
    start_deadline: str,
    end_floor: str,
    min_bars: int,
    max_abs_log_return: float = 0.0,
) -> float | None:
    """12-1 중간 모멘텀 = ``close(윈도우 끝) / close(윈도우 시작) - 1``. 불충분하면 None.

    ``series`` = **모멘텀 윈도우 [t-252, t-21] 로 이미 잘린** (YYYYMMDD, 종가) 오름차순 관측이다
    (``UsMarketOhlcvStore.close_series`` 산출). 호출자가 시장 거래일 캘린더로 창을 잡고, 그 안에서
    실제 거래된 세션만 넘어온다.

    왜 위치 인덱스가 아니라 **날짜 앵커**인가: 종목마다 상장일·거래정지로 결측 세션이 달라
    "뒤에서 252번째"는 종목마다 다른 날짜를 가리킨다 — 같은 cross-section 에 서로 다른 기간의
    수익률이 섞이면 순위가 기간 차이를 재는 것이 된다. 그래서 양끝 봉이 앵커에서 tolerance 이상
    밀리면 **계산을 거부**한다(가까운 아무 봉으로 대체하지 않는다 — KR 1층과 같은 규율).

    가격 점프만으로 기업행동을 단정하지 않는다. 미장은 일일 상·하한이 없어 실제 뉴스 갭과
    split-sized 조정 불연속을 종가만으로 구분할 수 없기 때문이다. 따라서 기본값은 모든 유효 봉을
    보존한다. 별도 기업행동 증거가 있는 진단·복구 경로만 ``max_abs_log_return`` 을 명시해 창을
    격리할 수 있다.
    """
    if len(series) < min_bars:
        return None
    (first_date, first_close), (last_date, last_close) = series[0], series[-1]
    if first_date > start_deadline or last_date < end_floor:
        return None
    if first_close <= 0 or last_close <= 0:
        return None
    if max_abs_log_return > 0 and has_corporate_action_jump(
        series, max_abs_log_return=max_abs_log_return
    ):
        return None
    return last_close / first_close - 1.0


def median_dollar_volume_usd(
    bars: Sequence[DailyBar], *, min_bars: int
) -> float | None:
    """최근 창의 일 거래대금 중앙값(USD 근사 = 완료봉 종가×거래량).

    원장에는 공식 ``Σ 체결가×수량``이 없으므로 종가×거래량 근사임을 스냅샷 notes 에 각인한다.
    하루짜리 이벤트 거래량이 유동성을 부풀리지 않게 평균 대신 중앙값을 쓰며, 표본이 부족하면
    0으로 채우지 않고 ``None``을 반환한다. 이 값은 표시·감사 축이고 점수나 등재를 바꾸지 않는다.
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
# 3. 횡단면 percentile
# ══════════════════════════════════════════════════════════════════════════════════════


def normalize_batch(
    values: Mapping[str, float | None], *, min_obs: int
) -> dict[str, float | None]:
    """횡단면 percentile(0~100). 표본 < ``min_obs`` 이거나 전원 동률이면 전부 None.

    순위 계산은 :func:`us_trade.observe.us_scout.percentile_ranks`(미장 스캔이 이미 쓰는 규칙)
    이고, 이 함수가 더하는 것은 KR ``factor_normalize.normalize_batch`` 와 같은 **정직 게이트**
    둘이다: ①표본이 모자라면 분포가 무의미하므로 순위를 내지 않는다 ②zero-dispersion(전원 동률)은
    변별 불가이므로 50점을 뿌리지 않는다. 두 게이트가 없으면 결측 많은 축이 "전원 중위"라는
    가짜 정보를 만들어 복합점수를 흔든다.
    """
    keys = list(values)
    finite = [float(v) for v in values.values() if _is_finite(v)]
    if len(finite) < min_obs or max(finite) == min(finite):
        return dict.fromkeys(keys, None)
    ordered = [float(values[k]) if _is_finite(values[k]) else None for k in keys]
    ranks = percentile_ranks(ordered)
    return dict(zip(keys, ranks, strict=True))


def _is_finite(value: float | None) -> bool:
    """finite 실수인가(None·bool·NaN·inf 는 전부 아님 — KR ``normalize_batch`` finite-only 규약)."""
    if value is None or isinstance(value, bool) or not isinstance(value, (int, float)):
        return False
    return math.isfinite(value)


def _clamp_percentile(value: float) -> float:
    """가중평균 결과를 [0, 100] 으로 조인다 — **부동소수 오차 전용** 보정이다.

    입력이 전부 [0,100] 이므로 가중평균도 수학적으로 [0,100] 이지만, 가용 가중 재정규화
    (``num/available``)에서 0.35+0.35+0.20 같은 이진 비표현 합이 끼면 결과가 100.00000000000001 이
    된다. 계약(:class:`CoreScreenRow`)은 범위 밖을 **계산 사고로 보고 거부**하므로, 상위 percentile
    이 정확히 100 인 미장 순위 규칙(:func:`us_trade.observe.us_scout.percentile_ranks`)에서는 이
    보정이 없으면 1등 종목이 스냅샷에서 통째로 탈락한다(실측 2026-08-23). KR 1층은 mid-rank 라
    100 이 나오지 않아 같은 경로가 드러나지 않았다.
    """
    return min(100.0, max(0.0, value))


def combine_equal(
    per_axis: Mapping[str, Mapping[str, float | None]], symbols: Sequence[str]
) -> dict[str, float | None]:
    """축 동일가중 평균(결측 축은 분자·분모 모두에서 제외 = available-weight 재정규화).

    결측을 0 으로 채우지 않으므로 "축 하나가 비었다"가 점수를 끌어내리지 않는다. 축이 전부 비면
    None 이고, 등재 여부는 상위의 family 수 게이트가 판정한다(KR ``combine_profile`` 과 동형).
    """
    out: dict[str, float | None] = {}
    for symbol in symbols:
        present = [
            scores.get(symbol) for scores in per_axis.values()
            if scores.get(symbol) is not None
        ]
        out[symbol] = (
            _clamp_percentile(sum(v for v in present if v is not None) / len(present))
            if present
            else None
        )
    return out


def combine_weighted(
    per_family: Mapping[str, Mapping[str, float | None]],
    weights: Mapping[str, float],
    symbols: Sequence[str],
) -> dict[str, float | None]:
    """family 가중평균(결측 family 는 available-weight 재정규화). 전부 결측이면 None."""
    out: dict[str, float | None] = {}
    for symbol in symbols:
        numerator = 0.0
        available = 0.0
        for family, weight in weights.items():
            if weight <= 0:
                continue
            value = per_family.get(family, {}).get(symbol)
            if value is not None:
                numerator += weight * value
                available += weight
        out[symbol] = (
            _clamp_percentile(numerator / available) if available > 0 else None
        )
    return out


def effective_axis_exposure(weights: Mapping[str, float]) -> dict[str, float]:
    """family 가중 → **실제 노출**(가격yield / 가격무관 퀄리티 / 모멘텀) 비중. 합 1.0."""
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


def _exposure_of(axis: str) -> str:
    """축 → 노출 버킷(무엇의 함수인가). family 소속이 아니라 분모로 나눈다."""
    if axis in _PRICE_YIELD_AXES:
        return EXPOSURE_PRICE_YIELD
    if axis in _NON_PRICE_QUALITY_AXES:
        return EXPOSURE_QUALITY_NON_PRICE
    return EXPOSURE_MOMENTUM


def realized_axis_exposure(
    axis_present: Mapping[str, Mapping[str, bool]],
    weights: Mapping[str, float],
    symbols: Sequence[str],
) -> dict[str, float]:
    """**등재 행들이 실제로 무엇에 노출됐나** — 결측 축을 반영한 실현 노출(합 1.0, 표본 0 이면 전부 0).

    :func:`effective_axis_exposure` 는 "모든 축이 살아 있을 때"의 설계 노출이다. 실제 단면에서는
    행마다 살아 있는 축이 달라(모멘텀은 원장 축적 전 전량 결측) 두 값이 크게 갈린다. 이 함수는
    점수를 만든 **바로 그 재정규화**(family = present 축 동일가중 평균 · 복합 = present family
    가중평균)를 그대로 되짚어 행별 축 기여도를 구하고 전 행 평균을 낸다 — 그래서 결과는 "이
    스냅샷의 순위가 실제로 무엇을 재고 있었나"다.

    ``axis_present[axis][symbol]`` = 그 행에서 이 축의 percentile 이 살아 있었나.
    """
    buckets = dict.fromkeys(ALL_EXPOSURES, 0.0)
    counted = 0
    for symbol in symbols:
        row_weights: dict[str, float] = dict.fromkeys(ALL_EXPOSURES, 0.0)
        available = 0.0
        for family, axes in _FAMILY_AXES.items():
            weight = weights.get(family, 0.0)
            if weight <= 0:
                continue
            present = [a for a in axes if axis_present.get(a, {}).get(symbol)]
            if not present:
                continue
            available += weight
            for axis in present:
                row_weights[_exposure_of(axis)] += weight / len(present)
        if available <= 0:
            continue
        counted += 1
        for key, value in row_weights.items():
            buckets[key] += value / available
    if counted == 0:
        return dict.fromkeys(ALL_EXPOSURES, 0.0)
    return {key: value / counted for key, value in buckets.items()}


def _sector_key(row: UsScreenInput) -> str:
    """섹터 그룹 키. 빈 섹터는 그룹을 만들지 않는다(빈 문자열 = 전시장 basis).

    NASDAQ screener 의 빈 sector 는 워런트·우선주·SPAC 등 비보통주 잔여이며(provider 실측 ~10%),
    묶으면 서로 무관한 종목들이 가짜 산업이 된다.
    """
    return (row.sector or "").strip()


def _axis_percentiles(
    rows: Mapping[str, UsScreenInput], params: UsCoreScreenParams
) -> tuple[
    dict[str, dict[str, float | None]], dict[str, str], dict[str, int], dict[str, list[str]]
]:
    """축별 percentile + 행별 basis·섹터 표본수·축 폴백 사유(KR 1층 ``_axis_percentiles`` 동형)."""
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
    for axis in US_ALL_AXES:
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
                    # 섹터내 분포가 이 축에서 변별 불가(표본 부족·동률) → 전시장으로만 폴백.
                    score = market_scores.get(symbol)
                    if score is not None:
                        fallbacks[symbol].append(f"axis_market_fallback:{axis}")
                elif not eligible:
                    score = market_scores.get(symbol)
                axis_scores[symbol] = score
        percentiles[axis] = axis_scores
    return percentiles, basis, group_size, fallbacks


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 표시 태그 · vintage
# ══════════════════════════════════════════════════════════════════════════════════════


def _days_between(earlier: str, later: str) -> int | None:
    try:
        start = datetime.strptime(earlier, "%Y%m%d")
        end = datetime.strptime(later, "%Y%m%d")
    except ValueError:
        return None
    return (end - start).days


def row_flags(
    row: UsScreenInput, *, price_asof: str, params: UsCoreScreenParams
) -> tuple[str, ...]:
    """값을 **의심할 이유** 태그. 값을 지우거나 순위를 바꾸지 않는다(표시 전용).

    ①``stale_fiscal_vintage`` — 재무 기준일이 가격일보다 크게 과거(미갱신·상장폐지 진행 등).
    ②``ttm_incomplete`` — 더 최근 분기가 있는데 형제 분기 결손으로 차분하지 못해 **연간 단독**
    으로 TTM 을 대체한 상태(그만큼 실적이 낡았다). KR 1층의 ``annualization_tail``·
    ``consolidated_scale_suspect`` 는 US 에 해당 사유가 없어 붙지 않는다(분기 ×4 외삽이 없고,
    지배주주 귀속이 US GAAP 상 이미 ``NetIncomeLoss`` 다).
    ③``bp_equity_newer_than_anchor`` — B/P 분자(자기자본)의 재무상태표 기준일이 손익 앵커 기간末
    보다 **뒤**다(감사 A3). SEC compact 캐시는 자기자본을 companyfacts 의 **최신 instant** 에서
    뽑으므로 앵커가 연간(FY)인 종목은 그 뒤 분기 재무상태표의 자본을 쓰게 된다 — 값이 틀린 것은
    아니지만 한 행 안에서 손익과 자본의 시점이 어긋나므로 그 사실을 표시한다(값은 지우지 않는다).
    ④``thin_liquidity`` — 60일 일 거래대금 중앙값이 표시 기준보다 얇다. 스캔의 20일 평균 ADV
    하드게이트와 창·통계량·권한이 다른 진단 태그이며 순위나 등재를 바꾸지 않는다.
    """
    flags: list[str] = []
    if row.fiscal_period_end and price_asof:
        age = _days_between(row.fiscal_period_end, price_asof)
        if age is not None and age >= params.stale_fiscal_days:
            flags.append(FLAG_STALE_FISCAL)
    if row.ttm_incomplete:
        flags.append(FLAG_TTM_INCOMPLETE)
    if (
        row.book_to_price is not None
        and row.total_equity_asof
        and row.fiscal_period_end
        and row.total_equity_asof > row.fiscal_period_end
    ):
        flags.append(FLAG_BP_EQUITY_NEWER)
    if (
        row.median_dollar_volume_usd is not None
        and row.median_dollar_volume_usd < params.thin_liquidity_usd
    ):
        flags.append(FLAG_THIN_LIQUIDITY)
    return tuple(flags)


def _vintage_label(fiscal_period_end: str) -> str:
    """``20260331`` → ``2026Q1`` · ``20251231`` → ``2025FY``. 판독 불가는 ``unknown``.

    미장은 회계연말이 회사마다 다르므로 이 라벨은 **달력 분기** 축약이다(회계 분기가 아니다) —
    행의 ``fiscal_period_end`` 가 원값이고, 여기서는 "이 단면에 몇 개 시점이 섞였나"만 본다.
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
# 5. 스냅샷 조립
# ══════════════════════════════════════════════════════════════════════════════════════


def build_us_core_screen(
    inputs: Iterable[UsScreenInput],
    *,
    trading_date: str,
    generated_at_utc: str,
    price_asof: str,
    momentum_window: tuple[str, str],
    value_asof: str = "",
    sector_asof: str = "",
    params: UsCoreScreenParams | None = None,
) -> CoreScreenSnapshot:
    """조립된 종목 사실 → 랭킹된 ``market="US"`` :class:`CoreScreenSnapshot` (순수).

    등재 조건은 KR 1층과 같은 형태다: **family 가 ``min_families`` 개 이상 살아 있을 것**. 못 넘긴
    종목은 사라지지 않고 ``exclusions`` 에 사유와 함께 남는다(어느 family 가 왜 비었는지 =
    다음 슬라이스의 작업 목록).
    """
    p = params or UsCoreScreenParams()
    materialized = list(inputs)
    rows = {row.symbol: row for row in materialized}
    if len(rows) != len(materialized):
        raise ValueError("duplicate symbols in inputs")
    symbols = sorted(rows)

    percentiles, basis, group_size, fallbacks = _axis_percentiles(rows, p)
    families = {
        family: combine_equal(
            {axis: percentiles[axis] for axis in axes}, symbols
        )
        for family, axes in _FAMILY_AXES.items()
    }
    composite = combine_weighted(families, dict(p.weights), symbols)

    ranked: list[CoreScreenRow] = []
    exclusions: list[CoreScreenExclusion] = []
    for symbol in symbols:
        source = rows[symbol]
        family_scores = {family: families[family].get(symbol) for family in US_ALL_FAMILIES}
        available = [f for f, v in family_scores.items() if v is not None]
        score = composite.get(symbol)
        if len(available) < p.min_families or score is None:
            exclusions.append(
                CoreScreenExclusion(
                    symbol=symbol,
                    name=source.name,
                    reasons=tuple(dict.fromkeys([
                        f"insufficient_families:{len(available)}<{p.min_families}",
                        *(f"family_missing:{f}" for f in US_ALL_FAMILIES
                          if family_scores[f] is None),
                        *source.blank_reasons,
                    ])),
                )
            )
            continue
        ranked.append(
            CoreScreenRow(
                symbol=symbol,
                name=source.name,
                board="",
                sector=source.sector,
                # NASDAQ 분류에는 코드 체계가 없다 — 라벨이 곧 코드다(가짜 코드를 만들지 않는다).
                sector_code=source.sector,
                # A14: 축 하나라도 전시장으로 폴백했으면 이 행은 "순수 산업내"가 아니다.
                percentile_basis=(
                    BASIS_SECTOR_WITH_MARKET_FALLBACK
                    if basis[symbol] == BASIS_SECTOR and fallbacks[symbol]
                    else basis[symbol]
                ),
                sector_group_size=group_size[symbol],
                composite_score=score,
                family_scores=family_scores,
                axis_percentiles={a: percentiles[a].get(symbol) for a in US_ALL_AXES},
                axis_values=source.axis_values(),
                close=source.close,
                close_date=source.close_date,
                fiscal_period_end=source.fiscal_period_end,
                total_equity_asof=source.total_equity_asof,
                shares_asof=source.shares_asof,
                # TTM = 12개월. 재무를 못 쓴 행은 None(연환산 계수를 지어내지 않는다).
                months_accumulated=12 if source.ttm_available else None,
                flags=row_flags(source, price_asof=price_asof, params=p),
                blank_reasons=tuple(dict.fromkeys(
                    [*source.blank_reasons, *fallbacks[symbol]]
                )),
                market=MARKET_US,
                exchange=source.exchange,
                market_cap_usd=source.market_cap_usd,
                median_dollar_volume_usd=source.median_dollar_volume_usd,
            )
        )
    # 동점은 심볼 오름차순 — 같은 입력이면 같은 순서(결정론).
    ranked.sort(key=lambda row: (-row.composite_score, row.symbol))

    vintage_counts: dict[str, int] = {}
    for row in ranked:
        label = _vintage_label(row.fiscal_period_end)
        vintage_counts[label] = vintage_counts.get(label, 0) + 1

    # A4 — 실현 노출과 family 별 실제 등재 수. 설계값(effective)과 **나란히** 싣는다.
    ranked_symbols = [row.symbol for row in ranked]
    axis_present = {
        axis: {
            symbol: percentiles[axis].get(symbol) is not None for symbol in ranked_symbols
        }
        for axis in US_ALL_AXES
    }
    realized = realized_axis_exposure(axis_present, dict(p.weights), ranked_symbols)
    family_counts = {
        family: sum(
            1 for row in ranked if row.family_scores.get(family) is not None
        )
        for family in US_ALL_FAMILIES
    }

    notes = list(SNAPSHOT_NOTES)
    if value_asof and price_asof and value_asof > price_asof:
        notes.append(
            f"재무 수집 as-of({value_asof})가 가격 as-of({price_asof})보다 늦다 — 행별 PIT "
            "게이트(period_filed ≤ 등재 세션)가 미래 공시를 이미 막지만, 이 간격 자체는 각인한다."
        )
    if ranked:
        momentum_rows = family_counts.get(FAMILY_MOMENTUM, 0)
        missing_rate = 1.0 - momentum_rows / len(ranked)
        if missing_rate > p.max_momentum_missing_rate:
            notes.append(
                f"모멘텀 축 결측률 {missing_rate * 100:.1f}% "
                f"(등재 {len(ranked)}행 중 {momentum_rows}행만 보유) — 이 단면의 실현 노출은 "
                f"모멘텀 {realized[EXPOSURE_MOMENTUM] * 100:.1f}% 로, 설계값 "
                f"{effective_axis_exposure(p.weights)[EXPOSURE_MOMENTUM] * 100:.1f}% 와 다르다. "
                "realized_axis_exposure 가 이 단면의 정본이다."
            )

    return CoreScreenSnapshot(
        market=MARKET_US,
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
        realized_axis_exposure=realized,
        family_row_counts=family_counts,
        fiscal_vintage_counts=vintage_counts,
        rows=tuple(ranked),
        exclusions=tuple(exclusions),
        notes=tuple(notes),
    )


__all__ = [
    "CORPORATE_ACTION_LOG_RETURN_LIMIT",
    "MISSING_DESIGN_AXES",
    "SNAPSHOT_NOTES",
    "UsCoreScreenParams",
    "UsScreenInput",
    "build_us_core_screen",
    "combine_equal",
    "combine_weighted",
    "effective_axis_exposure",
    "has_corporate_action_jump",
    "intermediate_momentum",
    "median_dollar_volume_usd",
    "normalize_batch",
    "realized_axis_exposure",
    "row_flags",
    "us_axis_values_from_facts",
]
