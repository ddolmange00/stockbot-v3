"""시총 universe 빌더 — KR 종목 universe 의 진입점 (Phase 1-B L1).

설계서 §1 펀넬 L1: Universe → DataQualityGate → ... 의 **Universe 단계 데이터 소스**.
시총·거래대금으로 "후보가 될 자격"만 본다(품질·매력도 판단 금지, §0 책임경계 A).

**데이터 소스(DK-18 S8-a · 2026-09-03 교체)**: 구 소스는 pykrx
``get_market_cap_by_ticker(date, market)``(KRX MDC — 로그인 필수)였다. owner 결정
("krx 완전히 빼고 … kis 로 대체")과 KRX 계정 CD007 잠금으로 라이브 경로에서 제거하고, 같은
행을 **두 KIS 파생 로컬 소스의 조인**으로 만든다:

===============  ==========================================  =========================
필드              소스                                        비고
===============  ==========================================  =========================
market_cap_krw   ``kis_value_master.json`` ``market_cap_100m``  기준가x상장주수 파생(억원x1e8)
close / volume   ``market_ohlcv_history/KR_<date>.json``       Open API 벌크 · KIS 스윕 write-through
turnover_krw     같은 파일의 **공식 ACC_TRDVAL**(v2 envelope)  없으면 close x volume 재계산
shares           **부재 → NaN**                                밸류 스냅샷이 상장주수를 영속하지 않음
===============  ==========================================  =========================

정직성 3가지(날조 금지):

1. ``turnover_krw`` 는 그 날짜 캐시 파일이 **공식 체결대금**(KRX ``ACC_TRDVAL``)을 들고 있으면
   그것을 쓰고(:attr:`UniverseRow.turnover_source` = ``krx_official_acc_trdval``), 없으면 종가x
   거래량 근사로 채우고 ``bar_close_x_volume`` 을 각인한다. 재계산은 **상향 편향**이 있다
   (2026-09-03 실측 중앙 +0.29% — 체결가 평균 대신 종가를 쓰기 때문 · 유동성 임계 근처 5~8종목이
   그 차이로 통과/탈락이 뒤집힌다). 계보는 행마다 남으므로 두 축이 조용히 섞이지 않는다.
2. ``shares`` 는 NaN 이다 — 밸류 스냅샷(``KisValueRow``)에 상장주수가 없다. 시총/종가로
   역산하지 않는다(시총은 마스터 **기준가** 기준, 종가는 해당 세션 종가라 분모가 다르다).
3. ``market_cap_krw`` 의 as-of 는 밸류 마스터 asof 이지 ``date`` 가 아니다 —
   거래정지 종목은 기준가가 갱신되지 않아 시총이 정지 시점에 머문다(마스터 소관 · 실측 근거는
   ``kis_sector_master`` 시총 항등식 절).

이 모듈은 KR universe 임계값·predicate 의 **단일 소스**다 — universe_filter.py(주입된
BarData post-indicator 필터)도 여기 `passes_kr_universe` 를 재사용(중복 로직 금지, 원칙 D).
"""
from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

# KR universe 임계값 — V2 kr_universe_selector 정렬. **단일 소스**(universe_filter 도 import).
KR_MIN_MARKET_CAP_KRW = 100_000_000_000  # 1000억 KRW
KR_MIN_TURNOVER_KRW = 5_000_000_000  # 50억 KRW 일거래대금
# 가격필터 제거(owner 2026-07-14): 가격은 품질 신호가 아니고(거래대금·시총이 진짜 필터), max 50만 상한이
# 삼성바이오로직스 등 고가 우량주를 조용히 배제하던 문제 → min/max 가격 밴드 폐지. 유동성/시총이 쓰레기 필터.

# 측정-전용(M-INTAKE) 소형주 하한 — 거래 universe(위)와 별개·trade-inert. **단일 소스**: scan_runner의
# WATCH_UNIVERSE가 인라인 매직 대신 이 상수를 참조(P3-4). 거래 하한은 절대 안 낮추고 측정 펀넬만 넓힌다.
KR_MEASUREMENT_MIN_MARKET_CAP_KRW = 30_000_000_000  # 300억 KRW
KR_MEASUREMENT_MIN_TURNOVER_KRW = 1_000_000_000  # 10억 KRW

