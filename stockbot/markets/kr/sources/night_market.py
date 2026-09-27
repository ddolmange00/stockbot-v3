"""야간 시장 축 provider — 토큰화 perp · GDR · KRX 야간선물 · 야간 공포탐욕 합성.

대표님 요구(2026-08-02, 타 서비스 실물 대조): KR 정규장이 닫힌 시간에도 *"삼성전자·SK하이닉스·
현대차가 지금 밖에서 얼마에 거래되는지"* 와 *"지금 시장 분위기가 공포인지 탐욕인지"* 를 본다.

## 왜 이 축이 필요한가

KR 정규장 마감(15:30) 후 국내 시세는 한 틱도 움직이지 않는다. 그러나 **같은 기업의 지분**은
밤새 세 곳에서 계속 거래된다:

  · **토큰화 perp** — Binance USD-M(``SAMSUNGUSDT`` 등 ``TRADIFI_PERPETUAL``·``KR_EQUITY``) ·
    Hyperliquid ``xyz`` dex(``xyz:SMSN`` 등). 둘 다 24시간·무키.
  · **GDR** — 런던 IOB 상장 ``SMSN.IL``(삼성전자 · DR 비율 25). 런던 정규장 시간에 갱신.
  · **KRX 자체 야간선물** — 2025-06-09 시작(평일 18:00~익일 05:00 KST). 우리 KIS 키로 조회한다.

이 값들의 **원화 환산가**를 정규장 종가와 나란히 놓으면 "내일 갭이 어디서 열릴 것 같은가"가
바로 읽힌다(2026-07-31 실측: 삼성전자 상한가 마감 뒤 perp 가 KRX 종가 대비 -10.8% 프라이싱).

## 정직성 계약 (이 모듈의 급소)

1. **환산 등락%의 분모는 지어내지 않는다.** 분모 = 그 종목의 **로컬 정규장 마지막 종가**
   (``chart_series`` 1d 마지막 봉 → 없으면 ``company_analysis.market_snapshot``). 둘 다 없으면
   그 종목은 ``status=NO_LOCAL_CLOSE`` + 사유로 남기고 **행을 만들되 값은 비운다**(숨기지 않는다 —
   대표님이 지적한 "오류를 숨기지 말고 해결" 규율. 사유가 보이면 분석 1회로 해소된다).
2. **환율 없이 원화 환산을 하지 않는다.** USD→KRW 는 ``KRW=X`` 실측값으로만 한다.
3. **KIS 야간선물 등락률의 기준가는 전일종가가 아니다** — KRX 야간세션의 기준가는 **T+1 정규거래
   기준가**다. 그래서 응답의 등락 필드를 그대로 싣고 ``change_basis`` 라벨을 함께 낸다.
4. **다른 시장 값을 야간선물이라 부르지 않는다.** Hyperliquid ``xyz:KR200`` perp 는 KRX 야간선물이
   아니라 **역외 파생**이므로 ``cross_reference`` 로 분리해 라벨을 붙인다(이 저장소의 기존 사고 —
   지수값을 "선물"로 표시한 결함 — 재생산 금지).
5. **두 거래소 교차 확인.** 같은 종목의 Binance/Hyperliquid 마크가 크게 벌어지면 한쪽이 고장난
   것이다 → ``cross_venue_diff_pct`` 를 같이 실어 값 자체로 진위를 판정한다(rt_cd/HTTP 200 은
   진위 증거가 아니다).

## 실조회 확정 (2026-08-02 02:4x KST · 축당 1콜)

``GET fapi.binance.com/fapi/v1/premiumIndex?symbol=SAMSUNGUSDT`` →
``{"symbol":"SAMSUNGUSDT","markPrice":"162.97020014","indexPrice":"163.15339306",
"estimatedSettlePrice":"163.09102796","lastFundingRate":"0.00000000","interestRate":"0.00000000",
"nextFundingTime":1785614400000,"time":1785605946143}`` (주말에도 갱신 — ``time`` = 조회 시각)

``POST api.hyperliquid.xyz/info`` body ``{"type":"metaAndAssetCtxs","dex":"xyz"}`` →
``[meta, ctxs]`` 두 원소 배열이고 ``meta["universe"][i]["name"]`` 과 ``ctxs[i]`` 가 **인덱스로**
대응한다(104종). 행 = ``{"funding","openInterest","prevDayPx","dayNtlVlm","premium","oraclePx",
"markPx","midPx","impactPxs","dayBaseVlm"}``. 실측: ``xyz:SMSN`` markPx 163.44 · ``xyz:SKHX``
1083.9 · ``xyz:HYUNDAI`` 256.1 · ``xyz:KR200`` 982.5.

``GET query1.finance.yahoo.com/v8/finance/chart/SMSN.IL`` → meta ``regularMarketPrice`` 4188.0(USD) ·
``chartPreviousClose`` 4112.0. ``KRW=X`` 1436.6 · ``^VIX`` 15.99.

**심볼 매핑을 값으로 검증했다**(이름 신뢰 금지): 005930 종가 262,500원 ÷ 1436.6 = $182.7 vs
perp $162.97 (배수 0.892) · 000660 종가 1,718,000원 ÷ 1436.6 = $1195.9 vs perp $1081.2 (배수 0.904).
둘 다 1주 단위이고 같은 폭의 할인(정규장 상한가 마감 뒤 되돌림 프라이싱)이라 매핑이 일치한다.

## Yahoo 경로를 여기서 재구현하지 않는 이유

``night_market.fetch_yahoo_quotes`` 가 이미 Yahoo v8 chart meta 조회의 SSOT 다(US 선물이
쓴다). 여기서 또 만들면 헤더·타임아웃·파싱이 갈린다 → **호출자가 주입**한다(``yahoo_fetch``).
Binance/Hyperliquid 는 저장소에 선례가 없어 이 모듈이 1차 구현을 갖는다.
"""
from __future__ import annotations

import math
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from itertools import pairwise
from pathlib import Path
from typing import Any

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.markets.kr.feed.kis_daily_records import (
    DAILY_CHART_PATH,
    build_daily_chart_params,
    fetch_daily_history,
)
from stockbot.shared.analysis_lake import stored_analysis_document
from stockbot.shared.kis.order_records import _to_float
from stockbot.shared.paths import chart_series_path
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import is_kr_manage_session, utc_now, utc_now_iso

log = get_logger(__name__)

NIGHT_MARKET_SCHEMA = "kr_night_live.v1"

# ── 외부 엔드포인트 계약 (2026-08-02 실조회 확정 — 모듈 docstring §실조회) ────────────────────
BINANCE_PREMIUM_INDEX_URL = "https://fapi.binance.com/fapi/v1/premiumIndex"
HYPERLIQUID_INFO_URL = "https://api.hyperliquid.xyz/info"
# Hyperliquid 의 주식 perp 은 기본 dex 가 아니라 ``xyz`` builder-deployed dex 에 있다 —
# ``dex`` 를 빼면 암호자산 universe 가 와서 KR 종목을 못 찾는다(실측).
HYPERLIQUID_XYZ_DEX = "xyz"
_HTTP_TIMEOUT_SEC = 4.0

# ── KRX 야간선물 (KIS) ────────────────────────────────────────────────────────────────
# 정규장과 **같은 TR·같은 종목코드**이고 시장구분코드만 바뀐다: F=정규장 · CM=야간선물 · EU=야간옵션.
NIGHT_FUTURES_TR = "FHMIF10000000"
NIGHT_FUTURES_PATH = "/uapi/domestic-futureoption/v1/quotations/inquire-price"
NIGHT_MARKET_DIV = "CM"      # 야간선물 세션
DAY_MARKET_DIV = "F"         # 정규장 세션(대조·probe 용)
# ⚠️ 야간세션 등락률의 기준가는 **전일 종가가 아니라 기준가(``futs_sdpr``)** 다 — 야간세션은
# 다음 거래일(T+1)에 속하므로 그 거래일의 기준가로 잰다. 응답의 등락 필드를 그대로 싣되
# ``base_price`` 를 같이 실어 소비자가 ``현재가 - 기준가 = 등락`` 을 직접 검산할 수 있게 한다.
# 2026-08-02 실측 검산: 978.40 - 1030.65 = -52.25 = ``futs_prdy_vrss`` · -5.07% = ``futs_prdy_ctrt``.
NIGHT_CHANGE_BASIS = "기준가(futs_sdpr) 대비 — 야간세션은 T+1 거래일 소속이라 전일 종가가 아니다"
DAY_CHANGE_BASIS = "기준가(futs_sdpr) 대비"

# 야간세션 창(KST): 평일 18:00 개시 → 익일 05:00 종료. 금요일 밤 세션은 토요일 05:00 에 끝난다.
NIGHT_SESSION_OPEN_HOUR = 18
NIGHT_SESSION_CLOSE_HOUR = 5
SESSION_OPEN = "OPEN"
SESSION_CLOSED = "CLOSED"

# 코스피200 지수선물 종목코드 = ``A01`` + 연도 끝자리 + 결제월 2자리(예 2026-09월물 = ``A01609``).
# KIS 선물 마스터(``fo_idx_code_mts.mst``) 실측 형식이다 — 포털 예시의 ``101W09``/``101W9000`` 은
# 이 TR 에서 전 필드 공백을 돌려준다(저장소 구 probe 가 "코드 체계 미확정"으로 남긴 원인).
FUTURES_CODE_PREFIX = "A01"
QUARTERLY_MONTHS: tuple[int, ...] = (3, 6, 9, 12)
# 만기 = 결제월 **둘째 목요일**. 그날 15:45(KST)에 근월물이 다음 분기물로 넘어간다.
_EXPIRY_WEEKDAY = 3          # Monday=0 … Thursday=3
_EXPIRY_ORDINAL = 2          # 둘째
_ROLLOVER_HHMM_KST = (15, 45)


@dataclass(frozen=True)
class TokenizedInstrument:
    """정규장 종목 ↔ 야간 토큰화 perp 심볼 매핑(값으로 검증 — 모듈 docstring §심볼 매핑)."""

    symbol: str            # KRX 종목코드
    name: str
    binance: str           # Binance USD-M perp 심볼
    hyperliquid: str       # Hyperliquid xyz dex 자산명


@dataclass(frozen=True)
class GdrInstrument:
    """정규장 종목 ↔ 해외 DR 매핑. ``ratio`` = DR 1주가 표창하는 원주 수."""

    symbol: str
    name: str
    yahoo: str
    ratio: float


