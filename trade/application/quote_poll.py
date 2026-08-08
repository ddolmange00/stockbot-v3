"""시세 폴 루프(QL) — 데스크가 보는 종목의 현재가·전일 대비를 워커가 주기적으로 갱신한다.

owner 2026-08-05: *"종목들 현재시세·어제 장마감 대비 몇퍼 움직였는지 안 나오네"* + *"종목검색해서
나온 한 종목은 그 시간 실시간으로."*

**왜 워커인가**: 지금까지 현재가는 러너(observe 루프)가 만드는 ``marks.json`` 뿐이었고, 러너는 꺼져
있다(owner 의도 — 자동매매 비가동). 그래서 조회 화면이 통째로 비었다. 이 모듈은 **자동매매와 무관한
조회 기능**을 러너 없이 세우는 자리이며, 계정 없는 시세 전용 키(``KisQuoteOnlyConfig`` — 계좌 필드
자체가 없어 주문·잔고가 구조적으로 불가)만 쓴다.

**2단 폴**:
  · 기본 :data:`BASE_INTERVAL_SEC` (60초) — 관심종목 + 포폴 목표 + 보유(core/shadow). 상한
    :data:`MAX_TARGETS` (50). 초과분은 버리는 것이 아니라 **사유와 함께 기록**한다.
  · 활성 조회 :data:`ACTIVE_INTERVAL_SEC` (7초) — 데스크가 분석 화면에서 남긴 "보는 중" 마커의
    종목만. 화면을 닫으면 마커가 TTL(:data:`WATCH_TTL_SEC`, 2분)로 만료돼 자동 복귀한다
    (비열람 종목에 고빈도 콜을 쓰지 않는다).

**값은 응답 필드 그대로**: 전일 대비·대비율(``change``/``change_pct``)은 KIS 가 이미 계산해
주므로 재계산하지 않는다(``prdy_vrss``·``prdy_ctrt``, 부호는 ``prdy_vrss_sign`` — 원본이 절대값을
담는 경우가 있어 부호 코드로 확정한다. 형제 파서 ``kis_index_realtime``·``night_market`` 과 같은
규약). 기준가(``stck_sdpr``)로 교차검산해 어긋나면 **값을 고치지 않고 플래그**만 남긴다(정직).

**세션 표시 분모**: NXT 는 미장 PRE/AFTER 와 같이 **직전 완료 정규장 종가(``stck_sdpr``)** 대비
``session_change_pct`` 를 따로 싣는다. 장중 REGULAR 의 ``change_pct`` 와 같은 분모지만, 화면이
"정규장 종가 대비" 라고 말할 수 있게 필드를 명시한다. 기준가가 없으면 분모·% 를 비운다(날조 0).

**장외**: 세션 밖에서는 기본 폴을 돌리지 않는다(콜 0). 단 "보는 중" 종목은 고빈도로 갱신해
프리·NXT 가 비지 않게 한다. NXT 활동이 확인되면 ``session="NXT"`` + 전일 종가 대비, 없으면
``session="OFF_HOURS"`` 정적 종가로 말한다.

🔴 주문 경계: 이 모듈은 시세 TR 만 호출한다. 주문·잔고 클라이언트를 만들지 않고, 러너·kill·env 를
건드리지 않는다.
"""
from __future__ import annotations

import logging
from collections.abc import Callable, Container, Iterable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
from datetime import time as dt_time
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from trade.shared.paths import (
    quote_poll_path,
    quote_watch_dir,
)
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import ET, UsSessionPhase, us_session_phase
from trade.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from trade.shared.utils.time_utils import (
    is_kr_manage_session,
    utc_now,
)

logger = logging.getLogger(__name__)

QUOTE_POLL_SCHEMA_VERSION = "quote_poll.v1"

