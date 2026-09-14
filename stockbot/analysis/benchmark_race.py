"""벤치마크 레이스 축 provider — 우리 봇 vs 워런 버핏(버크셔) vs 캐시 우드(ARK) vs 지수.

대표님 방향(2026-08-02): 단타봇 → **포트폴리오 운용 봇** 전환의 1단계 = *"우리 수익률이 버핏·
캐시 우드·지수 대비 어디에 있는가"* 를 한 화면에서 읽는 **수익률 레이스 보드**의 데이터 축.

## 축 구성 (수익률 곡선만 — 13F·ARK 보유종목 축은 이 범위가 아니다)

  · ``bot``     — 우리 봇의 자본곡선(일별 시가평가 원장 · 승격 전에는 청산 실현 누적 · 아래 §봇 곡선)
  · ``buffett`` — 버크셔 해서웨이 B주(``BRK-B``) · Yahoo 일봉 · **원화 환산**(§통화 정합)
  · ``cathie``  — ARK Innovation ETF(``ARKK``) · Yahoo 일봉 · **원화 환산**
  · ``sp500``   — S&P 500(``^GSPC``) · ``nasdaq`` — 나스닥 종합(``^IXIC``) · Yahoo 일봉 · **원화 환산**
  · ``kospi``/``kosdaq`` — **로컬 지수 캐시 직독**(``index_history_cache_path``) · 네트워크 0

## 봇 곡선의 정체 (라벨을 정확히 — 위장 금지)

봇 축은 **두 basis 중 하나**이고, 어느 쪽인지 ``basis`` 가 항상 말한다. 섞지 않는다.

**① 시가평가(정격) — ``MARK_TO_MARKET_EQUITY``**: KP-2(2026-08-02)부터 러너가 일별 equity 스냅샷을
원장(``data/learning/equity_curve/<mode>.json`` · producer =
``trade.learn.measurement.equity_curve``)에 쌓는다.

  level(d) = 명목자본 + 실현 net 누적(단타) + 실현 net(core) + 미실현 mark(단타 + core)

KP-3d(2026-08-04)부터 이 곡선은 **두 sleeve 를 합산**한다: 단타(satellite · shadow book)와 장기 적립
(core · ``core_fills.jsonl`` 전용 원장). core 는 종목별 스탑이 없어 ``Position`` 계약 밖에 살지만
**자본은 하나**라 곡선은 둘을 함께 센다(내역은 원장 행의 ``core_*`` 필드).

이 원장이 :data:`MIN_MARK_TO_MARKET_DAYS` 일 이상 쌓이면(창 안 기준) 봇 축을 이 곡선으로 **승격**한다.
과거는 백필하지 않는다 — 마크 이력이 없던 날의 시가평가는 계산이 아니라 창작이다. 그래서 곡선
시작일 = 첫 기록일이고, 그때까지는 ②를 쓴다.

**② 실현 누적(승격 전) — ``REALIZED_NET_EQUITY``/``REALIZED_GROSS_EQUITY``**:

  level(d) = 명목자본 + Σ(그날까지 청산된 거래의 실현 손익)

**보유 중 미실현이 반영되지 않는다** — 벤치마크(일별 종가)와 성격이 다르며 그 차이를 숨기면 화면이
거짓을 말한다. 그래서 승격 전에는 남은 일수를 ``blank_reason`` 에 그대로 싣는다.
⚠️ 이 축은 **청산 저널(단타)만** 집계한다 — core 적립은 청산 사건이 없어(장기 보유) 여기 나타나지
않는다. 즉 승격 전 곡선은 core 를 통째로 빼고 그린 것이고, 그 차이는 ①로 승격될 때 메워진다.

이원화 방지: 원장 로딩·손익 접근자·**일별 실현 집계**는 전부 SSOT
(``trade.learn.measurement.shadow_trade_summary`` — dashboard 의 성과 reader 와 **같은** 로더·
같은 net/gross 접근자·같은 net 완전성 게이트·같은 ``daily_realized_series``)를 재사용한다.
비용(수수료·세금)은 청산 시점에 영속된 값을 직독하고 여기서 재계산하지 않는다.

명목자본(분모)도 지어내지 않는다 — 호출자가 shadow 사이징 SSOT
(``shadow_lifecycle.nominal_equity_for_shadow_budget``)에서 얻은 값을 주입한다. 주입이 없으면
봇 축만 blank(사유 포함)이고 벤치마크 축은 그대로 산다(축별 실패 격리).

## 정규화 계약 (레이스 = 같은 출발선)

거래일 달력이 시장마다 다르므로(KR/US 휴장 불일치) **각 시리즈는 자기 달력을 유지**하고
정규화만 공통 앵커로 한다:

  1. ``anchor_date`` = 앵커 자격(포인트 ≥ 2 ∧ 관측 구간 ≥ 14일)이 있는 시리즈들의 **시작일 중 가장
     늦은 날** = 전원이 함께 달린 첫날. 표본이 그보다 짧은 시리즈는 앵커를 끌어내리지 않고
     ``anchored=False`` + 사유로 남는다(봇 표본 2건이 1년 보드를 2일로 만들지 않게).
  2. 각 시리즈의 기준값 = **앵커 당일 또는 그 이전의 마지막 값**(그날 휴장이면 직전 거래일) →
     그 값을 100 으로 두고 이후 구간을 지수화한다.
  3. 기간 수익률(``ret_1m``/``ret_3m``/``ret_1y``)·연환산은 **각 시리즈의 자기 전 구간**에서
     계산한다(공통 창에 갇히지 않게). 구간이 부족하면 ``None`` — 0 으로 강등하지 않는다.
     기준점은 ``±_PERIOD_START_TOLERANCE_DAYS``(7일) 오차를 허용한다(Yahoo ``range=1y`` 는 실측
     251 거래일 = 364일 구간이라 엄격히 잡으면 1년 수익률이 영원히 빈다). 실제 구간은
     ``coverage_days`` 로 함께 공개하므로 그 숫자가 무엇을 재는지 검산할 수 있다.

## 통화 정합 — 미장 축은 원화로 환산한다 (KP-4.1 · 2026-08-03)

봇 곡선은 **원화**다. 미장 축을 USD 종가 그대로 나란히 놓으면 비교되는 것이 "원화 투자자가 실제로
번 수익률"이 아니라 "USD 수익률"이라 **환율이 움직인 만큼 상대성과가 왜곡**된다(방향에 따라 봇에
유리하게도 불리하게도 — 어느 쪽이든 화면이 거짓을 말한다). 그래서:

  level_KRW(d) = 미장 종가(d) × USD/KRW 종가(d)      (환율 소스 = Yahoo ``KRW=X`` 일봉)

  1. **미래 환율 금지**: 그날 환율이 없으면 **직전 가용 환율**만 쓴다(forward-fill). 뒤에서 끌어오는
     backfill 은 그 시점에 알 수 없던 값이라 곡선을 미래로 오염시킨다 — 환산 못 하는 앞머리 구간은
     메우지 않고 **버리고 사유를 남긴다**.
  2. **조용한 미환산 금지**: ``KRW=X`` 를 못 받으면 USD 곡선을 슬쩍 그리지 않는다 — basis 를
     :data:`BASIS_US_USD_UNCONVERTED` 로 강등하고 사유를 시리즈에 싣는다(성공 시
     :data:`BASIS_US_KRW_CONVERTED`). 축을 숨기지도 않는다(빈 화면 ≠ 해결).
  3. **KR 지수 축은 무접촉** — 이미 원화다. (코스피/코스닥이 배당 제외 **가격지수**라는 별개의
     basis 편향은 ``BASIS_INDEX_CLOSE`` 로 라벨돼 있고 TR 지수 교체는 KP-4.1 ②의 별도 probe 트랙이다.)

실측(2026-08-03 · ``GET .../chart/KRW=X?interval=1d&range=1y``): ``meta.symbol="KRW=X"`` ·
``dataGranularity="1d"`` · ``gmtoffset=3600``(Europe/London — 봉 시작이 현지 00:00 이라 거래일 라벨이
그날 그대로다) · 263봉 · null 종가 2일(2025-12-25·2026-01-01 = 미국 휴장일). BRK-B 실응답 251
거래일은 **전부** 같은 날짜의 환율 봉을 가진다(forward-fill 은 상시 경로가 아니라 결손 안전망).

## Yahoo 경로를 여기서 재구현하지 않는 이유

``surface_export._fetch_yahoo_quotes_once``(meta 현재가)와 ``_fetch_yahoo_daily_charts_once``
(일봉 원문)가 Yahoo v8 chart 호출의 SSOT 다 — 헤더·타임아웃·URL 이 갈리지 않도록 **호출자가
주입**하고(``yahoo_daily_fetch``), 이 모듈은 **파싱·검증·조립**만 소유한다. 환율 축도 같은 주입
경로로 받는다(이 모듈이 심볼 목록에 ``KRW=X`` 를 더해 요청 = 6시간마다 1콜 추가, 별도 fetch 없음).

## 값으로 판정한다 (HTTP 200 은 진위 증거가 아니다)

Yahoo 는 심볼이 리다이렉트되거나 granularity 가 바뀌어도 200 을 준다. 그래서 응답의
``meta.symbol`` 이 요청 심볼과 다르거나 ``meta.dataGranularity`` 가 ``1d`` 가 아니면 **그 응답을
버린다**(이 저장소의 KIS 실사고 교훈 — 코스닥을 요청하고 코스피를 받은 적이 있다).

⚠️ 미국 정규장 중에는 Yahoo 일봉의 **마지막 봉이 진행 중인 세션**이다(``meta.regularMarketPrice``
와 같은 값). 표시 보드라 그 값을 그대로 쓰되, 시리즈마다 ``last_date`` 를 실어 소비자가 각 축의
관측 종료일을 직접 본다(봇은 마지막 청산일, 지수는 오늘일 수 있다).
"""
from __future__ import annotations

