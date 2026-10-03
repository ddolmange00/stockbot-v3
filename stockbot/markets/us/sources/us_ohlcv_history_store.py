"""US per-date 전유니버스 OHLCV 원장 — 스캔이 이미 받은 벌크 봉의 write-through 영속층.

문제(2026-08-23 실사): US 스캔은 매 세션 yfinance 벌크로 전 유니버스(~6.2k 심볼) 2y 일봉을
받아 **메모리에서만** 쓰고 버린다. 그래서 ①그 스캔이 무엇을 보고 판단했는지 사후 재현이 불가하고
②forward 측정(스코어카드 US 정산·횡단면 rank-IC)이 과거 종가를 되찾을 경로가 없으며 ③오프라인
횡단면 스크린이 매번 재다운로드에 묶인다. KR 은 같은 역할을
``data/state/market_ohlcv_history/KR_YYYYMMDD.json``
(:class:`trade.observe.providers.krx_ohlcv_cache.MarketOhlcvCache`)이 맡는다 — 이 모듈이 그 US
자매다. 파일 스키마와 판독 계약(``load_cached_trading_days``/``history_fetch``)을 KR 과 같게 둔다.

KR 과의 **의도적 비대칭 2가지**:

1. **네트워크 0** — KR 캐시는 결측 날짜를 스스로 per-date 벌크로 fetch 하지만, 이 store 는
   수집기가 이미 받은 2y 벌크를 **write-through** 할 뿐이다. fetch 콜러블 자체가 없다(생산자 =
   ``us_market_daily.collect_us_market_daily`` 한 곳 — STR-25 S4 전에는 US 스캔). 따라서 이 모듈이
   수집기의 네트워크 예산을 늘리지 않는다.
2. **불변 원장** — 이미 있는 날짜 파일은 다시 쓰지 않는다. 첫 실행이 2y 백필을 한 번에 만들고
   그 뒤로는 새 완료 세션 1개씩 증분된다. 재작성이 없으므로 "그때 무엇을 봤나"가 사후에 바뀌지
   않는다(측정의 전제).

**PIT**: ``latest_completed`` (``us_market_clock.latest_completed_session`` — us_gates 의 look-ahead
컷과 **같은 값**) 이후 날짜는 절대 쓰지 않는다. 미완료 당일 봉을 완료봉으로 영구 동결하면 D+1 의
모든 소비자가 오염된다(KR ``krx_ohlcv_cache`` F-B 동형). 날짜 축은 :class:`UsTradingCalendar` 가
소유한다 — 캘린더가 거래일로 인정하지 않는 날짜의 봉은 저장하지 않는다(유령 세션 방지).

**정직성**: 어떤 심볼이 그 날짜에 없으면(상장 전·yfinance 결측·stale tail) 그 파일에서 **그냥
없다**. 0 이나 직전 종가로 채우지 않는다. envelope 에 ``source``/``fetched_at``/실제 심볼 수/
요청 심볼 수를 각인하므로 커버리지가 낮은 날은 낮은 날로 읽힌다.

**심볼 키 = canonical 상장 심볼**(``UsSymbol.symbol``, 예 ``BRK.A``)이다. yfinance 조회 키
(``BRK-A``)가 아니라 candidate/analysis/scorecard 가 쓰는 축과 같은 축이어야 정산이 붙는다.

⚠️ **조정기준(adjustment basis) 잔여 위험**: yfinance ``auto_adjust=True`` 는 **fetch 시점 기준**
분할·배당 조정가다. 오래된 날짜 파일은 백필 당시 기준으로 굳고, 그 뒤 분할이 나면 이후에 쓰인
날짜 파일은 새 기준으로 쓰인다 — 한 심볼의 series 를 그 경계에서 이어 붙이면 분할만큼의 점프가
생긴다. 그래서 각 파일이 ``fetched_at``(= 그 파일의 조정기준)을 각인한다. 소비자가 긴 창을 쓸
때는 이 필드를 비교해야 하며, 이 store 는 값을 소급 수정하지 않는다(불변 원장).

**따라서 이 원장의 값 소비자는 corporate-action 가드를 스스로 가져야 한다**(2026-08-23 quant 감사
A1): 모멘텀은 :func:`us_trade.strategy.us_core_screen.has_corporate_action_jump`(인접 세션 로그수익
|Δ| ≥ 0.4 → 창 omit), 스코어카드 US 정산은 |signed_return| 임계 격리
(``trade.application.external_context_features``)가 담당한다. 판독 API 자체는 원장을 있는 그대로
돌려준다 — 판독층이 값을 지우면 "무엇이 저장돼 있었나"를 사후에 확인할 수 없기 때문이다.

**커버리지 floor**: 요청 심볼 수 대비 실제 행 수가 :data:`MIN_ROW_COVERAGE` 미만인 날짜는 파일을
**만들지 않는다**(``dates_deferred_low_coverage``). 불변 원장이라 열화 패스가 만든 희박한 파일이
그 날짜를 영구히 점유해, 나중에 깨끗한 패스가 와도 채울 수 없기 때문이다(감사 A7).
"""
from __future__ import annotations

