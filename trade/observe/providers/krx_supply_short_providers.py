"""KRX 일별 수급·공매도잔고 provider 어댑터(authed pykrx 세션).

SH-8.12(owner 2026-07-22 *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자"*): 수급
(투자자 순매수)의 **1차 소스는 이제 KIS**(`kis_supply_short_providers.KisSupplyFlowProvider`)이고
이 모듈의 ``KrxSupplyFlowProvider`` 는 **폴백**으로 남는다(pykrx/MDC 로그인 의존이 SH-8.5 에서
코스닥 지수를 5거래일 결손시킨 전력 때문). 공매도 **잔고**는 KIS 에 동등 지표가 없어(KIS
daily-short-sale = 공매도 *거래량*, 잔고 아님 — 상세는 kis_supply_short_providers 모듈 docstring)
``KrxShortInterestProvider`` 가 계속 유일 소스다.

캐시·프로세스락·scan-scoped breaker 로직은 소스 중립이라 ``DailySeriesProvider`` 에 있고 KIS
provider 들도 같은 기반을 재사용한다(이원화 0).
"""
from __future__ import annotations

import fcntl
import threading
from collections.abc import Callable, Sequence
from dataclasses import asdict
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any, Generic, TypeVar

from trade.observe.providers.krx_investor_flow import fetch_investor_flow
from trade.observe.providers.krx_short_interest import fetch_short_balance
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.flow_signals.short_interest import ShortBalanceDay
from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

log = get_logger(__name__)

_CACHE_VERSION = 1
# 조회 창(캘린더일) — provider 별로 다르다. 공시 지연이 다르기 때문이다(safety-audit F2).
#
#   수급(투자자 순매수) : 지연 T+1(2026-07-21 실측) → 창 14일이면 ~9-10 거래행.
#                         SupplyFlowParams.min_streak=3 에 충분.
#   공매도 잔고         : 지연 **T+6**(실측) → 창 14일이면 사용 가능 구간이 [T-14, T-6] = 9 캘린더일
#                         ~ 5-7 거래행. 그런데 ShortInterestParams.lookback_days=5 는 최신 포함
#                         **6행**이 필요하고, 부족하면 compute_short_signal 이 조용히 더 짧은
#                         구간으로 폴백한다(short_interest.py:131 `max(0, len-1-lookback)`).
#                         → 5일 변화라고 주장하면서 실제로는 2-3일 변화를 재게 된다.
#                         필요 창 = 지연 6 + 6거래행(~8.4 캘린더일) + 연휴 버퍼 ~ 25일.
_SUPPLY_LOOKBACK_CALENDAR_DAYS = 14
_SHORT_LOOKBACK_CALENDAR_DAYS = 25
_LOOKBACK_CALENDAR_DAYS = _SUPPLY_LOOKBACK_CALENDAR_DAYS  # 기본(하위호환)
_MAX_CONSECUTIVE_FAILURES = 3
T = TypeVar("T")


