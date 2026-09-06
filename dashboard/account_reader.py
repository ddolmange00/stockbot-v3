"""계좌 화면(W13 §2-6) 시장 분리 투영 — 혼재 표 하나를 KR/US/합산으로 나눈다.

현재 계좌 화면은 **국장·미장이 한 표에 섞여** 있고 현금은 7칸 스트립 하나다(인벤토리 §1-7). 명세는
"시장별 3칸(가용·예약·평가) + 합산 1행"을 요구한다. 이 모듈은 이미 존재하는 ``MANUAL_EXTERNAL``
레인(브로커 스냅샷 투영)을 **추가 키**로만 확장한다 — 기존 ``items``·``cash``·``totals`` 키는 그대로
두어 구 화면이 계속 렌더된다(하위호환).

정직 규약:
  - 금액은 브로커가 준 Decimal 문자열을 **그대로 합산**해 문자열로 낸다(부동소수 재해석 0).
  - ``reserved``(예약/증거금)는 브로커 스냅샷 계약(``ExternalBrokerCash`` = krw·usd 매수가능액)에
    **없다** → 0 으로 접지 않고 ``UNSUPPORTED`` + 사유로 남긴다.
  - 합산(KRW 환산)은 환율이 있을 때만 낸다. 환율 부재 = ``UNSUPPORTED`` + 사유(0 으로 위장 금지).
  - 시장 라벨이 없는 행은 ``UNKNOWN`` 버킷으로 **보이게** 남긴다(조용히 KR 로 접지 않는다).
"""
from __future__ import annotations

from decimal import Decimal, InvalidOperation
from typing import Any

SCHEMA_VERSION = "account_by_market.v1"

#: 시장 버킷 — ``UNKNOWN`` 은 결함 가시화용이며 화면이 그 사유를 그대로 보여준다.
MARKET_BUCKETS = ("KR", "US", "UNKNOWN")

_CURRENCY_BY_MARKET = {"KR": "KRW", "US": "USD", "UNKNOWN": None}

_RESERVED_UNSUPPORTED = (
    "예약(주문 대기 증거금) 잔고는 브로커 조회 계약(계좌 매수가능액 krw/usd)에 없습니다 — "
    "0 이 아니라 미제공입니다."
)


def _decimal(value: Any) -> Decimal | None:
    """문자열/수치 → Decimal. 파싱 불가·비유한은 None(0 으로 강등하지 않는다)."""
    if value is None or isinstance(value, bool):
        return None
    try:
        number = Decimal(str(value))
    except (InvalidOperation, ValueError, ArithmeticError):
        return None
    return number if number.is_finite() else None


def _text(value: Decimal | None) -> str | None:
    return None if value is None else str(value)


def _market_of(row: dict[str, Any]) -> str:
    market = str(row.get("market") or "").strip().upper()
    if market in ("KR", "US"):
        return market
    currency = str(row.get("currency") or "").strip().upper()
    if currency == "KRW":
        return "KR"
    if currency == "USD":
        return "US"
    return "UNKNOWN"


def _row_amounts(row: dict[str, Any]) -> tuple[Decimal | None, Decimal | None, Decimal | None]:
    """(평가금액, 매입금액, 평가손익) — 브로커가 각인한 값만 읽는다(재계산 0)."""
    value = row.get("market_value") if isinstance(row.get("market_value"), dict) else {}
    pnl = row.get("profit_loss") if isinstance(row.get("profit_loss"), dict) else {}
    return (
        _decimal(value.get("amount")),
        _decimal(value.get("purchase_amount")),
        _decimal(pnl.get("amount")),
    )


