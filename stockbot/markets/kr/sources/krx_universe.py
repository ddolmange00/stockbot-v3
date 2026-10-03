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
close / volume   lake ``bars/market=KR/tf=D1``(그 날짜 봉)      KRX 보드 적재(2026-10-04 까지 JSON 원장)
turnover_krw     같은 봉의 **공식 ACC_TRDVAL**(``turnover``)   없으면 close x volume 재계산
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

from stockbot.shared.utils.logging import get_logger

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
    from stockbot.markets.kr.sources.kis_sector_master import load_value_master_cache
    from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars
    from stockbot.shared.paths import (
        analysis_artifact_lake_dir,
        kis_value_master_cache_path,
        lake_canonical_dir,
    )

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

    cache = KrLakeDailyBars(
        lake_canonical_dir(state_dir), analysis_root=analysis_artifact_lake_dir(state_dir)
    )
    # 판독은 lake 판독기가 소유한다. 네트워크 0 — 결측 날짜를 fetch 하지 않는 read-only 진입점이다.
    if date not in cache.load_cached_trading_days(end_date=date, since=date):
        log.warning(
            "universe: no cached KR bars for %s — empty universe "
            "(membership_as_of=%s · 다른 날짜 봉으로 대체하지 않음)",
            date, snapshot.asof,
        )
        return []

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
            "bars_source": "lake:bars/market=KR/tf=D1",
            "bars_price_basis": "corporate_action_view",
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



# ── L1 유동성 하한 재교정(2026-09-06) ─────────────────────────────────────────────────────
# 문제: :data:`KR_MIN_TURNOVER_KRW`(50억)는 **절대값**이라 시장 유동성이 반토막 나면 같은 상대
# 유동성의 종목이 유니버스에서 조용히 빠진다. 실측(``scripts/measure_kr_liquidity_floor.py`` ·
# per-date 공식 ACC_TRDVAL 원장 163세션, 2026-01~09):
#
#     월       시총적격 종목수   50억 통과   50억이 놓인 분위
#     2026-01      1,490          549          0.651
#     2026-07      1,290          344          0.733
#     2026-08      1,320          359          0.728
#
# 임계는 그대로인데 **잣대가 저 혼자 엄해졌다**(하위 65% 컷 → 하위 73% 컷 = 같은 상대 유동성의
# 종목 ~190개가 유니버스 밖으로). 재교정 = 분위를 1월 값으로 고정하고 임계값을 매달 다시 산출한다.
#
# 규약 3가지(조용한 완화 금지 · 원칙 D):
#   1. 표본은 **공식 체결대금(ACC_TRDVAL)만** 쓴다 — close x volume 재계산(상향 편향 중앙 +0.29%)을
#      섞으면 하한이 그 편향을 물려받는다. 공식값이 없는 세션은 표본에서 빼고 그 수를 남긴다.
#   2. 산출값은 [:data:`KR_MEASUREMENT_MIN_TURNOVER_KRW`(10억), :data:`KR_MIN_TURNOVER_KRW`(50억)]
#      로 **클램프**한다. 하한 10억 = 이미 문서화된 체결가능 경계(equity 1억 x max_position 20% =
#      2천만 주문이 ADV 2% — scan_orchestration.WATCH_UNIVERSE 주석). 상한 50억 = 오늘의 고정 임계
#      이므로 재교정은 **넓히기만** 한다(2~5월처럼 시장이 뜨거워 원값이 71억까지 올라도 기존 대비
#      기회를 줄이지 않는다 — 개별 주문의 체결 안전은 참여율 상한[RiskSizer]이 따로 맡는다).
#   3. 표본일이 부족하거나 캐시가 없으면 **고정 50억으로 정직 폴백**하고 사유를 원장에 각인한다.
KR_LIQUIDITY_FLOOR_MODE_QUANTILE = "quantile"
KR_LIQUIDITY_FLOOR_MODE_FIXED = "fixed"
# 2026-01(21세션) 중앙값으로 역산한 "50억이 놓이던 분위" — 시총적격 코호트 기준. 직관값이 아니라
# 실측 anchor 다(위 표 · 측정 스크립트로 재현 가능).
KR_LIQUIDITY_FLOOR_QUANTILE = 0.6513
KR_LIQUIDITY_LOOKBACK_DAYS = 20          # 최근 완료 거래일 표본 창(≈1개월)
KR_LIQUIDITY_MIN_SAMPLE_DAYS = 10        # 이보다 적으면 분위 산출 거부 → 고정 폴백
# 한 세션 횡단면이 이보다 작으면 부분 결손 파일로 보고 표본에서 제외한다(형제 규약 =
# krx_bar_provider._MIN_LATEST_SESSION_TICKERS = 500, 같은 "degenerate universe 금지" 근거).
KR_LIQUIDITY_MIN_CROSS_SECTION = 500