import logging
import math
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime
from pathlib import Path

from stockbot.market_data.bar_integrity import daily_series_integrity
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.shared.contracts.bar_integrity import (
    PRICE_BASES,
    PRICE_BASIS_ADJUSTED,
    PRICE_BASIS_UNKNOWN,
    BarIntegrity,
)
from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json

logger = logging.getLogger(__name__)

# v2(W3-T6): envelope 에 ``price_basis`` 를 각인한다. v1 파일에는 그 필드가 **없고**, 없는 것을
# "adjusted 였겠지"로 읽으면 그 순간 거짓이 된다 — 판독기는 v1 을 ``PRICE_BASIS_UNKNOWN`` 으로
# 돌려주고, 그 미상이 창을 가로지르면 :class:`BarIntegrity` 가 UNKNOWN 을 낸다(COMPLETE 강등 금지).
STORE_VERSION = 2
STORE_SOURCE = "yfinance"
STORE_PREFIX = "US"
# 이 원장의 값 기준. 생산자는 ``yf_bar_provider``(``auto_adjust=True`` — 그 파일 53 행)뿐이므로
# 조정가가 사실이다. 다른 기준의 소스를 붙이면 생성자 인자로 바꿔 각인한다(추정 금지).
STORE_PRICE_BASIS = PRICE_BASIS_ADJUSTED

# 한 번에 메모리로 pivot 하는 날짜 수. 전 유니버스 × 전체 2y 를 한 번에 pivot 하면 백필 첫
# 실행에서 수백 MB 가 뜨므로(6.2k 심볼 × ~500 세션 = ~3.1M 행) 날짜를 나눠 처리한다. 대신 벌크를
# 청크 수만큼 재순회하므로(집합 조회) 청크가 너무 작으면 CPU 가 늘어난다 — 60 = 메모리 ~수십 MB,
# 정상 상태(결측 1일)는 청크 1개 = 1회 순회.
_DEFAULT_CHUNK_DATES = 60

# 날짜 파일 생성 최소 커버리지 = 그 패스가 요청한 심볼 수 대비 실제 행 수(감사 A7ⓑ).
#
# 왜 필요한가: 이 원장은 **불변**이다. yfinance 열화 패스(실측 2026-08-18: 6,174 요청 중 stale
# 6,143 · 정상 행 31)가 만든 파일이 그 날짜를 영구히 점유하면, 다음 깨끗한 패스는 그 날짜를
# "이미 있음"으로 건너뛰어 **그 세션의 횡단면이 영구히 31 종목으로 굳는다**. 파일을 아예 만들지
# 않으면 다음 패스가 같은 날짜를 결측으로 보고 마저 채운다(복구 가능).
#
# 0.5 = "요청의 절반도 못 받았으면 그건 그날의 횡단면이 아니라 사고다"라는 판정선이다. 정상 패스는
# 상장폐지·신규상장·거래정지를 감안해도 0.9 대가 나오므로(원장 실측 대상) 이 하한이 정상을 막지
# 않는다. ``requested_symbols`` 를 모르면(None) 분모가 없어 floor 를 적용하지 않는다.
MIN_ROW_COVERAGE = 0.5