class DailySeriesProvider(Generic[T]):
    """Per-(symbol, scan date) memory+disk cache and scan-scoped systemic breaker.

    **소스 중립**(SH-8.12): ``_fetch``/``_deserialize`` 훅만 서브클래스가 채우므로 KRX(pykrx)든
    KIS(read-only client)든 같은 캐시·락·breaker 계약을 공유한다. KIS 서브클래스는
    ``kis_supply_short_providers`` 에 있다.
    """

    name: str
    capabilities: frozenset[str]
    _cache_prefix: str
    _failure_event: str

    def __init__(
        self,
        cache_dir: str | Path,
        *,
        fetch_fn: Callable[[str, str, str], Any] | None = None,
        max_consecutive_failures: int = _MAX_CONSECUTIVE_FAILURES,
        lookback_calendar_days: int = _LOOKBACK_CALENDAR_DAYS,
    ) -> None:
        if max_consecutive_failures < 1:
            raise ValueError("max_consecutive_failures must be >= 1")
        if lookback_calendar_days < 1:
            raise ValueError("lookback_calendar_days must be >= 1")
        self.cache_dir = Path(cache_dir)
        self._fetch_fn = fetch_fn
        self._max_consecutive_failures = max_consecutive_failures
        self._lookback_calendar_days = lookback_calendar_days
        self._mem: dict[tuple[str, str], tuple[T, ...]] = {}
        self._lock = threading.Lock()
        self._key_locks: dict[tuple[str, str], threading.Lock] = {}
        self._consecutive_failures = 0
        self._disabled_for_scan = False
        self._systemic_logged = False

    @property
    def had_systemic_failure(self) -> bool:
        return self._disabled_for_scan

    @property
    def failure_summary(self) -> str:
        return f"{self._consecutive_failures} consecutive failures"

    def _date_file(self, trading_date: str) -> Path:
        return self.cache_dir / f"{self._cache_prefix}_{trading_date}.json"

    def _load_symbol(self, symbol: str, trading_date: str) -> tuple[T, ...] | None:
        key = (symbol, trading_date)
        if key in self._mem:
            return self._mem[key]
        try:
            payload = read_json_or_none(self._date_file(trading_date))
        except Exception as exc:
            log.debug(
                "%s_cache_read_failed",
                self._failure_event,
                extra={"symbol": symbol, "error": str(exc)},
            )
            return None
        if not isinstance(payload, dict) or payload.get("version") != _CACHE_VERSION:
            return None
        bars = payload.get("bars")
        if not isinstance(bars, dict) or symbol not in bars:
            return None
        raw_rows = bars[symbol]
        if not isinstance(raw_rows, list):
            return None
        if any(not isinstance(row, dict) for row in raw_rows):
            return None
        try:
            rows = tuple(self._deserialize(row) for row in raw_rows)
        except (TypeError, ValueError):
            return None
        self._mem[key] = rows
        return rows

    def _store_symbol(self, symbol: str, trading_date: str, rows: Sequence[T]) -> None:
        self.cache_dir.mkdir(parents=True, exist_ok=True)
        lock_path = self.cache_dir / f".{self._cache_prefix}_{trading_date}.lock"
        with lock_path.open("a", encoding="utf-8") as lock_file:
            fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX)
            try:
                path = self._date_file(trading_date)
                try:
                    payload = read_json_or_none(path)
                except Exception:
                    payload = None
                if not isinstance(payload, dict) or payload.get("version") != _CACHE_VERSION:
                    payload = {"version": _CACHE_VERSION, "bars": {}}
                bars = payload.get("bars")
                if not isinstance(bars, dict):
                    bars = {}
                bars[symbol] = [asdict(row) for row in rows]
                write_json(path, {"version": _CACHE_VERSION, "bars": bars})
            finally:
                fcntl.flock(lock_file.fileno(), fcntl.LOCK_UN)

    def _record_failure(self, symbol: str, exc: Exception | None = None) -> None:
        self._consecutive_failures += 1
        log.debug(
            "%s_symbol_skipped",
            self._failure_event,
            extra={"symbol": symbol, "error": str(exc) if exc is not None else "empty"},
        )
        if self._consecutive_failures >= self._max_consecutive_failures:
            self._disabled_for_scan = True
            if not self._systemic_logged:
                log.error(
                    "%s_systemic_failure",
                    self._failure_event,
                    extra={"failures": self.failure_summary},
                )
                self._systemic_logged = True

    def _get(self, symbol: str, trading_date: str) -> tuple[T, ...]:
        normalized = trading_date.replace("-", "")
        with self._lock:
            key = (symbol, normalized)
            key_lock = self._key_locks.setdefault(key, threading.Lock())
        with key_lock:
            if key in self._mem:
                return self._mem[key]
            try:
                self.cache_dir.mkdir(parents=True, exist_ok=True)
                process_lock_path = (
                    self.cache_dir / f".{self._cache_prefix}_{normalized}_{symbol}.lock"
                )
                process_lock = process_lock_path.open("a", encoding="utf-8")
            except OSError as exc:
                log.debug(
                    "%s_cache_lock_unavailable",
                    self._failure_event,
                    extra={"symbol": symbol, "error": str(exc)},
                )
                return self._get_locked(symbol, normalized)
            with process_lock:
                try:
                    fcntl.flock(process_lock.fileno(), fcntl.LOCK_EX)
                except OSError as exc:
                    log.debug(
                        "%s_cache_lock_unavailable",
                        self._failure_event,
                        extra={"symbol": symbol, "error": str(exc)},
                    )
                    return self._get_locked(symbol, normalized)
                try:
                    return self._get_locked(symbol, normalized)
                finally:
                    try:
                        fcntl.flock(process_lock.fileno(), fcntl.LOCK_UN)
                    except OSError as exc:
                        log.debug(
                            "%s_cache_unlock_failed",
                            self._failure_event,
                            extra={"symbol": symbol, "error": str(exc)},
                        )

    def _get_locked(self, symbol: str, normalized: str) -> tuple[T, ...]:
        cached = self._load_symbol(symbol, normalized)
        if cached is not None:
            return cached
        with self._lock:
            if self._disabled_for_scan:
                return ()
        end = datetime.strptime(normalized, "%Y%m%d").date()
        start = (end - timedelta(days=self._lookback_calendar_days)).strftime("%Y%m%d")
        try:
            rows = tuple(self._fetch(symbol, start, normalized))
        except Exception as exc:
            with self._lock:
                self._record_failure(symbol, exc)
            return ()

        # ⚠️ **빈 응답은 성공이 아니다**(safety-audit F1 · 2026-07-21). 파서 계약상 KRX 의 지배적
        # 실패 형태는 예외가 아니라 **빈 프레임**이다(krx_investor_flow.py:100 "네트워크/인증 실패로
        # pykrx 가 빈 프레임을 반환하면 []"). 빈 응답을 성공으로 처리하면 세 가지가 동시에 깨진다:
        #   ① breaker 무력화 — _consecutive_failures 가 매번 0 으로 리셋돼 연속 실패가 안 쌓인다
        #   ② **일 캐시 오염** — "확인된 빈 값"으로 디스크에 박혀 KRX 가 복구돼도 그날 내내 빈 값을
        #      서빙한다(PREMARKET 의 장애가 CLOSE_REVIEW 까지 전염). unknown 을 fact 로 강등 = 원칙 D 위반
        #   ③ 지연 폭증 — breaker 가 안 걸려 20s 넷 타임아웃이 종목마다 반복(최악 20 x 20s x 2)
        # 같은 결함 클래스를 오늘 새벽 verdict_runner 에서도 고쳤다(빈 dict 를 succeeded 로 계수).
        # 정상적으로 데이터가 없는 경우(신규상장·거래정지)도 여기서는 실패로 센다 — 그 구분은 이
        # 계층에서 불가능하고, 오판의 대가가 비대칭이기 때문이다(빈 값 서빙 = 조용한 알파 소실).
        if not rows:
            with self._lock:
                self._record_failure(symbol, ValueError("empty response (auth/network/no-data)"))
            return ()

        with self._lock:
            self._consecutive_failures = 0
            self._mem[(symbol, normalized)] = rows
        try:
            self._store_symbol(symbol, normalized, rows)
        except Exception as exc:
            log.debug(
                "%s_cache_write_failed",
                self._failure_event,
                extra={"symbol": symbol, "error": str(exc)},
            )
        return rows

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[T]:
        raise NotImplementedError

    def _deserialize(self, row: dict[str, Any]) -> T:
        raise NotImplementedError