# 대표님이 지목한 3종(삼성전자·SK하이닉스·현대차).
TOKENIZED_INSTRUMENTS: tuple[TokenizedInstrument, ...] = (
    TokenizedInstrument("005930", "삼성전자", "SAMSUNGUSDT", "xyz:SMSN"),
    TokenizedInstrument("000660", "SK하이닉스", "SKHYNIXUSDT", "xyz:SKHX"),
    TokenizedInstrument("005380", "현대차", "HYUNDAIUSDT", "xyz:HYUNDAI"),
)
# ⚠️ ``xyz:SKHY`` 는 하이닉스 **ADR(0.1주)** 라 원주 1주 기준의 ``xyz:SKHX`` 와 다르다 — 배수가
# 10배 어긋나므로 절대 바꿔 쓰지 않는다(2026-08-02 실측 배수로 SKHX 가 원주임을 확인).

# GDR = 삼성전자만 배선한다. 하이닉스 런던 GDR 은 심볼을 실조회로 확정하지 않았다(추측 등재 금지).
GDR_INSTRUMENTS: tuple[GdrInstrument, ...] = (
    GdrInstrument("005930", "삼성전자 GDR", "SMSN.IL", 25.0),
)

# 환율·변동성 축(Yahoo). 라벨은 호출자 주입 fetch 계약(``(심볼, 라벨)`` 튜플)에 맞춘다.
USDKRW_YAHOO_SYMBOL = "KRW=X"
# VIX **수준** 1개는 이 축(공포탐욕 재료)의 소유다. 만기 사다리(^VIX9D/3M/6M·^VVIX·^SKEW)와 그
# 파생 비율은 다른 축이라 ``stockbot/markets/us/sources/vix_term_structure.py`` 가 소유하고 이 상수를
# 재사용한다(심볼 리터럴 SSOT 1곳). 그쪽은 DAY_LEVEL 일 관측 파일이고 여기 스냅샷과 무관하다.
VIX_YAHOO_SYMBOL = "^VIX"

# 상태 어휘 — 소비자가 "값 없음"의 종류를 구분할 수 있어야 한다(honest-blank 규율).
STATUS_OK = "OK"
STATUS_NO_LOCAL_CLOSE = "NO_LOCAL_CLOSE"     # 야간 시세는 있는데 분모(정규장 종가)가 로컬에 없음
STATUS_NO_QUOTE = "NO_QUOTE"                 # 정규장 종가는 있는데 야간 시세를 못 받음
STATUS_NO_FX = "NO_FX"                       # 환율 부재 → 원화 환산 불가
# 분모(정규장 종가)가 **낡음** — 값은 있으나 최종 거래일 종가가 아니라 등락%를 만들 수 없다.
# 실사고(2026-08-26): 000660 로컬 종가가 19일 전(08-07)인 채 status=OK 로 통과 → perp 대비
# +18.4% 가 산출돼 공포탐욕 평균을 '탐욕'으로 밀어올렸다. 낡은 분모의 등락은 등락이 아니다.
STATUS_STALE_LOCAL_CLOSE = "STALE_LOCAL_CLOSE"


