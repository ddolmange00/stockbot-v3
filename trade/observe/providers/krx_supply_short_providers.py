"""Authenticated KRX daily supply-flow and short-interest provider adapters."""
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
_LOOKBACK_CALENDAR_DAYS = 14
_MAX_CONSECUTIVE_FAILURES = 3
T = TypeVar("T")


class _KrxDailySeriesProvider(Generic[T]):
    """Per-(symbol, scan date) memory+disk cache and scan-scoped systemic breaker."""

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


class KrxSupplyFlowProvider(_KrxDailySeriesProvider[InvestorFlowDay]):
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


class KrxShortInterestProvider(_KrxDailySeriesProvider[ShortBalanceDay]):
    name = "krx_short_interest"
    capabilities = frozenset({"short_interest"})
    _cache_prefix = "KR_short_interest"
    _failure_event = "krx_short_interest"

    def _fetch(self, symbol: str, start: str, end: str) -> Sequence[ShortBalanceDay]:
        return fetch_short_balance(symbol, start, end, fetch_fn=self._fetch_fn)

    def _deserialize(self, row: dict[str, Any]) -> ShortBalanceDay:
        return ShortBalanceDay(**row)

    def get_short_balances(
        self, symbol: str, trading_date: str
    ) -> Sequence[ShortBalanceDay]:
        return list(self._get(symbol, trading_date))


__all__ = ["KrxShortInterestProvider", "KrxSupplyFlowProvider"]