BASE_INTERVAL_SEC = 60.0     # 기본 폴 주기(관심·목표·보유)
ACTIVE_INTERVAL_SEC = 7.0    # "보는 중" 종목 주기(체감 실시간 — REST 한계 정직)
OFF_HOURS_ACTIVE_INTERVAL_SEC = 7.0   # 프리·애프터·NXT도 활성 종목은 체감 실시간
WATCH_TTL_SEC = 120.0        # "보는 중" 마커 수명(데스크가 30초마다 재발행)
MAX_TARGETS = 50             # 기본 폴 1회 대상 상한(rate limit 보수)
# 동시 고빈도 대상 상한(2026-08-05 교차검수 S2). 데스크는 화면 하나만 보는데 마커가 쌓이면
# 7초 주기 × N 으로 콜이 곱해진다 — 최신 요청 5건까지만 고빈도로 돌린다.
MAX_ACTIVE_WATCHES = 5
STALE_MULTIPLIER = 3         # age > 3×주기 = STALE 라벨(화면 판정 기준 SSOT)
# 이상치 대역(2026-08-05 교차검수 S2). KRX 일일 변동 한도는 ±30% 라 ±40% 를 넘는 "전일 대비"는
# 정상 시세가 아니라 파싱·기준가 오류(권리락 미반영 등)일 가능성이 높다. 값을 고치지 않고
# **INVALID 라벨**을 붙여 화면·프리필이 후보에서 빼게 한다(날조 0 · 침묵 0).
MAX_ABS_CHANGE_PCT = 40.0
MIN_PRICE = 1.0
MAX_PRICE = 100_000_000.0

_KR_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_KR_MARKET_DIV = "UN"  # KIS official unified KRX+NXT quote board
# 부호 코드(전 KIS 시세 TR 공통) — 형제 파서와 같은 집합. 미지 코드는 값 폐기(0 강등 금지).
_SIGN_UP = frozenset({"1", "2"})
_SIGN_FLAT = frozenset({"3"})
_SIGN_DOWN = frozenset({"4", "5"})
# 우선순위(상한 초과 시 남기는 순서) — 돈이 걸린 것부터.
_PRIORITY = {"HOLDING": 0, "TARGET": 1, "WATCHLIST": 2}
_KR_TZ = ZoneInfo("Asia/Seoul")
_NXT_OPEN, _NXT_CLOSE = dt_time(8, 0), dt_time(20, 0)
_US_CALENDAR = UsTradingCalendar()


@dataclass(frozen=True)
class QuoteTarget:
    symbol: str
    market: str          # KR | US
    source: str          # HOLDING | TARGET | WATCHLIST | ACTIVE_VIEW

    @property
    def key(self) -> tuple[str, str]:
        return (self.symbol, self.market)


@dataclass(frozen=True)
class Quote:
    """시세 1건. ``change_pct`` 는 **KIS 가 준 값**이고 우리가 계산한 값이 아니다."""

    symbol: str
    market: str
    price: float
    prev_close: float | None
    change: float | None
    change_pct: float | None
    currency: str
    asof_utc: str
    session: str                  # DAY | PRE | REGULAR | AFTER | NXT | CLOSED | OFF_HOURS
    source: str                   # 어떤 TR 에서 왔는지(진위 추적)
    consistency_flag: str | None = None  # 응답 %와 기준가 계산이 어긋날 때만
    session_prices: dict[str, float] = field(default_factory=dict)
    regular_close: float | None = None
    session_change_pct: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol, "market": self.market, "price": self.price,
            "prev_close": self.prev_close, "change": self.change,
            "change_pct": self.change_pct, "currency": self.currency,
            "asof_utc": self.asof_utc, "session": self.session, "source": self.source,
            "consistency_flag": self.consistency_flag,
            "session_prices": dict(self.session_prices),
            "regular_close": self.regular_close,
            "session_change_pct": self.session_change_pct,
        }


def is_us_regular_session(now: datetime | None = None) -> bool:
    """미장 정규장 여부 — **표시용 폴 게이트**다.

    집행 게이트가 아니다(미장 주문 경로는 이 술어를 쓰지 않는다). 공유 NYSE 달력과 ET
    세션 커널을 그대로 사용해 휴장일과 13:00 조기폐장을 평일 16:00으로 오인하지 않는다.
    """
    moment = now or utc_now()
    et_now = moment.astimezone(ET)
    trading_day = _US_CALENDAR.is_trading_day(et_now.date())
    return us_session_phase(
        moment,
        is_trading_day=trading_day,
        early_close=_US_CALENDAR.is_early_close_day(et_now.date()),
    ) is UsSessionPhase.REGULAR