# 원장 스키마·계보 어휘(파일 = stockbot.shared.paths.kr_liquidity_floor_path).
LIQUIDITY_FLOOR_SCHEMA = "kr_liquidity_floor.v1"
FLOOR_BASIS_QUANTILE = "quantile_recalibrated"      # 분위 산출값을 그대로 적용
FLOOR_BASIS_CLAMPED_LOW = "quantile_clamped_low"    # 산출값 < 10억 → 체결가능 하한으로 올림
FLOOR_BASIS_CLAMPED_HIGH = "quantile_clamped_high"  # 산출값 > 50억 → 고정 임계로 내림(넓히기만)
FLOOR_BASIS_FIXED_MODE = "fixed_mode"               # env 가 fixed 를 요구
FLOOR_BASIS_FIXED_FALLBACK = "fixed_fallback"       # 표본 부족·캐시 부재 → 고정 폴백
FLOOR_BASIS_LEDGER_ABSENT = "ledger_absent"         # 소비자가 원장을 못 찾음(첫 스캔 전) → 고정


@dataclass(frozen=True)
class LiquidityFloor:
    """적용 유동성 하한 1건 + 그 계보. 값만 들고 다니면 "왜 이 숫자인가"가 사라진다."""

    value_krw: float          # 실제 적용값(소비자가 읽는 유일한 숫자)
    mode: str                 # 요청 모드(quantile|fixed)
    basis: str                # 적용 근거(FLOOR_BASIS_*)
    reason: str               # 사람이 읽는 사유 한 줄
    quantile: float
    lookback_days: int
    sample_days: int          # 실제로 쓴 표본 세션 수
    sample_first: str | None  # YYYYMMDD
    sample_last: str | None
    cohort_symbols_median: float   # 표본 세션의 시총적격 종목 수 중앙값
    min_market_cap_krw: float
    raw_quantile_krw: float   # 클램프 **전** 산출값(NaN = 미산출)
    clamp_low_krw: float
    clamp_high_krw: float
    fixed_floor_krw: float
    skipped_days: int         # 공식 거래대금 부재·부분 결손으로 제외한 세션 수
    computed_at: str          # ISO8601 UTC

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": LIQUIDITY_FLOOR_SCHEMA,
            "value_krw": self.value_krw,
            "mode": self.mode,
            "basis": self.basis,
            "reason": self.reason,
            "quantile": self.quantile,
            "lookback_days": self.lookback_days,
            "sample_days": self.sample_days,
            "sample_first": self.sample_first,
            "sample_last": self.sample_last,
            "cohort_symbols_median": (
                None
                if not math.isfinite(self.cohort_symbols_median)
                else self.cohort_symbols_median
            ),
            "min_market_cap_krw": self.min_market_cap_krw,
            "raw_quantile_krw": (
                None if not math.isfinite(self.raw_quantile_krw) else self.raw_quantile_krw
            ),
            "clamp_low_krw": self.clamp_low_krw,
            "clamp_high_krw": self.clamp_high_krw,
            "fixed_floor_krw": self.fixed_floor_krw,
            "skipped_days": self.skipped_days,
            "computed_at": self.computed_at,
        }

    @classmethod
    def from_dict(cls, raw: Any) -> LiquidityFloor | None:
        """원장 판독. 스키마 불일치·필수값 결손·비유한 값이면 ``None``(추정 복구 금지)."""
        if not isinstance(raw, dict) or raw.get("schema") != LIQUIDITY_FLOOR_SCHEMA:
            return None
        value = _to_float(raw.get("value_krw"))
        if not (math.isfinite(value) and value >= 0.0):
            return None
        first, last = raw.get("sample_first"), raw.get("sample_last")
        try:
            lookback = int(raw.get("lookback_days") or 0)
            sample_days = int(raw.get("sample_days") or 0)
            skipped = int(raw.get("skipped_days") or 0)
        except (TypeError, ValueError):
            return None
        return cls(
            value_krw=value,
            mode=str(raw.get("mode") or KR_LIQUIDITY_FLOOR_MODE_FIXED),
            basis=str(raw.get("basis") or FLOOR_BASIS_FIXED_FALLBACK),
            reason=str(raw.get("reason") or ""),
            quantile=_to_float(raw.get("quantile")),
            lookback_days=lookback,
            sample_days=sample_days,
            sample_first=first if isinstance(first, str) else None,
            sample_last=last if isinstance(last, str) else None,
            cohort_symbols_median=_to_float(raw.get("cohort_symbols_median")),
            min_market_cap_krw=_to_float(raw.get("min_market_cap_krw")),
            raw_quantile_krw=_to_float(raw.get("raw_quantile_krw")),
            clamp_low_krw=_to_float(raw.get("clamp_low_krw")),
            clamp_high_krw=_to_float(raw.get("clamp_high_krw")),
            fixed_floor_krw=_to_float(raw.get("fixed_floor_krw")),
            skipped_days=skipped,
            computed_at=str(raw.get("computed_at") or ""),
        )