# 밸류 마스터 시총 단위(억원) → KRW.
_MCAP_100M_TO_KRW = 100_000_000.0

# 밸류 마스터 ``market`` 값 → 이 모듈의 submarket 인자. RS/factor 는 KOSPI/KOSDAQ 을 따로 부르고
# 각 응답이 비면 cross-section 을 통째로 버리므로(부분 벤치마크 오염 방지) 분리 축을 보존한다.
_SUBMARKET_ALIASES: dict[str, str] = {"KOSPI": "KOSPI", "KOSDAQ": "KOSDAQ"}

# turnover 계보 라벨(단일 SSOT — per-date 캐시 envelope 도 이 어휘를 쓴다).
TURNOVER_SOURCE_BAR = "bar_close_x_volume"        # 종가x거래량 재계산(상향 편향·근사)
TURNOVER_SOURCE_OFFICIAL = "krx_official_acc_trdval"  # KRX 공식 체결대금 Σ(체결가x수량)
TURNOVER_SOURCE_ABSENT = "unavailable"            # 그 소스가 공식값을 주지 않았다


@dataclass(frozen=True)
class UniverseRow:
    """universe 후보 1종목(지표 계산 전 경량). 결손은 NaN(필터가 honest 제외).

    ``turnover_source`` = ``turnover_krw`` 의 계보(공식 체결대금이 아닌 재계산이면 그 사실을
    행이 직접 들고 다닌다). 미지정("")은 계보 미기록이라는 뜻이지 "공식값"이라는 뜻이 아니다.
    """

    ticker: str
    close: float
    market_cap_krw: float
    turnover_krw: float
    volume: float = math.nan
    shares: float = math.nan
    turnover_source: str = ""


@dataclass(frozen=True)
class UniverseParams:
    """universe 필터 임계값 — KR 기본값(단일 소스 상수)."""

    min_market_cap: float = KR_MIN_MARKET_CAP_KRW
    min_turnover: float = KR_MIN_TURNOVER_KRW

    def __post_init__(self) -> None:
        # P3-4: env-tunable이므로 boot에서 범위검증한다(기본값은 통과). 하한은 finite >=0.
        for _name, _val in (
            ("min_market_cap", self.min_market_cap),
            ("min_turnover", self.min_turnover),
        ):
            if not (math.isfinite(_val) and _val >= 0):
                raise ValueError(f"UniverseParams.{_name} must be a finite number >= 0, got {_val!r}")


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def _to_float(v: Any) -> float:
    try:
        return float(v)
    except (TypeError, ValueError):
        return math.nan


def passes_kr_universe(
    *,
    market_cap_krw: float,
    turnover_krw: float,
    min_market_cap: float = KR_MIN_MARKET_CAP_KRW,
    min_turnover: float = KR_MIN_TURNOVER_KRW,
) -> bool:
    """KR universe 통과 predicate(단일 소스). 비유한 값은 제외(honest, 날조 아님).

    시총·거래대금만 게이트(가격필터 폐지·owner 2026-07-14 — 가격은 품질 신호 아님·고가 우량주 배제 방지).
    universe_filter.py(BarData) 와 krx_universe(UniverseRow) 가 공유 — 중복 로직 금지.
    """
    return (
        _finite(market_cap_krw)
        and market_cap_krw >= min_market_cap
        and _finite(turnover_krw)
        and turnover_krw >= min_turnover
    )


def filter_universe_rows(
    rows: Sequence[UniverseRow], params: UniverseParams | None = None
) -> list[UniverseRow]:
    """시총/거래대금/가격 임계값을 통과하는 행만(비유한·미달은 제외)."""
    p = params or UniverseParams()
    return [
        r
        for r in rows
        if passes_kr_universe(
            market_cap_krw=r.market_cap_krw,
            turnover_krw=r.turnover_krw,
            min_market_cap=p.min_market_cap,
            min_turnover=p.min_turnover,
        )
    ]