def _number(raw: Any) -> float | None:
    try:
        value = float(str(raw).strip().replace(",", ""))
    except (TypeError, ValueError):
        return None
    return value if value == value and abs(value) != float("inf") else None


def _signed(magnitude: float | None, sign_code: str) -> float | None:
    """``prdy_vrss_sign`` 으로 부호 확정(원본이 절대값이어도 안전). 미지 코드 → None."""
    if magnitude is None:
        return None
    size = abs(magnitude)
    if sign_code in _SIGN_UP:
        return size
    if sign_code in _SIGN_DOWN:
        return -size
    if sign_code in _SIGN_FLAT:
        return 0.0
    return None


def parse_kr_quote(symbol: str, output: dict[str, Any], *, session: str, now_iso: str) -> Quote | None:
    """``FHKST01010100``(inquire-price) output → :class:`Quote`. 현재가 없으면 None(날조 0).

    필드는 2026-08-05 라이브 probe 로 확인한 것만 쓴다(``scripts/probe_kis_price_band.py`` 출력의
    80필드): ``stck_prpr``(현재가) · ``prdy_vrss``(전일 대비) · ``prdy_ctrt``(대비율) ·
    ``prdy_vrss_sign``(부호) · ``stck_sdpr``(기준가 = 전일 종가).
    """
    price = _number(output.get("stck_prpr"))
    if price is None or price <= 0:
        return None
    sign = str(output.get("prdy_vrss_sign", "")).strip()
    change = _signed(_number(output.get("prdy_vrss")), sign)
    change_pct = _signed(_number(output.get("prdy_ctrt")), sign)
    prev_close = _number(output.get("stck_sdpr"))
    flag = _consistency_flag(price, prev_close, change_pct)
    actual_session = session
    if session == "OFF_HOURS":
        try:
            local = datetime.fromisoformat(now_iso).astimezone(_KR_TZ)
        except ValueError:
            local = None
        traded = (_number(output.get("acml_vol")) or 0) > 0
        opened = (_number(output.get("stck_oprc")) or 0) > 0
        if (
            local is not None and local.weekday() < 5
            and _NXT_OPEN <= local.time().replace(tzinfo=None) < _NXT_CLOSE
            and traded and opened
        ):
            actual_session = "NXT"
    price_key = "REGULAR" if actual_session == "REGULAR" else (
        "NXT" if actual_session == "NXT" else "CLOSE"
    )
    # ``regular_close`` = 표시용 "직전 완료 정규장 종가" 분모.
    #   · REGULAR: 전일 종가(stck_sdpr) — 장중 전일 대비
    #   · NXT:     전일 종가(stck_sdpr) — 장전·야간 NXT 를 완료 정규장 종가와 비교(미장 PRE/AFTER 와 대칭)
    #   · OFF_HOURS(NXT 활동 없음): 응답 현재가 = 정적 완료 종가 그 자체
    # 기준가가 없으면 분모를 지어내지 않는다 → 화면이 "정규장 종가 미확보"로 말하게 둔다.
    regular_close: float | None
    session_change_pct: float | None
    if actual_session == "NXT":
        regular_close = prev_close if prev_close is not None and prev_close > 0 else None
        session_change_pct = (
            (price / regular_close - 1.0) * 100.0 if regular_close is not None else None
        )
    elif actual_session == "REGULAR":
        regular_close = prev_close if prev_close is not None and prev_close > 0 else None
        session_change_pct = change_pct
    else:
        # OFF_HOURS: 정적 종가. 세션 등락은 없다.
        regular_close = price
        session_change_pct = None
    return Quote(
        symbol=symbol, market="KR", price=price, prev_close=prev_close, change=change,
        change_pct=change_pct, currency="KRW", asof_utc=now_iso, session=actual_session,
        source="kis_inquire_price_unified_krx_nxt", consistency_flag=flag,
        session_prices={price_key: price},
        regular_close=regular_close,
        session_change_pct=session_change_pct,
    )