@dataclass(frozen=True)
class UsHistoryWriteResult:
    """write-through 1회의 결과 — 전부 "무엇이 왜 안 쓰였나"까지 세는 관측값."""

    dates_written: int = 0            # 새로 만든 날짜 파일
    dates_existing: int = 0           # 이미 있어 건너뛴 날짜(불변 원장)
    dates_empty: int = 0              # 거래일이나 벌크에 행이 0 → 파일 생성 안 함(데이터 공백)
    dates_deferred: int = 0           # max_backfill_dates 상한에 걸려 이번엔 미룬 날짜
    # 커버리지 floor 미달로 이번 패스가 만들지 않은 날짜(감사 A7ⓑ). ``dates_deferred`` 와 단위를
    # 나눈다 — 하나는 "예산 때문에 미룸", 이쪽은 "이 패스의 데이터가 그 날짜를 대표하지 못함"이다.
    dates_deferred_low_coverage: int = 0
    rows_written: int = 0             # 새로 쓴 파일들의 심볼 행 합계
    symbols_with_forming_bar: int = 0  # 마지막 봉이 완료 세션 이후(미완료 당일 봉) — PIT 로 제외됨

    def as_counts(self) -> dict[str, int]:
        """요약/로그용 평면 dict(스캔 summary 에 그대로 실린다)."""
        return {
            "dates_written": self.dates_written,
            "dates_existing": self.dates_existing,
            "dates_empty": self.dates_empty,
            "dates_deferred": self.dates_deferred,
            "dates_deferred_low_coverage": self.dates_deferred_low_coverage,
            "rows_written": self.rows_written,
            "symbols_with_forming_bar": self.symbols_with_forming_bar,
        }


def _bar_to_ohlcv(bar: DailyBar) -> list[float] | None:
    """DailyBar → [o,h,l,c,v]. 전값 finite ∧ OHLC>0 ∧ volume>=0 아니면 None(honest skip).

    KR ``krx_ohlcv_cache._row_to_ohlcv`` 와 같은 유효성 게이트다. yf 어댑터가 이미 같은 검사를
    하지만 쓰기 경계에서 한 번 더 본다 — 원장에 깨진 행이 영구 동결되는 것이 결측보다 나쁘다.
    """
    o, h, low_, c, v = bar.open, bar.high, bar.low, bar.close, bar.volume
    if daily_bar_issue_values(o, h, low_, c, v) is not None:
        return None
    return [o, h, low_, c, v]


def _row_to_bar(date_str: str, value: object) -> DailyBar | None:
    """저장된 [o,h,l,c,v] → DailyBar. 형태가 깨졌으면 None(그 행만 정직하게 없다)."""
    if not isinstance(value, (list, tuple)) or len(value) != 5:
        return None
    try:
        o, h, low_, c, v = (float(x) for x in value)
    except (TypeError, ValueError):
        return None
    if daily_bar_issue_values(o, h, low_, c, v) is not None:
        return None
    return DailyBar(date=date_str, open=o, high=h, low=low_, close=c, volume=v)


def _parse_yyyymmdd(value: str) -> date | None:
    if not (isinstance(value, str) and len(value) == 8 and value.isdigit()):
        return None
    try:
        return date(int(value[:4]), int(value[4:6]), int(value[6:8]))
    except ValueError:
        return None