import math
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

# 환율 심볼 SSOT — 야간 축(``night_market``)이 이미 이 심볼로 원화 환산을 한다. 문자열을 여기서 다시
# 선언하면 두 화면이 다른 환율 소스를 쓰게 되는 순간을 아무도 못 본다.
from stockbot.markets.kr.sources.night_market import USDKRW_YAHOO_SYMBOL
from stockbot.portfolio.equity_curve import BASIS_MARK_TO_MARKET_EQUITY
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now, utc_now_iso

log = get_logger(__name__)

BENCHMARK_RACE_SCHEMA = "benchmark_race.v1"

# ── 표시명 SSOT ─────────────────────────────────────────────────────────────────────────
# 봇 이름은 확정 전이다(구 "KAIROS" 후보는 미래에셋 HTS 와 충돌해 폐기 — 대표님 2026-08-02).
# 화면 라벨은 **이 상수 한 곳**만 바꾸면 전 표면이 따라온다. 시리즈 key(``bot``)는 소비자 계약이라
# 이름과 분리한다(이름이 바뀌어도 대시보드 코드·저장된 스냅샷이 깨지지 않게).
BOT_SERIES_KEY = "bot"
BOT_DISPLAY_NAME = "KAIVROS"  # 카이브로스 — 대표님 확정 2026-08-02(카이브라+카이로스 합성·충돌 0 검증)

# 시리즈 종류(소비자가 색·통화·해석을 고르는 축).
KIND_BOT = "BOT"
KIND_US_EQUITY = "US_EQUITY"
KIND_US_INDEX = "US_INDEX"
KIND_KR_INDEX = "KR_INDEX"

# 원화 환산 대상 = 값이 USD 로 오는 축(§통화 정합). KR 지수·봇 축은 이미 원화라 대상이 아니다.
_US_KINDS = frozenset({KIND_US_EQUITY, KIND_US_INDEX})

# 값의 정체(basis) — 라벨 없이 숫자만 내보내지 않는다.
BASIS_ADJUSTED_CLOSE = "ADJUSTED_CLOSE"          # 배당·분할 반영 종가(총수익 근사)
BASIS_CLOSE = "CLOSE"                            # 수정 종가 부재 시 원 종가
BASIS_INDEX_CLOSE = "INDEX_CLOSE"                # 가격지수 종가(배당 미반영)
# 미장 축의 최종 basis — 봇(원화)과 같은 통화로 놓였는지를 라벨 하나로 판정할 수 있어야 한다.
BASIS_US_KRW_CONVERTED = "US_CLOSE_KRW_CONVERTED"      # 미장 종가 × 당일 USD/KRW = 원화 투자자 수익률
BASIS_US_USD_UNCONVERTED = "US_CLOSE_USD_UNCONVERTED"  # 환율 미확보 → 미환산 USD(원화 곡선과 직접 비교 불가)
BASIS_BOT_REALIZED_NET = "REALIZED_NET_EQUITY"   # 명목자본 + 실현 net 손익 누적
BASIS_BOT_REALIZED_GROSS = "REALIZED_GROSS_EQUITY"  # net 결손 → gross(비용 미차감) 누적
# 정격 봇 곡선 = 일별 시가평가 자본(명목 + 실현 net + 미실현 mark). 라벨 정의는 producer 소유
# (``stockbot.portfolio.equity_curve``) — 여기서 문자열을 재선언하면 두 이름이 갈린다.
BASIS_BOT_MARK_TO_MARKET = BASIS_MARK_TO_MARKET_EQUITY

_YAHOO_DAILY_GRANULARITY = "1d"

# 앵커 자격: 포인트 2개 미만이거나 관측 구간이 14일 미만인 시리즈는 공통 출발선을 끌어내리지 않는다
# (봇 표본이 3일이라고 1년 보드를 3일 레이스로 만들지 않는다 — 그 시리즈만 자기 시작일 기준으로 낸다).
_MIN_ANCHOR_POINTS = 2
_MIN_ANCHOR_SPAN_DAYS = 14
# 연환산은 표본 구간이 이만큼은 돼야 한다(2주 수익률을 연환산하면 숫자가 거짓말을 한다).
_MIN_ANNUALIZE_DAYS = 30
# 기간 수익률 기준점 허용 오차(일). Yahoo ``range=1y`` 는 실측 251 거래일 = 구간 364일이라 엄격히
# 365일 이전 관측을 요구하면 1년 수익률이 영원히 비어 화면이 고장난 것처럼 보인다.
_PERIOD_START_TOLERANCE_DAYS = 7
# 보드 기본 관측 창(일봉 1년).
DEFAULT_WINDOW_DAYS = 365
# 봇 축 승격 게이트: 일별 시가평가 원장이 창 안에 이만큼 쌓이면 실현 누적 곡선을 **대체**한다.
# 2점짜리 곡선을 "정격 자본곡선"이라 부르면 보드가 우스워지고, 반대로 너무 높게 잡으면 정격 데이터를
# 두고도 열등한 곡선을 계속 보여준다. 5거래일 = 한 주 — 첫 주가 지나면 갈아탄다.
MIN_MARK_TO_MARKET_DAYS = 5
# 이 개수를 넘으면 주 1포인트로 다운샘플(스냅샷 용량). 짧은 시리즈는 원본 해상도를 지킨다.
_DOWNSAMPLE_MIN_POINTS = 60

_DAYS_PER_YEAR = 365.0


@dataclass(frozen=True)
class BenchmarkSpec:
    """Yahoo 로 받는 벤치마크 1축(로컬 소스 축은 별도 조립)."""

    key: str
    name: str
    yahoo: str
    kind: str