def _consistency_flag(
    price: float, prev_close: float | None, change_pct: float | None,
) -> str | None:
    """응답 %와 기준가 계산이 크게 어긋나면 사유. **값은 고치지 않는다**(응답이 권위).

    어긋남 자체가 정보다 — 기준가가 권리락 등으로 조정됐거나 필드 의미가 바뀐 신호일 수 있다.
    """
    if change_pct is None or prev_close is None or prev_close <= 0:
        return None
    computed = (price / prev_close - 1.0) * 100.0
    if abs(computed - change_pct) <= 0.15:  # 반올림·틱 오차 허용
        return None
    return (
        f"응답 등락률 {change_pct:.2f}% 와 기준가 계산 {computed:.2f}% 가 어긋남"
        f"(기준가 {prev_close:g}) — 응답 값을 그대로 표시합니다"
    )


def fetch_kr_quote(client: Any, symbol: str, *, session: str, now_iso: str) -> Quote | None:
    """국내 1종목 현재가(계정없는 quote 클라이언트). 실패는 None(로그) — 폴 전체를 죽이지 않는다."""
    try:
        payload = client.query(
            tr_id=client.config.tr_ids.price,
            path=_KR_PRICE_PATH,
            params={"FID_COND_MRKT_DIV_CODE": _KR_MARKET_DIV, "FID_INPUT_ISCD": symbol},
        )
    except Exception as exc:
        logger.info("quote poll KR %s failed: %r", symbol, exc)
        return None
    output = payload.get("output") if isinstance(payload, dict) else None
    if not isinstance(output, dict):
        return None
    return parse_kr_quote(symbol, output, session=session, now_iso=now_iso)


def fetch_us_quote_row(
    fetch_fn: Callable[[str], Any] | None, symbol: str, *, session: str, now_iso: str,
    prior: dict[str, Any] | None = None,
) -> Quote | None:
    """미장 1종목 — ``us_trade`` 의 기존 ``fetch_us_quote``(HHDFS00000300) 산출을 그대로 옮긴다.

    필드(``last``·``base``·``diff``·``rate``)는 그 모듈이 이미 실측·파싱한 것이라 여기서 다시
    해석하지 않는다(사본 금지). ``fetch_fn`` 미주입 = 미장 폴 비활성.
    """
    if fetch_fn is None:
        return None
    try:
        quote = fetch_fn(symbol)
    except Exception as exc:
        logger.info("quote poll US %s failed: %r", symbol, exc)
        return None
    if quote is None:
        return None
    last = _number(getattr(quote, "last", None))
    if last is None or last <= 0:
        return None
    actual_session = str(getattr(quote, "session", None) or session).upper()
    change = _number(getattr(quote, "diff", None))
    base = _number(getattr(quote, "base", None))
    if (base is None or base <= 0) and change is not None:
        base = last - change
    # One observation carries only prices re-verified in THIS fetch.  Copying the prior
    # dictionary retained yesterday's DAY/PRE/AFTER values without dates and made a stale
    # session ladder look current after midnight/restart.
    prices: dict[str, float] = {}
    supplied_prices = getattr(quote, "session_prices", None)
    if isinstance(supplied_prices, dict):
        prices.update({
            str(key).upper(): float(value) for key, value in supplied_prices.items()
            if isinstance(value, (int, float)) and not isinstance(value, bool) and value > 0
        })
    if actual_session in {"DAY", "PRE", "REGULAR", "AFTER"}:
        prices[actual_session] = last
    regular_close = _number(getattr(quote, "regular_close", None))
    session_change_pct: float | None = None
    # 정규장 밖의 가격은 모두 가장 최근 정규장 종가와 비교한다. KIS ``diff/rate`` 또는
    # ``base`` 는 조회 TR/세션에 따라 기준 의미가 달라질 수 있으므로 DAY/PRE/AFTER 표시 기준으로
    # 재사용하지 않는다. 정규장만 공식 전일 대비 값을 그대로 보존한다.
    if actual_session in {"DAY", "PRE", "AFTER"} and regular_close is not None:
        session_change_pct = (last / regular_close - 1.0) * 100.0
    return Quote(
        symbol=symbol, market="US", price=last, prev_close=base,
        change=change,
        change_pct=_number(getattr(quote, "rate", None)),
        currency="USD", asof_utc=now_iso, session=actual_session,
        source=("kis_overseas_day_minute" if actual_session == "DAY"
                else "kis_overseas_session_trade"),
        session_prices=prices, regular_close=regular_close,
        session_change_pct=session_change_pct,
    )