def _median(values: Sequence[float]) -> float:
    """유한값만의 중앙값(빈 표본 → NaN — 0 으로 강등 금지)."""
    vals = sorted(float(v) for v in values if _finite(v))
    if not vals:
        return math.nan
    mid = len(vals) // 2
    if len(vals) % 2 == 1:
        return vals[mid]
    return (vals[mid - 1] + vals[mid]) / 2.0


def quantile_of_sorted(values: Sequence[float], q: float) -> float:
    """오름차순 표본의 ``q`` 분위값(선형보간 = statistics.quantiles('inclusive') 정의).

    빈 표본 → NaN. ``q`` 는 [0, 1] 로 클립한다(범위 검증은 :class:`LiquidityFloorConfig` 소관).
    """
    n = len(values)
    if n == 0:
        return math.nan
    if n == 1:
        return float(values[0])
    q = min(1.0, max(0.0, q))
    pos = q * (n - 1)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return float(values[int(pos)])
    return float(values[lo]) + (float(values[hi]) - float(values[lo])) * (pos - lo)


def eligible_turnovers(
    cross_section: dict[str, tuple[float, float]], *, min_market_cap: float
) -> list[float]:
    """한 세션 횡단면 → **시총적격** 종목의 공식 거래대금 오름차순 리스트.

    코호트를 시총적격으로 좁히는 이유: 하한은 시총 게이트를 이미 통과한 종목에게만 작용하므로
    (:func:`passes_kr_universe` 는 두 조건의 논리곱), 분포도 그 조건부 모집단이어야 "상위 몇 %"가
    의미를 갖는다. 시총 축은 그 날짜 파일의 **공식 MKTCAP** 이다 — 라이브 게이트의 밸류 마스터
    시총과 다른 소스지만 그 관례는 이미 섹터 RS cap-weight 의 1차 축으로 쓰이고 있고
    (``live_providers._sector_rs_cap_lookup``), 밸류 마스터는 과거 날짜의 시총을 갖고 있지 않아
    재교정에는 쓸 수 없다. 결손(NaN)은 제외한다(날조 금지).
    """
    out = [
        turnover
        for turnover, cap in cross_section.values()
        if _finite(turnover) and turnover > 0.0 and _finite(cap) and cap >= min_market_cap
    ]
    out.sort()
    return out