# 대표님 지목 3축 + 지수 2축. 이름이 아니라 **심볼**이 계약이다.
BENCHMARKS: tuple[BenchmarkSpec, ...] = (
    BenchmarkSpec("buffett", "워런 버핏(버크셔 BRK-B)", "BRK-B", KIND_US_EQUITY),
    BenchmarkSpec("cathie", "캐시 우드(ARKK)", "ARKK", KIND_US_EQUITY),
    BenchmarkSpec("sp500", "S&P 500", "^GSPC", KIND_US_INDEX),
    BenchmarkSpec("nasdaq", "나스닥 종합", "^IXIC", KIND_US_INDEX),
)


@dataclass(frozen=True)
class KrIndexSpec:
    """로컬 지수 캐시에서 읽는 KR 지수 1축(네트워크 0)."""

    key: str
    name: str
    market: str          # index_history_cache_path 의 market 인자(KOSPI/KOSDAQ)


KR_INDEXES: tuple[KrIndexSpec, ...] = (
    KrIndexSpec("kospi", "코스피", "KOSPI"),
    KrIndexSpec("kosdaq", "코스닥", "KOSDAQ"),
)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 값 계약
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class LevelPoint:
    """한 거래일의 **원시 레벨**(정규화 전). ``date`` = 거래소 로컬 거래일(YYYY-MM-DD)."""

    date: str
    level: float


@dataclass(frozen=True)
class CurvePoint:
    """정규화 후 곡선 1점(앵커 = 100)."""

    date: str
    value: float


@dataclass(frozen=True)
class RaceSeries:
    """정규화 전 시리즈 1축. 값이 없으면 ``blank_reason`` 이 왜인지 말한다(빈칸 금지)."""

    key: str
    name: str
    kind: str
    basis: str | None
    source: str
    levels: tuple[LevelPoint, ...]
    fetched_at_utc: str | None = None
    blank_reason: str | None = None
    # 봇 축 전용 진단(벤치마크 축은 None) — 표본이 얼마나 얇은지 화면이 그대로 안다.
    n_closed_trades: int | None = None
    net_available: bool | None = None
    equity_base_krw: float | None = None


@dataclass(frozen=True)
class RaceCurve:
    """소비자에게 나가는 최종 1행(정규화 곡선 + 기간 수익률 + 사유)."""

    key: str
    name: str
    kind: str
    basis: str | None
    source: str
    points: tuple[CurvePoint, ...]
    n_points: int            # 실제로 실어 보내는 점 수(다운샘플 후) — 소비자가 그리는 것
    n_observations: int      # 정규화 구간의 원 관측 수(다운샘플 전) — 해상도 축소를 숨기지 않는다
    first_date: str | None
    last_date: str | None
    anchored: bool
    ret_1m: float | None
    ret_3m: float | None
    ret_1y: float | None
    ann_pct: float | None
    coverage_days: int | None
    n_closed_trades: int | None
    net_available: bool | None
    equity_base_krw: float | None
    fetched_at_utc: str | None
    blank_reason: str | None


@dataclass(frozen=True)
class BenchmarkRaceSnapshot:
    """레이스 보드 1회 관측."""

    curves: tuple[RaceCurve, ...]
    anchor_date: str | None
    window_days: int | None
    as_of: str
    blank_reason: str | None


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 순수 유틸
# ══════════════════════════════════════════════════════════════════════════════════════