def build_account_by_market(lane: dict[str, Any]) -> dict[str, Any]:
    """``positions.lanes.MANUAL_EXTERNAL`` → 시장별 현금·보유 + KRW 합산.

    입력 레인을 변형하지 않는다(호출부가 같은 dict 를 계속 쓴다). 반환은 레인에 additive 로
    얹을 ``by_market`` 블록 하나다.
    """
    items = lane.get("items") if isinstance(lane.get("items"), list) else []
    cash = lane.get("cash") if isinstance(lane.get("cash"), dict) else {}
    usdkrw = _decimal(lane.get("usdkrw"))

    buckets: dict[str, dict[str, Any]] = {}
    for name in MARKET_BUCKETS:
        buckets[name] = {
            "market": name,
            "currency": _CURRENCY_BY_MARKET[name],
            "cash": {
                "available": None,
                "reserved": None,
                "reserved_status": "UNSUPPORTED",
                "reserved_reason": _RESERVED_UNSUPPORTED,
                "evaluation": None,
            },
            "holdings": [],
            "holdings_count": 0,
            "market_value": None,
            "purchase_value": None,
            "unrealized_pnl": None,
            "blank_reason": None,
        }
    buckets["KR"]["cash"]["available"] = _text(_decimal(cash.get("krw")))
    buckets["US"]["cash"]["available"] = _text(_decimal(cash.get("usd")))

    totals: dict[str, dict[str, Decimal | None]] = {
        name: {"value": None, "purchase": None, "pnl": None} for name in MARKET_BUCKETS
    }
    for row in items:
        if not isinstance(row, dict):
            continue
        market = _market_of(row)
        bucket = buckets[market]
        bucket["holdings"].append(row)
        bucket["holdings_count"] += 1
        value, purchase, pnl = _row_amounts(row)
        for key, amount in (("value", value), ("purchase", purchase), ("pnl", pnl)):
            if amount is None:
                continue
            current = totals[market][key]
            totals[market][key] = amount if current is None else current + amount

    for name in MARKET_BUCKETS:
        bucket = buckets[name]
        bucket["market_value"] = _text(totals[name]["value"])
        bucket["purchase_value"] = _text(totals[name]["purchase"])
        bucket["unrealized_pnl"] = _text(totals[name]["pnl"])
        bucket["cash"]["evaluation"] = bucket["market_value"]
        if not bucket["holdings_count"]:
            bucket["blank_reason"] = (
                f"{name} 보유 0건입니다."
                if name != "UNKNOWN" else None
            )
        elif name == "UNKNOWN":
            bucket["blank_reason"] = (
                "시장 라벨이 없는 보유 행입니다 — 브로커 스냅샷의 market/currency 결손이며 "
                "KR/US 합산에서 제외됩니다."
            )

    kr_value = totals["KR"]["value"]
    us_value = totals["US"]["value"]
    if usdkrw is not None and usdkrw > 0:
        converted = None
        if us_value is not None:
            converted = us_value * usdkrw
        parts = [part for part in (kr_value, converted) if part is not None]
        total_krw = sum(parts, Decimal("0")) if parts else None
        total_block = {
            "status": "MEASURED",
            "basis": "KRW",
            "usdkrw": _text(usdkrw),
            "fx_source": lane.get("fx_source"),
            "kr_market_value_krw": _text(kr_value),
            "us_market_value_krw": _text(converted),
            "market_value_krw": _text(total_krw),
            "blank_reason": None,
        }
    else:
        total_block = {
            "status": "UNSUPPORTED",
            "basis": "KRW",
            "usdkrw": None,
            "fx_source": lane.get("fx_source"),
            "kr_market_value_krw": _text(kr_value),
            "us_market_value_krw": None,
            "market_value_krw": None,
            "blank_reason": (
                "USD/KRW 환율이 스냅샷에 없어 두 시장을 한 통화로 합산하지 않습니다 — "
                "시장별 금액만 읽어 주십시오."
            ),
        }

    return {
        "schema_version": SCHEMA_VERSION,
        "KR": buckets["KR"],
        "US": buckets["US"],
        "UNKNOWN": buckets["UNKNOWN"],
        "total": total_block,
        "row_count": sum(buckets[name]["holdings_count"] for name in MARKET_BUCKETS),
        "source": "positions.lanes.MANUAL_EXTERNAL",
    }


__all__ = ["MARKET_BUCKETS", "SCHEMA_VERSION", "build_account_by_market"]