def collect_liquidity_samples(
    cache: Any,
    *,
    lookback_days: int = KR_LIQUIDITY_LOOKBACK_DAYS,
    min_market_cap: float = KR_MIN_MARKET_CAP_KRW,
    end_date: str | None = None,
) -> tuple[list[tuple[str, list[float]]], int]:
    """최근 완료 거래일의 표본 ``[(날짜, 적격 거래대금 오름차순)]`` 과 **제외한 세션 수**.

    ``cache`` = :class:`stockbot.markets.kr.sources.kr_lake_daily.KrLakeDailyBars`(판독 전용 ·
    네트워크 0). 공식 거래대금이 없는 세션(구 v1 파일·KIS 스윕 날짜)과 횡단면이
    :data:`KR_LIQUIDITY_MIN_CROSS_SECTION` 미만인 부분 결손 세션은 **건너뛰고 센다** — 조용히
    섞으면 하한이 근사·결손을 물려받는다.
    """
    # 건너뛴 날짜만큼 창을 넓혀 훑되(최대 3배) 상한을 둔다 — 무한히 거슬러 올라가면 "최근 한 달"
    # 이라는 표본의 의미가 사라진다.
    dates = cache.load_cached_trading_days(limit=max(lookback_days * 3, 1), end_date=end_date)
    samples: list[tuple[str, list[float]]] = []
    skipped = 0
    for date in reversed(dates):
        cross = cache.official_cross_section(date)
        if len(cross) < KR_LIQUIDITY_MIN_CROSS_SECTION:
            skipped += 1
            continue
        turnovers = eligible_turnovers(cross, min_market_cap=min_market_cap)
        if not turnovers:
            skipped += 1  # 공식 거래대금 전무 — 근사(closexvolume)로 대체하지 않는다
            continue
        samples.append((date, turnovers))
        if len(samples) >= lookback_days:
            break
    samples.reverse()
    return samples, skipped


def compute_liquidity_floor(
    samples: Sequence[tuple[str, Sequence[float]]],
    *,
    now_iso: str,
    quantile: float = KR_LIQUIDITY_FLOOR_QUANTILE,
    lookback_days: int = KR_LIQUIDITY_LOOKBACK_DAYS,
    min_sample_days: int = KR_LIQUIDITY_MIN_SAMPLE_DAYS,
    min_market_cap: float = KR_MIN_MARKET_CAP_KRW,
    fixed_floor: float = KR_MIN_TURNOVER_KRW,
    clamp_low: float = KR_MEASUREMENT_MIN_TURNOVER_KRW,
    skipped_days: int = 0,
) -> LiquidityFloor:
    """표본 → 적용 하한(순수 함수 · IO 0).

    추정량 = **세션별 횡단면 분위값의 중앙값**. 표본을 한 덩어리로 pool 하면 거래대금이 폭발한
    하루가 분포 전체를 끌어올리는데, 게이트는 어차피 "그 세션의 횡단면"에 작용하므로 세션마다
    분위를 구한 뒤 중앙값을 잡는 편이 그 작용과 같은 축이고 이상치에 둔감하다.
    """
    usable = [(date, list(vals)) for date, vals in samples if vals]
    cohort_median = _median([float(len(v)) for _, v in usable]) if usable else math.nan
    if len(usable) < min_sample_days:
        return LiquidityFloor(
            value_krw=fixed_floor,
            mode=KR_LIQUIDITY_FLOOR_MODE_QUANTILE,
            basis=FLOOR_BASIS_FIXED_FALLBACK,
            reason=(
                f"표본 세션 {len(usable)}일 < 최소 {min_sample_days}일 — 고정 하한 유지"
                f"(제외 {skipped_days}일: 공식 거래대금 부재·부분 결손)"
            ),
            quantile=quantile,
            lookback_days=lookback_days,
            sample_days=len(usable),
            sample_first=usable[0][0] if usable else None,
            sample_last=usable[-1][0] if usable else None,
            cohort_symbols_median=cohort_median,
            min_market_cap_krw=min_market_cap,
            raw_quantile_krw=math.nan,
            clamp_low_krw=clamp_low,
            clamp_high_krw=fixed_floor,
            fixed_floor_krw=fixed_floor,
            skipped_days=skipped_days,
            computed_at=now_iso,
        )
    raw = _median([quantile_of_sorted(vals, quantile) for _, vals in usable])
    if not math.isfinite(raw):
        value, basis = fixed_floor, FLOOR_BASIS_FIXED_FALLBACK
        reason = "분위 산출값이 비유한 — 고정 하한 유지"
    elif raw < clamp_low:
        value, basis = clamp_low, FLOOR_BASIS_CLAMPED_LOW
        reason = f"분위 산출 {raw:,.0f}원 < 체결가능 하한 {clamp_low:,.0f}원 — 하한으로 올림"
    elif raw > fixed_floor:
        value, basis = fixed_floor, FLOOR_BASIS_CLAMPED_HIGH
        reason = f"분위 산출 {raw:,.0f}원 > 고정 임계 {fixed_floor:,.0f}원 — 재교정은 넓히기만 한다"
    else:
        value, basis = raw, FLOOR_BASIS_QUANTILE
        reason = (
            f"최근 {len(usable)}세션 시총적격 코호트 하위 {quantile:.4f} 분위(세션 분위의 중앙값) "
            f"= {raw:,.0f}원"
        )
    return LiquidityFloor(
        value_krw=float(value),
        mode=KR_LIQUIDITY_FLOOR_MODE_QUANTILE,
        basis=basis,
        reason=reason,
        quantile=quantile,
        lookback_days=lookback_days,
        sample_days=len(usable),
        sample_first=usable[0][0],
        sample_last=usable[-1][0],
        cohort_symbols_median=cohort_median,
        min_market_cap_krw=min_market_cap,
        raw_quantile_krw=raw,
        clamp_low_krw=clamp_low,
        clamp_high_krw=fixed_floor,
        fixed_floor_krw=fixed_floor,
        skipped_days=skipped_days,
        computed_at=now_iso,
    )


