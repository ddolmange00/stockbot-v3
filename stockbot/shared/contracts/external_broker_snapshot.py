"""Exact, non-executable contracts for external broker account observations.

Toss represents quantities, prices, P&L, and costs as decimal strings.  These
types intentionally retain them as :class:`Decimal`; converting through float
would irreversibly change the broker observation.  Broker enums are open sets
per the official schema and are therefore preserved as strings.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime
from decimal import Decimal, InvalidOperation
from typing import Any


class ExternalBrokerContractError(ValueError):
    """An external broker response does not satisfy the pinned read contract."""


def _object(value: object, name: str) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise ExternalBrokerContractError(f"{name} must be an object")
    return value


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ExternalBrokerContractError(f"{name} must be a non-empty string")
    return value


def _integer(value: object, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int):
        raise ExternalBrokerContractError(f"{name} must be an integer")
    return value


def _decimal(value: object, name: str, *, nullable: bool = False) -> Decimal | None:
    if value is None and nullable:
        return None
    if not isinstance(value, str) or not value:
        raise ExternalBrokerContractError(f"{name} must be a decimal string")
    try:
        number = Decimal(value)
    except InvalidOperation as exc:
        raise ExternalBrokerContractError(f"{name} must be a decimal string") from exc
    if not number.is_finite():
        raise ExternalBrokerContractError(f"{name} must be finite")
    return number


@dataclass(frozen=True)
class TossAccount:
    """Transient account lookup result; raw account_no must never enter snapshots/logs."""

    account_no: str
    account_seq: int
    account_type: str

    @classmethod
    def from_dict(cls, raw: object) -> TossAccount:
        doc = _object(raw, "account")
        return cls(
            account_no=_text(doc.get("accountNo"), "accountNo"),
            account_seq=_integer(doc.get("accountSeq"), "accountSeq"),
            account_type=_text(doc.get("accountType"), "accountType"),
        )

    @classmethod
    def parse_many(cls, response: object) -> tuple[TossAccount, ...]:
        result = _object(response, "accounts response").get("result")
        if not isinstance(result, list):
            raise ExternalBrokerContractError("accounts result must be an array")
        return tuple(cls.from_dict(item) for item in result)


@dataclass(frozen=True)
class CurrencyAmounts:
    krw: Decimal
    usd: Decimal | None

    @classmethod
    def from_dict(cls, raw: object, name: str) -> CurrencyAmounts:
        doc = _object(raw, name)
        return cls(
            krw=_decimal(doc.get("krw"), f"{name}.krw"),
            usd=_decimal(doc.get("usd"), f"{name}.usd", nullable=True),
        )


@dataclass(frozen=True)
class MarketValue:
    purchase_amount: Decimal
    amount: Decimal
    amount_after_cost: Decimal

    @classmethod
    def from_dict(cls, raw: object) -> MarketValue:
        doc = _object(raw, "marketValue")
        return cls(
            purchase_amount=_decimal(doc.get("purchaseAmount"), "marketValue.purchaseAmount"),
            amount=_decimal(doc.get("amount"), "marketValue.amount"),
            amount_after_cost=_decimal(doc.get("amountAfterCost"), "marketValue.amountAfterCost"),
        )


@dataclass(frozen=True)
class ProfitLoss:
    amount: Decimal
    amount_after_cost: Decimal
    rate: Decimal
    rate_after_cost: Decimal

    @classmethod
    def from_dict(cls, raw: object) -> ProfitLoss:
        doc = _object(raw, "profitLoss")
        return cls(
            amount=_decimal(doc.get("amount"), "profitLoss.amount"),
            amount_after_cost=_decimal(doc.get("amountAfterCost"), "profitLoss.amountAfterCost"),
            rate=_decimal(doc.get("rate"), "profitLoss.rate"),
            rate_after_cost=_decimal(doc.get("rateAfterCost"), "profitLoss.rateAfterCost"),
        )


@dataclass(frozen=True)
class DailyProfitLoss:
    amount: Decimal
    rate: Decimal

    @classmethod
    def from_dict(cls, raw: object) -> DailyProfitLoss:
        doc = _object(raw, "dailyProfitLoss")
        return cls(
            amount=_decimal(doc.get("amount"), "dailyProfitLoss.amount"),
            rate=_decimal(doc.get("rate"), "dailyProfitLoss.rate"),
        )


@dataclass(frozen=True)
class HoldingCost:
    commission: Decimal
    tax: Decimal | None

    @classmethod
    def from_dict(cls, raw: object) -> HoldingCost:
        doc = _object(raw, "cost")
        return cls(
            commission=_decimal(doc.get("commission"), "cost.commission"),
            tax=_decimal(doc.get("tax"), "cost.tax", nullable=True),
        )


@dataclass(frozen=True)
class TossHolding:
    symbol: str
    name: str
    market_country: str
    currency: str
    quantity: Decimal
    last_price: Decimal
    average_purchase_price: Decimal
    market_value: MarketValue
    profit_loss: ProfitLoss
    daily_profit_loss: DailyProfitLoss
    cost: HoldingCost

    @classmethod
    def from_dict(cls, raw: object) -> TossHolding:
        doc = _object(raw, "holding")
        return cls(
            symbol=_text(doc.get("symbol"), "symbol"),
            name=_text(doc.get("name"), "name"),
            market_country=_text(doc.get("marketCountry"), "marketCountry"),
            currency=_text(doc.get("currency"), "currency"),
            quantity=_decimal(doc.get("quantity"), "quantity"),
            last_price=_decimal(doc.get("lastPrice"), "lastPrice"),
            average_purchase_price=_decimal(
                doc.get("averagePurchasePrice"), "averagePurchasePrice"
            ),
            market_value=MarketValue.from_dict(doc.get("marketValue")),
            profit_loss=ProfitLoss.from_dict(doc.get("profitLoss")),
            daily_profit_loss=DailyProfitLoss.from_dict(doc.get("dailyProfitLoss")),
            cost=HoldingCost.from_dict(doc.get("cost")),
        )


@dataclass(frozen=True)
class OverviewMarketValue:
    amount: CurrencyAmounts
    amount_after_cost: CurrencyAmounts

    @classmethod
    def from_dict(cls, raw: object) -> OverviewMarketValue:
        doc = _object(raw, "overview.marketValue")
        return cls(
            amount=CurrencyAmounts.from_dict(doc.get("amount"), "marketValue.amount"),
            amount_after_cost=CurrencyAmounts.from_dict(
                doc.get("amountAfterCost"), "marketValue.amountAfterCost"
            ),
        )


@dataclass(frozen=True)
class OverviewProfitLoss:
    amount: CurrencyAmounts
    amount_after_cost: CurrencyAmounts
    rate: Decimal
    rate_after_cost: Decimal

    @classmethod
    def from_dict(cls, raw: object) -> OverviewProfitLoss:
        doc = _object(raw, "overview.profitLoss")
        return cls(
            amount=CurrencyAmounts.from_dict(doc.get("amount"), "profitLoss.amount"),
            amount_after_cost=CurrencyAmounts.from_dict(
                doc.get("amountAfterCost"), "profitLoss.amountAfterCost"
            ),
            rate=_decimal(doc.get("rate"), "overview.profitLoss.rate"),
            rate_after_cost=_decimal(
                doc.get("rateAfterCost"), "overview.profitLoss.rateAfterCost"
            ),
        )


@dataclass(frozen=True)
class OverviewDailyProfitLoss:
    amount: CurrencyAmounts
    rate: Decimal

    @classmethod
    def from_dict(cls, raw: object) -> OverviewDailyProfitLoss:
        doc = _object(raw, "overview.dailyProfitLoss")
        return cls(
            amount=CurrencyAmounts.from_dict(doc.get("amount"), "dailyProfitLoss.amount"),
            rate=_decimal(doc.get("rate"), "overview.dailyProfitLoss.rate"),
        )


@dataclass(frozen=True)
class TossHoldingsOverview:
    total_purchase_amount: CurrencyAmounts
    market_value: OverviewMarketValue
    profit_loss: OverviewProfitLoss
    daily_profit_loss: OverviewDailyProfitLoss
    items: tuple[TossHolding, ...]

    @classmethod
    def from_api_response(cls, response: object) -> TossHoldingsOverview:
        result = _object(_object(response, "holdings response").get("result"), "result")
        items = result.get("items")
        if not isinstance(items, list):
            raise ExternalBrokerContractError("holdings items must be an array")
        return cls(
            total_purchase_amount=CurrencyAmounts.from_dict(
                result.get("totalPurchaseAmount"), "totalPurchaseAmount"
            ),
            market_value=OverviewMarketValue.from_dict(result.get("marketValue")),
            profit_loss=OverviewProfitLoss.from_dict(result.get("profitLoss")),
            daily_profit_loss=OverviewDailyProfitLoss.from_dict(
                result.get("dailyProfitLoss")
            ),
            items=tuple(TossHolding.from_dict(item) for item in items),
        )


def _iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ExternalBrokerContractError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ExternalBrokerContractError(f"{name} must include timezone")
    return text


def _decimal_text(value: Decimal | None) -> str | None:
    return None if value is None else str(value)


@dataclass(frozen=True)
class ExternalPosition:
    """A broker-observed position that can never grant execution ownership."""

    position_id: str
    symbol: str
    name: str
    market: str
    currency: str
    quantity: Decimal
    current_price: Decimal
    actual_avg_entry: Decimal
    market_value: MarketValue
    profit_loss: ProfitLoss
    daily_profit_loss: DailyProfitLoss
    cost: HoldingCost
    ownership: str = "MANUAL_EXTERNAL"
    execution_authority: str = "ADVISORY_ONLY"

    def __post_init__(self) -> None:
        _text(self.position_id, "position_id")
        _text(self.symbol, "symbol")
        _text(self.name, "name")
        _text(self.market, "market")
        _text(self.currency, "currency")
        if self.ownership != "MANUAL_EXTERNAL":
            raise ExternalBrokerContractError("external ownership must be MANUAL_EXTERNAL")
        if self.execution_authority != "ADVISORY_ONLY":
            raise ExternalBrokerContractError(
                "external execution_authority must be ADVISORY_ONLY"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "position_id": self.position_id,
            "symbol": self.symbol,
            "name": self.name,
            "market": self.market,
            "currency": self.currency,
            "quantity": str(self.quantity),
            "current_price": str(self.current_price),
            "actual_avg_entry": str(self.actual_avg_entry),
            "market_value": {
                "purchase_amount": str(self.market_value.purchase_amount),
                "amount": str(self.market_value.amount),
                "amount_after_cost": str(self.market_value.amount_after_cost),
            },
            "profit_loss": {
                "amount": str(self.profit_loss.amount),
                "amount_after_cost": str(self.profit_loss.amount_after_cost),
                "rate": str(self.profit_loss.rate),
                "rate_after_cost": str(self.profit_loss.rate_after_cost),
            },
            "daily_profit_loss": {
                "amount": str(self.daily_profit_loss.amount),
                "rate": str(self.daily_profit_loss.rate),
            },
            "cost": {
                "commission": str(self.cost.commission),
                "tax": _decimal_text(self.cost.tax),
            },
            "ownership": self.ownership,
            "execution_authority": self.execution_authority,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ExternalPosition:
        doc = _object(raw, "external position")
        market_value = _object(doc.get("market_value"), "market_value")
        profit_loss = _object(doc.get("profit_loss"), "profit_loss")
        daily = _object(doc.get("daily_profit_loss"), "daily_profit_loss")
        cost = _object(doc.get("cost"), "cost")
        return cls(
            position_id=_text(doc.get("position_id"), "position_id"),
            symbol=_text(doc.get("symbol"), "symbol"),
            name=_text(doc.get("name"), "name"),
            market=_text(doc.get("market"), "market"),
            currency=_text(doc.get("currency"), "currency"),
            quantity=_decimal(doc.get("quantity"), "quantity"),
            current_price=_decimal(doc.get("current_price"), "current_price"),
            actual_avg_entry=_decimal(doc.get("actual_avg_entry"), "actual_avg_entry"),
            market_value=MarketValue(
                purchase_amount=_decimal(
                    market_value.get("purchase_amount"), "market_value.purchase_amount"
                ),
                amount=_decimal(market_value.get("amount"), "market_value.amount"),
                amount_after_cost=_decimal(
                    market_value.get("amount_after_cost"), "market_value.amount_after_cost"
                ),
            ),
            profit_loss=ProfitLoss(
                amount=_decimal(profit_loss.get("amount"), "profit_loss.amount"),
                amount_after_cost=_decimal(
                    profit_loss.get("amount_after_cost"), "profit_loss.amount_after_cost"
                ),
                rate=_decimal(profit_loss.get("rate"), "profit_loss.rate"),
                rate_after_cost=_decimal(
                    profit_loss.get("rate_after_cost"), "profit_loss.rate_after_cost"
                ),
            ),
            daily_profit_loss=DailyProfitLoss(
                amount=_decimal(daily.get("amount"), "daily_profit_loss.amount"),
                rate=_decimal(daily.get("rate"), "daily_profit_loss.rate"),
            ),
            cost=HoldingCost(
                commission=_decimal(cost.get("commission"), "cost.commission"),
                tax=_decimal(cost.get("tax"), "cost.tax", nullable=True),
            ),
            ownership=_text(doc.get("ownership"), "ownership"),
            execution_authority=_text(
                doc.get("execution_authority"), "execution_authority"
            ),
        )


@dataclass(frozen=True)
class ExternalBrokerCash:
    """Official cash buying-power. Missing USD is None, never a silent 0."""

    krw: Decimal
    usd: Decimal | None = None

    def to_dict(self) -> dict[str, Any]:
        return {"krw": str(self.krw), "usd": _decimal_text(self.usd)}

    @classmethod
    def from_dict(cls, raw: object) -> ExternalBrokerCash:
        doc = _object(raw, "cash")
        return cls(
            krw=_decimal(doc.get("krw"), "cash.krw"),
            usd=_decimal(doc.get("usd"), "cash.usd", nullable=True),
        )


@dataclass(frozen=True)
class ExternalBrokerTotals:
    """Holdings overview in KRW terms as Toss already converted them."""

    purchase_krw: Decimal
    market_krw: Decimal
    pnl_krw: Decimal
    pnl_rate: Decimal
    daily_pnl_krw: Decimal
    daily_pnl_rate: Decimal

    def to_dict(self) -> dict[str, Any]:
        return {
            "purchase_krw": str(self.purchase_krw),
            "market_krw": str(self.market_krw),
            "pnl_krw": str(self.pnl_krw),
            "pnl_rate": str(self.pnl_rate),
            "daily_pnl_krw": str(self.daily_pnl_krw),
            "daily_pnl_rate": str(self.daily_pnl_rate),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ExternalBrokerTotals:
        doc = _object(raw, "totals")
        return cls(
            purchase_krw=_decimal(doc.get("purchase_krw"), "totals.purchase_krw"),
            market_krw=_decimal(doc.get("market_krw"), "totals.market_krw"),
            pnl_krw=_decimal(doc.get("pnl_krw"), "totals.pnl_krw"),
            pnl_rate=_decimal(doc.get("pnl_rate"), "totals.pnl_rate"),
            daily_pnl_krw=_decimal(doc.get("daily_pnl_krw"), "totals.daily_pnl_krw"),
            daily_pnl_rate=_decimal(doc.get("daily_pnl_rate"), "totals.daily_pnl_rate"),
        )


@dataclass(frozen=True)
class ExternalBrokerSnapshot:
    schema_version: str
    snapshot_id: str
    broker: str
    account_id: str
    observed_at: str
    status: str
    positions: tuple[ExternalPosition, ...]
    cash: ExternalBrokerCash | None = None
    totals: ExternalBrokerTotals | None = None

    def __post_init__(self) -> None:
        if self.schema_version != "external_broker_snapshot.v1":
            raise ExternalBrokerContractError("unsupported external broker snapshot schema")
        _text(self.snapshot_id, "snapshot_id")
        if self.broker != "TOSS":
            raise ExternalBrokerContractError("broker must be TOSS")
        _text(self.account_id, "account_id")
        _iso(self.observed_at, "observed_at")
        if self.status != "LIVE":
            raise ExternalBrokerContractError("new external snapshot status must be LIVE")

    def to_dict(self) -> dict[str, Any]:
        payload = {
            "schema_version": self.schema_version,
            "snapshot_id": self.snapshot_id,
            "broker": self.broker,
            "account_id": self.account_id,
            "observed_at": self.observed_at,
            "status": self.status,
            "positions": [position.to_dict() for position in self.positions],
        }
        if self.cash is not None:
            payload["cash"] = self.cash.to_dict()
        if self.totals is not None:
            payload["totals"] = self.totals.to_dict()
        return payload

    @classmethod
    def from_dict(cls, raw: object) -> ExternalBrokerSnapshot:
        doc = _object(raw, "external broker snapshot")
        positions = doc.get("positions")
        if not isinstance(positions, list):
            raise ExternalBrokerContractError("positions must be an array")
        cash_raw = doc.get("cash")
        totals_raw = doc.get("totals")
        return cls(
            schema_version=_text(doc.get("schema_version"), "schema_version"),
            snapshot_id=_text(doc.get("snapshot_id"), "snapshot_id"),
            broker=_text(doc.get("broker"), "broker"),
            account_id=_text(doc.get("account_id"), "account_id"),
            observed_at=_text(doc.get("observed_at"), "observed_at"),
            status=_text(doc.get("status"), "status"),
            positions=tuple(ExternalPosition.from_dict(item) for item in positions),
            cash=None if cash_raw is None else ExternalBrokerCash.from_dict(cash_raw),
            totals=(
                None if totals_raw is None else ExternalBrokerTotals.from_dict(totals_raw)
            ),
        )


@dataclass(frozen=True)
class ExternalPositionEvent:
    event_id: str
    event_type: str
    position_id: str
    symbol: str
    before_quantity: str | None
    after_quantity: str | None
    before_avg_entry: str | None
    after_avg_entry: str | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "event_id": self.event_id,
            "event_type": self.event_type,
            "position_id": self.position_id,
            "symbol": self.symbol,
            "before_quantity": self.before_quantity,
            "after_quantity": self.after_quantity,
            "before_avg_entry": self.before_avg_entry,
            "after_avg_entry": self.after_avg_entry,
        }


@dataclass(frozen=True)
class ExternalBrokerSyncReceipt:
    schema_version: str
    sync_id: str
    broker: str
    account_id: str
    observed_at: str
    previous_snapshot_id: str | None
    snapshot_id: str
    events: tuple[ExternalPositionEvent, ...]

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "sync_id": self.sync_id,
            "broker": self.broker,
            "account_id": self.account_id,
            "observed_at": self.observed_at,
            "previous_snapshot_id": self.previous_snapshot_id,
            "snapshot_id": self.snapshot_id,
            "events": [event.to_dict() for event in self.events],
        }