class UsMarketOhlcvStore:
    """날짜별 전유니버스 OHLCV 디스크 원장(write-through 전용, 네트워크 0).

    파일 = ``{cache_dir}/{prefix}_{YYYYMMDD}.json`` =
    ``{"version", "market", "date", "source", "fetched_at", "symbol_count",
    "requested_symbol_count", "bars": {symbol: [o,h,l,c,v]}}``.
    ``bars`` 는 KR 파일과 같은 모양이라 판독 코드가 대칭이다(추가 키는 provenance 각인).
    파일 부재 = 그 날짜 미보유. **빈 ``bars`` 파일은 만들지 않는다** — KR 은 빈 파일을 "확인된
    비거래일"로 쓰지만(재fetch 방지) US 는 fetch 자체가 없고, 빈 파일은 "그날 데이터가 없었다"는
    사실을 영구 동결해 다음 스캔의 복구 기회를 없애므로 쓰지 않는다.
    """

    def __init__(
        self,
        cache_dir: str | Path,
        *,
        calendar: UsTradingCalendar | None = None,
        prefix: str = STORE_PREFIX,
        source: str = STORE_SOURCE,
        price_basis: str = STORE_PRICE_BASIS,
    ) -> None:
        self._dir = Path(cache_dir)
        self._calendar = calendar or UsTradingCalendar()
        self._prefix = prefix
        self._source = source
        self._price_basis = price_basis

    @property
    def cache_dir(self) -> Path:
        return self._dir

    def _date_file(self, date_str: str) -> Path:
        return self._dir / f"{self._prefix}_{date_str}.json"

    # ── write-through ────────────────────────────────────────────────────────────────────────
    def write_through(
        self,
        bars_by_symbol: Mapping[str, Sequence[DailyBar]],
        *,
        latest_completed: date,
        fetched_at: datetime,
        requested_symbols: int | None = None,
        max_backfill_dates: int | None = None,
        chunk_dates: int = _DEFAULT_CHUNK_DATES,
        min_row_coverage: float = MIN_ROW_COVERAGE,
    ) -> UsHistoryWriteResult:
        """벌크로 받은 봉을 결측 날짜 파일로 영속한다. 신규 네트워크 콜 0.

        ``bars_by_symbol`` = {canonical 심볼: 오름차순 DailyBar} — 스캔이 방금 받은 그 객체다.
        ``latest_completed`` 이후(미완료 당일 봉) 날짜는 대상 축에서 아예 제외된다(PIT).
        ``fetched_at`` = tz-aware 취득 시각. 각 파일의 **조정기준**으로 각인되므로 지어내지
        않는다(naive datetime 은 거부).
        ``requested_symbols`` = 이번 벌크가 요청한 심볼 수(커버리지 분모). None 이면 각인 안 함이고
        커버리지 floor 도 적용되지 않는다(분모 없이 비율을 만들지 않는다).
        ``max_backfill_dates`` = 이번 호출에서 만들 날짜 파일 상한(**최신 결측 우선** — KR
        ``warm(max_fetch=...)`` 동형). None = 무제한(첫 실행 2y 일괄 백필).
        ``min_row_coverage`` = 날짜 파일 생성 최소 커버리지(:data:`MIN_ROW_COVERAGE`). 0 이하면 꺼진다.

        이미 있는 날짜 파일은 열지도 않는다(불변 원장). 부분 실패(디스크 오류)는 그 자리에서
        올라가고, 그때까지 쓴 날짜는 유효하게 남아 다음 스캔이 이어서 채운다(재개 가능).
        """
        if chunk_dates < 1:
            raise ValueError("chunk_dates must be >= 1")
        if max_backfill_dates is not None and max_backfill_dates < 0:
            raise ValueError("max_backfill_dates must be >= 0 or None")
        if min_row_coverage > 1:
            raise ValueError("min_row_coverage must be <= 1")
        if fetched_at.tzinfo is None:
            raise ValueError("fetched_at must be timezone-aware (adjustment basis is a fact)")

        cutoff = latest_completed.strftime("%Y%m%d")
        # 관측 전용 카운터(값 경로 아님) — 봉 tuple 은 provider 계약상 오름차순이다
        # (yf_bar_provider._adapt_ticker_frame 이 정렬).
        forming = sum(1 for bars in bars_by_symbol.values() if bars and bars[-1].date > cutoff)

        earliest: str | None = None
        for bars in bars_by_symbol.values():
            if not bars:
                continue
            first = bars[0].date
            if earliest is None or first < earliest:
                earliest = first
        start = _parse_yyyymmdd(earliest) if earliest is not None else None
        if start is None or start > latest_completed:
            return UsHistoryWriteResult(symbols_with_forming_bar=forming)

        sessions = [
            d.strftime("%Y%m%d")
            for d in self._calendar.trading_days_between(start, latest_completed)
        ]
        existing: list[str] = []
        missing: list[str] = []
        for date_str in sessions:
            (existing if self._date_file(date_str).exists() else missing).append(date_str)
        deferred = 0
        if max_backfill_dates is not None and len(missing) > max_backfill_dates:
            deferred = len(missing) - max_backfill_dates
            missing = missing[len(missing) - max_backfill_dates :]  # 최신 결측 우선

        floor_rows = (
            math.ceil(min_row_coverage * requested_symbols)
            if requested_symbols is not None and requested_symbols > 0 and min_row_coverage > 0
            else 0
        )
        self._dir.mkdir(parents=True, exist_ok=True)
        written = empty = rows_written = low_coverage = 0
        for offset in range(0, len(missing), chunk_dates):
            chunk = missing[offset : offset + chunk_dates]
            pivot = self._pivot(bars_by_symbol, frozenset(chunk))
            for date_str in chunk:
                rows = pivot.get(date_str)
                if not rows:
                    empty += 1
                    continue
                if len(rows) < floor_rows:
                    # 열화 패스 — 이 날짜를 만들지 않는다(불변 원장이라 만들면 영구 고착).
                    low_coverage += 1
                    continue
                if self._write_date(
                    date_str, rows, fetched_at=fetched_at, requested_symbols=requested_symbols
                ):
                    written += 1
                    rows_written += len(rows)
        if low_coverage:
            logger.warning(
                "us_ohlcv_history deferred %d date(s): rows < %d (= %.2f x %s requested)",
                low_coverage, floor_rows, min_row_coverage, requested_symbols,
            )
        result = UsHistoryWriteResult(
            dates_written=written,
            dates_existing=len(existing),
            dates_empty=empty,
            dates_deferred=deferred,
            dates_deferred_low_coverage=low_coverage,
            rows_written=rows_written,
            symbols_with_forming_bar=forming,
        )
        logger.info("us_ohlcv_history write-through: %s", result.as_counts())
        return result

    def _pivot(
        self, bars_by_symbol: Mapping[str, Sequence[DailyBar]], wanted: frozenset[str]
    ) -> dict[str, dict[str, list[float]]]:
        """심볼축 봉 → 날짜축 행({date: {symbol: [o,h,l,c,v]}}). ``wanted`` 날짜만 담는다.

        집합 조회만 쓰고 봉 순서를 가정하지 않는다(정렬 가정을 값 경로에 두지 않기 위함).
        """
        out: dict[str, dict[str, list[float]]] = {}
        for symbol, bars in bars_by_symbol.items():
            for bar in bars:
                if bar.date not in wanted:
                    continue
                row = _bar_to_ohlcv(bar)
                if row is None:
                    continue
                out.setdefault(bar.date, {})[symbol] = row
        return out

    def _write_date(
        self,
        date_str: str,
        rows: dict[str, list[float]],
        *,
        fetched_at: datetime,
        requested_symbols: int | None,
    ) -> bool:
        """한 날짜 파일을 atomic 으로 만든다. 이미 있으면 쓰지 않고 False.

        단일 writer(일 수집 잡 ``us_market_daily`` 의 ``.us_market_ohlcv.lock``) 전제라 per-date lock 파일을 두지 않는다 —
        KR 캐시는 런타임 스캔과 warmup CLI 두 writer 가 있어 lock 이 필요했지만, 이 store 의
        생산자는 스캔 한 곳이다. 최악의 경합(두 스캔 동시 기동)에서도 결과는 같은 봉을 담은
        파일의 재작성이며, ``write_json`` 의 tmp→replace 로 부분 파일은 보이지 않는다.
        """
        path = self._date_file(date_str)
        if path.exists():
            return False
        payload: dict[str, object] = {
            "version": STORE_VERSION,
            "market": self._prefix,
            "date": date_str,
            "source": self._source,
            "fetched_at": fetched_at.astimezone(UTC).isoformat(),
            # v2 각인: 이 파일의 값이 **어느 기준으로 찍혔나**. ``fetched_at`` 은 "언제 받았나"이고
            # 이 필드는 "무엇으로 조정된 값인가"다 — 둘을 한 필드로 겸하면 소비자가 조정기준
            # 경계를 시각 비교로 추측하게 된다(구 판독기가 ``fetched_at`` 소비자 0 이던 이유).
            "price_basis": self._price_basis,
            "symbol_count": len(rows),
            "requested_symbol_count": requested_symbols,
            # 심볼 정렬: 같은 입력이면 유니버스 순회 순서와 무관하게 같은 바이트가 나온다
            # (원장 파일을 diff·해시로 대조할 수 있게).
            "bars": dict(sorted(rows.items())),
        }
        # indent=None: 전 유니버스 6천여 행 × 5값이라 들여쓰기가 파일의 절반을 넘는다
        # (core_screen 스냅샷과 같은 판정).
        write_json(path, payload, indent=None)
        return True

    # ── envelope v1 -> v2 마이그레이션(W3-T6) ────────────────────────────────────────────────
    def migrate_envelope_price_basis(
        self, *, price_basis: str = STORE_PRICE_BASIS, dry_run: bool = True
    ) -> dict[str, int]:
        """v1 날짜 파일(``price_basis`` 부재)에 조정기준을 각인한다. **봉은 건드리지 않는다**.

        기본 ``dry_run=True`` — 무엇이 바뀔지 세기만 한다. 실제 적용은 명시적으로 끄고 호출한다
        (운영 원장 쓰기는 owner/lead 판단).

        각인 근거를 지어내지 않는다: envelope 의 ``source`` 가 이 store 의 소스와 **같을 때만**
        각인한다(그 소스의 조정기준을 우리가 알기 때문이다 — ``yfinance``/``auto_adjust=True``).
        소스가 다르면 그 파일은 건드리지 않고 ``skipped_unknown_source`` 로 센다: 모르는 파일에
        기준을 찍는 순간 "미상"이 "확인됨"으로 둔갑한다(원칙 D).

        반환 = {"scanned", "already_v2", "migrated", "skipped_unknown_source", "unreadable"}.
        """
        if price_basis not in PRICE_BASES:
            raise ValueError(f"unsupported price_basis: {price_basis!r}")
        counts = {
            "scanned": 0, "already_v2": 0, "migrated": 0,
            "skipped_unknown_source": 0, "unreadable": 0,
        }
        for date_str in self.load_cached_trading_days():
            counts["scanned"] += 1
            payload = self._load_payload(date_str)
            if payload is None:
                counts["unreadable"] += 1
                continue
            if isinstance(payload.get("price_basis"), str) and payload["price_basis"].strip():
                counts["already_v2"] += 1
                continue
            if payload.get("source") != self._source:
                counts["skipped_unknown_source"] += 1
                continue
            counts["migrated"] += 1
            if dry_run:
                continue
            migrated = {
                **payload, "version": STORE_VERSION, "price_basis": price_basis,
            }
            # bars 는 그대로 옮긴다(값 무변경). indent=None 은 생성 시와 같은 규약.
            write_json(self._date_file(date_str), migrated, indent=None)
        logger.info(
            "us_ohlcv_history envelope migration (dry_run=%s): %s", dry_run, counts
        )
        return counts

    # ── 판독(오프라인 소비자: 스코어카드 US 정산·횡단면 스크린) ──────────────────────────────
    def load_cached_trading_days(
        self,
        *,
        limit: int | None = None,
        end_date: str | None = None,
        since: str | None = None,
    ) -> list[str]:
        """디스크에 있는 날짜 파일 목록 → 오름차순 거래일(YYYYMMDD). 네트워크·파일 읽기 0.

        KR ``MarketOhlcvCache.load_cached_trading_days`` 대칭 시그니처다. ``limit`` = 최신부터
        몇 거래일 · ``end_date`` = 이 날짜 이하만 · ``since`` = 이 날짜 이상만(forward 측정이
        가장 오래된 등재일까지 덮게 하는 용도 — KR 과 같은 이유).

        KR 판은 각 파일을 읽어 메모리에 올리지만 여기서는 **파일명만** 본다. US 파일 하나가
        수백 KB 라 목록을 얻자고 2y 를 전부 읽으면 수백 MB 를 든다. 내용 검증은 실제로 그 날짜를
        읽는 :meth:`bar_series`/:meth:`close_series`/:meth:`history_fetch` 가 하고, 읽히지 않는 파일은 그 자리에서
        정직하게 건너뛴다.
        """
        if not self._dir.exists():
            return []
        available: list[str] = []
        for path in self._dir.glob(f"{self._prefix}_*.json"):
            date_str = path.stem.split("_")[-1]
            if len(date_str) != 8 or not date_str.isdigit():
                continue
            if end_date is not None and date_str > end_date:
                continue
            if since is not None and date_str < since:
                continue
            available.append(date_str)
        available.sort()
        if limit is not None:
            # limit 이 보유량보다 크면 있는 만큼만 — 요청보다 적은 건 정직한 사실이다(KR 동형).
            available = available[-limit:] if limit > 0 else []
        return available

    def _load_payload(self, date_str: str) -> dict[str, object] | None:
        """한 날짜 파일 전체(envelope + bars). 부재/손상 → None(사유 로그, 날조 없음)."""
        try:
            payload = read_json_or_none(self._date_file(date_str))
        except JSON_STATE_READ_ERRORS as exc:
            logger.warning("us_ohlcv_history unreadable date file %s: %s", date_str, exc)
            return None
        return payload if isinstance(payload, dict) else None

    @staticmethod
    def _payload_price_basis(payload: Mapping[str, object] | None) -> str:
        """envelope 의 조정기준. v1(필드 부재)·미상 값 → ``unknown``(adjusted 로 가정하지 않는다)."""
        value = (payload or {}).get("price_basis")
        return value if isinstance(value, str) and value.strip() else PRICE_BASIS_UNKNOWN

    def price_basis(self, date_str: str) -> str:
        """그 날짜 파일이 각인한 조정기준(판독 진입점). 파일 부재도 ``unknown``."""
        return self._payload_price_basis(self._load_payload(date_str))

    def _load_bars(self, date_str: str) -> dict[str, object] | None:
        """한 날짜 파일의 ``bars`` dict. 부재/손상/형태불일치 → None."""
        payload = self._load_payload(date_str)
        bars = (payload or {}).get("bars")
        return bars if isinstance(bars, dict) else None

    def bar_series(
        self,
        symbols: Iterable[str],
        *,
        start: str | None = None,
        end: str | None = None,
    ) -> dict[str, tuple[DailyBar, ...]]:
        """심볼별 OHLCV 시계열 — ``{symbol: (DailyBar, ...)}`` 오래된→최신.

        횡단면 스크린의 모멘텀·최근가·거래대금을 한 번의 날짜 순회로 조립하는 벌크 판독
        진입점이다. 날짜 파일을 **한 번씩만**
        열고 요청 심볼만 뽑으므로 메모리는 (요청 심볼 × 기간)에 비례한다 — 심볼마다 다시 여는
        방식이면 같은 파일을 N 번 읽는다. 그 날짜에 없는 심볼은 그냥 빠진다(0 채움 금지).
        요청 심볼 중 한 봉도 없는 것은 결과 dict 에 빈 tuple 로 남아 "관측 0"이 보인다.
        """
        wanted = list(dict.fromkeys(symbols))
        out: dict[str, list[DailyBar]] = {s: [] for s in wanted}
        if not wanted:
            return {}
        wanted_set = frozenset(wanted)
        for date_str in self.load_cached_trading_days(since=start, end_date=end):
            bars = self._load_bars(date_str)
            if not bars:
                continue
            for symbol in wanted_set:
                bar = _row_to_bar(date_str, bars.get(symbol))
                if bar is not None:
                    out[symbol].append(bar)
        return {s: tuple(rows) for s, rows in out.items()}

    def close_series(
        self,
        symbols: Iterable[str],
        *,
        start: str | None = None,
        end: str | None = None,
    ) -> dict[str, tuple[tuple[str, float], ...]]:
        """심볼별 종가 시계열 — {symbol: ((YYYYMMDD, close), ...)} 오래된→최신.

        스코어카드 US 정산·횡단면 forward 측정의 기존 판독 계약이다. OHLCV 벌크 판독을
        단일 구현으로 두고 여기서는 종가만 투영해 두 API의 파일 검증 규칙이 갈리지 않게 한다.
        """
        return {
            symbol: tuple((bar.date, bar.close) for bar in bars)
            for symbol, bars in self.bar_series(symbols, start=start, end=end).items()
        }

    def history_fetch(self, start: str, end: str, symbol: str) -> tuple[DailyBar, ...]:
        """[start,end] 완료 거래일의 symbol 일봉(오래된→최신) — KR ``history_fetch`` 대칭 시그니처.

        KR 판은 ``warm()`` 이 올려둔 메모리에서 읽지만 여기서는 요청 구간만 디스크에서 읽는다
        (네트워크 fetch 가 없으므로 warm 단계 자체가 없다). 없는 날짜/심볼은 결측으로 빠진다.

        ⚠️ **corporate-action 가드는 이 판독기에 없다 — 소비자가 갖는다**(2026-08-23 감사 A1 정정).
        구 주석은 "벌크가 이미 ``auto_adjust=True`` 조정가라 KR 의 갭 omit 이 불필요하다"고 적었는데
        그것이 정확히 틀린 지점이었다: ``auto_adjust`` 는 **fetch 시점 기준**이라 서로 다른 시점에
        쓰인 날짜 파일을 이어 붙이는 이 함수의 산출이 바로 그 봉합면을 만든다(모듈 docstring ⚠️ 절).
        판독층에서 지우지 않는 이유는 "무엇이 저장돼 있었나"를 사후 확인 가능하게 두기 위함이고,
        값 소비자(모멘텀·정산)는 각자 임계 가드를 통과시킨 뒤에만 값으로 쓴다. 그 봉합면 자체를
        **관측**하려면 :meth:`history_fetch_with_integrity` 가 조정기준 경계와 결번을 함께 낸다
        (W3-T6 — 값은 동일, 영수증만 추가).
        """
        return self.history_fetch_with_integrity(start, end, symbol)[0]

    def history_fetch_with_integrity(
        self, start: str, end: str, symbol: str
    ) -> tuple[tuple[DailyBar, ...], BarIntegrity]:
        """:meth:`history_fetch` + **그 산출의 무결성 계량**(W3-T2 US 판, KR 동형).

        구 판독기는 날짜 파일이 없거나 그 심볼 행이 없으면 조용히 건너뛰었고(``continue``),
        소비자는 "촘촘한 시계열"만 받아 **무엇이 빠졌는지 알 수 없었다**(2026-09-05 실측: US
        5,444 심볼 중 1,358[24.94%]이 60 세션 창 내부에 결번). 여기서 세는 값은 봉을 바꾸지
        않는다 — 관측 전용이고 결번 봉을 채우지도 지우지도 않는다.

        조정기준(``price_basis``)은 파일마다 각인돼 있고, 창 안에서 기준이 **섞이면**
        ``MISALIGNED``(``fetched_at`` 시점이 다른 파일을 이어 붙인 봉합면 — 모듈 docstring ⚠️ 절).
        v1 파일이 섞이면 ``unknown`` 이라 ``UNKNOWN`` 이다(온전하다고 말하지 않는다).
        """
        bars: list[DailyBar] = []
        observed: list[str] = []
        bases: set[str] = set()
        for date_str in self.load_cached_trading_days(since=start, end_date=end):
            payload = self._load_payload(date_str)
            rows = (payload or {}).get("bars")
            if not isinstance(rows, dict) or not rows:
                continue
            bar = _row_to_bar(date_str, rows.get(symbol))
            if bar is None:
                continue
            bars.append(bar)
            observed.append(date_str)
            bases.add(self._payload_price_basis(payload))
        bars.sort(key=lambda b: b.date)
        expected = None
        start_date, end_date = _parse_yyyymmdd(start), _parse_yyyymmdd(end)
        if start_date is not None and end_date is not None and start_date <= end_date:
            expected = [
                d.strftime("%Y%m%d")
                for d in self._calendar.trading_days_between(start_date, end_date)
            ]
        if len(bases) == 1:
            basis = next(iter(bases))
        else:
            basis = PRICE_BASIS_UNKNOWN if bases else None
        integrity = daily_series_integrity(
            observed,
            expected_sessions=expected,
            price_basis=basis,
            price_basis_boundary=len(bases) > 1,  # 서로 다른 기준의 파일을 이어 붙였다
        )
        return tuple(bars), integrity


__all__ = [
    "MIN_ROW_COVERAGE",
    "STORE_PREFIX",
    "STORE_SOURCE",
    "STORE_VERSION",
    "UsHistoryWriteResult",
    "UsMarketOhlcvStore",
]
