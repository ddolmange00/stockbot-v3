"""Run-bounded DART annual bundle provider for scanner Piotroski inputs."""
from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

from stockbot.markets.kr.sources.dart_client import DartApiError, load_dart_corp_code_map
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    load_full_financial_report_cached,
    normalize_dart_annual_report_pair,
)
from stockbot.shared.contracts.company_analysis import FinancialPeriod
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)


class DartPiotroskiProvider:
    """Add a whole DART annual pair beside, never inside, the existing KIS bundle.

    ``get_fundamentals`` remains the KIS source used for SUE and as the fallback Piotroski bundle.
    ``get_dart_financial_periods`` returns current/prior values extracted from one annual filing,
    which proves identical receipt, scope, currency and source unit.  Receipt dates after the
    injected point-in-time cutoff are rejected.  All caches are request-keyed by the existing
    official OpenDART loaders and the instance is scoped to one scan run.
    """

    name = "kis_fundamentals_with_dart_cash_flow"
    capabilities = frozenset({"fundamentals", "dart_cash_flow"})

    def __init__(
        self,
        kis_provider: object,
        *,
        api_key: str,
        get_bytes: Callable[[str, dict[str, str]], bytes],
        get_json: Callable[[str, dict[str, str]], dict],
        cache_dir: str | Path,
        as_of_yyyymmdd: str,
        unit: int = 1,
        max_business_year_lookback: int = 3,
    ) -> None:
        if len(as_of_yyyymmdd) != 8 or not as_of_yyyymmdd.isdigit():
            raise ValueError("as_of_yyyymmdd must be YYYYMMDD")
        if isinstance(unit, bool) or not isinstance(unit, int) or unit <= 0:
            raise ValueError("unit must be a positive integer")
        if max_business_year_lookback < 1:
            raise ValueError("max_business_year_lookback must be positive")
        self._kis = kis_provider
        self._api_key = api_key
        self._get_bytes = get_bytes
        self._get_json = get_json
        self._cache_dir = Path(cache_dir)
        self._as_of = as_of_yyyymmdd
        self._unit = unit
        self._lookback = max_business_year_lookback
        self._corp_map: dict[str, str] | None = None
        self._period_cache: dict[str, tuple[FinancialPeriod, ...]] = {}

    def get_fundamentals(self, symbol: str) -> dict[str, dict[str, dict]] | None:
        return self._kis.get_fundamentals(symbol)

    def _mapping(self) -> dict[str, str]:
        if self._corp_map is None:
            try:
                self._corp_map = load_dart_corp_code_map(
                    self._get_bytes,
                    self._api_key,
                    self._cache_dir / "corp_codes.json",
                    self._as_of,
                )
            except Exception as exc:
                log.warning("dart_piotroski_corp_map_failed", extra={"error_type": type(exc).__name__})
                self._corp_map = {}
        return self._corp_map

    def get_dart_financial_periods(self, symbol: str) -> tuple[FinancialPeriod, ...]:
        if symbol in self._period_cache:
            return self._period_cache[symbol]
        corp_code = self._mapping().get(symbol)
        if corp_code is None:
            self._period_cache[symbol] = ()
            return ()

        latest_possible_year = int(self._as_of[:4]) - 1
        try:
            for business_year in range(
                latest_possible_year,
                latest_possible_year - self._lookback,
                -1,
            ):
                for fs_div in ("CFS", "OFS"):
                    report = load_full_financial_report_cached(
                        self._get_json,
                        self._api_key,
                        corp_code,
                        business_year,
                        "11011",
                        fs_div,
                        self._cache_dir
                        / f"financial_{corp_code}_{business_year}_11011_{fs_div}.json",
                    )
                    if report is None:
                        continue
                    receipt_date = report.receipt_no[:8]
                    if len(receipt_date) != 8 or not receipt_date.isdigit():
                        continue
                    if receipt_date > self._as_of:
                        continue
                    periods = normalize_dart_annual_report_pair(report, unit=self._unit)
                    self._period_cache[symbol] = periods
                    return periods
        except (DartApiError, OSError, ValueError, TypeError) as exc:
            log.warning(
                "dart_piotroski_financial_failed",
                extra={"symbol": symbol, "error_type": type(exc).__name__},
            )
        self._period_cache[symbol] = ()
        return ()