# ── "보는 중" 마커 ───────────────────────────────────────────────────────────


def write_watch_marker(
    state_dir: str | Path | None, symbol: str, market: str = "KR",
    *, now: datetime | None = None,
) -> Path:
    """데스크가 분석 화면을 여는 동안 남기는 마커(TTL :data:`WATCH_TTL_SEC`).

    파일명이 ``<market>_<symbol>.json`` 이라 같은 종목을 다시 열어도 마커가 늘지 않는다(재발행 =
    같은 파일 덮어쓰기 = TTL 연장).
    """
    code = str(symbol).strip().upper()
    board = str(market or "KR").strip().upper()
    if board not in {"KR", "US"} or not code.replace(".", "").replace("-", "").isalnum():
        raise ValueError(f"unsafe quote watch target: {market!r}/{symbol!r}")
    path = quote_watch_dir(state_dir) / f"{board}_{code}.json"
    write_json(path, {
        "symbol": code, "market": board,
        "requested_at_utc": (now or utc_now()).isoformat(),
        "ttl_sec": WATCH_TTL_SEC,
    })
    return path


def load_active_watches(
    state_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    known_symbols: Container[str] | None = None,
    limit: int = MAX_ACTIVE_WATCHES,
) -> list[QuoteTarget]:
    """살아 있는 "보는 중" 마커 → 대상. 만료 마커는 지운다(디렉토리가 무한히 자라지 않게).

    두 겹의 방어(2026-08-05 교차검수 S2):
      · ``known_symbols`` 를 주면 **마스터에 없는 심볼은 폴하지 않는다** — 임의 문자열 마커로
        브로커에 무의미한 고빈도 콜을 유도하는 경로를 막는다(마커는 그대로 두고 대상에서만 뺀다).
      · 동시 고빈도 대상은 ``limit`` 건까지. 초과분은 **요청이 최신인 순**으로 남기고 나머지는
        사유와 함께 버린다(조용히 사라지지 않게 로그).
    """
    directory = quote_watch_dir(state_dir)
    if not directory.is_dir():
        return []
    moment = now or utc_now()
    dated: list[tuple[datetime, QuoteTarget]] = []
    for path in sorted(directory.glob("*.json")):
        try:
            raw = read_json_or_none(path)
        except JSON_STATE_READ_ERRORS:
            raw = None
        if not isinstance(raw, dict):
            path.unlink(missing_ok=True)
            continue
        stamp = str(raw.get("requested_at_utc") or "")
        try:
            requested = datetime.fromisoformat(stamp)
        except ValueError:
            path.unlink(missing_ok=True)
            continue
        if requested.tzinfo is None:
            requested = requested.replace(tzinfo=UTC)
        ttl = float(raw.get("ttl_sec") or WATCH_TTL_SEC)
        if (moment - requested).total_seconds() > ttl:
            path.unlink(missing_ok=True)   # 화면을 닫으면 자동 복귀
            continue
        symbol = str(raw.get("symbol") or "").strip().upper()
        market = str(raw.get("market") or "KR").strip().upper()
        if not symbol:
            continue
        if known_symbols is not None and market == "KR" and symbol not in known_symbols:
            logger.info("quote watch %s skipped — 종목 마스터에 없는 심볼", symbol)
            continue
        dated.append((requested, QuoteTarget(symbol, market, "ACTIVE_VIEW")))
    dated.sort(key=lambda row: row[0], reverse=True)   # 최신 요청 우선
    if len(dated) > max(0, limit):
        dropped = [item.symbol for _stamp, item in dated[limit:]]
        logger.info("quote watch 상한 %d 초과 — 제외 %s", limit, ", ".join(dropped[:8]))
    return [item for _stamp, item in dated[:max(0, limit)]]


# ── 대상 수집 ────────────────────────────────────────────────────────────────