def fixed_liquidity_floor(
    *,
    now_iso: str,
    basis: str = FLOOR_BASIS_FIXED_MODE,
    reason: str = "env KR_LIQUIDITY_FLOOR_MODE=fixed — 고정 하한",
    mode: str = KR_LIQUIDITY_FLOOR_MODE_FIXED,
    quantile: float = KR_LIQUIDITY_FLOOR_QUANTILE,
    lookback_days: int = KR_LIQUIDITY_LOOKBACK_DAYS,
    fixed_floor: float = KR_MIN_TURNOVER_KRW,
    min_market_cap: float = KR_MIN_MARKET_CAP_KRW,
    clamp_low: float = KR_MEASUREMENT_MIN_TURNOVER_KRW,
) -> LiquidityFloor:
    """고정 하한 1건(모드가 fixed 이거나 원장이 없을 때) — 값의 사유를 비우지 않는다."""
    return LiquidityFloor(
        value_krw=fixed_floor,
        mode=mode,
        basis=basis,
        reason=reason,
        quantile=quantile,
        lookback_days=lookback_days,
        sample_days=0,
        sample_first=None,
        sample_last=None,
        cohort_symbols_median=math.nan,
        min_market_cap_krw=min_market_cap,
        raw_quantile_krw=math.nan,
        clamp_low_krw=clamp_low,
        clamp_high_krw=fixed_floor,
        fixed_floor_krw=fixed_floor,
        skipped_days=0,
        computed_at=now_iso,
    )


@dataclass(frozen=True)
class LiquidityFloorConfig:
    """env 로 조정하는 재교정 설정(값 자체가 아니라 **산출 규칙**)."""

    mode: str = KR_LIQUIDITY_FLOOR_MODE_QUANTILE
    quantile: float = KR_LIQUIDITY_FLOOR_QUANTILE
    lookback_days: int = KR_LIQUIDITY_LOOKBACK_DAYS

    def __post_init__(self) -> None:
        if self.mode not in (KR_LIQUIDITY_FLOOR_MODE_QUANTILE, KR_LIQUIDITY_FLOOR_MODE_FIXED):
            raise ValueError(
                f"KR_LIQUIDITY_FLOOR_MODE must be 'quantile' or 'fixed', got {self.mode!r}"
            )
        # 0/1 은 표본의 최소/최대값 그 자체라 분위의 의미가 없다(0=하한 무력·1=최상위 1종목만).
        if not (math.isfinite(self.quantile) and 0.0 < self.quantile < 1.0):
            raise ValueError(
                f"KR_LIQUIDITY_FLOOR_QUANTILE must be a finite number in (0, 1), "
                f"got {self.quantile!r}"
            )
        if type(self.lookback_days) is not int or self.lookback_days < 1:
            raise ValueError(
                f"KR_LIQUIDITY_LOOKBACK_DAYS must be an int >= 1, got {self.lookback_days!r}"
            )