def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(NaN/inf/비수치가 스냅샷·계산에 새지 않게)."""
    f = _to_float(value)
    if f is None or not math.isfinite(f):
        return None
    return f


def _pct(now_value: float, base_value: float) -> float | None:
    """``base`` 대비 등락률(%). base 가 0 이하면 판정 불가(None) — 0 으로 나누지 않는다."""
    if base_value <= 0.0:
        return None
    return (now_value / base_value - 1.0) * 100.0


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. Yahoo v8 chart 판독 — **시장 중립 SSOT**
# ══════════════════════════════════════════════════════════════════════════════════════
# 구현이 ``stockbot/surface/surface_export.py`` 안에만 살던 것을 여기로 옮겼다(사본 0). 소비자가
# 표면 하나가 아니기 때문이다: 야간 축(:class:`NightMarketProvider`)·US 선물 행·GDR·VIX·환율이
# 전부 같은 엔드포인트를 쓰고, **US 리스크 게이트의 USD/KRW 환산**(``stockbot/app/us_shadow_runner.py``)
# 도 같은 판독을 써야 한다. 표면 모듈에 두면 US 코드가 그것을 부를 수 없다
# (``tests/unit/test_us_layer_boundary.py`` — ``us_*`` 는 ``stockbot.surface`` 를 import 할 수 없다)
# 서 사본이 생긴다. 환율 심볼 SSOT(:data:`USDKRW_YAHOO_SYMBOL`)가 이미 이 모듈이라 여기가 그 집이다.
YAHOO_CHART_URL = "https://query1.finance.yahoo.com/v8/finance/chart/{symbol}"
# 실시간 축(meta 1건) 타임아웃. 일봉 원문(payload 30KB/심볼)은 소비자가 더 긴 값을 쓴다.
YAHOO_QUOTE_TIMEOUT_SEC = 2.5


def yahoo_chart_payload(http: Any, symbol: str, *, interval: str, range_: str) -> dict[str, Any]:
    """Yahoo v8 chart 원문 1건(예외는 호출자가 처리 — 실패 격리 정책이 축마다 다르다)."""
    response = http.get(
        YAHOO_CHART_URL.format(symbol=symbol), params={"interval": interval, "range": range_}
    )
    response.raise_for_status()
    payload = response.json()
    return payload if isinstance(payload, dict) else {}


def _epoch_seconds_to_iso(value: Any) -> str | None:
    """Yahoo 의 epoch 초 → ISO UTC. 비수치/0 이하 → None(시각을 지어내지 않는다)."""
    seconds = _finite(value)
    if seconds is None or seconds <= 0.0:
        return None
    return datetime.fromtimestamp(seconds, tz=UTC).isoformat()


def fetch_yahoo_quotes(symbols: tuple[tuple[str, str], ...]) -> list[dict[str, Any]]:
    """Yahoo v8 chart meta 에서 (심볼, 라벨) 목록의 현재가/전일종가 1회 fetch(예외는 호출자가 처리).

    심볼-불문 일반 함수다 — US 선물(ES/NQ)·GDR·환율(``KRW=X``)·VIX 가 같은 경로를 쓴다(이원화 금지).
    빈 목록이면 빈 리스트를 반환한다(호출자가 blank_reason 으로 사유를 표기).

    ``market_time_utc`` = Yahoo 가 알려준 **거래소 최종 체결시각**이다. 조회 시각과 다를 수 있고
    (런던 GDR 은 주말이면 20시간 이상 벌어진다) 그 차이를 감추면 옛 값이 방금 값으로 위장된다.
    """
    import httpx

    rows: list[dict[str, Any]] = []
    if not symbols:
        return rows
    with httpx.Client(
        timeout=YAHOO_QUOTE_TIMEOUT_SEC, headers={"User-Agent": "Mozilla/5.0"}
    ) as http:
        for sym, label in symbols:
            payload = yahoo_chart_payload(http, sym, interval="1m", range_="1d")
            meta = (((payload.get("chart") or {}).get("result") or [{}])[0].get("meta")) or {}
            price = _finite(meta.get("regularMarketPrice"))
            prev = _finite(meta.get("chartPreviousClose")) or _finite(meta.get("previousClose"))
            if price is None:
                continue
            chg = ((price - prev) / prev * 100.0) if prev else None
            rows.append({
                "symbol": sym, "label": label, "current": price,
                "prev_close": prev, "change_pct": round(chg, 2) if chg is not None else None,
                "market_time_utc": _epoch_seconds_to_iso(meta.get("regularMarketTime")),
            })
    return rows


# ── USD/KRW 단일 판독기(단일 장부 NAV 의 환산 축) ─────────────────────────────────────
# 소비자가 둘이다: ``app.us_shadow_runner``(US 등록 게이트)와 ``app.runtime.observe_loop``
# (KR 진입 게이트의 US 항). 두 프로세스가 같은 캐시 규약·같은 stale 기준을 써야 같은 (장부, FX)
# 입력에서 같은 NAV 가 나온다 — 러너 안에 두면 KR 코어가 그것을 부를 수 없어 사본이 생긴다.
#: 조회 TTL(초) — 야간 축과 같은 90s 예의. 캐시는 프로세스 전역이고 마지막 성공값·그 값의
#: 거래소 시각(``as_of``)을 보존한다(조회 1회 실패로 게이트가 꺼지지 않게).
USDKRW_TTL_SEC = 90.0
#: ``as_of`` 나이 상한. 금요일 종가가 월요일 장중까지 살아 있으면 그건 "현재 환율"이 아니다 —
#: 6시간을 넘으면 stale 로 보고 호출자가 판정 자체를 보류한다(옛 값을 방금 값으로 위장 금지).
USDKRW_MAX_AGE_SEC = 6 * 3600.0
@dataclass(frozen=True)
class _UsdKrwCache:
    """마지막 성공 판독 1건. **불변 스냅샷**이라 세 필드가 따로 놀 수 없다(safety-audit F10).

    구 구현은 모듈 전역 dict 를 ``update`` 로 3키 갱신하고 소비자가 키별로 다시 읽어, 러너
    스레드와 관측 패스가 같은 캐시를 볼 때 ``rate`` 는 새 값·``as_of`` 는 옛 값인 찰나가
    존재했다(= 낡음 판정이 뒤집혀 stale 환율이 유효로 통과). 한 번에 대입하는 객체면 읽는 쪽이
    항상 정합한 쌍을 본다.
    """

    at_mono: float | None = None
    rate: float | None = None
    as_of: str | None = None


_usdkrw_cache = _UsdKrwCache()


def usdkrw_from_rows(rows: Any) -> tuple[float | None, str | None]:
    """``fetch_yahoo_quotes`` 출력에서 ``KRW=X`` 행 추출 → ``(환율, 거래소 최종 체결시각)``.

    유한 > 0 이 아니면 ``(None, None)`` — 0/음수/NaN 을 환율로 쓰면 NAV 가 통째로 날조된다.
    """
    for row in rows if isinstance(rows, list) else []:
        if not isinstance(row, Mapping) or row.get("symbol") != USDKRW_YAHOO_SYMBOL:
            continue
        rate = row.get("current")
        if isinstance(rate, (int, float)) and not isinstance(rate, bool):
            value = float(rate)
            if math.isfinite(value) and value > 0.0:
                as_of = row.get("market_time_utc")
                return value, (as_of if isinstance(as_of, str) and as_of else None)
    return None, None


def usdkrw_age_sec(as_of: str | None, now: datetime) -> float | None:
    """``as_of``(ISO UTC) 기준 나이(초). 파싱 불가/부재 = ``None``(= 나이 미확인 → stale 취급)."""
    if not as_of:
        return None
    try:
        moment = datetime.fromisoformat(as_of)
    except ValueError:
        return None
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    return (now - moment).total_seconds()


def usdkrw_quote(now: datetime) -> tuple[float | None, str | None]:
    """USD/KRW 현재 환율 + ``as_of``. TTL 90s 캐시 · 조회 실패 시 마지막 성공값 유지.

    반환 ``(None, as_of)`` = 이 틱에 쓸 수 있는 환율이 없다(부재 또는 ``as_of`` 6시간 초과).
    ``as_of`` 는 사유 표기용으로 그대로 돌려준다(무엇이 낡았는지 요약에 남는다).
    """
    global _usdkrw_cache

    cached = _usdkrw_cache
    at_mono = cached.at_mono
    if at_mono is None or (time.monotonic() - at_mono) >= USDKRW_TTL_SEC:
        try:
            rows = fetch_yahoo_quotes(((USDKRW_YAHOO_SYMBOL, "USD/KRW"),))
        except Exception as exc:   # 조회 실패는 마지막 성공값을 남긴다(다음 틱 재시도)
            log.warning("usdkrw_quote_failed — 마지막 값 유지: %s", repr(exc)[:200])
            rows = []
        rate, as_of = usdkrw_from_rows(rows)
        if rate is not None:
            # 세 필드를 **한 번에** 교체한다(부분 갱신 찰나 없음).
            cached = _UsdKrwCache(at_mono=time.monotonic(), rate=rate, as_of=as_of)
            _usdkrw_cache = cached
    rate, as_of = cached.rate, cached.as_of
    if rate is None:
        return None, as_of
    age = usdkrw_age_sec(as_of, now)
    if age is None or age > USDKRW_MAX_AGE_SEC:
        return None, as_of
    return rate, as_of


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 근월물 코드 산출
# ══════════════════════════════════════════════════════════════════════════════════════

def _nth_weekday(year: int, month: int, weekday: int, ordinal: int) -> date:
    """``year-month`` 의 ``ordinal`` 번째 ``weekday``(월=0). 달력 규칙만 — 외부 조회 0."""
    first = date(year, month, 1)
    offset = (weekday - first.weekday()) % 7
    return first + timedelta(days=offset + 7 * (ordinal - 1))


def futures_expiry_kst(year: int, month: int) -> datetime:
    """분기물 만기 롤오버 시각(KST) = 결제월 둘째 목요일 15:45.

    ⚠️ 공휴일 이월(만기일이 휴장이면 직전 영업일)은 반영하지 않는다 — 이 프로세스에는 KR 휴장
    캘린더가 없다(``idle_policy`` 도 같은 이유로 요일 폴백). 오차는 만기 당일 몇 시간뿐이고
    그때 잘못된 코드로 조회하면 응답이 **빈다**(값을 지어내지 않는다 = 안전한 방향).
    """
    day = _nth_weekday(year, month, _EXPIRY_WEEKDAY, _EXPIRY_ORDINAL)
    return datetime(
        day.year, day.month, day.day, _ROLLOVER_HHMM_KST[0], _ROLLOVER_HHMM_KST[1], tzinfo=KST
    )


@dataclass(frozen=True)
class FuturesContract:
    """근월물 1건. ``yyyymm`` 은 **응답 신원 검증**에 쓴다(코드만으로는 무엇이 왔는지 모른다)."""

    code: str                 # FID_INPUT_ISCD (예 A01609)
    yyyymm: str               # 결제 연월 (예 202609)
    expiry_kst: datetime      # 롤오버 시각(둘째 목요일 15:45 KST)


def near_month_futures_contract(now: datetime) -> FuturesContract:
    """``now`` 시점의 코스피200 지수선물 **근월물**.

    3·6·9·12월물 중 만기(둘째 목요일 15:45 KST)가 아직 지나지 않은 첫 계약. 12월물 만기 후에는
    다음 해 3월물로 넘어간다(연도 끝자리도 함께 바뀐다).

    2026-08-02 KIS 실응답으로 규칙을 검증했다 — ``A01609`` 의 ``futs_last_tr_date`` 가 ``20260910``
    이고 이 함수의 ``expiry_kst`` 도 2026-09-10 이다(``hts_rmnn_dynu=39`` 잔존일수와도 일치).
    """
    if now.tzinfo is None:
        raise ValueError("near_month_futures_contract requires a timezone-aware datetime")
    moment = now.astimezone(KST)
    for year in (moment.year, moment.year + 1):
        for month in QUARTERLY_MONTHS:
            expiry = futures_expiry_kst(year, month)
            if expiry > moment:
                return FuturesContract(
                    code=f"{FUTURES_CODE_PREFIX}{year % 10}{month:02d}",
                    yyyymm=f"{year}{month:02d}",
                    expiry_kst=expiry,
                )
    raise AssertionError("unreachable: quarterly cycle always yields a future expiry")


def near_month_futures_code(now: datetime) -> str:
    """근월물 종목코드만 필요한 호출자를 위한 얇은 래퍼(예 ``A01609``)."""
    return near_month_futures_contract(now).code


def night_session_state(now: datetime) -> str:
    """``now`` 가 KRX 야간세션 창 안인가 — ``OPEN``/``CLOSED``.

    KIS 야간선물 응답에는 **관측 시각 필드가 없다**(2026-08-02 실측 31필드 전수 확인). 세션 밖에서
    조회하면 마지막 세션 종가가 그대로 오므로, 이 판정 없이 조회 시각을 붙이면 22시간 전 값이
    "방금 값"으로 위장된다. → 값과 함께 세션 상태를 실어 나이를 드러낸다.

    ⚠️ 공휴일은 반영하지 않는다(이 프로세스에 KR 휴장 캘린더가 없다 — ``idle_policy`` 와 같은
    요일 폴백 한계). 휴장일 밤에 ``OPEN`` 으로 보이더라도 값 자체는 마지막 세션 종가라 거짓이
    되지 않고, 상태 라벨만 낙관적이다.
    """
    k = now.astimezone(KST)
    if k.hour >= NIGHT_SESSION_OPEN_HOUR and k.weekday() <= 4:      # 월~금 18:00~24:00
        return SESSION_OPEN
    if k.hour < NIGHT_SESSION_CLOSE_HOUR and 1 <= k.weekday() <= 5:  # 화~토 00:00~05:00
        return SESSION_OPEN
    return SESSION_CLOSED


def expected_last_kr_trade_date(now: datetime) -> str:
    """야간 등락%의 분모가 되어야 할 **기대 최종 KR 거래일**(YYYY-MM-DD, 캘린더-리스 근사).

    평일 16:00(KST) 이후 = 당일, 그 전 = 직전 평일. 공휴일은 이 프로세스가 모른다
    (``night_session_state`` 와 같은 한계) — 공휴일이면 기대일이 실제 최종 거래일보다 하루
    앞서지만, 그 결과는 "심볼당 KIS 재확인 1회"뿐이고 KIS 가 돌려준 실제 최종 봉이 정본으로
    채택되므로 값 왜곡은 없다(:meth:`NightMarketProvider.snapshot` 의 verified 마커 참조).
    """
    if now.tzinfo is None:
        raise ValueError("expected_last_kr_trade_date requires a timezone-aware datetime")
    k = now.astimezone(KST)
    day = k.date()
    if k.hour < 16:                # 정규장 완결(15:30) + 봉 확정 여유 전 = 전 거래일을 기대
        day -= timedelta(days=1)
    while day.weekday() >= 5:      # 주말 → 직전 금요일
        day -= timedelta(days=1)
    return day.isoformat()


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 값 계약
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class VenueMark:
    """한 거래소의 마크가격 1건 + 그 거래소가 알려준 관측 시각."""

    venue: str
    price_usd: float
    fetched_at_utc: str | None
    prev_day_px: float | None = None


@dataclass(frozen=True)
class RegularClose:
    """로컬에 영속된 정규장 마지막 종가(= 야간 등락%의 분모). 출처와 거래일을 같이 낸다."""

    symbol: str
    close_krw: float
    close_date: str | None        # 봉의 거래일(YYYY-MM-DD). 확인 불가면 None
    source: str                   # "chart_series" | "company_analysis"


@dataclass(frozen=True)
class NightQuote:
    """야간 시세 1행. 값이 없으면 ``status``/``blank_reason`` 이 왜인지 말한다(빈칸 금지)."""

    symbol: str
    name: str
    venue: str | None
    price_usd: float | None
    price_krw: float | None
    close_krw: float | None
    close_date: str | None
    change_pct: float | None
    cross_venue_diff_pct: float | None
    fetched_at_utc: str | None
    status: str
    blank_reason: str | None


@dataclass(frozen=True)
class NightFuturesQuote:
    """선물 시세 1건. ``change_basis`` 없이 등락률을 내보내지 않는다(기준가가 특수하다).

    ``observed_at_utc`` 는 **우리가 조회한 시각**이지 체결 시각이 아니다(KIS 응답에 시각 필드가
    없다). 값의 나이는 ``session_state`` 가 말한다 — ``CLOSED`` 면 마지막 세션 종가다.
    """

    contract_code: str
    contract_name: str | None      # hts_kor_isnm (예 "F 202609") — 신원 검증에 쓴 값 그대로
    market_div: str
    price: float
    base_price: float | None       # futs_sdpr — 등락의 분모. 소비자가 직접 검산할 수 있게 싣는다
    change: float | None
    change_pct: float | None
    change_basis: str
    last_trade_date: str | None    # futs_last_tr_date (YYYYMMDD)
    session_state: str
    observed_at_utc: str


@dataclass(frozen=True)
class FearGreedComponent:
    """공포탐욕 재료 1축 — 원재료 값·환산 점수·**관측 시각**을 전부 공개한다(blackbox 금지).

    ``observed_at_utc`` = 그 재료의 원천 관측 시각(거래소 체결시각 또는 우리 조회 시각 중
    원천이 알려준 것). 낡은 재료는 :func:`compose_fear_greed` 가 합성에서 제외하고
    ``detail`` 에 나이와 사유를 남긴다 — 시각 없는 심리 점수는 옛 값의 위장이다.
    """

    key: str
    label: str
    value: float | None      # 원재료(등락% 또는 VIX 포인트)
    unit: str
    score: float | None      # 0~100 (100 = 탐욕)
    available: bool
    detail: str
    observed_at_utc: str | None = None


@dataclass(frozen=True)
class FearGreedGauge:
    """합성 게이지. ``components`` 전량을 항상 싣는다 — 가용/미가용 모두."""

    score: float | None
    label: str
    available_count: int
    component_count: int
    components: tuple[FearGreedComponent, ...]
    blank_reason: str | None


@dataclass(frozen=True)
class NightMarketSnapshot:
    """야간 시장 축 1회 관측 묶음."""

    tokenized: tuple[NightQuote, ...]
    gdr: tuple[NightQuote, ...]
    night_futures: NightFuturesQuote | None
    night_futures_blank_reason: str | None
    index_perp: NightFuturesQuote | None       # 역외 KOSPI200 perp(교차참조 — 야간선물 아님)
    fear_greed: FearGreedGauge
    usdkrw: float | None
    usdkrw_blank_reason: str | None
    as_of: str


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 순수 파서 (네트워크 0 — 실응답 fixture 로 테스트)
# ══════════════════════════════════════════════════════════════════════════════════════

def parse_binance_premium_index(payload: Any) -> dict[str, VenueMark]:
    """``/fapi/v1/premiumIndex`` 응답 → ``{심볼: VenueMark}``.

    심볼 지정 조회는 dict 1건, 미지정은 dict 리스트로 온다 — 둘 다 받는다. ``markPrice`` 가
    비유한/≤0 이면 그 행을 버린다(0 으로 강등하지 않는다).
    """
    rows: Iterable[Any]
    if isinstance(payload, Mapping):
        rows = (payload,)
    elif isinstance(payload, Sequence) and not isinstance(payload, str | bytes):
        rows = payload
    else:
        return {}
    out: dict[str, VenueMark] = {}
    for row in rows:
        if not isinstance(row, Mapping):
            continue
        symbol = str(row.get("symbol") or "").strip()
        mark = _finite(row.get("markPrice"))
        if not symbol or mark is None or mark <= 0.0:
            continue
        out[symbol] = VenueMark(
            venue="binance",
            price_usd=mark,
            fetched_at_utc=_epoch_ms_to_iso(row.get("time")),
        )
    return out


def parse_hyperliquid_asset_ctxs(payload: Any, *, fetched_at_utc: str | None = None) -> dict[str, VenueMark]:
    """``metaAndAssetCtxs`` 응답 → ``{자산명: VenueMark}``.

    응답은 ``[meta, ctxs]`` 두 원소이고 ``meta["universe"][i]`` 와 ``ctxs[i]`` 가 **인덱스로**
    대응한다(이름 키가 아니다 — 길이가 어긋나면 짝이 맞는 앞부분만 쓴다). Hyperliquid 는 응답에
    시각을 싣지 않으므로 관측 시각은 호출자가 준다.
    """
    if not isinstance(payload, Sequence) or isinstance(payload, str | bytes) or len(payload) < 2:
        return {}
    meta, ctxs = payload[0], payload[1]
    if not isinstance(meta, Mapping) or not isinstance(ctxs, Sequence):
        return {}
    universe = meta.get("universe")
    if not isinstance(universe, Sequence):
        return {}
    out: dict[str, VenueMark] = {}
    for asset, ctx in zip(universe, ctxs, strict=False):
        if not isinstance(asset, Mapping) or not isinstance(ctx, Mapping):
            continue
        name = str(asset.get("name") or "").strip()
        mark = _finite(ctx.get("markPx"))
        if not name or mark is None or mark <= 0.0:
            continue
        out[name] = VenueMark(
            venue="hyperliquid",
            price_usd=mark,
            fetched_at_utc=fetched_at_utc,
            prev_day_px=_finite(ctx.get("prevDayPx")),
        )
    return out


# KIS 국내 선물 현재가 응답의 가격/등락 필드(KIS 국내선물 계약).
_FUTURES_PRICE_KEYS = ("futs_prpr", "stck_prpr")
_FUTURES_CHANGE_KEYS = ("futs_prdy_vrss", "prdy_vrss")
_FUTURES_CHANGE_PCT_KEYS = ("futs_prdy_ctrt", "prdy_ctrt")
_SIGN_UP = frozenset({"1", "2"})
_SIGN_FLAT = frozenset({"3"})
_SIGN_DOWN = frozenset({"4", "5"})


def _first_finite(row: Mapping[str, Any], keys: Sequence[str]) -> float | None:
    for key in keys:
        value = _finite(row.get(key))
        if value is not None:
            return value
    return None


def _signed(magnitude: float | None, sign_code: str) -> float | None:
    """``prdy_vrss_sign`` 으로 부호를 확정. 미지 코드 → None(그 값 폐기 · 0 강등 금지).

    ``kis_index_realtime._signed`` 와 같은 규약이다 — 원본이 음수를 담든 절대값을 담든 결과가
    같도록 abs 후 부호를 적용한다(하락일 응답 미관측 구간에서도 안전).
    """
    if magnitude is None:
        return None
    m = abs(magnitude)
    if sign_code in _SIGN_UP:
        return m
    if sign_code in _SIGN_DOWN:
        return -m
    if sign_code in _SIGN_FLAT:
        return 0.0
    return None


def parse_kis_night_futures(
    payload: Any,
    *,
    contract: FuturesContract,
    market_div: str = NIGHT_MARKET_DIV,
    now: datetime | None = None,
) -> NightFuturesQuote | None:
    """``FHMIF10000000`` 응답 → 선물 시세 1건. 값이 없거나 **신원이 안 맞으면** ``None``.

    선물 본체는 ``output1`` 이다. 이 TR 은 종목코드가 틀리면 rt_cd=0 을 주면서 ``output1`` 을
    전부 빈 문자열로 돌려준다(2026-07-22 실측) — 그래서 rt_cd 가 아니라 **값의 유무**로 판정한다
    (``rt_cd=0`` 은 진위 증거가 아니다).

    **신원 2중 guard**: 값이 있어도 그것이 *우리가 요청한 계약*이라는 보장은 없다(이 저장소는
    코스닥을 요청하고 코스피를 받은 실사고가 있다). 그래서 ``hts_kor_isnm``(예 ``F 202609``)
    또는 ``futs_last_tr_date``(``20260910``) 중 **하나라도** 요청 결제연월과 일치해야 채택하고,
    둘 다 확인 불가면 값을 버린다.

    ``output2``/``output3`` 는 코스피·KOSPI200 **지수**다. 선물이 비었다고 그 지수로 폴백하면
    지수를 선물이라 부르게 되므로 **절대 폴백하지 않는다**(이 저장소가 겪은 결함).
    """
    if not isinstance(payload, Mapping):
        return None
    body = payload.get("output1")
    if not isinstance(body, Mapping):
        return None
    price = _first_finite(body, _FUTURES_PRICE_KEYS)
    if price is None or price <= 0.0:
        return None
    name = str(body.get("hts_kor_isnm") or "").strip() or None
    last_trade_date = str(body.get("futs_last_tr_date") or "").strip() or None
    identified = (name is not None and contract.yyyymm in name) or (
        last_trade_date is not None and last_trade_date.startswith(contract.yyyymm)
    )
    if not identified:
        log.warning(
            "kis futures identity mismatch: requested %s (%s) but got name=%r last_trade=%r",
            contract.code, contract.yyyymm, name, last_trade_date,
        )
        return None
    sign_code = str(body.get("prdy_vrss_sign", "")).strip()
    return NightFuturesQuote(
        contract_code=contract.code,
        contract_name=name,
        market_div=market_div,
        price=price,
        base_price=_finite(body.get("futs_sdpr")),
        change=_signed(_first_finite(body, _FUTURES_CHANGE_KEYS), sign_code),
        change_pct=_signed(_first_finite(body, _FUTURES_CHANGE_PCT_KEYS), sign_code),
        change_basis=NIGHT_CHANGE_BASIS if market_div == NIGHT_MARKET_DIV else DAY_CHANGE_BASIS,
        last_trade_date=last_trade_date,
        session_state=night_session_state(now if now is not None else utc_now()),
        observed_at_utc=utc_now_iso(),
    )


def _epoch_ms_to_iso(value: Any) -> str | None:
    ms = _finite(value)
    if ms is None or ms <= 0.0:
        return None
    return datetime.fromtimestamp(ms / 1000.0, tz=UTC).isoformat()


def oldest_observed_iso(values: Iterable[str | None]) -> str | None:
    """여러 기여 관측 시각의 **대표 시각 = 가장 오래된 것**(평균 재료의 나이는 최악 기준으로 잰다).

    하나라도 미상/파싱 불가면 None — 대표 시각을 지어내지 않는다(신선도 게이트가 fail-closed 로
    그 재료를 제외한다).
    """
    parsed: list[tuple[datetime, str]] = []
    for value in values:
        if not value:
            return None
        try:
            moment = datetime.fromisoformat(value.replace("Z", "+00:00"))
        except ValueError:
            return None
        if moment.tzinfo is None:
            return None
        parsed.append((moment.astimezone(UTC), value))
    if not parsed:
        return None
    return min(parsed, key=lambda item: item[0])[1]


def _fresher_close(a: RegularClose | None, b: RegularClose | None) -> RegularClose | None:
    """두 종가 후보 중 **거래일이 최신**인 쪽(동률·판정불가는 첫 인자 우선).

    로컬 chart_series 가 낡고 캐시에 더 새 KIS 종가가 있을 때 낡은 쪽이 그림자를 드리우지 않게
    한다(resolve-first 순서가 최신 캐시를 가리던 결함 방지).
    """
    if a is None:
        return b
    if b is None:
        return a
    if (b.close_date or "") > (a.close_date or ""):
        return b
    return a


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 정규장 종가 — 로컬 SSOT 재사용 (네트워크 0)
# ══════════════════════════════════════════════════════════════════════════════════════

def resolve_regular_close(
    observe_dir: str | Path | None, symbol: str, *, market: str = "KR",
) -> RegularClose | None:
    """그 종목의 **정규장 마지막 종가**를 로컬 durable 저장소에서 읽는다. 없으면 ``None``.

    우선순위:
      1. ``chart_series/<M>_<SYM>_1d.json`` 마지막 봉 — ``date`` 가 있어 **거래일이 명시적**이다.
      2. 저장 종목분석(분석 lake)의 ``market_snapshot.price`` — 거래일 대신 관측시각.

    새로 fetch 하지 않는다. 야간 카드는 관측 표면이고, 여기서 KIS 를 부르면 종목 수만큼 콜이
    늘어 러너와 앱키 rate-limit 을 다툰다.
    """
    try:
        chart = read_json_or_none(chart_series_path(observe_dir, market, symbol, "1d"))
    except (ValueError, OSError) as exc:
        log.debug("night_close_chart_unreadable", extra={"symbol": symbol, "error": repr(exc)[:100]})
        chart = None
    if isinstance(chart, Mapping):
        bars = chart.get("bars")
        if isinstance(bars, Sequence) and bars:
            last = bars[-1]
            if isinstance(last, Mapping):
                close = _finite(last.get("close"))
                if close is not None and close > 0.0:
                    raw_date = last.get("date")
                    return RegularClose(
                        symbol=symbol,
                        close_krw=close,
                        close_date=str(raw_date) if raw_date else None,
                        source="chart_series",
                    )
    try:
        analysis = stored_analysis_document(observe_dir, market, symbol)
    except (ValueError, OSError) as exc:
        log.debug("night_close_analysis_unreadable", extra={"symbol": symbol, "error": repr(exc)[:100]})
        analysis = None
    if isinstance(analysis, Mapping):
        snap = analysis.get("market_snapshot")
        if isinstance(snap, Mapping):
            close = _finite(snap.get("price"))
            if close is not None and close > 0.0:
                as_of = snap.get("price_as_of")
                return RegularClose(
                    symbol=symbol,
                    close_krw=close,
                    close_date=str(as_of)[:10] if isinstance(as_of, str) and as_of else None,
                    source="company_analysis",
                )
    return None


def fetch_kis_regular_close(client: Any, symbol: str, *, now: datetime) -> RegularClose | None:
    """Fetch one completed daily close through the account-less KIS quote client."""
    end = now.astimezone(KST).strftime("%Y%m%d")
    start = (now.astimezone(KST) - timedelta(days=14)).strftime("%Y%m%d")

    def fetch_page(page_start: str, page_end: str) -> dict:
        return client.query(
            tr_id=client.config.tr_ids.daily_chart,
            path=DAILY_CHART_PATH,
            params=build_daily_chart_params(
                symbol,
                start_yyyymmdd=page_start,
                end_yyyymmdd=page_end,
            ),
        )

    bars = fetch_daily_history(
        fetch_page,
        start_yyyymmdd=start,
        end_yyyymmdd=end,
        target_bars=1,
        max_pages=1,
    )
    if not bars:
        return None
    bar = bars[-1]
    return RegularClose(
        symbol=symbol,
        close_krw=bar.close,
        close_date=f"{bar.date[:4]}-{bar.date[4:6]}-{bar.date[6:8]}",
        source="kis_daily_history",
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 행 조립
# ══════════════════════════════════════════════════════════════════════════════════════

def _blank_row(inst_symbol: str, name: str, status: str, reason: str) -> NightQuote:
    return NightQuote(
        symbol=inst_symbol, name=name, venue=None, price_usd=None, price_krw=None,
        close_krw=None, close_date=None, change_pct=None, cross_venue_diff_pct=None,
        fetched_at_utc=None, status=status, blank_reason=reason,
    )


def build_tokenized_rows(
    instruments: Sequence[TokenizedInstrument],
    *,
    binance: Mapping[str, VenueMark],
    hyperliquid: Mapping[str, VenueMark],
    closes: Mapping[str, RegularClose | None],
    usdkrw: float | None,
    stale_closes: Mapping[str, str] | None = None,
) -> tuple[NightQuote, ...]:
    """토큰화 perp 행 조립. Binance 우선(거래대금이 깊다) · Hyperliquid 폴백 + 교차 확인.

    한 축이 없다고 다른 축까지 버리지 않는다 — 종목마다 독립으로 판정하고, 못 채운 칸은
    ``status``/``blank_reason`` 으로 이유를 남긴다.

    ``stale_closes`` = 분모 종가가 최종 거래일보다 낡은 심볼(→ 사유). 그 심볼은 시세·종가를
    그대로 보이되 ``change_pct`` 를 만들지 않는다 — 낡은 분모의 등락은 등락이 아니다.
    """
    stale = stale_closes or {}
    rows: list[NightQuote] = []
    for inst in instruments:
        bn = binance.get(inst.binance)
        hl = hyperliquid.get(inst.hyperliquid)
        primary = bn or hl
        if primary is None:
            rows.append(_blank_row(
                inst.symbol, inst.name, STATUS_NO_QUOTE,
                f"야간 perp 시세 없음({inst.binance}·{inst.hyperliquid} 둘 다 미응답).",
            ))
            continue
        cross = None
        if bn is not None and hl is not None:
            cross = _pct(hl.price_usd, bn.price_usd)
        close = closes.get(inst.symbol)
        if close is None:
            rows.append(NightQuote(
                symbol=inst.symbol, name=inst.name, venue=primary.venue,
                price_usd=_round(primary.price_usd, 4),
                price_krw=_round(primary.price_usd * usdkrw, 1) if usdkrw else None,
                close_krw=None, close_date=None, change_pct=None,
                cross_venue_diff_pct=_round(cross, 3),
                fetched_at_utc=primary.fetched_at_utc, status=STATUS_NO_LOCAL_CLOSE,
                blank_reason=(
                    f"{inst.symbol} 정규장 종가가 로컬에 없음"
                    "(chart_series·company_analysis 부재) — 등락% 분모를 지어내지 않는다."
                ),
            ))
            continue
        if inst.symbol in stale:
            rows.append(NightQuote(
                symbol=inst.symbol, name=inst.name, venue=primary.venue,
                price_usd=_round(primary.price_usd, 4),
                price_krw=_round(primary.price_usd * usdkrw, 1) if usdkrw else None,
                close_krw=close.close_krw, close_date=close.close_date, change_pct=None,
                cross_venue_diff_pct=_round(cross, 3),
                fetched_at_utc=primary.fetched_at_utc, status=STATUS_STALE_LOCAL_CLOSE,
                blank_reason=stale[inst.symbol],
            ))
            continue
        if usdkrw is None:
            rows.append(NightQuote(
                symbol=inst.symbol, name=inst.name, venue=primary.venue,
                price_usd=_round(primary.price_usd, 4), price_krw=None,
                close_krw=close.close_krw, close_date=close.close_date, change_pct=None,
                cross_venue_diff_pct=_round(cross, 3),
                fetched_at_utc=primary.fetched_at_utc, status=STATUS_NO_FX,
                blank_reason="USD/KRW 환율 미확보 — 원화 환산·등락% 산출 불가.",
            ))
            continue
        price_krw = primary.price_usd * usdkrw
        rows.append(NightQuote(
            symbol=inst.symbol, name=inst.name, venue=primary.venue,
            price_usd=_round(primary.price_usd, 4), price_krw=_round(price_krw, 1),
            close_krw=close.close_krw, close_date=close.close_date,
            change_pct=_round(_pct(price_krw, close.close_krw), 2),
            cross_venue_diff_pct=_round(cross, 3),
            fetched_at_utc=primary.fetched_at_utc, status=STATUS_OK, blank_reason=None,
        ))
    return tuple(rows)


def build_gdr_rows(
    instruments: Sequence[GdrInstrument],
    *,
    quotes: Mapping[str, float | None],
    quote_times: Mapping[str, str | None],
    closes: Mapping[str, RegularClose | None],
    usdkrw: float | None,
    stale_closes: Mapping[str, str] | None = None,
) -> tuple[NightQuote, ...]:
    """GDR 행 조립. 원주 1주 환산가 = ``GDR_USD × USDKRW ÷ DR비율``.

    ``stale_closes`` 계약은 :func:`build_tokenized_rows` 와 같다(낡은 분모 → 등락% 미산출).
    """
    stale = stale_closes or {}
    rows: list[NightQuote] = []
    for inst in instruments:
        price_usd = _finite(quotes.get(inst.yahoo))
        if price_usd is None or price_usd <= 0.0 or inst.ratio <= 0.0:
            rows.append(_blank_row(
                inst.symbol, inst.name, STATUS_NO_QUOTE,
                f"GDR 시세 없음({inst.yahoo} 미응답)." if inst.ratio > 0.0
                else f"GDR 비율 설정 오류({inst.yahoo} ratio={inst.ratio}) — 환산 불가.",
            ))
            continue
        close = closes.get(inst.symbol)
        fetched = quote_times.get(inst.yahoo)
        if close is None:
            rows.append(NightQuote(
                symbol=inst.symbol, name=inst.name, venue="lse_iob",
                price_usd=_round(price_usd, 4),
                price_krw=(
                    _round(price_usd * usdkrw / inst.ratio, 1)
                    if usdkrw and inst.ratio > 0.0 else None
                ),
                close_krw=None, close_date=None, change_pct=None, cross_venue_diff_pct=None,
                fetched_at_utc=fetched, status=STATUS_NO_LOCAL_CLOSE,
                blank_reason=(
                    f"{inst.symbol} 정규장 종가가 로컬에 없음 — 등락% 분모를 지어내지 않는다."
                ),
            ))
            continue
        if inst.symbol in stale:
            rows.append(NightQuote(
                symbol=inst.symbol, name=inst.name, venue="lse_iob",
                price_usd=_round(price_usd, 4),
                price_krw=(
                    _round(price_usd * usdkrw / inst.ratio, 1)
                    if usdkrw and inst.ratio > 0.0 else None
                ),
                close_krw=close.close_krw, close_date=close.close_date, change_pct=None,
                cross_venue_diff_pct=None, fetched_at_utc=fetched,
                status=STATUS_STALE_LOCAL_CLOSE, blank_reason=stale[inst.symbol],
            ))
            continue
        if usdkrw is None:
            rows.append(NightQuote(
                symbol=inst.symbol, name=inst.name, venue="lse_iob",
                price_usd=_round(price_usd, 4), price_krw=None,
                close_krw=close.close_krw, close_date=close.close_date, change_pct=None,
                cross_venue_diff_pct=None, fetched_at_utc=fetched, status=STATUS_NO_FX,
                blank_reason="USD/KRW 환율 미확보 — 원화 환산·등락% 산출 불가.",
            ))
            continue
        price_krw = price_usd * usdkrw / inst.ratio
        rows.append(NightQuote(
            symbol=inst.symbol, name=inst.name, venue="lse_iob",
            price_usd=_round(price_usd, 4), price_krw=_round(price_krw, 1),
            close_krw=close.close_krw, close_date=close.close_date,
            change_pct=_round(_pct(price_krw, close.close_krw), 2),
            cross_venue_diff_pct=None, fetched_at_utc=fetched,
            status=STATUS_OK, blank_reason=None,
        ))
    return tuple(rows)


def _round(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 야간 공포·탐욕 합성 (순수 함수 — 재료·점수 전량 공개)
# ══════════════════════════════════════════════════════════════════════════════════════
#
# 왜 자체 합성인가: 한국 야간 시간대의 공포·탐욕 지수를 발행하는 무료 공개 소스가 없다(CNN 은
# 미국 정규장 기준). 그래서 **우리가 이미 관측하는 재료로 합성**하고, 대신 재료별 점수·가용
# 여부를 전부 공개해 블랙박스가 되지 않게 한다.
#
# 정규화 규약: 각 재료를 0~100 으로 옮긴 뒤 **가용한 것만 등가중 평균**한다(가중치 최적화는
# 표본 없이 하면 curve-fit 이므로 하지 않는다 — 등가중이 정직한 prior).
#
# ⚠️ 알려진 한계(표본 축적 후 개선): 등락% 재료는 ±3% 를 만점/영점으로 보는 **고정 스케일**이다.
# 지수(야간선물·ES/NQ)와 개별종목(perp·GDR)의 야간 변동폭은 원래 다르므로 개별종목 축이 더 쉽게
# 포화된다. 축별 스케일을 다르게 두려면 근거가 될 야간 변동폭 분포를 먼저 쌓아야 한다(그 전에
# 상수를 손으로 갈라놓는 것은 근거 없는 조정이다). 지금은 축 하나의 포화가 전체를 지배하지 않도록
# 등가중 평균으로 흡수한다.
CHANGE_FULL_SCALE_PCT = 3.0

# VIX 는 수준 자체가 심리다(등락이 아니라). 앵커 사이는 선형 보간, 밖은 클램프.
# 낮은 VIX = 탐욕, 높은 VIX = 공포(역방향 축).
VIX_ANCHORS: tuple[tuple[float, float], ...] = (
    (12.0, 90.0),   # 극단적 안도
    (15.0, 75.0),   # 탐욕
    (20.0, 50.0),   # 중립
    (25.0, 35.0),   # 위축
    (30.0, 20.0),   # 공포
)

# 라벨 경계(상한 배타). 대표님 지정: 0-25 공포 / 25-45 위축 / 45-55 중립 / 55-75 탐욕 / 75-100 과열.
FEAR_GREED_BANDS: tuple[tuple[float, str], ...] = (
    (25.0, "공포"),
    (45.0, "위축"),
    (55.0, "중립"),
    (75.0, "탐욕"),
    (100.0, "과열"),
)
UNKNOWN_LABEL = "판정불가"


def _clamp(value: float, low: float = 0.0, high: float = 100.0) -> float:
    return max(low, min(high, value))


def score_from_change_pct(pct: float | None) -> float | None:
    """등락%(→ 심리) 0~100 환산. 0% = 50, +full scale = 100, -full scale = 0, 밖은 클램프."""
    if pct is None or not math.isfinite(pct):
        return None
    return _clamp(50.0 + (pct / CHANGE_FULL_SCALE_PCT) * 50.0)


def score_from_vix(level: float | None) -> float | None:
    """VIX 수준 → 0~100(역방향). :data:`VIX_ANCHORS` 사이 선형 보간, 앵커 밖은 클램프."""
    if level is None or not math.isfinite(level) or level <= 0.0:
        return None
    if level <= VIX_ANCHORS[0][0]:
        return VIX_ANCHORS[0][1]
    for (x0, y0), (x1, y1) in pairwise(VIX_ANCHORS):
        if level <= x1:
            weight = (level - x0) / (x1 - x0)
            return _clamp(y0 + (y1 - y0) * weight)
    return VIX_ANCHORS[-1][1]


def fear_greed_label(score: float | None) -> str:
    if score is None or not math.isfinite(score):
        return UNKNOWN_LABEL
    for upper, label in FEAR_GREED_BANDS:
        if score < upper:
            return label
    return FEAR_GREED_BANDS[-1][1]


def _mean(values: Sequence[float]) -> float | None:
    return sum(values) / len(values) if values else None


# ── 재료 신선도 게이트 (2026-08-26 owner 지적 — "탐욕이 말이 안 된다" 실사고 환류) ────────────
# 이 게이지는 "**지금** 야간 심리"다. 관측 시각이 없거나 낡은 재료를 평균에 넣으면 옛 값이 방금
# 심리로 위장된다(실사고: 19일 낡은 분모로 +18.4% perp 등락이 게이지를 '탐욕'으로 견인).
#   · 등락형(선물·perp·미선물·GDR): 야간 창(18:00~익일 05:00, 11h)의 절반 근방인 6h 를 상한으로
#     — 같은 야간 세션 안의 관측만 재료로 인정한다(주말의 금요일 종가류가 걸러진다).
#   · 수준형(VIX): 변동성 레짐은 세션이 닫혀도 하루 안에서는 유효한 심리 수준이다 → 24h.
#   · 관측 시각 미제공 = 신선도 판정 불가 → 재료 제외(unknown 을 신선으로 강등하지 않는다).
FEAR_GREED_CHANGE_MAX_AGE_H = 6.0
FEAR_GREED_LEVEL_MAX_AGE_H = 24.0


def _observed_age_hours(observed_at_utc: str | None, now: datetime) -> float | None:
    """관측 시각 → 나이(시간). 파싱 불가 = None(판정 불가)."""
    if not observed_at_utc:
        return None
    try:
        observed = datetime.fromisoformat(observed_at_utc.replace("Z", "+00:00"))
    except ValueError:
        return None
    if observed.tzinfo is None:
        return None
    return (now.astimezone(UTC) - observed.astimezone(UTC)).total_seconds() / 3600.0


def _staleness_reason(
    observed_at_utc: str | None, *, now: datetime, max_age_h: float,
) -> str | None:
    """재료 제외 사유(신선하면 None). 나이를 숫자로 남겨 소비자가 검산할 수 있게 한다."""
    age = _observed_age_hours(observed_at_utc, now)
    if age is None:
        return "관측 시각 미제공 — 신선도 판정 불가로 재료 제외."
    if age > max_age_h:
        return f"관측 {age:.1f}h 전(허용 {max_age_h:g}h) — 낡은 값이라 재료 제외."
    return None


def _change_component(
    key: str, label: str, pct: float | None, *,
    detail_ok: str, detail_missing: str,
    observed_at_utc: str | None, exclusion: str | None,
) -> FearGreedComponent:
    score = score_from_change_pct(pct)
    if score is not None and exclusion is not None:
        # 값은 공개하되(blackbox 금지) 점수를 만들지 않는다 — 낡은 재료는 평균에 넣지 않는다.
        return FearGreedComponent(
            key=key, label=label, value=_round(pct, 3), unit="pct",
            score=None, available=False, detail=exclusion, observed_at_utc=observed_at_utc,
        )
    return FearGreedComponent(
        key=key, label=label, value=_round(pct, 3), unit="pct",
        score=_round(score, 1), available=score is not None,
        detail=(
            f"{detail_ok} (±{CHANGE_FULL_SCALE_PCT:g}% → 0~100 선형·클램프)"
            if score is not None else detail_missing
        ),
        observed_at_utc=observed_at_utc,
    )


def _vix_component(
    level: float | None, *, observed_at_utc: str | None, exclusion: str | None,
) -> FearGreedComponent:
    score = score_from_vix(level)
    if score is not None and exclusion is not None:
        return FearGreedComponent(
            key="vix", label="VIX 수준", value=_round(level, 2), unit="point",
            score=None, available=False, detail=exclusion, observed_at_utc=observed_at_utc,
        )
    return FearGreedComponent(
        key="vix", label="VIX 수준", value=_round(level, 2), unit="point",
        score=_round(score, 1), available=score is not None,
        detail=(
            "VIX 12→90 · 15→75 · 20→50 · 25→35 · 30→20 선형보간(역방향·클램프)"
            if score is not None else "VIX 미확보."
        ),
        observed_at_utc=observed_at_utc,
    )


def compose_fear_greed(
    *,
    night_futures_pct: float | None,
    tokenized_pcts: Sequence[float],
    us_futures_pcts: Sequence[float],
    vix_level: float | None,
    gdr_pcts: Sequence[float],
    night_futures_observed_at: str | None = None,
    night_futures_session: str | None = None,
    tokenized_observed_at: str | None = None,
    us_futures_observed_at: str | None = None,
    vix_observed_at: str | None = None,
    gdr_observed_at: str | None = None,
    now: datetime | None = None,
) -> FearGreedGauge:
    """야간 공포·탐욕 게이지 합성(순수). **신선한** 가용 재료만 등가중 평균하고 전 재료를 공개한다.

    재료가 하나도 없으면 점수 없이 ``blank_reason`` 만 낸다 — 0 이나 50 으로 강등하지 않는다
    (없는 것을 '중립'이라 부르면 화면이 거짓을 말한다).

    ``*_observed_at`` = 각 재료의 대표 관측 시각(여러 심볼 평균이면 **가장 오래된** 기여 시각).
    미제공/낡음이면 그 재료는 값만 공개되고 평균에서 빠진다(§신선도 게이트 주석).
    야간선물은 추가로 ``night_futures_session=OPEN`` 일 때만 재료다 — 세션 밖 값은 마지막
    세션 종가라 "지금 심리"가 아니다(응답에 시각 필드가 없어 나이를 세션으로 판정한다).
    """
    moment = now if now is not None else utc_now()
    tokenized_mean = _mean([p for p in tokenized_pcts if p is not None and math.isfinite(p)])
    us_mean = _mean([p for p in us_futures_pcts if p is not None and math.isfinite(p)])
    gdr_mean = _mean([p for p in gdr_pcts if p is not None and math.isfinite(p)])

    if night_futures_session is not None and night_futures_session != SESSION_OPEN:
        futures_exclusion: str | None = (
            "야간세션 미진행 — 마지막 세션 값이라 재료 제외(시세 표시는 유지)."
        )
    else:
        futures_exclusion = _staleness_reason(
            night_futures_observed_at, now=moment, max_age_h=FEAR_GREED_CHANGE_MAX_AGE_H,
        )
    components = (
        _change_component(
            "night_futures", "KRX 야간선물 등락", night_futures_pct,
            detail_ok="코스피200 야간선물 등락률",
            detail_missing="야간선물 시세 미확보(세션 밖 또는 조회 실패).",
            observed_at_utc=night_futures_observed_at, exclusion=futures_exclusion,
        ),
        _change_component(
            "tokenized_perp", "토큰화 perp 평균(정규장 종가 대비)", tokenized_mean,
            detail_ok="삼성전자·SK하이닉스 등 perp 원화환산가의 정규장 종가 대비 평균",
            detail_missing="토큰화 perp 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
            observed_at_utc=tokenized_observed_at,
            exclusion=_staleness_reason(
                tokenized_observed_at, now=moment, max_age_h=FEAR_GREED_CHANGE_MAX_AGE_H,
            ),
        ),
        _change_component(
            "us_futures", "미국 지수선물 평균(ES·NQ)", us_mean,
            detail_ok="ES/NQ 전일종가 대비 등락 평균",
            detail_missing="미국 지수선물 시세 미확보.",
            observed_at_utc=us_futures_observed_at,
            exclusion=_staleness_reason(
                us_futures_observed_at, now=moment, max_age_h=FEAR_GREED_CHANGE_MAX_AGE_H,
            ),
        ),
        _vix_component(
            vix_level, observed_at_utc=vix_observed_at,
            exclusion=_staleness_reason(
                vix_observed_at, now=moment, max_age_h=FEAR_GREED_LEVEL_MAX_AGE_H,
            ),
        ),
        _change_component(
            "gdr", "GDR 등락(정규장 종가 대비)", gdr_mean,
            detail_ok="런던 GDR 원화환산가의 정규장 종가 대비 등락",
            detail_missing="GDR 등락 산출 불가(시세·종가·환율 중 결손 또는 종가 낡음).",
            observed_at_utc=gdr_observed_at,
            exclusion=_staleness_reason(
                gdr_observed_at, now=moment, max_age_h=FEAR_GREED_CHANGE_MAX_AGE_H,
            ),
        ),
    )
    scores = [c.score for c in components if c.score is not None]
    if not scores:
        return FearGreedGauge(
            score=None, label=UNKNOWN_LABEL, available_count=0,
            component_count=len(components), components=components,
            blank_reason="가용 재료 0건 — 점수를 중립(50)으로 강등하지 않는다.",
        )
    score = round(sum(scores) / len(scores), 1)
    return FearGreedGauge(
        score=score, label=fear_greed_label(score), available_count=len(scores),
        component_count=len(components), components=components, blank_reason=None,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 라이브 fetch (기본 구현 — 테스트는 전부 주입 seam 을 쓴다)
# ══════════════════════════════════════════════════════════════════════════════════════

def fetch_binance_marks(symbols: Sequence[str]) -> dict[str, VenueMark]:
    """Binance USD-M perp 마크가격(심볼당 1콜). 한 심볼 실패가 나머지를 죽이지 않는다."""
    import httpx

    out: dict[str, VenueMark] = {}
    with httpx.Client(timeout=_HTTP_TIMEOUT_SEC, headers={"User-Agent": "Mozilla/5.0"}) as http:
        for symbol in symbols:
            try:
                response = http.get(BINANCE_PREMIUM_INDEX_URL, params={"symbol": symbol})
                response.raise_for_status()
                payload = response.json()
            except Exception as exc:
                log.debug("binance_mark_failed", extra={"symbol": symbol, "error": repr(exc)[:120]})
                continue
            out.update(parse_binance_premium_index(payload))
    return out


def fetch_hyperliquid_marks() -> dict[str, VenueMark]:
    """Hyperliquid ``xyz`` dex 전 자산 마크가격(1콜). 실패 → 빈 dict(호출자가 사유 표기)."""
    import httpx

    try:
        response = httpx.post(
            HYPERLIQUID_INFO_URL,
            json={"type": "metaAndAssetCtxs", "dex": HYPERLIQUID_XYZ_DEX},
            timeout=_HTTP_TIMEOUT_SEC,
            headers={"User-Agent": "Mozilla/5.0"},
        )
        response.raise_for_status()
        payload = response.json()
    except Exception as exc:
        log.debug("hyperliquid_marks_failed", extra={"error": repr(exc)[:120]})
        return {}
    return parse_hyperliquid_asset_ctxs(payload, fetched_at_utc=utc_now_iso())


def fetch_kis_night_futures(client: Any, contract: FuturesContract) -> NightFuturesQuote | None:
    """KRX 야간선물 1콜. 실패·신원 불일치 → ``None``(호출자가 사유를 표기).

    ⚠️ 모의(paper) 서버는 선물옵션 TR 을 제공하지 않는다 — quote-split prod 앱키(``KIS_QUOTE_*``,
    계좌 필드 없음)로만 응답이 온다. ``build_quote_client`` 가 그 네임스페이스를 1순위로 쓴다.
    """
    try:
        payload = client.query(
            tr_id=NIGHT_FUTURES_TR, path=NIGHT_FUTURES_PATH,
            params={"FID_COND_MRKT_DIV_CODE": NIGHT_MARKET_DIV, "FID_INPUT_ISCD": contract.code},
        )
    except Exception as exc:
        log.warning("kis night futures fetch failed: %s", type(exc).__name__)
        return None
    return parse_kis_night_futures(payload, contract=contract)


# ══════════════════════════════════════════════════════════════════════════════════════
# 8. Provider
# ══════════════════════════════════════════════════════════════════════════════════════

# Hyperliquid ``xyz`` dex 의 코스피200 perp — **KRX 야간선물이 아니다**(역외 파생). 교차참조로만.
INDEX_PERP_HL_NAME = "xyz:KR200"
INDEX_PERP_LABEL = "KOSPI200 perp(Hyperliquid xyz · 역외)"
INDEX_PERP_BASIS = "24시간 전 대비(prevDayPx)"


class NightMarketProvider:
    """야간 시장 축 1회 관측 조립기. 축별 실패 격리 + 라이브 fetch 주입 seam.

    ``yahoo_fetch`` 는 **필수 주입**이다 — Yahoo v8 chart meta 조회는 이미
    ``night_market.fetch_yahoo_quotes`` 가 SSOT 라 여기서 재구현하면 이원화된다.
    계약: ``yahoo_fetch(((심볼, 라벨), ...)) -> [{"symbol","current","prev_close",...}, ...]``.

    ``kis_client`` 가 없으면 야간선물 축만 blank 가 되고 나머지 축은 그대로 산다(격리).
    """

    def __init__(
        self,
        *,
        yahoo_fetch: Callable[[tuple[tuple[str, str], ...]], list[dict[str, Any]]],
        kis_client: Any = None,
        binance_fetch: Callable[[Sequence[str]], dict[str, VenueMark]] | None = None,
        hyperliquid_fetch: Callable[[], dict[str, VenueMark]] | None = None,
        kis_futures_fetch: (
            Callable[[Any, FuturesContract], NightFuturesQuote | None] | None
        ) = None,
        regular_close_fetch: (
            Callable[[Any, str, datetime], RegularClose | None] | None
        ) = None,
        observe_dir: str | Path | None = None,
        instruments: Sequence[TokenizedInstrument] = TOKENIZED_INSTRUMENTS,
        gdr_instruments: Sequence[GdrInstrument] = GDR_INSTRUMENTS,
    ) -> None:
        self._yahoo_fetch = yahoo_fetch
        self._kis_client = kis_client
        self._binance_fetch = binance_fetch if binance_fetch is not None else fetch_binance_marks
        self._hyperliquid_fetch = (
            hyperliquid_fetch if hyperliquid_fetch is not None else fetch_hyperliquid_marks
        )
        self._kis_futures_fetch = (
            kis_futures_fetch if kis_futures_fetch is not None else fetch_kis_night_futures
        )
        self._regular_close_fetch = regular_close_fetch
        self._observe_dir = observe_dir
        self._instruments = tuple(instruments)
        self._gdr_instruments = tuple(gdr_instruments)
        # 마지막 포착값(축·심볼 단위). owner 규율: *"마지막 포착된 값을 보여주고 그때 시각을 같이"*
        # — 이번 조회가 실패했다고 화면을 비우지 않는다. 값에 붙은 ``fetched_at_utc`` 가 그때의
        # 관측 시각 그대로라 나이는 드러난다(현재시각으로 갱신하면 옛 값이 방금 값으로 위장된다).
        self._last_binance: dict[str, VenueMark] = {}
        self._last_hyperliquid: dict[str, VenueMark] = {}
        self._last_yahoo: dict[str, dict[str, Any]] = {}
        self._last_futures: NightFuturesQuote | None = None
        self._last_closes: dict[str, RegularClose] = {}
        # 분모 신선도 상태(2026-08-26 실사고 — 19일 낡은 종가가 OK 로 통과):
        #   verified_for: KIS 일봉 재확인이 성공한 "기대 최종 거래일"(그 기대일 동안 KIS 가 돌려준
        #     최신 봉을 정본으로 신뢰 — 공휴일로 기대일이 실제보다 앞서도 재조회를 반복하지 않는다).
        #   refetch_attempt_at: 실패 시 무한 재시도 방지(90s TTL 마다 KIS 를 두드리지 않는다).
        self._close_verified_for: dict[str, str] = {}
        self._close_refetch_attempt_at: dict[str, datetime] = {}

    # -- 축별 fetch(각각 total wrapper — 한 축의 실패가 스냅샷을 죽이지 않는다) ------------
    def _marks(self) -> tuple[dict[str, VenueMark], dict[str, VenueMark]]:
        try:
            binance = self._binance_fetch([i.binance for i in self._instruments])
        except Exception as exc:
            log.debug("night_binance_axis_failed", extra={"error": repr(exc)[:120]})
            binance = {}
        try:
            hyperliquid = self._hyperliquid_fetch()
        except Exception as exc:
            log.debug("night_hyperliquid_axis_failed", extra={"error": repr(exc)[:120]})
            hyperliquid = {}
        # 심볼 단위 병합: 새로 온 것은 덮고, 이번에 안 온 심볼은 마지막 포착값을 유지한다.
        self._last_binance = {**self._last_binance, **binance}
        self._last_hyperliquid = {**self._last_hyperliquid, **hyperliquid}
        return self._last_binance, self._last_hyperliquid

    def _yahoo(self) -> dict[str, dict[str, Any]]:
        symbols: tuple[tuple[str, str], ...] = (
            (USDKRW_YAHOO_SYMBOL, "원/달러"),
            (VIX_YAHOO_SYMBOL, "VIX"),
            *[(g.yahoo, g.name) for g in self._gdr_instruments],
        )
        try:
            rows = self._yahoo_fetch(symbols)
        except Exception as exc:
            log.debug("night_yahoo_axis_failed", extra={"error": repr(exc)[:120]})
            rows = []
        fresh: dict[str, dict[str, Any]] = {}
        for row in rows or []:
            if isinstance(row, Mapping) and row.get("symbol"):
                fresh[str(row["symbol"])] = dict(row)
        # 심볼 단위 마지막 포착값 유지(환율 1회 실패로 원화 환산 전체가 꺼지지 않게).
        # 행에 실린 ``market_time_utc`` 가 그때의 거래소 시각이라 나이는 그대로 드러난다.
        self._last_yahoo = {**self._last_yahoo, **fresh}
        return self._last_yahoo

    def _futures(self, now: datetime) -> tuple[NightFuturesQuote | None, str | None]:
        if self._kis_client is None:
            return None, (
                "KIS quote 자격증명 부재 — KRX 야간선물 조회 불가"
                "(모의 서버는 선물 TR 미지원 · quote 전용 prod 앱키 필요)."
            )
        contract = near_month_futures_contract(now)
        try:
            quote = self._kis_futures_fetch(self._kis_client, contract)
        except Exception as exc:
            log.debug("night_futures_axis_failed", extra={"error": repr(exc)[:120]})
            quote = None
            reason = f"KRX 야간선물 조회 실패({type(exc).__name__})."
        else:
            reason = (
                f"KRX 야간선물({contract.code}·{contract.yyyymm}) 시세 없음 — 응답 공백이거나 "
                "요청 계약과 신원 불일치. 지수값으로 대체하지 않는다."
            )
        if quote is not None:
            self._last_futures = quote
            return quote, None
        # 마지막 포착값 유지 — 단 **같은 계약일 때만**. 롤오버 후 옛 월물을 그대로 내면 화면이
        # 조용히 다른 계약을 '야간선물'이라 부른다(신원 guard 를 캐시가 우회하면 안 된다).
        last = self._last_futures
        if last is not None and last.contract_code == contract.code:
            return last, None
        return None, reason

    # 재확인 실패(예외·빈 응답) 후 90s TTL 마다 KIS 를 두드리지 않기 위한 최소 간격.
    _CLOSE_REFETCH_MIN_GAP = timedelta(minutes=15)

    def _close_refetch_allowed(self, symbol: str, moment: datetime) -> bool:
        last = self._close_refetch_attempt_at.get(symbol)
        return last is None or (moment - last) >= self._CLOSE_REFETCH_MIN_GAP

    def _index_perp(self, hyperliquid: Mapping[str, VenueMark]) -> NightFuturesQuote | None:
        """역외 KOSPI200 perp — **KRX 야간선물이 아니다**. 라벨과 기준을 명시해 교차참조로만 낸다."""
        mark = hyperliquid.get(INDEX_PERP_HL_NAME)
        if mark is None:
            return None
        prev = mark.prev_day_px if mark.prev_day_px and mark.prev_day_px > 0.0 else None
        return NightFuturesQuote(
            contract_code=INDEX_PERP_HL_NAME, contract_name=INDEX_PERP_LABEL,
            market_div="hyperliquid", price=round(mark.price_usd, 3), base_price=prev,
            change=round(mark.price_usd - prev, 3) if prev else None,
            change_pct=_round(_pct(mark.price_usd, prev) if prev else None, 2),
            change_basis=INDEX_PERP_BASIS, last_trade_date=None,
            session_state=SESSION_OPEN,   # perp 은 24시간 거래(휴장 개념 없음)
            observed_at_utc=mark.fetched_at_utc or utc_now_iso(),
        )

    def snapshot(
        self,
        *,
        us_futures_pcts: Sequence[float] = (),
        us_futures_observed_at: str | None = None,
        now: datetime | None = None,
    ) -> NightMarketSnapshot:
        """야간 축 1회 관측. ``us_futures_pcts`` 는 이미 조회된 ES/NQ 등락(재조회 0)이고
        ``us_futures_observed_at`` 은 그 관측의 대표 시각(없으면 그 재료는 게이지에서 제외)."""
        moment = now if now is not None else utc_now()
        binance, hyperliquid = self._marks()
        yahoo = self._yahoo()

        fx_row = yahoo.get(USDKRW_YAHOO_SYMBOL) or {}
        usdkrw = _finite(fx_row.get("current"))
        fx_reason = None if usdkrw else "USD/KRW(KRW=X) 시세 미확보 — 원화 환산 보류."
        vix_row = yahoo.get(VIX_YAHOO_SYMBOL) or {}
        vix = _finite(vix_row.get("current"))

        # 종가는 종목당 1회만 읽는다(토큰화·GDR 이 같은 종목을 가리켜도 중복 IO 없음).
        # 분모 신선도: 보유 종가의 거래일이 기대 최종 거래일보다 낡으면 KIS 일봉으로 1회 재확인
        # 하고, 그래도 못 채우면 STALE 로 정직 표기 + 등락% 미산출(2026-08-26 실사고 재발 방지).
        wanted = dict.fromkeys(
            [i.symbol for i in self._instruments] + [g.symbol for g in self._gdr_instruments]
        )
        expected_close_date = expected_last_kr_trade_date(moment)
        closes: dict[str, RegularClose | None] = {}
        stale_closes: dict[str, str] = {}
        for symbol in wanted:
            close = _fresher_close(
                resolve_regular_close(self._observe_dir, symbol),
                self._last_closes.get(symbol),
            )
            outdated = close is None or (
                (close.close_date is None or close.close_date < expected_close_date)
                and self._close_verified_for.get(symbol) != expected_close_date
            )
            if (
                outdated
                and self._kis_client is not None
                and not is_kr_manage_session(moment)
                and self._close_refetch_allowed(symbol, moment)
            ):
                self._close_refetch_attempt_at[symbol] = moment
                try:
                    fetch = self._regular_close_fetch
                    fetched = (
                        fetch(self._kis_client, symbol, moment)
                        if fetch is not None
                        else fetch_kis_regular_close(self._kis_client, symbol, now=moment)
                    )
                except Exception as exc:
                    log.debug(
                        "night_regular_close_fetch_failed",
                        extra={"symbol": symbol, "error": repr(exc)[:120]},
                    )
                else:
                    if fetched is not None:
                        close = _fresher_close(fetched, close)
                        # KIS 일봉이 돌려준 최신 완결 봉 = 이 기대일 구간의 정본. 공휴일로
                        # 기대일이 실제 최종 거래일보다 앞서 있어도 재조회를 반복하지 않는다.
                        self._close_verified_for[symbol] = expected_close_date
            if close is not None:
                self._last_closes[symbol] = close
                if (
                    (close.close_date is None or close.close_date < expected_close_date)
                    and self._close_verified_for.get(symbol) != expected_close_date
                ):
                    stale_closes[symbol] = (
                        f"{symbol} 정규장 종가가 낡음(보유 {close.close_date or '날짜 미상'} < "
                        f"기대 최종 거래일 {expected_close_date} · KIS 재확인 실패/보류) — "
                        "낡은 분모로 등락%를 만들지 않는다."
                    )
            closes[symbol] = close
        tokenized = build_tokenized_rows(
            self._instruments, binance=binance, hyperliquid=hyperliquid,
            closes=closes, usdkrw=usdkrw, stale_closes=stale_closes,
        )
        gdr = build_gdr_rows(
            self._gdr_instruments,
            quotes={g.yahoo: _finite((yahoo.get(g.yahoo) or {}).get("current"))
                    for g in self._gdr_instruments},
            # Yahoo 는 **거래소 최종 체결시각**(``market_time_utc``)을 준다 — 조회 시각으로 덮으면
            # 26시간 전 런던 종가가 "방금 값"으로 위장된다(값과 나이는 항상 같이 간다).
            quote_times={
                g.yahoo: (yahoo.get(g.yahoo) or {}).get("market_time_utc")
                for g in self._gdr_instruments
            },
            closes=closes, usdkrw=usdkrw, stale_closes=stale_closes,
        )
        futures, futures_reason = self._futures(moment)
        gauge = compose_fear_greed(
            night_futures_pct=futures.change_pct if futures is not None else None,
            tokenized_pcts=[r.change_pct for r in tokenized if r.change_pct is not None],
            us_futures_pcts=list(us_futures_pcts),
            vix_level=vix,
            gdr_pcts=[r.change_pct for r in gdr if r.change_pct is not None],
            night_futures_observed_at=(
                futures.observed_at_utc if futures is not None else None
            ),
            # 게이트는 **지금** 세션 상태로 판정한다 — 캐시된 quote 의 세션 스탬프는 조회 당시다.
            night_futures_session=night_session_state(moment),
            tokenized_observed_at=oldest_observed_iso(
                r.fetched_at_utc for r in tokenized if r.change_pct is not None
            ),
            us_futures_observed_at=us_futures_observed_at,
            vix_observed_at=(
                vix_row.get("market_time_utc") if vix is not None else None
            ),
            gdr_observed_at=oldest_observed_iso(
                r.fetched_at_utc for r in gdr if r.change_pct is not None
            ),
            now=moment,
        )
        return NightMarketSnapshot(
            tokenized=tokenized, gdr=gdr, night_futures=futures,
            night_futures_blank_reason=futures_reason,
            index_perp=self._index_perp(hyperliquid), fear_greed=gauge,
            usdkrw=_round(usdkrw, 2), usdkrw_blank_reason=fx_reason,
            as_of=moment.astimezone(UTC).isoformat(),
        )


__all__ = [
    "BINANCE_PREMIUM_INDEX_URL",
    "CHANGE_FULL_SCALE_PCT",
    "FEAR_GREED_BANDS",
    "FEAR_GREED_CHANGE_MAX_AGE_H",
    "FEAR_GREED_LEVEL_MAX_AGE_H",
    "GDR_INSTRUMENTS",
    "HYPERLIQUID_INFO_URL",
    "HYPERLIQUID_XYZ_DEX",
    "INDEX_PERP_HL_NAME",
    "NIGHT_CHANGE_BASIS",
    "NIGHT_FUTURES_PATH",
    "NIGHT_FUTURES_TR",
    "NIGHT_MARKET_DIV",
    "NIGHT_MARKET_SCHEMA",
    "STATUS_NO_FX",
    "STATUS_NO_LOCAL_CLOSE",
    "STATUS_NO_QUOTE",
    "STATUS_OK",
    "STATUS_STALE_LOCAL_CLOSE",
    "TOKENIZED_INSTRUMENTS",
    "USDKRW_YAHOO_SYMBOL",
    "VIX_ANCHORS",
    "VIX_YAHOO_SYMBOL",
    "FearGreedComponent",
    "FearGreedGauge",
    "FuturesContract",
    "GdrInstrument",
    "NightFuturesQuote",
    "NightMarketProvider",
    "NightMarketSnapshot",
    "NightQuote",
    "RegularClose",
    "TokenizedInstrument",
    "VenueMark",
    "build_gdr_rows",
    "build_tokenized_rows",
    "compose_fear_greed",
    "expected_last_kr_trade_date",
    "fear_greed_label",
    "fetch_binance_marks",
    "fetch_hyperliquid_marks",
    "fetch_kis_night_futures",
    "fetch_kis_regular_close",
    "near_month_futures_code",
    "near_month_futures_contract",
    "night_session_state",
    "oldest_observed_iso",
    "parse_binance_premium_index",
    "parse_hyperliquid_asset_ctxs",
    "parse_kis_night_futures",
    "resolve_regular_close",
    "score_from_change_pct",
    "score_from_vix",
]