def collect_targets(
    *,
    holdings: Iterable[str] = (),
    targets: Iterable[str] = (),
    watchlist: Iterable[str] = (),
    active: Sequence[QuoteTarget] = (),
    limit: int = MAX_TARGETS,
) -> tuple[list[QuoteTarget], list[str]]:
    """(폴 대상, 제외 사유). 중복 제거 + 우선순위(보유 > 목표 > 관심) + 상한.

    상한 초과분은 조용히 사라지지 않는다 — 몇 건이 왜 빠졌는지 사유로 남겨 화면이 말할 수 있게 한다.
    "보는 중" 종목은 별도 고빈도 폴이라 여기 상한을 소비하지 않는다.
    """
    ordered: dict[tuple[str, str], QuoteTarget] = {}
    for source, symbols in (("HOLDING", holdings), ("TARGET", targets), ("WATCHLIST", watchlist)):
        for raw in symbols:
            code = str(raw or "").strip().upper()
            if not code:
                continue
            item = QuoteTarget(code, "KR", source)
            current = ordered.get(item.key)
            if current is None or _PRIORITY[source] < _PRIORITY.get(current.source, 9):
                ordered[item.key] = item
    for watch in active:  # 활성 조회 종목은 기본 폴에서 제외(고빈도 경로가 따로 갱신)
        ordered.pop(watch.key, None)
    ranked = sorted(ordered.values(), key=lambda item: (_PRIORITY.get(item.source, 9), item.symbol))
    kept, dropped = ranked[:limit], ranked[limit:]
    reasons: list[str] = []
    if dropped:
        reasons.append(
            f"대상 {len(ranked)}건 중 상한 {limit}건만 폴했습니다 — 제외 {len(dropped)}건"
            f"(우선순위 보유>목표>관심): {', '.join(item.symbol for item in dropped[:8])}"
            + (" 외" if len(dropped) > 8 else "")
        )
    return kept, reasons


# ── 폴 1회 ───────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class QuotePollResult:
    fetched: int
    attempted: int
    active: int
    skipped_reasons: tuple[str, ...]
    kr_session: bool
    us_session: bool


def poll_once(
    *,
    state_dir: str | Path | None = None,
    kr_client: Any | None = None,
    us_fetch_fn: Callable[[str], Any] | None = None,
    holdings: Iterable[str] = (),
    targets: Iterable[str] = (),
    watchlist: Iterable[str] = (),
    include_base: bool = True,
    known_symbols: Container[str] | None = None,
    now: datetime | None = None,
    throttle_fn: Callable[[], None] | None = None,
) -> QuotePollResult:
    """대상 폴 1회 + ``quote_poll.json`` 갱신(부분 갱신 — 못 받은 종목은 이전 값 유지).

    ``include_base=False`` = 활성 조회 종목만 갱신하는 고빈도 틱. 값을 못 받은 종목의 옛 값을
    지우지 않는 이유: 화면이 "N분 전 시세"라고 말할 수 있어야 하고(신선도는 asof 로 판정), 빈칸은
    "값이 없다"는 잘못된 사실을 만든다.
    """
    moment = now or utc_now()
    now_iso = moment.isoformat()
    kr_open = is_kr_manage_session(moment)
    us_open = is_us_regular_session(moment)
    active = load_active_watches(state_dir, now=moment, known_symbols=known_symbols)

    selected: list[QuoteTarget] = list(active)
    reasons: list[str] = []
    if include_base and (kr_open or us_open):
        base_targets, base_reasons = collect_targets(
            holdings=holdings, targets=targets, watchlist=watchlist, active=active,
        )
        selected.extend(base_targets)
        reasons.extend(base_reasons)
    elif include_base:
        reasons.append("장외 시간이라 기본 폴을 돌리지 않았습니다(활성 조회 종목만 갱신).")

    existing = read_quotes(state_dir)
    quotes: dict[str, dict[str, Any]] = dict(existing.get("quotes") or {})
    fetched = 0
    for item in selected:
        session = "REGULAR" if (item.market == "KR" and kr_open) or (
            item.market == "US" and us_open
        ) else "OFF_HOURS"
        if throttle_fn is not None:
            throttle_fn()
        quote = (
            fetch_kr_quote(kr_client, item.symbol, session=session, now_iso=now_iso)
            if item.market == "KR" and kr_client is not None
            else fetch_us_quote_row(
                us_fetch_fn, item.symbol, session=session, now_iso=now_iso,
                prior=quotes.get(f"{item.market}_{item.symbol}"),
            )
        )
        if quote is None:
            continue
        row = quote.to_dict()
        row["poll_source"] = item.source
        quotes[f"{item.market}_{item.symbol}"] = row
        fetched += 1

    write_json(quote_poll_path(state_dir), {
        "schema_version": QUOTE_POLL_SCHEMA_VERSION,
        "generated_at_utc": now_iso,
        "producer": "stock_analysis_worker.quote_poll",
        "session": {"kr_open": kr_open, "us_open": us_open},
        "poll": {
            "attempted": len(selected), "fetched": fetched, "active_view": len(active),
            "base_interval_sec": BASE_INTERVAL_SEC, "active_interval_sec": ACTIVE_INTERVAL_SEC,
            "stale_multiplier": STALE_MULTIPLIER,
            "skipped_reasons": reasons,
        },
        "quotes": quotes,
    })
    return QuotePollResult(
        fetched=fetched, attempted=len(selected), active=len(active),
        skipped_reasons=tuple(reasons), kr_session=kr_open, us_session=us_open,
    )