def load_liquidity_floor_config(settings: Any) -> LiquidityFloorConfig:
    """env → :class:`LiquidityFloorConfig`(오타는 boot fail-loud · 조용한 무력화 금지)."""
    d = LiquidityFloorConfig()
    return LiquidityFloorConfig(
        mode=str(settings.get("KR_LIQUIDITY_FLOOR_MODE", d.mode) or d.mode).strip().lower(),
        quantile=settings.get_float("KR_LIQUIDITY_FLOOR_QUANTILE", d.quantile),
        lookback_days=settings.get_int("KR_LIQUIDITY_LOOKBACK_DAYS", d.lookback_days),
    )


def read_liquidity_floor_ledger(state_dir: str | Path | None = None) -> LiquidityFloor | None:
    """재교정 원장 판독(계산·쓰기 0). 파일 부재·손상·스키마 불일치 → ``None``."""
    from stockbot.shared.paths import kr_liquidity_floor_path
    from stockbot.shared.utils.atomic_json import read_json_or_none

    path = kr_liquidity_floor_path(state_dir)
    try:
        raw = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        # ValueError ⊃ JSONDecodeError — 손상 원장은 사유를 **로그로 시끄럽게** 남기고 소비자는
        # 고정 폴백(basis=ledger_absent, reason 에 '부재/손상')을 받는다. 조용히 0/빈 값으로
        # 강등하지 않는다(원칙 D).
        log.warning(
            "liquidity_floor_ledger_unreadable", extra={"path": str(path), "error": str(exc)}
        )
        return None
    if raw is None:
        return None
    floor = LiquidityFloor.from_dict(raw)
    if floor is None:
        log.warning("liquidity_floor_ledger_invalid", extra={"path": str(path)})
    return floor


# 원장 판독 mtime 캐시(프로세스-로컬): {경로: (stat 지문, 판독 결과)}. 지문 = (mtime_ns, size)
# — 파일이 원자적으로 교체되면(atomic write) 둘 중 하나는 반드시 바뀐다.
_FLOOR_LEDGER_CACHE: dict[str, tuple[tuple[int, int] | None, LiquidityFloor | None]] = {}


def read_liquidity_floor_ledger_cached(
    state_dir: str | Path | None = None,
) -> LiquidityFloor | None:
    """:func:`read_liquidity_floor_ledger` + **mtime 캐시** — 틱 경로용 판독 진입점.

    왜 있나(2026-09-07 L1-1): 발화 확인 게이트는 부팅 1회 로드한 임계로 하루를 돈다. 월이 바뀐
    첫 스캔이 하한을 재산출하면 유니버스는 새 값, 발화 게이트는 옛 값이 되어 **같은 프로세스
    안에서 두 유동성 잣대가 공존**한다. 여기서 파일 stat 1회로 갱신을 감지해 그 창을 닫는다 —
    JSON 판독은 지문(mtime_ns·size)이 바뀐 순간에만 한다(틱마다 파싱하지 않는다).

    stat 실패(파일 부재 포함)는 지문 ``None`` 으로 캐시한다 — 원장이 생기면 지문이 바뀌므로
    그때 판독한다(부재를 영구 고착시키지 않는다).
    """
    from stockbot.shared.paths import kr_liquidity_floor_path

    path = kr_liquidity_floor_path(state_dir)
    key = str(path)
    try:
        st = path.stat()
        fingerprint: tuple[int, int] | None = (st.st_mtime_ns, st.st_size)
    except OSError:
        fingerprint = None
    hit = _FLOOR_LEDGER_CACHE.get(key)
    if hit is not None and hit[0] == fingerprint:
        return hit[1]
    floor = None if fingerprint is None else read_liquidity_floor_ledger(state_dir)
    _FLOOR_LEDGER_CACHE[key] = (fingerprint, floor)
    return floor


def reset_liquidity_floor_cache() -> None:
    """mtime 캐시 비우기(테스트 격리 훅 — 같은 경로를 다른 내용으로 재사용하는 tmp 픽스처용)."""
    _FLOOR_LEDGER_CACHE.clear()