def fetch_kis_universe_rows(
    date: str, market: str = "KOSPI", *, state_dir: str | Path | None = None
) -> list[UniverseRow]:
    """KIS 파생 로컬 소스 조인 → UniverseRow 리스트(미필터). **네트워크 0**.

    ``date`` = YYYYMMDD 완료 거래일 · ``market`` ∈ {KOSPI, KOSDAQ}.

    조인 규칙(모듈 docstring 표):

    * 멤버십·시총 = 밸류 마스터의 해당 ``market`` 행. 마스터 부재/손상 → ``[]``(빈 유니버스로
      위장하지 않고 사유를 로그로 남긴다 — 호출부 RS/factor 는 빈 응답을 "부분 벤치마크 오염"
      으로 보고 cross-section 전체를 omit 한다).
    * 종가·거래량 = ``date`` 의 per-date 일봉 스냅샷. **그 날짜 파일이 없으면 ``[]``** — 다른
      날짜 봉으로 대체하지 않는다(날짜가 어긋난 turnover 로 랭킹하면 조용한 오염).
    * 봉은 있는데 마스터에 없는 티커, 마스터에 있는데 봉이 없는 티커는 각각 제외(교집합만) —
      한쪽만 있는 행은 시총 또는 거래대금이 NaN 이라 어차피 predicate 를 통과하지 못한다.
    """
    from trade.observe.providers.kis_sector_master import load_value_master_cache
    from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache
    from trade.shared.paths import kis_value_master_cache_path, market_ohlcv_cache_dir

    submarket = _SUBMARKET_ALIASES.get(market.upper())
    if submarket is None:
        log.warning(
            "universe: unsupported submarket %r (supported=%s) — empty universe",
            market, sorted(_SUBMARKET_ALIASES),
        )
        return []

    snapshot = load_value_master_cache(kis_value_master_cache_path(state_dir))
    if snapshot is None:
        log.warning(
            "universe: KIS value master unavailable (%s) — empty universe (no fabricated pool)",
            kis_value_master_cache_path(state_dir),
        )
        return []

    cache = MarketOhlcvCache(market_ohlcv_cache_dir(state_dir), ("KR",), prefix="KR")
    # 판독은 캐시 클래스가 소유한다(파일 포맷 재구현 금지). 네트워크 0 — 결측 날짜를 fetch 하지
    # 않는 read-only 진입점이다.
    if date not in cache.load_cached_trading_days(end_date=date, since=date):
        log.warning(
            "universe: no cached KR bars for %s — empty universe "
            "(membership_as_of=%s · 다른 날짜 봉으로 대체하지 않음)",
            date, snapshot.asof,
        )
        return []

    envelope = cache.envelope(date)
    out: list[UniverseRow] = []
    matched_bars = 0
    official_turnover_rows = 0
    for code, row in snapshot.rows.items():
        if row.market != submarket:
            continue
        bars = cache.history_fetch(date, date, code)
        if not bars:
            continue
        matched_bars += 1
        close, volume = bars[0].close, bars[0].volume
        mcap = (
            row.market_cap_100m * _MCAP_100M_TO_KRW
            if isinstance(row.market_cap_100m, int)
            else math.nan
        )
        # 공식 체결대금이 그 날짜 파일에 있으면 그것이 1차다(재계산은 상향 편향 — 모듈 docstring
        # 정직성 ①). 시총은 계속 밸류 마스터 축을 쓴다: 공식 MKTCAP 은 파일에 보존만 하고
        # universe 게이트의 분모를 갈아끼우지 않는다(축 교체는 측정 후 별도 슬라이스).
        official_turnover, _official_cap = cache.official_values(date, code)
        if _finite(official_turnover):
            turnover = official_turnover
            turnover_source = TURNOVER_SOURCE_OFFICIAL
            official_turnover_rows += 1
        else:
            turnover = close * volume if _finite(close) and _finite(volume) else math.nan
            turnover_source = TURNOVER_SOURCE_BAR
        out.append(
            UniverseRow(
                ticker=code,
                close=_to_float(close),
                market_cap_krw=_to_float(mcap),
                turnover_krw=_to_float(turnover),
                volume=_to_float(volume),
                shares=math.nan,  # 밸류 스냅샷 미영속 — 역산 금지(분모 기준일이 다르다)
                turnover_source=turnover_source,
            )
        )
    log.info(
        "universe_rows_built",
        extra={
            "date": date,
            "submarket": submarket,
            "rows": len(out),
            "membership_as_of": snapshot.asof,
            "membership_rows": len(snapshot.rows),
            "matched_bar_tickers": matched_bars,
            "official_turnover_rows": official_turnover_rows,
            "bar_turnover_rows": len(out) - official_turnover_rows,
            "bars_source": envelope.source if envelope is not None else None,
            "bars_price_basis": envelope.price_basis if envelope is not None else None,
        },
    )
    return out