def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(NaN/inf/비수치가 곡선에 새지 않게)."""
    if isinstance(value, bool) or not isinstance(value, int | float | str):
        return None
    try:
        out = float(value)
    except (TypeError, ValueError):
        return None
    return out if math.isfinite(out) else None


def _parse_date(value: str) -> date | None:
    try:
        return date.fromisoformat(value)
    except (TypeError, ValueError):
        return None


def _round(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


def _pct_change(end_level: float, start_level: float) -> float | None:
    """``start`` 대비 변화율(%). start 가 0 이하면 판정 불가(None) — 0 으로 나누지 않는다."""
    if start_level <= 0.0:
        return None
    out = (end_level / start_level - 1.0) * 100.0
    return out if math.isfinite(out) else None


def _level_at_or_before(levels: Sequence[LevelPoint], target: str) -> LevelPoint | None:
    """``target`` 당일 또는 그 이전의 마지막 포인트(그날 휴장이면 직전 거래일). 없으면 None."""
    found: LevelPoint | None = None
    for point in levels:
        if point.date <= target:
            found = point
        else:
            break
    return found


def series_span_days(levels: Sequence[LevelPoint]) -> int | None:
    """시리즈의 관측 구간(일). 포인트 2개 미만이면 None."""
    if len(levels) < 2:
        return None
    first = _parse_date(levels[0].date)
    last = _parse_date(levels[-1].date)
    if first is None or last is None:
        return None
    return (last - first).days


def _trim_to_window(levels: Sequence[LevelPoint], start: str) -> tuple[LevelPoint, ...]:
    """``start`` 이후 구간만 남긴다(오래된 캐시가 보드 창을 넘어 흘러들지 않게)."""
    return tuple(p for p in levels if p.date >= start)


def downsample_weekly(
    points: Sequence[CurvePoint], *, min_points: int = _DOWNSAMPLE_MIN_POINTS
) -> tuple[CurvePoint, ...]:
    """포인트가 ``min_points`` 를 넘으면 **주(ISO week) 마지막 값**만 남긴다(첫·끝 포인트는 항상 보존).

    짧은 시리즈(봇 표본 등)는 손대지 않는다 — 몇 개 없는 관측을 다운샘플하면 곡선이 사라진다.
    """
    if len(points) <= min_points:
        return tuple(points)
    by_week: dict[tuple[int, int], CurvePoint] = {}
    for point in points:
        parsed = _parse_date(point.date)
        if parsed is None:
            continue
        iso = parsed.isocalendar()
        by_week[(iso[0], iso[1])] = point       # 같은 주의 마지막 값이 남는다(입력은 시간 오름차순)
    kept = {p.date: p for p in by_week.values()}
    kept[points[0].date] = points[0]
    kept[points[-1].date] = points[-1]
    return tuple(sorted(kept.values(), key=lambda p: p.date))


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. Yahoo 일봉 파서 (네트워크 0 — 실응답 fixture 로 테스트)
# ══════════════════════════════════════════════════════════════════════════════════════

def _local_trading_date(epoch_seconds: Any, gmt_offset: float) -> str | None:
    """Yahoo epoch(UTC 초) + 거래소 오프셋 → **거래소 로컬 거래일**(YYYY-MM-DD).

    UTC 로 그냥 자르면 NYSE 09:30(EDT) 봉이 같은 날 13:30Z 라 우연히 맞지만, 오프셋이 큰 시장·
    서머타임 경계에서 하루가 밀린다. ``meta.gmtoffset`` 을 더해 로컬 벽시계 날짜로 자른다.
    """
    seconds = _finite(epoch_seconds)
    if seconds is None or seconds <= 0.0:
        return None
    return datetime.fromtimestamp(seconds + gmt_offset, tz=UTC).date().isoformat()


def parse_yahoo_daily_levels(payload: Any, *, expect_symbol: str) -> tuple[tuple[LevelPoint, ...], str | None]:
    """Yahoo v8 chart(1d) 응답 → (시간 오름차순 레벨, basis). 신원 불일치/공백 → ``((), None)``.

    · **신원 2중 guard**: ``meta.symbol`` 이 요청 심볼과 다르거나 ``meta.dataGranularity`` 가 ``1d``
      가 아니면 그 응답을 통째로 버린다(HTTP 200 은 진위 증거가 아니다).
    · **수정종가 우선**: ``indicators.adjclose`` 가 있으면 그것을 쓴다(배당·분할 반영 = 총수익 근사).
      없으면 원 종가 + ``basis=CLOSE`` 로 정직하게 라벨한다.
    · null 종가(휴장·결손 봉)는 **행째로 건너뛴다** — 0 이나 직전값으로 메우지 않는다.
    """
    if not isinstance(payload, Mapping):
        return (), None
    chart = payload.get("chart")
    results = chart.get("result") if isinstance(chart, Mapping) else None
    if not isinstance(results, Sequence) or isinstance(results, str | bytes) or not results:
        return (), None
    result = results[0]
    if not isinstance(result, Mapping):
        return (), None
    meta = result.get("meta")
    if not isinstance(meta, Mapping):
        return (), None
    got_symbol = str(meta.get("symbol") or "").strip()
    granularity = str(meta.get("dataGranularity") or "").strip()
    if got_symbol.upper() != expect_symbol.strip().upper() or granularity != _YAHOO_DAILY_GRANULARITY:
        log.warning(
            "yahoo daily identity mismatch: requested %r but got symbol=%r granularity=%r",
            expect_symbol, got_symbol, granularity,
        )
        return (), None
    stamps = result.get("timestamp")
    if not isinstance(stamps, Sequence) or isinstance(stamps, str | bytes):
        return (), None
    indicators = result.get("indicators")
    if not isinstance(indicators, Mapping):
        return (), None
    closes, basis = _yahoo_close_column(indicators)
    if closes is None:
        return (), None
    gmt_offset = _finite(meta.get("gmtoffset")) or 0.0
    by_date: dict[str, float] = {}
    for stamp, close in zip(stamps, closes, strict=False):
        level = _finite(close)
        if level is None or level <= 0.0:
            continue
        day = _local_trading_date(stamp, gmt_offset)
        if day is None:
            continue
        by_date[day] = level                      # 같은 날 중복 봉은 마지막 값 채택
    levels = tuple(LevelPoint(date=d, level=by_date[d]) for d in sorted(by_date))
    return levels, (basis if levels else None)


def _yahoo_close_column(indicators: Mapping[str, Any]) -> tuple[Sequence[Any] | None, str]:
    """(종가 열, basis) — 수정종가 우선, 없으면 원 종가."""
    adj = indicators.get("adjclose")
    if isinstance(adj, Sequence) and not isinstance(adj, str | bytes) and adj:
        first = adj[0]
        if isinstance(first, Mapping):
            column = first.get("adjclose")
            if isinstance(column, Sequence) and not isinstance(column, str | bytes):
                return column, BASIS_ADJUSTED_CLOSE
    quote = indicators.get("quote")
    if isinstance(quote, Sequence) and not isinstance(quote, str | bytes) and quote:
        first = quote[0]
        if isinstance(first, Mapping):
            column = first.get("close")
            if isinstance(column, Sequence) and not isinstance(column, str | bytes):
                return column, BASIS_CLOSE
    return None, BASIS_CLOSE


# ══════════════════════════════════════════════════════════════════════════════════════
# 3-b. 통화 환산 (USD 미장 축 → 원화 · §통화 정합)
# ══════════════════════════════════════════════════════════════════════════════════════

def convert_levels_to_krw(
    levels: Sequence[LevelPoint], fx_levels: Sequence[LevelPoint]
) -> tuple[tuple[LevelPoint, ...], dict[str, Any]]:
    """USD 레벨 × **그날(또는 직전) USD/KRW** → 원화 레벨 + 진단. 환산 불가 = 빈 튜플 + 사유.

    두 시리즈 모두 날짜 오름차순이라는 파서 계약(:func:`parse_yahoo_daily_levels` 이 ``sorted`` 로
    보장)에 기대어 한 번의 병합 스캔으로 맞춘다.

    · **미래 환율 금지**: 관측일 이전 환율이 하나도 없는 앞머리 구간(= 환율 시계열이 더 늦게 시작)은
      ``n_dropped`` 로 세어 **버린다**. 뒤의 환율로 메우면 그 시점에 알 수 없던 값이 곡선에 들어간다.
    · **결손은 직전값 유지**: 그날 환율 봉이 없으면(휴장·null) 직전 거래일 환율로 환산하고 그 일수를
      ``n_gap_filled``(환율 시계열 구간 안) / ``n_stale_tail``(환율 시계열 끝 이후) 로 나눠 센다 —
      "환율이 며칠 늦다"와 "중간에 하루 비었다"는 다른 사실이다.
    · 반환 ``diag['converted']`` 가 False 면 **한 점도 환산하지 못했다**는 뜻이고, 그때 호출자는 USD
      원값을 :data:`BASIS_US_USD_UNCONVERTED` 로 **라벨해서** 낸다(축을 숨기지 않는다).
    """
    diag: dict[str, Any] = {
        "converted": False, "n_converted": 0, "n_dropped": 0,
        "n_gap_filled": 0, "n_stale_tail": 0,
        "fx_first": None, "fx_last": None, "note": None,
    }
    if not levels:
        return (), diag           # 환산할 값 자체가 없다 — 사유는 호출자(무응답·창 밖)가 이미 안다
    if not fx_levels:
        diag["note"] = (
            f"USD/KRW({USDKRW_YAHOO_SYMBOL}) 일봉 미확보 — 이 축은 **미환산 USD** 라 원화 곡선과 "
            "직접 비교할 수 없다(환율 변동만큼 상대성과가 왜곡된다)."
        )
        return (), diag
    fx_first, fx_last = fx_levels[0].date, fx_levels[-1].date
    diag["fx_first"], diag["fx_last"] = fx_first, fx_last

    out: list[LevelPoint] = []
    cursor = 0
    current: LevelPoint | None = None
    for point in levels:
        while cursor < len(fx_levels) and fx_levels[cursor].date <= point.date:
            current = fx_levels[cursor]
            cursor += 1
        if current is None:                       # 이 관측 이전의 환율이 없다 → 미래 환율로 메우지 않는다
            diag["n_dropped"] += 1
            continue
        if current.date < point.date:
            key = "n_stale_tail" if point.date > fx_last else "n_gap_filled"
            diag[key] += 1
        out.append(LevelPoint(date=point.date, level=point.level * current.level))

    diag["n_converted"] = len(out)
    diag["converted"] = bool(out)
    notes: list[str] = []
    if not out:
        notes.append(
            f"USD/KRW 시계열({fx_first}~{fx_last})이 이 축의 관측 구간을 덮지 않아 **미환산 USD** 로 "
            "표시한다(원화 곡선과 직접 비교 불가)."
        )
    else:
        if diag["n_dropped"]:
            notes.append(
                f"환율 시계열 시작({fx_first}) 이전 {diag['n_dropped']}일은 환산 불가로 제외"
                "(뒤의 환율로 메우지 않는다)"
            )
        if diag["n_gap_filled"]:
            notes.append(f"환율 결손 {diag['n_gap_filled']}일은 직전 거래일 환율로 환산(forward-fill)")
        if diag["n_stale_tail"]:
            notes.append(
                f"환율 시계열이 {fx_last} 에서 끝나 이후 {diag['n_stale_tail']}일은 그 환율로 환산"
                "(미래 환율 사용 금지)"
            )
    diag["note"] = " · ".join(notes) if notes else None
    return tuple(out), diag


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 로컬 소스 — KR 지수 캐시(네트워크 0) · 봇 실현 자본곡선
# ══════════════════════════════════════════════════════════════════════════════════════

def kr_index_levels(state_dir: str | Path | None, market: str) -> tuple[LevelPoint, ...]:
    """로컬 지수 history 캐시 → 시간 오름차순 레벨(종가). 부재/손상 → 빈 튜플(honest).

    캐시 로딩·봉 변환은 SSOT(``trade.observe.market_context.krx_index_history``) 재사용이다 —
    같은 파일을 두 벌 파싱하지 않는다. **새로 fetch 하지 않는다**(이 캐시는 지수 warmup·스캔 경로가
    채우는 것이고, 보드가 KIS/KRX 를 추가로 부르면 러너와 rate-limit 을 다툰다).
    """
    from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache
    from stockbot.shared.paths import index_history_cache_path

    try:
        cache = load_cache(index_history_cache_path(market, state_dir))
    except (OSError, ValueError) as exc:
        log.debug("benchmark_kr_index_unreadable", extra={"market": market, "error": repr(exc)[:120]})
        return ()
    out: list[LevelPoint] = []
    for bar in cache_to_bars(cache):
        level = _finite(bar.close)
        raw = str(bar.date)
        if level is None or level <= 0.0 or len(raw) != 8 or not raw.isdigit():
            continue
        out.append(LevelPoint(date=f"{raw[:4]}-{raw[4:6]}-{raw[6:]}", level=level))
    return tuple(out)


def bot_realized_levels(
    partition_dir: str | Path, *, equity_base_krw: float,
) -> tuple[tuple[LevelPoint, ...], dict[str, Any]]:
    """청산 원장 → **실현 손익 누적 자본곡선** + 진단(basis·표본수·net 완전성·사유).

    승격 전(일별 시가평가 원장이 아직 얇을 때)의 봇 축이다 — 정격 곡선은
    :func:`bot_mark_to_market_levels`.

    · 로더/손익 접근자/**일별 집계** = ``shadow_trade_summary`` SSOT(대시보드 성과 reader 와 동일
      소스·동일 net 완전성 규약·동일 반올림). 비용은 청산 시 영속된 값을 직독하고 재계산하지 않는다.
    · net 은 **집계 대상 청산이 전부 net 을 가질 때만** 쓴다(부분 net 을 전체 net 으로 오표시 금지).
      결손이면 gross 로 내리고 ``basis`` 와 사유로 그 사실을 밝힌다.
    · 곡선의 출발점 = **가장 이른 진입일의 명목자본**(원장에 실재하는 날짜다 — 첫날 손익이
      보이지 않게 만드는 합성 시작점을 지어내지 않는다). 첫 진입일과 첫 청산일이 같으면 시작점을
      두지 않는다(같은 날짜 2점 금지).
    · 청산일이 없는(구형) 레코드는 **진입일로 추정하지 않고** 제외하고 그 수를 사유에 남긴다.
    """
    from stockbot.learning.measurement.shadow_trade_summary import (
        daily_realized_series,
        load_shadow_closed_trades,
    )
    from stockbot.learning.measurement.shadow_trade_summary import (
        entry_date as _entry_date,
    )
    from stockbot.learning.measurement.shadow_trade_summary import (
        exit_date as _exit_date,
    )
    from stockbot.learning.measurement.shadow_trade_summary import (
        gross_pnl as _gross_pnl,
    )
    from stockbot.learning.measurement.shadow_trade_summary import (
        net_pnl as _net_pnl,
    )
    from stockbot.shared.contracts.trade_journal import TradeStatus

    diag: dict[str, Any] = {
        "basis": None, "n_closed_trades": 0, "net_available": None,
        "equity_base_krw": equity_base_krw, "blank_reason": None,
    }
    try:
        trades = load_shadow_closed_trades(partition_dir)
    except (OSError, ValueError) as exc:
        diag["blank_reason"] = f"청산 원장 읽기 실패({type(exc).__name__}) — 봇 곡선 산출 불가."
        return (), diag
    closed = [
        t for t in trades
        if t.status == TradeStatus.CLOSED and t.outcome is not None and _gross_pnl(t) is not None
    ]
    diag["n_closed_trades"] = len(closed)
    if not closed:
        diag["blank_reason"] = (
            "청산된 반사실 거래 0건 — 봇 수익률 곡선을 만들 표본이 아직 없다"
            "(러너 미가동 또는 첫 청산 전)."
        )
        return (), diag
    net_available = all(_net_pnl(t) is not None for t in closed)
    diag["net_available"] = net_available
    diag["basis"] = BASIS_BOT_REALIZED_NET if net_available else BASIS_BOT_REALIZED_GROSS

    # 일별 집계는 SSOT(shadow_trade_summary.daily_realized_series) — 대시보드 P&L 그래프와 **같은**
    # 집계·같은 반올림을 쓴다(두 화면이 다른 숫자를 보이던 이원화를 닫는다).
    series = daily_realized_series(closed, net_available=net_available)
    undated = sum(1 for t in closed if _exit_date(t) is None)
    if not series:
        diag["blank_reason"] = (
            f"청산 {len(closed)}건 전부 청산일 결손(구형 원장) — 진입일로 추정하지 않는다."
        )
        return (), diag

    entry_days = sorted(d for d in (_entry_date(t) for t in closed) if d is not None)
    levels: list[LevelPoint] = []
    if entry_days and entry_days[0] < series[0].date:
        # 자본 기준선(= 100 이 될 점). 첫 청산일과 다른 실재 날짜일 때만 둔다.
        levels.append(LevelPoint(date=entry_days[0], level=equity_base_krw))
    for point in series:
        cumulative = point.cumulative_net_krw if net_available else point.cumulative_gross_krw
        if cumulative is None:      # net_available=True 면 항상 채워진다(계약) — 방어적 skip
            continue
        levels.append(LevelPoint(date=point.date, level=equity_base_krw + cumulative))

    notes: list[str] = []
    if undated:
        notes.append(f"청산일 결손 {undated}건 제외(진입일 추정 금지)")
    if not net_available:
        notes.append("일부 청산에 net(비용 차감) 결손 — gross 기준 곡선")
    if len(closed) < 30:
        notes.append(f"청산 표본 {len(closed)}건 — 수익률 비교는 통계적으로 얇다")
    diag["blank_reason"] = " · ".join(notes) if notes else None
    return tuple(levels), diag


def bot_mark_to_market_levels(
    learning_dir: str | Path | None, *, mode: str,
) -> tuple[tuple[LevelPoint, ...], dict[str, Any]]:
    """일별 시가평가 자본곡선 원장(KP-2) → 레벨 + 진단. 원장 부재/손상 = 빈 튜플 + 사유(무raise).

    원장의 한 행이 곧 한 점이다 — 여기서 equity 를 다시 계산하지 않는다(producer 가 기록 시점의
    실제 마크로 산출한 값이며, 사후 재계산은 그 시점 마크가 없어 애초에 불가능하다).
    ``unmarked_days`` = 보유 일부가 마크 결손이라 취득가로 평가된 날 수(승격 후 사유에 싣는다).
    ``path`` = 실제로 들여다본 원장 경로 — writer(러너 훅)와 경로가 어긋나면 화면이 그 사실을 본다.
    """
    from stockbot.portfolio.equity_curve import load_equity_curve
    from stockbot.shared.paths import equity_curve_path

    diag: dict[str, Any] = {"n_days": 0, "unmarked_days": 0, "path": None, "blank_reason": None}
    try:
        path = equity_curve_path(learning_dir, mode=mode)
    except ValueError as exc:
        diag["blank_reason"] = f"자본곡선 원장 경로 무효({exc})."
        return (), diag
    diag["path"] = str(path)
    ledger = load_equity_curve(path)
    if ledger.error is not None:
        diag["blank_reason"] = ledger.error
        return (), diag
    levels = tuple(
        LevelPoint(date=row.date, level=row.equity_krw)
        for row in ledger.rows
        if math.isfinite(row.equity_krw) and row.equity_krw > 0.0
    )
    diag["n_days"] = len(levels)
    diag["unmarked_days"] = sum(1 for row in ledger.rows if row.unmarked_position_count)
    notes: list[str] = []
    if ledger.malformed:
        notes.append(f"자본곡선 원장 손상 행 {ledger.malformed}건 제외")
    # 자본 ≤ 0(파산)은 지수화(값/기준값×100)가 표현할 수 없어 곡선에서 빠진다 — 그 사실을 **말한다**
    # (조용히 빼면 화면이 최악의 날을 못 본다). 정상 운용에선 0 건이다.
    if (dropped := len(ledger.rows) - len(levels)) > 0:
        notes.append(f"자본 0 이하 {dropped}일은 지수화 불가로 곡선에서 제외(원장에는 그대로 있다)")
    diag["blank_reason"] = " · ".join(notes) if notes else None
    return levels, diag


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 정규화·수익률
# ══════════════════════════════════════════════════════════════════════════════════════

def resolve_anchor_date(series: Iterable[RaceSeries]) -> str | None:
    """공통 출발선 = 앵커 자격 시리즈들의 시작일 중 **가장 늦은 날**. 자격자가 없으면 None.

    자격 = 포인트 ≥ :data:`_MIN_ANCHOR_POINTS` ∧ 관측 구간 ≥ :data:`_MIN_ANCHOR_SPAN_DAYS`.
    표본이 그보다 짧은 시리즈는 공통 창을 자기 길이로 끌어내리지 못한다(보드 붕괴 방지).
    """
    firsts: list[str] = []
    for item in series:
        if len(item.levels) < _MIN_ANCHOR_POINTS:
            continue
        span = series_span_days(item.levels)
        if span is None or span < _MIN_ANCHOR_SPAN_DAYS:
            continue
        firsts.append(item.levels[0].date)
    return max(firsts) if firsts else None


def normalize_to_anchor(
    levels: Sequence[LevelPoint], anchor_date: str
) -> tuple[tuple[CurvePoint, ...], bool]:
    """앵커 기준 100 정규화 → (곡선, anchored).

    기준값 = 앵커 당일 또는 직전 거래일의 값(그 시장이 앵커일에 휴장일 수 있다). 앵커 이전 값이
    아예 없으면(= 시리즈가 앵커보다 늦게 시작) **자기 첫 값**을 100 으로 두고 ``anchored=False``
    로 표시한다 — 공통 창 밖이라는 사실을 소비자가 알아야 한다(같은 출발선인 척 금지).
    """
    if not levels:
        return (), False
    base_point = _level_at_or_before(levels, anchor_date)
    anchored = base_point is not None
    if base_point is None:
        base_point = levels[0]
    if base_point.level <= 0.0:
        return (), False
    start = base_point.date
    points = tuple(
        CurvePoint(date=p.date, value=round(100.0 * p.level / base_point.level, 4))
        for p in levels
        if p.date >= start
    )
    return points, anchored


def period_return_pct(
    levels: Sequence[LevelPoint], days: int, *, tolerance_days: int = _PERIOD_START_TOLERANCE_DAYS
) -> float | None:
    """마지막 값 기준 ``days`` 일 수익률(%). 그 구간 관측이 없으면 None(0 강등 금지).

    기준점 = ``end - days`` **이전의 마지막 관측**. 그런 관측이 없어도 시리즈의 첫 관측이 목표일
    ``tolerance_days`` 안이면 그 첫 관측을 쓴다 — Yahoo ``range=1y`` 는 251 거래일(구간 364일)이라
    엄격하게 보면 "1년 수익률"이 영원히 산출되지 않는다(실측). 오차 구간은 ``coverage_days`` 로
    함께 공개하므로 숫자가 무엇을 재는지 소비자가 검산할 수 있다. 표본이 그보다 짧으면(예: 3개월치
    시리즈의 1년 수익률) 여전히 None 이다 — 짧은 구간을 긴 구간인 척하지 않는다.
    """
    if len(levels) < 2:
        return None
    end = levels[-1]
    end_date = _parse_date(end.date)
    if end_date is None:
        return None
    target_date = end_date - timedelta(days=days)
    start = _level_at_or_before(levels, target_date.isoformat())
    if start is None:
        first_date = _parse_date(levels[0].date)
        if first_date is None or (first_date - target_date).days > tolerance_days:
            return None
        start = levels[0]
    if start.date == end.date:
        return None
    return _pct_change(end.level, start.level)


def annualized_pct(levels: Sequence[LevelPoint]) -> float | None:
    """관측 전 구간의 연환산 수익률(%). 구간이 :data:`_MIN_ANNUALIZE_DAYS` 미만이면 None."""
    span = series_span_days(levels)
    if span is None or span < _MIN_ANNUALIZE_DAYS:
        return None
    start = levels[0].level
    end = levels[-1].level
    if start <= 0.0 or end <= 0.0:
        return None
    try:
        out = ((end / start) ** (_DAYS_PER_YEAR / span) - 1.0) * 100.0
    except (OverflowError, ValueError, ZeroDivisionError):
        return None
    return out if math.isfinite(out) else None


def build_curve(series: RaceSeries, *, anchor_date: str | None) -> RaceCurve:
    """시리즈 1축 → 최종 행(정규화 곡선 + 기간 수익률 + 사유). 값이 없어도 **행은 남긴다**."""
    levels = series.levels
    if not levels:
        return RaceCurve(
            key=series.key, name=series.name, kind=series.kind, basis=series.basis,
            source=series.source, points=(), n_points=0, n_observations=0,
            first_date=None, last_date=None,
            anchored=False, ret_1m=None, ret_3m=None, ret_1y=None, ann_pct=None,
            coverage_days=None, n_closed_trades=series.n_closed_trades,
            net_available=series.net_available, equity_base_krw=series.equity_base_krw,
            fetched_at_utc=series.fetched_at_utc,
            blank_reason=series.blank_reason or "시계열 없음(사유 미상).",
        )
    if anchor_date is None:
        points, anchored = normalize_to_anchor(levels, levels[0].date)
    else:
        points, anchored = normalize_to_anchor(levels, anchor_date)
    shipped = downsample_weekly(points)
    return RaceCurve(
        key=series.key, name=series.name, kind=series.kind, basis=series.basis,
        source=series.source, points=shipped, n_points=len(shipped),
        n_observations=len(points),
        first_date=levels[0].date, last_date=levels[-1].date, anchored=anchored,
        ret_1m=_round(period_return_pct(levels, 30), 2),
        ret_3m=_round(period_return_pct(levels, 91), 2),
        ret_1y=_round(period_return_pct(levels, 365), 2),
        ann_pct=_round(annualized_pct(levels), 2),
        coverage_days=series_span_days(levels),
        n_closed_trades=series.n_closed_trades, net_available=series.net_available,
        equity_base_krw=series.equity_base_krw, fetched_at_utc=series.fetched_at_utc,
        blank_reason=series.blank_reason,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. Provider
# ══════════════════════════════════════════════════════════════════════════════════════

class BenchmarkRaceProvider:
    """레이스 보드 1회 관측 조립기. 축별 실패 격리 + 마지막 포착값 유지.

    ``yahoo_daily_fetch`` 는 **필수 주입**이다 — Yahoo v8 chart 호출은
    ``surface_export._fetch_yahoo_daily_charts_once`` 가 SSOT 라 여기서 재구현하면 헤더·타임아웃·
    URL 이 갈린다. 계약: ``fetch((심볼, ...)) -> {심볼: 원문 payload}``(부분 실패는 키 누락으로).
    미장 축이 하나라도 있으면 요청 심볼에 ``KRW=X`` 를 더한다 — 환산 환율도 **같은 주입 경로**로
    받는다(§통화 정합. 별도 fetch 를 만들면 두 번째 Yahoo 클라이언트가 생긴다).
    """

    def __init__(
        self,
        *,
        yahoo_daily_fetch: Callable[[tuple[str, ...]], Mapping[str, Any]],
        state_dir: str | Path | None = None,
        ledger_dir: str | Path | None = None,
        learning_dir: str | Path | None = None,
        equity_base_krw: float | None = None,
        mode_label: str | None = None,
        benchmarks: Sequence[BenchmarkSpec] = BENCHMARKS,
        kr_indexes: Sequence[KrIndexSpec] = KR_INDEXES,
        window_days: int = DEFAULT_WINDOW_DAYS,
        bot_name: str = BOT_DISPLAY_NAME,
    ) -> None:
        self._yahoo_daily_fetch = yahoo_daily_fetch
        self._state_dir = state_dir
        self._ledger_dir = ledger_dir
        # 일별 시가평가 원장(KP-2)의 learning 계층 루트. 미주입이면 paths 의 기본 루트를 본다 —
        # writer(러너 훅)가 env ``DATA_LEARNING_DIR`` 로 다른 루트를 쓰면 원장을 못 찾고 실현 누적
        # 곡선에 머문다(거짓 곡선은 아니지만 승격이 안 된다). 그 사실은 봇 축 사유에 경로로 드러난다.
        self._learning_dir = learning_dir
        self._equity_base_krw = equity_base_krw
        self._mode_label = mode_label or "counterfactual"
        self._benchmarks = tuple(benchmarks)
        self._kr_indexes = tuple(kr_indexes)
        self._window_days = window_days
        self._bot_name = bot_name
        # 마지막 포착값(심볼 단위). 이번 조회가 실패했다고 보드를 비우지 않는다 — 값에 붙은
        # ``fetched_at_utc`` 가 그때의 관측 시각 그대로라 나이는 드러난다(현재 시각으로 덮지 않는다).
        self._last_yahoo: dict[str, tuple[tuple[LevelPoint, ...], str, str]] = {}
        # 환율도 같은 규약(마지막 포착값 유지). 값 자체가 날짜를 달고 있어서 나이는 환산 사유로 드러난다
        # (``n_stale_tail`` — 환율이 며칠 늦으면 그 일수를 시리즈 사유에 싣는다).
        self._last_fx_levels: tuple[LevelPoint, ...] = ()

    # -- Yahoo 축 -----------------------------------------------------------------------
    def _fx_levels(self, payloads: Mapping[str, Any]) -> tuple[LevelPoint, ...]:
        """USD/KRW 일봉(마지막 포착값 유지). 신원 검증은 벤치마크 축과 **같은** 파서가 한다."""
        levels, _basis = parse_yahoo_daily_levels(
            payloads.get(USDKRW_YAHOO_SYMBOL), expect_symbol=USDKRW_YAHOO_SYMBOL
        )
        if levels:
            self._last_fx_levels = levels
        return self._last_fx_levels

    def _yahoo_series(self, window_start: str) -> list[RaceSeries]:
        needs_fx = any(spec.kind in _US_KINDS for spec in self._benchmarks)
        symbols = tuple(spec.yahoo for spec in self._benchmarks)
        if needs_fx:
            symbols += (USDKRW_YAHOO_SYMBOL,)
        try:
            payloads = self._yahoo_daily_fetch(symbols)
        except Exception as exc:      # 축 전체 실패 — 나머지 축(KR 지수·봇)은 그대로 산다
            log.debug("benchmark_yahoo_axis_failed", extra={"error": repr(exc)[:120]})
            payloads = {}
        if not isinstance(payloads, Mapping):
            payloads = {}
        fetched_at = utc_now_iso()
        fx_levels = self._fx_levels(payloads) if needs_fx else ()
        out: list[RaceSeries] = []
        for spec in self._benchmarks:
            levels, basis = parse_yahoo_daily_levels(
                payloads.get(spec.yahoo), expect_symbol=spec.yahoo
            )
            if levels:
                self._last_yahoo[spec.yahoo] = (levels, basis or BASIS_CLOSE, fetched_at)
            cached = self._last_yahoo.get(spec.yahoo)
            if cached is None:
                out.append(RaceSeries(
                    key=spec.key, name=spec.name, kind=spec.kind, basis=None,
                    source=f"yahoo:{spec.yahoo}", levels=(), fetched_at_utc=None,
                    blank_reason=(
                        f"{spec.yahoo} 일봉 미확보(무응답 또는 신원 불일치) — 값을 지어내지 않는다."
                    ),
                ))
                continue
            cached_levels, cached_basis, cached_at = cached
            trimmed = _trim_to_window(cached_levels, window_start)
            out.append(self._priced_series(
                spec, trimmed, cached_basis, cached_at, fx_levels, window_start,
            ))
        return out

    def _priced_series(
        self,
        spec: BenchmarkSpec,
        levels: tuple[LevelPoint, ...],
        close_basis: str,
        fetched_at: str,
        fx_levels: Sequence[LevelPoint],
        window_start: str,
    ) -> RaceSeries:
        """창 절단된 Yahoo 레벨 → 시리즈 1축. 미장 축은 여기서 **원화로 환산**된다(§통화 정합).

        환산에 실패해도 축을 지우지 않는다 — USD 원값을 :data:`BASIS_US_USD_UNCONVERTED` 로 라벨하고
        사유를 싣는다(라벨 없는 USD 곡선이 원화 곡선 옆에 서는 것이 이 작업이 없앤 결함이다).
        """
        if not levels:
            return RaceSeries(
                key=spec.key, name=spec.name, kind=spec.kind, basis=close_basis,
                source=f"yahoo:{spec.yahoo}", levels=(), fetched_at_utc=fetched_at,
                blank_reason=f"{spec.yahoo} 일봉이 보드 창({window_start} 이후)에 없다.",
            )
        notes: list[str] = []
        if close_basis == BASIS_CLOSE:
            # 구 basis 라벨이 담던 사실(수정종가 부재)을 환산 라벨이 덮지 않게 사유로 옮긴다.
            notes.append("수정종가 부재 → 원 종가 기준(배당·분할 미반영)")
        if spec.kind not in _US_KINDS:
            # 미장이 아닌 축(주입 확장)은 환산 대상이 아니다 — 통화가 USD 라는 근거가 없다.
            priced, basis = levels, close_basis
        else:
            priced, fx_diag = convert_levels_to_krw(levels, fx_levels)
            if fx_diag["converted"]:
                basis = BASIS_US_KRW_CONVERTED
            else:
                priced, basis = levels, BASIS_US_USD_UNCONVERTED
            if fx_diag["note"]:
                notes.append(str(fx_diag["note"]))
        return RaceSeries(
            key=spec.key, name=spec.name, kind=spec.kind, basis=basis,
            source=(
                f"yahoo:{spec.yahoo}×yahoo:{USDKRW_YAHOO_SYMBOL}"
                if basis == BASIS_US_KRW_CONVERTED else f"yahoo:{spec.yahoo}"
            ),
            levels=priced, fetched_at_utc=fetched_at,
            blank_reason=" · ".join(notes) if notes else None,
        )

    # -- 로컬 축 ------------------------------------------------------------------------
    def _kr_series(self, window_start: str) -> list[RaceSeries]:
        out: list[RaceSeries] = []
        for spec in self._kr_indexes:
            try:
                levels = _trim_to_window(kr_index_levels(self._state_dir, spec.market), window_start)
            except Exception as exc:  # 캐시 축 실패가 보드를 죽이지 않는다
                log.debug(
                    "benchmark_kr_axis_failed",
                    extra={"market": spec.market, "error": repr(exc)[:120]},
                )
                levels = ()
            out.append(RaceSeries(
                key=spec.key, name=spec.name, kind=KIND_KR_INDEX, basis=BASIS_INDEX_CLOSE,
                source=f"local_index_cache:{spec.market}", levels=levels,
                fetched_at_utc=None,
                blank_reason=(
                    None if levels else
                    f"{spec.name} 지수 캐시가 비었다(warmup 전 또는 창 밖) — 이 축은 네트워크 조회 0 규약."
                ),
            ))
        return out

    def _mark_to_market_axis(self, window_start: str) -> tuple[tuple[LevelPoint, ...], dict[str, Any]]:
        """일별 시가평가 원장 축(창 절단 후). 실패해도 봇 축 전체를 죽이지 않는다(빈 축 + 사유)."""
        try:
            levels, diag = bot_mark_to_market_levels(self._learning_dir, mode=self._mode_label)
        except Exception as exc:
            log.debug("benchmark_mtm_axis_failed", extra={"error": repr(exc)[:120]})
            return (), {
                "n_days": 0, "unmarked_days": 0, "path": None,
                "blank_reason": f"일별 시가평가 원장 조립 실패({type(exc).__name__}).",
            }
        trimmed = _trim_to_window(levels, window_start)
        diag["n_days"] = len(trimmed)
        return trimmed, diag

    def _bot_series(self, window_start: str) -> RaceSeries:
        base = _finite(self._equity_base_krw)
        if base is None or base <= 0.0:
            return RaceSeries(
                key=BOT_SERIES_KEY, name=self._bot_name, kind=KIND_BOT, basis=None,
                source=f"trade_events:{self._mode_label}", levels=(),
                blank_reason=(
                    "봇 명목자본(shadow 사이징 SSOT)을 확인할 수 없어 자본곡선 지수화 보류 — "
                    "분모를 지어내지 않는다."
                ),
            )
        # ① 정격 곡선: 일별 시가평가 원장이 창 안에 충분히 쌓였으면 그것으로 **대체**한다(혼합 금지 —
        #    두 basis 를 한 곡선에 이어붙이면 미실현이 갑자기 생기는 계단이 생긴다).
        mtm_levels, mtm_diag = self._mark_to_market_axis(window_start)
        if len(mtm_levels) >= MIN_MARK_TO_MARKET_DAYS:
            return RaceSeries(
                key=BOT_SERIES_KEY, name=self._bot_name, kind=KIND_BOT,
                basis=BASIS_BOT_MARK_TO_MARKET,
                source=f"equity_curve:{self._mode_label}", levels=mtm_levels,
                equity_base_krw=base,
                blank_reason=self._mtm_notes(mtm_diag, len(mtm_levels)),
            )
        # ② 승격 전: 청산 실현 누적(미실현 미반영) + 승격까지 남은 일수를 사유로 밝힌다.
        source = f"trade_events:{self._mode_label}"
        pending = self._promotion_pending_note(mtm_diag, len(mtm_levels))
        if self._ledger_dir is None:
            return RaceSeries(
                key=BOT_SERIES_KEY, name=self._bot_name, kind=KIND_BOT, basis=None,
                source=source, levels=(), equity_base_krw=base,
                blank_reason=f"청산 원장 경로 미주입 — 봇 곡선 산출 불가. · {pending}",
            )
        try:
            levels, diag = bot_realized_levels(self._ledger_dir, equity_base_krw=base)
        except Exception as exc:      # 봇 축 실패가 벤치마크 축을 죽이지 않는다
            log.debug("benchmark_bot_axis_failed", extra={"error": repr(exc)[:120]})
            return RaceSeries(
                key=BOT_SERIES_KEY, name=self._bot_name, kind=KIND_BOT, basis=None,
                source=source, levels=(), equity_base_krw=base,
                blank_reason=f"봇 곡선 조립 실패({type(exc).__name__}).",
            )
        trimmed = _trim_to_window(levels, window_start)
        reason = diag.get("blank_reason")
        if levels and not trimmed:
            reason = f"봇 청산 기록이 보드 창({window_start} 이후)에 없다(마지막 청산 {levels[-1].date})."
        return RaceSeries(
            key=BOT_SERIES_KEY, name=self._bot_name, kind=KIND_BOT,
            basis=diag.get("basis"), source=source, levels=trimmed,
            n_closed_trades=diag.get("n_closed_trades"),
            net_available=diag.get("net_available"),
            equity_base_krw=diag.get("equity_base_krw"),
            blank_reason=" · ".join(x for x in (reason, pending) if x),
        )

    @staticmethod
    def _mtm_notes(diag: dict[str, Any], n_days: int) -> str | None:
        """승격 후 사유: 표본 길이 + 마크 결손일(있으면). 없으면 None(정상)."""
        notes = [f"일별 시가평가 {n_days}일(첫 기록일부터 — 과거는 마크 이력 부재로 백필하지 않음)"]
        unmarked = diag.get("unmarked_days") or 0
        if unmarked:
            notes.append(f"보유 마크 결손일 {unmarked}일은 그 보유를 취득가로 평가")
        if diag.get("blank_reason"):
            notes.append(str(diag["blank_reason"]))
        return " · ".join(notes)

    @staticmethod
    def _promotion_pending_note(diag: dict[str, Any], n_days: int) -> str:
        """승격 전 사유: 며칠 더 쌓이면 정격 곡선으로 바뀌는지 + 원장이 아예 없으면 그 경로."""
        if diag.get("blank_reason"):
            return str(diag["blank_reason"])
        remaining = MIN_MARK_TO_MARKET_DAYS - n_days
        where = f" [{diag.get('path')}]" if n_days == 0 and diag.get("path") else ""
        return (
            f"곡선 basis = 청산 실현 누적(보유 중 미실현 미반영) — 일별 시가평가 원장 {n_days}일"
            f"{where}, {remaining}일 더 쌓이면 시가평가 곡선으로 전환"
        )

    # -- 조립 --------------------------------------------------------------------------
    def snapshot(self, *, now: datetime | None = None) -> BenchmarkRaceSnapshot:
        moment = now if now is not None else utc_now()
        window_start = (moment.astimezone(UTC).date() - timedelta(days=self._window_days)).isoformat()
        series = [
            self._bot_series(window_start),
            *self._yahoo_series(window_start),
            *self._kr_series(window_start),
        ]
        anchor = resolve_anchor_date(series)
        curves = tuple(build_curve(item, anchor_date=anchor) for item in series)
        window_days: int | None = None
        if anchor is not None:
            last_dates = [c.last_date for c in curves if c.last_date is not None and c.anchored]
            anchor_date_obj = _parse_date(anchor)
            if last_dates and anchor_date_obj is not None:
                end = _parse_date(max(last_dates))
                window_days = (end - anchor_date_obj).days if end is not None else None
        priced = [c for c in curves if c.points]
        return BenchmarkRaceSnapshot(
            curves=curves,
            anchor_date=anchor,
            window_days=window_days,
            as_of=moment.astimezone(UTC).isoformat(),
            blank_reason=(
                None if priced
                else "전 축 결손 — 각 시리즈의 blank_reason 을 확인한다(값을 지어내지 않는다)."
            ),
        )


__all__ = [
    "BASIS_ADJUSTED_CLOSE",
    "BASIS_BOT_MARK_TO_MARKET",
    "BASIS_BOT_REALIZED_GROSS",
    "BASIS_BOT_REALIZED_NET",
    "BASIS_CLOSE",
    "BASIS_INDEX_CLOSE",
    "BASIS_US_KRW_CONVERTED",
    "BASIS_US_USD_UNCONVERTED",
    "BENCHMARKS",
    "BENCHMARK_RACE_SCHEMA",
    "BOT_DISPLAY_NAME",
    "BOT_SERIES_KEY",
    "DEFAULT_WINDOW_DAYS",
    "KIND_BOT",
    "KIND_KR_INDEX",
    "KIND_US_EQUITY",
    "KIND_US_INDEX",
    "KR_INDEXES",
    "MIN_MARK_TO_MARKET_DAYS",
    "USDKRW_YAHOO_SYMBOL",
    "BenchmarkRaceProvider",
    "BenchmarkRaceSnapshot",
    "BenchmarkSpec",
    "CurvePoint",
    "KrIndexSpec",
    "LevelPoint",
    "RaceCurve",
    "RaceSeries",
    "annualized_pct",
    "bot_mark_to_market_levels",
    "bot_realized_levels",
    "build_curve",
    "convert_levels_to_krw",
    "downsample_weekly",
    "kr_index_levels",
    "normalize_to_anchor",
    "parse_yahoo_daily_levels",
    "period_return_pct",
    "resolve_anchor_date",
    "series_span_days",
]