def applied_liquidity_policy(settings: Any) -> dict[str, Any]:
    """정책 계보 지문에 편입되는 **적용값**(env 문자열이 아니라 실제로 작용한 숫자).

    왜(2026-09-07 L1-4): ``public_config_hash`` 는 env 만 해싱한다. 유동성 하한은 이제 **원장**
    (데이터)에서 오고 참여율 상한은 env 미지정이면 코드 기본값이라, 임계가 바뀌어도 코호트가
    갈리지 않았다 — 다른 잣대로 만든 거래가 한 코호트에 섞이면 성과 비교가 무의미해진다.
    여기서 적용값을 계보 입력으로 노출한다(값 + 그 값의 근거 basis).
    """
    from stockbot.shared.quant.risk_sizer import load_sizing_params

    floor = load_kr_liquidity_floor(settings)
    return {
        "liquidity_floor_krw": floor.value_krw,
        "liquidity_floor_basis": floor.basis,
        "max_participation_pct": load_sizing_params(settings).max_participation_pct,
    }


def load_kr_liquidity_floor(settings: Any, *, now_iso: str | None = None) -> LiquidityFloor:
    """**소비자 진입점**(판독 전용) — 유니버스 하한·발화 확인 게이트·데스크가 같이 부른다.

    ``fixed`` 모드거나 원장이 없으면 고정 50억을 사유와 함께 돌려준다(빈 값·무언의 완화 없음).
    원장을 만드는 쪽은 :func:`refresh_kr_liquidity_floor`(라이브 스캔 조립) 하나뿐이다 — 판독
    경로가 계산·쓰기를 하면 대시보드 같은 read-only 프로세스가 거래 임계를 흔든다.
    """
    from stockbot.shared.paths import resolve_state_dir
    from stockbot.shared.utils.time_utils import utc_now_iso

    stamp = now_iso or utc_now_iso()
    cfg = load_liquidity_floor_config(settings)
    if cfg.mode == KR_LIQUIDITY_FLOOR_MODE_FIXED:
        return fixed_liquidity_floor(
            now_iso=stamp, quantile=cfg.quantile, lookback_days=cfg.lookback_days
        )
    floor = read_liquidity_floor_ledger(resolve_state_dir(settings))
    if floor is None:
        return fixed_liquidity_floor(
            now_iso=stamp,
            basis=FLOOR_BASIS_LEDGER_ABSENT,
            reason="재교정 원장 부재/손상 — 고정 하한(다음 라이브 스캔이 산출)",
            mode=KR_LIQUIDITY_FLOOR_MODE_QUANTILE,
            quantile=cfg.quantile,
            lookback_days=cfg.lookback_days,
        )
    return floor


def liquidity_floor_needs_refresh(
    floor: LiquidityFloor | None, cfg: LiquidityFloorConfig, latest_date: str | None
) -> bool:
    """월별 재교정 판정 — 원장 부재·설정 변경·**새 달의 세션 등장** 중 하나면 재산출.

    벽시계가 아니라 **데이터**(최신 캐시 거래일)를 기준으로 삼는다: 시계만 보면 데이터가 안 들어온
    달에도 표본 없이 재산출하고, 반대로 백필로 과거가 채워져도 갱신되지 않는다.
    """
    if floor is None:
        return True
    if floor.mode != cfg.mode or floor.lookback_days != cfg.lookback_days:
        return True
    if not math.isclose(floor.quantile, cfg.quantile, rel_tol=0.0, abs_tol=1e-12):
        return True
    if floor.sample_last is None:
        return True  # 폴백으로 적힌 원장 — 표본이 생겼는지 매번 다시 본다
    if latest_date is None:
        return False
    return latest_date[:6] > floor.sample_last[:6]