class KrxSupplyFlowProvider(DailySeriesProvider[InvestorFlowDay]):
    name = "krx_supply_flow"
    capabilities = frozenset({"supply_flow"})
    _cache_prefix = "KR_supply_flow"
    _failure_event = "krx_supply_flow"

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[InvestorFlowDay]:
        return fetch_investor_flow(symbol, start, end, fetch_fn=self._fetch_fn)

    def _deserialize(self, row: dict[str, Any]) -> InvestorFlowDay:
        return InvestorFlowDay(**row)

    def get_investor_flows(
        self, symbol: str, trading_date: str
    ) -> Sequence[InvestorFlowDay]:
        return list(self._get(symbol, trading_date))


class KrxShortInterestProvider(DailySeriesProvider[ShortBalanceDay]):
    name = "krx_short_interest"
    capabilities = frozenset({"short_interest"})
    _cache_prefix = "KR_short_interest"
    _failure_event = "krx_short_interest"

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        # 공매도는 공시 지연(T+6)이 커서 기본 창으로는 lookback_days=5 가 요구하는 6행을 못 채운다
        # (safety-audit F2). 호출자가 명시 지정하지 않으면 short 전용 창을 쓴다.
        kwargs.setdefault("lookback_calendar_days", _SHORT_LOOKBACK_CALENDAR_DAYS)
        super().__init__(*args, **kwargs)

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[ShortBalanceDay]:
        return fetch_short_balance(symbol, start, end, fetch_fn=self._fetch_fn)

    def _deserialize(self, row: dict[str, Any]) -> ShortBalanceDay:
        return ShortBalanceDay(**row)

    def get_short_balances(
        self, symbol: str, trading_date: str
    ) -> Sequence[ShortBalanceDay]:
        return list(self._get(symbol, trading_date))


__all__ = ["DailySeriesProvider", "KrxShortInterestProvider", "KrxSupplyFlowProvider"]