def read_quotes(state_dir: str | Path | None = None) -> dict[str, Any]:
    """``quote_poll.json`` 판독(부재·손상 = 빈 문서 + 사유). 표면과 폴이 같은 판독기를 쓴다."""
    try:
        raw = read_json_or_none(quote_poll_path(state_dir))
    except JSON_STATE_READ_ERRORS as exc:
        return {"quotes": {}, "blank_reason": f"시세 파일 판독 불가({type(exc).__name__})"}
    if not isinstance(raw, dict) or raw.get("schema_version") != QUOTE_POLL_SCHEMA_VERSION:
        return {
            "quotes": {},
            "blank_reason": (
                "시세 폴 산출이 아직 없습니다 — 분석 워커가 뜨면 관심종목·보유·목표부터 채워집니다."
                if raw is None else "시세 파일 스키마가 맞지 않습니다(구 버전)."
            ),
        }
    return raw


def quotes_snapshot(
    state_dir: str | Path | None = None, *, now: datetime | None = None,
) -> dict[str, Any]:
    """화면용 투영 — 각 행에 나이(초)와 STALE 여부를 붙인다(신선도 판정 SSOT).

    판정 기준은 그 값이 **어느 폴에서 왔는지**를 따른다: 활성 조회 값은 7초 주기라 21초면 낡았고,
    기본 폴 값은 60초 주기라 180초까지는 정상이다.
    """
    document = read_quotes(state_dir)
    moment = now or utc_now()
    rows: dict[str, Any] = {}
    for key, row in (document.get("quotes") or {}).items():
        if not isinstance(row, dict):
            continue
        asof = str(row.get("asof_utc") or "")
        age: float | None = None
        try:
            stamp = datetime.fromisoformat(asof)
            if stamp.tzinfo is None:
                stamp = stamp.replace(tzinfo=UTC)
            age = (moment - stamp).total_seconds()
        except ValueError:
            age = None
        interval = (
            ACTIVE_INTERVAL_SEC if row.get("poll_source") == "ACTIVE_VIEW" else BASE_INTERVAL_SEC
        )
        rows[key] = {
            **row,
            "age_sec": None if age is None else round(age, 1),
            "stale": True if age is None else age > interval * STALE_MULTIPLIER,
            **_validity(row),
        }
    return {
        "quotes": rows,
        "session": document.get("session") or {},
        "poll": document.get("poll") or {},
        "generated_at_utc": document.get("generated_at_utc"),
        "blank_reason": document.get("blank_reason"),
    }