def fetch_universe(
    date: str,
    market: str = "KOSPI",
    fetch_fn: Callable[[str, str], list[UniverseRow]] | None = None,
    *,
    state_dir: str | Path | None = None,
) -> list[UniverseRow]:
    """universe fetch → UniverseRow 리스트(미필터). 기본 = :func:`fetch_kis_universe_rows`.

    ``fetch_fn`` 주입 = 무네트워크 테스트 seam. **계약이 바뀌었다**(DK-18 S8-a): 구 버전은
    pykrx DataFrame 을 받아 파싱했고 이제는 ``(date, market) -> list[UniverseRow]`` 다 —
    KRX MDC 소스와 그 프레임 파서(``parse_market_cap_frame``)는 함께 제거했다.
    """
    fetch = fetch_fn if fetch_fn is not None else (
        lambda d, m: fetch_kis_universe_rows(d, m, state_dir=state_dir)
    )
    return list(fetch(date, market))


def build_universe_fetch(
    state_dir: str | Path | None = None,
) -> Callable[[str, str], list[UniverseRow]]:
    """state_dir 를 고정한 **메모이즈** universe fetch 콜러블(RS/factor 주입용).

    두 가지를 동시에 해결한다:

    1. RS/factor provider 는 ``(date, submarket)`` 두 인자만 넘기므로 상태 루트를 여기서 닫는다
       (env ``DATA_STATE_DIR`` 오버라이드가 조립 경계에서 해석돼야 테스트·다중 루트가 안전).
    2. **(date, submarket) 당 1회만 조달**한다 — 구 구조는 RS 와 factor 가 각자 유니버스를
       조달해 같은 스캔에서 같은 데이터를 두 번(서브마켓 2개 x provider 2개 = 4회) 읽었다.
       조립 경계가 이 콜러블 **한 인스턴스**를 두 provider 에 주입하면 총 2회(서브마켓당 1회)다.

    캐시는 인스턴스 수명(=스캔 1회) 한정이라 날짜를 넘어 stale 이 되지 않는다. 빈 결과도
    캐시한다 — 같은 스캔 안에서 소스가 갑자기 생기지 않고, 재시도가 실패 로그만 두 배로 늘린다.
    """
    cache: dict[tuple[str, str], list[UniverseRow]] = {}

    def _fetch(date: str, market: str) -> list[UniverseRow]:
        key = (date, market)
        if key not in cache:
            cache[key] = fetch_kis_universe_rows(date, market, state_dir=state_dir)
        return cache[key]

    return _fetch


__all__ = [
    "KR_MIN_MARKET_CAP_KRW",
    "KR_MIN_TURNOVER_KRW",
    "TURNOVER_SOURCE_ABSENT",
    "TURNOVER_SOURCE_BAR",
    "TURNOVER_SOURCE_OFFICIAL",
    "UniverseParams",
    "UniverseRow",
    "build_universe_fetch",
    "fetch_kis_universe_rows",
    "fetch_universe",
    "filter_universe_rows",
    "passes_kr_universe",
]