def refresh_kr_liquidity_floor(
    settings: Any, *, now_iso: str | None = None, cache: Any | None = None
) -> LiquidityFloor:
    """**생산자 진입점** — 필요할 때만 재산출하고 원장에 영속한다(라이브 스캔 조립이 호출).

    캐시 부재·판독 실패는 예외로 스캔을 멈추지 않고 고정 폴백을 **사유와 함께** 원장에 적는다
    (빈 파일·조용한 완화 금지). 재산출 조건은 :func:`liquidity_floor_needs_refresh`.
    """
    from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars
    from stockbot.shared.paths import (
        analysis_artifact_lake_dir,
        kr_liquidity_floor_path,
        lake_canonical_dir,
        resolve_state_dir,
    )
    from stockbot.shared.utils.atomic_json import write_json
    from stockbot.shared.utils.time_utils import utc_now_iso

    stamp = now_iso or utc_now_iso()
    cfg = load_liquidity_floor_config(settings)
    state_dir = resolve_state_dir(settings)
    if cfg.mode == KR_LIQUIDITY_FLOOR_MODE_FIXED:
        floor = fixed_liquidity_floor(
            now_iso=stamp, quantile=cfg.quantile, lookback_days=cfg.lookback_days
        )
        write_json(kr_liquidity_floor_path(state_dir), floor.to_dict())
        return floor

    handle = (
        cache
        if cache is not None
        else KrLakeDailyBars(
            lake_canonical_dir(state_dir), analysis_root=analysis_artifact_lake_dir(state_dir)
        )
    )
    existing = read_liquidity_floor_ledger(state_dir)
    try:
        latest = handle.load_cached_trading_days(limit=1)
    except (OSError, RuntimeError) as exc:
        log.warning("liquidity_floor_cache_unreadable", extra={"error": str(exc)})
        latest = []
    if existing is not None and not liquidity_floor_needs_refresh(
        existing, cfg, latest[-1] if latest else None
    ):
        return existing

    samples, skipped = collect_liquidity_samples(
        handle, lookback_days=cfg.lookback_days, min_market_cap=KR_MIN_MARKET_CAP_KRW
    )
    floor = compute_liquidity_floor(
        samples,
        now_iso=stamp,
        quantile=cfg.quantile,
        lookback_days=cfg.lookback_days,
        skipped_days=skipped,
    )
    write_json(kr_liquidity_floor_path(state_dir), floor.to_dict())
    log.info(
        "liquidity_floor_recalibrated",
        extra={
            "value_krw": floor.value_krw,
            "basis": floor.basis,
            "raw_quantile_krw": floor.raw_quantile_krw,
            "sample_days": floor.sample_days,
            "sample_last": floor.sample_last,
            "skipped_days": floor.skipped_days,
        },
    )
    return floor


__all__ = [
    "FLOOR_BASIS_CLAMPED_HIGH",
    "FLOOR_BASIS_CLAMPED_LOW",
    "FLOOR_BASIS_FIXED_FALLBACK",
    "FLOOR_BASIS_FIXED_MODE",
    "FLOOR_BASIS_LEDGER_ABSENT",
    "FLOOR_BASIS_QUANTILE",
    "KR_LIQUIDITY_FLOOR_MODE_FIXED",
    "KR_LIQUIDITY_FLOOR_MODE_QUANTILE",
    "KR_LIQUIDITY_FLOOR_QUANTILE",
    "KR_LIQUIDITY_LOOKBACK_DAYS",
    "KR_LIQUIDITY_MIN_CROSS_SECTION",
    "KR_LIQUIDITY_MIN_SAMPLE_DAYS",
    "KR_MIN_MARKET_CAP_KRW",
    "KR_MIN_TURNOVER_KRW",
    "LIQUIDITY_FLOOR_SCHEMA",
    "TURNOVER_SOURCE_ABSENT",
    "TURNOVER_SOURCE_BAR",
    "TURNOVER_SOURCE_OFFICIAL",
    "LiquidityFloor",
    "LiquidityFloorConfig",
    "UniverseParams",
    "UniverseRow",
    "build_universe_fetch",
    "collect_liquidity_samples",
    "compute_liquidity_floor",
    "eligible_turnovers",
    "fetch_kis_universe_rows",
    "fetch_universe",
    "filter_universe_rows",
    "fixed_liquidity_floor",
    "liquidity_floor_needs_refresh",
    "load_kr_liquidity_floor",
    "load_liquidity_floor_config",
    "passes_kr_universe",
    "quantile_of_sorted",
    "read_liquidity_floor_ledger",
    "refresh_kr_liquidity_floor",
]