def quote_marks_snapshot(
    state_dir: str | Path | None = None, *, now: datetime | None = None,
) -> dict[str, dict[str, Any]]:
    """유효한 KR 폴 시세를 surface ``marks`` 형상으로 투영한다.

    US 시세는 통화·세션 의미가 다른 별도 workspace 소비 경로를 유지한다. 이상치 판정을 통과하지
    못한 값도 현재가 보강에 쓰지 않는다. 이 함수는 quote 파일을 읽기만 하며 ``marks.json`` 을
    덮어쓰지 않으므로 observe runtime writer와 소유권이 충돌하지 않는다.
    """
    rows = quotes_snapshot(state_dir, now=now).get("quotes") or {}
    out: dict[str, dict[str, Any]] = {}
    for row in rows.values():
        if not isinstance(row, dict) or row.get("market") != "KR" or row.get("valid") is not True:
            continue
        symbol = str(row.get("symbol") or "").strip()
        price = row.get("price")
        if not symbol or not isinstance(price, (int, float)) or isinstance(price, bool):
            continue
        age_sec = row.get("age_sec")
        out[symbol] = {
            "price": float(price),
            "asof": row.get("asof_utc") if isinstance(row.get("asof_utc"), str) else None,
            "age_minutes": (
                round(float(age_sec) / 60.0, 3)
                if isinstance(age_sec, (int, float)) and not isinstance(age_sec, bool)
                else None
            ),
            "stale": bool(row.get("stale")),
            "source": "quote_poll",
        }
    return out


def _validity(row: dict[str, Any]) -> dict[str, Any]:
    """시세 1행의 대역 검증 → ``{valid, invalid_reason}``. **값은 고치지 않는다**(라벨만).

    쓰이는 곳이 둘이라 판독 투영이 소유한다: 화면이 이상치를 빨간 값으로 그대로 보여주지 않게,
    그리고 편입 프리필이 이상치를 목표가 후보 계산의 기준으로 쓰지 않게.
    """
    price = row.get("price")
    change_pct = row.get("change_pct")
    if not isinstance(price, (int, float)) or isinstance(price, bool):
        return {"valid": False, "invalid_reason": "현재가가 숫자가 아닙니다"}
    if not (MIN_PRICE <= float(price) <= MAX_PRICE):
        return {"valid": False,
                "invalid_reason": f"현재가 {price:g} 가 정상 대역을 벗어났습니다"}
    if (isinstance(change_pct, (int, float)) and not isinstance(change_pct, bool)
            and abs(float(change_pct)) > MAX_ABS_CHANGE_PCT):
        return {"valid": False,
                "invalid_reason": (
                    f"전일 대비 {change_pct:+.2f}% 가 일일 변동 한도(±30%)를 크게 벗어났습니다 "
                    "— 기준가·파싱 오류 의심이라 후보에서 제외합니다"
                )}
    return {"valid": True, "invalid_reason": None}


def next_due(last_run: float | None, interval_sec: float, *, monotonic: float) -> bool:
    """폴 주기 도래 여부(워커 틱이 매번 부르는 값싼 시계 검사)."""
    return last_run is None or (monotonic - last_run) >= interval_sec


def stale_after_sec(poll_source: str | None) -> float:
    """그 값의 STALE 임계(초) — 화면·테스트가 같은 상수를 본다."""
    interval = ACTIVE_INTERVAL_SEC if poll_source == "ACTIVE_VIEW" else BASE_INTERVAL_SEC
    return interval * STALE_MULTIPLIER


__all__ = [
    "ACTIVE_INTERVAL_SEC",
    "BASE_INTERVAL_SEC",
    "MAX_ABS_CHANGE_PCT",
    "MAX_ACTIVE_WATCHES",
    "MAX_TARGETS",
    "OFF_HOURS_ACTIVE_INTERVAL_SEC",
    "QUOTE_POLL_SCHEMA_VERSION",
    "STALE_MULTIPLIER",
    "WATCH_TTL_SEC",
    "Quote",
    "QuotePollResult",
    "QuoteTarget",
    "collect_targets",
    "fetch_kr_quote",
    "fetch_us_quote_row",
    "is_us_regular_session",
    "load_active_watches",
    "next_due",
    "parse_kr_quote",
    "poll_once",
    "quote_marks_snapshot",
    "quotes_snapshot",
    "read_quotes",
    "stale_after_sec",
    "write_watch_marker",
]
