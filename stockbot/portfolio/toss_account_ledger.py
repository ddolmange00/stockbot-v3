"""Local Toss account follow-up: frozen entry reviews and daily P&L samples.

This module never calls Toss or any order path.  The isolated poller feeds it
receipts after a successful GET-only sync.
"""
from __future__ import annotations

import json
import re
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJobError,
    submit_analyze_symbol,
)
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.horizon_scoring import build_horizon_decision_scores
from stockbot.shared.paths import (
    capital_flow_log_path,
    capital_samples_dir,
    toss_entry_reviews_dir,
    toss_orders_dir,
    toss_pnl_samples_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.log_partition import append_dated_jsonl, dated_log_partition_paths

_KST = ZoneInfo("Asia/Seoul")
_SCALE_IN = "INCREASED"
_NEW = "NEW"


def _kst_date(observed_at: str) -> str:
    parsed = datetime.fromisoformat(observed_at.replace("Z", "+00:00"))
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.astimezone(_KST).date().isoformat()


def entry_review_path(state_dir: str | Path, position_id: str) -> Path:
    safe = "".join(ch if ch.isalnum() or ch in "._-" else "_" for ch in position_id)
    return toss_entry_reviews_dir(state_dir) / f"{safe}.json"


def apply_position_events(
    events: tuple[Any, ...],
    *,
    state_dir: str | Path,
    observed_at: str,
    actor: str,
) -> list[dict[str, Any]]:
    """Record first-seen buy receipts and scale-in counts. Queue analysis for new names.

    ``actor`` names the process writing this row (analysis-job provenance) — no default: a quiet
    fallback here would silently mislabel whichever process happens to call this next.
    """
    updated: list[dict[str, Any]] = []
    for event in events:
        event_type = getattr(event, "event_type", None) or (
            event.get("event_type") if isinstance(event, dict) else None
        )
        position_id = getattr(event, "position_id", None) or (
            event.get("position_id") if isinstance(event, dict) else None
        )
        symbol = getattr(event, "symbol", None) or (
            event.get("symbol") if isinstance(event, dict) else None
        )
        if not isinstance(position_id, str) or not isinstance(symbol, str):
            continue
        if event_type == _NEW:
            updated.append(_open_review(
                state_dir, event, observed_at=observed_at, actor=actor,
            ))
        elif event_type == _SCALE_IN:
            updated.append(_mark_scale_in(
                state_dir, event, observed_at=observed_at, actor=actor,
            ))
    return [row for row in updated if row]


def _open_review(
    state_dir: str | Path, event: Any, *, observed_at: str, actor: str,
) -> dict[str, Any]:
    position_id = event.position_id if hasattr(event, "position_id") else event["position_id"]
    symbol = event.symbol if hasattr(event, "symbol") else event["symbol"]
    path = entry_review_path(state_dir, position_id)
    existing = read_json_or_none(path)
    if isinstance(existing, dict) and existing.get("first_seen_at"):
        return existing
    # A KRX short code is six digits and uppercase letters, a digit first (letters since 2024:
    # 0009K0); "any letter -> US" put such a KR holding under US.
    market = "KR" if re.fullmatch(r"[0-9][0-9A-Z]{5}", symbol) else "US"
    after_qty = (
        event.after_quantity if hasattr(event, "after_quantity") else event.get("after_quantity")
    )
    after_avg = (
        event.after_avg_entry if hasattr(event, "after_avg_entry") else event.get("after_avg_entry")
    )
    receipt = {
        "schema_version": "toss_entry_review.v1",
        "position_id": position_id,
        "symbol": symbol,
        "market": market,
        "first_seen_at": observed_at,
        "entry_qty": after_qty,
        "entry_avg": after_avg,
        "scale_in_count": 0,
        "buy_score": None,
        "buy_score_status": "PENDING_ANALYSIS",
        "buy_score_frozen_at": None,
        "execution_authority": "ADVISORY_ONLY",
    }
    write_json(path, receipt)
    try:
        submit_analyze_symbol(
            state_dir,
            symbol=symbol,
            fallback_name=symbol,
            actor=actor,
            market=market,
        )
    except (AnalyzeSymbolJobError, OSError, ValueError):
        receipt["analysis_submit"] = "FAILED"
        write_json(path, receipt)
    return receipt


def _mark_scale_in(
    state_dir: str | Path, event: Any, *, observed_at: str, actor: str,
) -> dict[str, Any]:
    position_id = event.position_id if hasattr(event, "position_id") else event["position_id"]
    path = entry_review_path(state_dir, position_id)
    current = read_json_or_none(path)
    if not isinstance(current, dict):
        return _open_review(state_dir, event, observed_at=observed_at, actor=actor)
    current["scale_in_count"] = int(current.get("scale_in_count") or 0) + 1
    current["last_scale_in_at"] = observed_at
    after_qty = (
        event.after_quantity if hasattr(event, "after_quantity") else event.get("after_quantity")
    )
    after_avg = (
        event.after_avg_entry if hasattr(event, "after_avg_entry") else event.get("after_avg_entry")
    )
    current["last_scale_in_qty"] = after_qty
    current["last_scale_in_avg"] = after_avg
    write_json(path, current)
    return current


#: 시장별 계좌 — (시장, 통화, 예수금 키). 시장은 따로 굴러가는 계좌라 환산하지 않는다(STRATEGY §1).
_SAMPLE_MARKETS: tuple[tuple[str, str, str], ...] = (("KR", "KRW", "krw"), ("US", "USD", "usd"))


def sample_market_values(snapshot: Any) -> dict[str, dict[str, Any]]:
    """시장마다 그 통화의 예수금 + 그 시장·그 통화 보유 평가액 = 그 시장 계좌 NAV(환산 없음).

    데스크 계좌 성장곡선(``ui.account.v1`` ``curve.markets``)의 일별 원천이다. 규칙은 표면의
    시장 블록(``account_toss.market_block``)과 같다: 그 시장의 다른 통화 보유는 합계에서 빼고
    건수만 남기며, 예수금을 모르면 NAV 를 만들지 않는다(0 으로 강등 금지).
    """
    cash = getattr(snapshot, "cash", None)
    out: dict[str, dict[str, Any]] = {}
    for market, currency, cash_key in _SAMPLE_MARKETS:
        rows = [p for p in snapshot.positions if p.market == market]
        counted = [p for p in rows if p.currency == currency]
        holdings = sum((p.market_value.amount for p in counted), Decimal("0"))
        cash_value = getattr(cash, cash_key, None) if cash is not None else None
        nav = None if cash_value is None else cash_value + holdings
        out[market] = {
            "currency": currency,
            "cash": None if cash_value is None else str(cash_value),
            "holdings": str(holdings),
            "holding_count": len(counted),
            "excluded_count": len(rows) - len(counted),
            "nav": None if nav is None else str(nav),
            "blank_reason": (
                None if nav is not None
                else f"{currency} 예수금 판독 실패 — 0 으로 강등하지 않고 NAV 를 만들지 않습니다."
            ),
        }
    return out


def write_daily_pnl_sample(
    snapshot: Any,
    *,
    learning_dir: str | Path,
    observed_at: str,
) -> Path:
    """Overwrite today's sample so week/month rollups start from first live day.

    ``market_values`` = 시장별 계좌 NAV(그 통화, 환산 없음) — 데스크 시장별 성장곡선의 원천.
    """
    day = _kst_date(observed_at)
    dest = toss_pnl_samples_dir(learning_dir) / f"{day}.json"
    totals = snapshot.totals
    cash = snapshot.cash
    payload = {
        "schema_version": "toss_pnl_sample.v1",
        "kst_date": day,
        "observed_at": observed_at,
        "snapshot_id": snapshot.snapshot_id,
        "position_count": len(snapshot.positions),
        "totals": None if totals is None else totals.to_dict(),
        "cash": None if cash is None else cash.to_dict(),
        "markets": sorted({position.market for position in snapshot.positions}),
        "market_values": sample_market_values(snapshot),
    }
    write_json(dest, payload)
    return dest


def advisory_action_band(pnl_rate: Decimal, *, scale_in_count: int) -> dict[str, Any]:
    """Deterministic suggestion menu. Never an order."""
    if pnl_rate < 0:
        options = ("SCALE_IN", "PARTIAL_CUT", "FULL_CUT")
        primary = "PARTIAL_CUT" if scale_in_count else "REVIEW"
    elif pnl_rate > 0:
        options = ("PARTIAL_TAKE", "ADD", "FULL_TAKE")
        primary = "PARTIAL_TAKE"
    else:
        options = ("HOLD",)
        primary = "HOLD"
    return {
        "primary": primary,
        "options": list(options),
        "execution_authority": "ADVISORY_ONLY",
        "scale_in_count": scale_in_count,
    }


def load_entry_reviews(state_dir: str | Path) -> dict[str, dict[str, Any]]:
    root = toss_entry_reviews_dir(state_dir)
    if not root.exists():
        return {}
    rows: dict[str, dict[str, Any]] = {}
    for path in root.glob("*.json"):
        try:
            body = read_json_or_none(path)
        except (OSError, ValueError):
            continue
        if isinstance(body, dict) and isinstance(body.get("position_id"), str):
            rows[body["position_id"]] = body
    return rows


def parse_decimal(value: object) -> Decimal | None:
    """주문 원장 값(문자열 Decimal) → :class:`Decimal`. 판독 불가·비유한은 ``None``(0 강등 금지).

    복기 계층(:mod:`trade.application.trade_plan_review`)도 같은 원장 행을 읽으므로 이 파서를
    공유한다 — 사본을 두면 같은 문자열이 두 규칙으로 해석된다.
    """
    if value is None or isinstance(value, bool):
        return None
    try:
        parsed = Decimal(str(value).strip())
    except (InvalidOperation, ArithmeticError, ValueError, TypeError):
        return None
    return parsed if parsed.is_finite() else None


def apply_live_quotes_to_lane(lane: dict[str, Any], quotes: dict[str, Any] | None) -> dict[str, Any]:
    """Replace Toss lastPrice with a fresh quote_poll tick. Quantity and avg stay Toss."""
    items = lane.get("items")
    if not isinstance(items, list) or not items:
        lane["live_quote_count"] = 0
        return lane
    rows = quotes.get("quotes") if isinstance(quotes, dict) else None
    if not isinstance(rows, dict):
        rows = {}
    live = 0
    for item in items:
        if not isinstance(item, dict):
            continue
        market = str(item.get("market") or "KR").strip().upper()
        symbol = str(item.get("symbol") or "").strip().upper()
        quote = rows.get(f"{market}_{symbol}")
        price = parse_decimal((quote or {}).get("price")) if isinstance(quote, dict) else None
        qty = parse_decimal(item.get("quantity"))
        avg = parse_decimal(item.get("actual_avg_entry"))
        usable = (
            isinstance(quote, dict)
            and quote.get("valid") is True
            and price is not None
            and price > 0
            and qty is not None
            and qty > 0
            and avg is not None
            and avg > 0
        )
        if not usable:
            item["_price_source"] = "toss_holdings"
            continue
        purchase = qty * avg
        market_value = qty * price
        pnl = market_value - purchase
        rate = (pnl / purchase) if purchase != 0 else Decimal("0")
        cost = item.get("cost") if isinstance(item.get("cost"), dict) else {}
        commission = parse_decimal(cost.get("commission")) or Decimal("0")
        after_cost = market_value - commission
        after_pnl = after_cost - purchase
        after_rate = (after_pnl / purchase) if purchase != 0 else Decimal("0")
        market_doc = item.get("market_value") if isinstance(item.get("market_value"), dict) else {}
        item["current_price"] = str(price)
        item["market_value"] = {
            "purchase_amount": str(market_doc.get("purchase_amount") or purchase),
            "amount": str(market_value),
            "amount_after_cost": str(after_cost),
        }
        item["profit_loss"] = {
            "amount": str(pnl),
            "amount_after_cost": str(after_pnl),
            "rate": str(rate),
            "rate_after_cost": str(after_rate),
        }
        prev = parse_decimal(quote.get("prev_close"))
        if prev is not None and prev > 0:
            daily = (price - prev) * qty
            item["daily_profit_loss"] = {
                "amount": str(daily),
                "rate": str((price / prev) - 1),
            }
        item["_price_source"] = "quote_poll_stale" if quote.get("stale") else "quote_poll"
        item["_quote_asof"] = quote.get("asof_utc")
        item["_quote_session"] = quote.get("session")
        live += 1
    kr_items = [
        item for item in items
        if isinstance(item, dict) and str(item.get("currency") or item.get("market") or "") in {
            "KRW", "KR",
        }
    ]
    if live and kr_items and all(
        str(item.get("_price_source") or "").startswith("quote_poll") for item in kr_items
    ):
        purchase = sum((parse_decimal((item.get("market_value") or {}).get("purchase_amount")) or Decimal("0")) for item in kr_items)
        market_krw = sum((parse_decimal((item.get("market_value") or {}).get("amount")) or Decimal("0")) for item in kr_items)
        pnl = market_krw - purchase
        daily = sum((parse_decimal((item.get("daily_profit_loss") or {}).get("amount")) or Decimal("0")) for item in kr_items)
        totals = lane.get("totals") if isinstance(lane.get("totals"), dict) else {}
        lane["totals"] = {
            **totals,
            "purchase_krw": str(purchase),
            "market_krw": str(market_krw),
            "pnl_krw": str(pnl),
            "pnl_rate": str((pnl / purchase) if purchase != 0 else Decimal("0")),
            "daily_pnl_krw": str(daily),
        }
        lane["totals_source"] = "quote_poll"
    lane["live_quote_count"] = live
    return lane


def _score_payload(analysis: Any) -> dict[str, Any] | None:
    try:
        receipt = build_horizon_decision_scores(analysis)
    except (TypeError, ValueError, AttributeError):
        return None
    swing = (receipt.get("scores") or {}).get("SWING") if isinstance(receipt, dict) else None
    if not isinstance(swing, dict):
        return None
    score = swing.get("score")
    if score is None:
        return {
            "status": str(swing.get("status") or "INSUFFICIENT_DATA"),
            "score": None,
            "grade": swing.get("grade"),
            "horizon": "SWING",
            "analysis_id": getattr(analysis, "analysis_id", None),
            "analysis_revision": getattr(analysis, "revision", None),
            "pit_cutoff": getattr(analysis, "pit_cutoff", None),
        }
    return {
        "status": "SCORED",
        "score": score,
        "grade": swing.get("grade"),
        "horizon": "SWING",
        "analysis_id": getattr(analysis, "analysis_id", None),
        "analysis_revision": getattr(analysis, "revision", None),
        "pit_cutoff": getattr(analysis, "pit_cutoff", None),
    }


def classify_entry_style(
    *,
    first_seen_at: str | None,
    analysis_pit: str | None,
    has_thesis: bool,
) -> str:
    """Receipt-only style tag. Missing evidence stays UNKNOWN, never IMPULSIVE by default."""
    if has_thesis and analysis_pit and first_seen_at:
        try:
            seen = datetime.fromisoformat(first_seen_at.replace("Z", "+00:00"))
            pit = datetime.fromisoformat(analysis_pit.replace("Z", "+00:00"))
        except ValueError:
            return "UNKNOWN"
        if pit <= seen:
            return "PLANNED"
    if has_thesis:
        return "PLANNED"
    if analysis_pit and first_seen_at:
        try:
            seen = datetime.fromisoformat(first_seen_at.replace("Z", "+00:00"))
            pit = datetime.fromisoformat(analysis_pit.replace("Z", "+00:00"))
        except ValueError:
            return "UNKNOWN"
        if pit <= seen:
            return "PLANNED"
        return "UNKNOWN"
    return "UNKNOWN"


def freeze_pending_buy_scores(
    state_dir: str | Path,
    *,
    observe_dir: str | Path,
) -> list[dict[str, Any]]:
    """Freeze the first available SWING research score. Later analyses do not overwrite it."""
    store = CompanyAnalysisStore(observe_dir)
    updated: list[dict[str, Any]] = []
    for review in load_entry_reviews(state_dir).values():
        symbol = review.get("symbol")
        market = str(review.get("market") or "KR")
        if not isinstance(symbol, str):
            continue
        analysis = store.load(market, symbol)
        current = _score_payload(analysis) if analysis is not None else None
        if current is not None:
            review["stock_score"] = current.get("score")
            review["stock_score_status"] = current.get("status")
            review["stock_score_grade"] = current.get("grade")
            review["stock_score_analysis_id"] = current.get("analysis_id")
        if review.get("buy_score_status") != "FROZEN" and current and current.get("score") is not None:
            review["buy_score"] = current["score"]
            review["buy_score_status"] = "FROZEN"
            review["buy_score_grade"] = current.get("grade")
            review["buy_score_horizon"] = "SWING"
            review["buy_score_frozen_at"] = datetime.now(UTC).isoformat()
            review["buy_score_analysis_id"] = current.get("analysis_id")
            review["buy_score_analysis_revision"] = current.get("analysis_revision")
        review["entry_style"] = classify_entry_style(
            first_seen_at=str(review.get("first_seen_at") or "") or None,
            analysis_pit=None if analysis is None else analysis.pit_cutoff,
            has_thesis=False,
        )
        write_json(entry_review_path(state_dir, review["position_id"]), review)
        updated.append(review)
    return updated


def summarize_pnl_windows(
    learning_dir: str | Path,
    *,
    as_of: date | None = None,
) -> dict[str, Any]:
    """Week/month/year only when a sample exists on/before the window start and today."""
    day = as_of or datetime.now(_KST).date()
    root = toss_pnl_samples_dir(learning_dir)
    samples: dict[str, dict[str, Any]] = {}
    if root.exists():
        for path in root.glob("*.json"):
            body = read_json_or_none(path)
            if isinstance(body, dict) and isinstance(body.get("kst_date"), str):
                samples[body["kst_date"]] = body

    def window(days: int, name: str) -> dict[str, Any]:
        start = day - timedelta(days=days - 1)
        start_key = start.isoformat()
        today_key = day.isoformat()
        covering = [
            samples[key] for key in sorted(samples)
            if start_key <= key <= today_key
        ]
        first = None
        for key in sorted(samples):
            if key <= start_key:
                first = samples[key]
            if key == start_key:
                break
        last = samples.get(today_key)
        if first is None or last is None:
            return {
                "window": name, "status": "INSUFFICIENT",
                "start": start_key, "end": today_key,
                "sample_count": len(covering),
                "return_rate": None, "start_market_krw": None, "end_market_krw": None,
                "blank_reason": "표본이 창 시작일과 오늘을 모두 덮지 않습니다.",
            }
        start_mv = parse_decimal((first.get("totals") or {}).get("market_krw"))
        end_mv = parse_decimal((last.get("totals") or {}).get("market_krw"))
        if start_mv is None or end_mv is None or start_mv == 0:
            return {
                "window": name, "status": "INSUFFICIENT",
                "start": start_key, "end": today_key,
                "sample_count": len(covering),
                "return_rate": None,
                "start_market_krw": None if start_mv is None else str(start_mv),
                "end_market_krw": None if end_mv is None else str(end_mv),
                "blank_reason": "평가금액이 없어 수익률을 계산하지 않습니다.",
            }
        return {
            "window": name, "status": "COVERED",
            "start": start_key, "end": today_key,
            "sample_count": len(covering),
            "return_rate": str((end_mv / start_mv) - 1),
            "start_market_krw": str(start_mv),
            "end_market_krw": str(end_mv),
            "blank_reason": None,
        }

    return {
        "schema_version": "toss_pnl_windows.v1",
        "as_of": day.isoformat(),
        "week": window(7, "week"),
        "month": window(30, "month"),
        "year": window(365, "year"),
    }


def _safe_order_id(order_id: str) -> str:
    return "".join(ch if ch.isalnum() or ch in "._-" else "_" for ch in order_id)


def parse_toss_order(raw: object) -> dict[str, Any] | None:
    if not isinstance(raw, dict):
        return None
    order_id = raw.get("orderId")
    symbol = raw.get("symbol")
    if not isinstance(order_id, str) or not order_id or not isinstance(symbol, str):
        return None
    execution = raw.get("execution") if isinstance(raw.get("execution"), dict) else {}
    return {
        "schema_version": "toss_order.v1",
        "order_id": order_id,
        "symbol": symbol,
        "side": raw.get("side"),
        "order_type": raw.get("orderType"),
        "time_in_force": raw.get("timeInForce"),
        "status": raw.get("status"),
        "price": raw.get("price"),
        "quantity": raw.get("quantity"),
        "currency": raw.get("currency"),
        "ordered_at": raw.get("orderedAt"),
        "canceled_at": raw.get("canceledAt"),
        "filled_quantity": execution.get("filledQuantity"),
        "average_filled_price": execution.get("averageFilledPrice"),
        "filled_amount": execution.get("filledAmount"),
        "commission": execution.get("commission"),
        "tax": execution.get("tax"),
        "filled_at": execution.get("filledAt"),
        "settlement_date": execution.get("settlementDate"),
    }


def upsert_toss_orders(state_dir: str | Path, orders: list[dict[str, Any]]) -> int:
    root = toss_orders_dir(state_dir)
    written = 0
    for row in orders:
        parsed = parse_toss_order(row) if "orderId" in row else row
        if not isinstance(parsed, dict) or not isinstance(parsed.get("order_id"), str):
            continue
        write_json(root / f"{_safe_order_id(parsed['order_id'])}.json", parsed)
        written += 1
    return written


def load_toss_orders(state_dir: str | Path, *, limit: int = 500) -> list[dict[str, Any]]:
    root = toss_orders_dir(state_dir)
    if not root.exists():
        return []
    rows: list[dict[str, Any]] = []
    for path in root.glob("*.json"):
        body = read_json_or_none(path)
        if isinstance(body, dict) and isinstance(body.get("order_id"), str):
            rows.append(body)
    rows.sort(key=lambda row: str(row.get("filled_at") or row.get("ordered_at") or ""), reverse=True)
    return rows[: max(0, limit)]


def order_stamp(row: dict[str, Any]) -> datetime | None:
    """체결 시각(``filled_at`` 우선, 없으면 ``ordered_at``). tz 없는 값은 KST 로 읽는다.

    기간 버킷·성장 곡선·복기 세션 날짜가 **같은 시각 해석**을 써야 화면의 같은 행이 같은 날짜로
    묶인다 — 그래서 여기 하나만 둔다.
    """
    raw = row.get("filled_at") or row.get("ordered_at")
    if not isinstance(raw, str) or not raw:
        return None
    try:
        parsed = datetime.fromisoformat(raw.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=_KST)
    return parsed


def _filled_qty(row: dict[str, Any]) -> Decimal | None:
    qty = parse_decimal(row.get("filled_quantity"))
    if (qty is None or qty <= 0) and str(row.get("status") or "") == "FILLED":
        qty = parse_decimal(row.get("quantity"))
    if qty is None or qty <= 0:
        return None
    return qty


def annotate_realized_order_pnl(orders: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """FIFO realized P&L on SELL fills. Unmatched sells stay blank, never a silent 0."""
    lots: dict[tuple[str, str], list[dict[str, Decimal]]] = {}
    chronological = sorted(
        orders,
        key=lambda row: (
            order_stamp(row) or datetime.min.replace(tzinfo=UTC),
            str(row.get("order_id") or ""),
        ),
    )
    annotated: dict[str, dict[str, Any]] = {}
    for row in chronological:
        out = dict(row)
        out["realized_pnl"] = None
        out["realized_status"] = "NOT_APPLICABLE"
        qty = _filled_qty(row)
        price = parse_decimal(row.get("average_filled_price") or row.get("price"))
        side = str(row.get("side") or "").upper()
        symbol = str(row.get("symbol") or "")
        currency = str(row.get("currency") or "")
        if qty is None or price is None or not symbol:
            annotated[str(row.get("order_id"))] = out
            continue
        key = (symbol, currency)
        commission = parse_decimal(row.get("commission")) or Decimal("0")
        tax = parse_decimal(row.get("tax")) or Decimal("0")
        if side == "BUY":
            lots.setdefault(key, []).append({
                "qty": qty, "price": price, "fee": commission + tax,
            })
            out["realized_status"] = "OPEN_LOT"
        elif side == "SELL":
            remaining = qty
            realized = Decimal("0")
            matched = Decimal("0")
            leftover = lots.setdefault(key, [])
            while remaining > 0 and leftover:
                lot = leftover[0]
                take = min(remaining, lot["qty"])
                fee_share = (lot["fee"] * take / lot["qty"]) if lot["qty"] else Decimal("0")
                realized += (price - lot["price"]) * take - fee_share
                lot["qty"] -= take
                lot["fee"] -= fee_share
                remaining -= take
                matched += take
                if lot["qty"] <= 0:
                    leftover.pop(0)
            sell_fee = commission + tax
            if matched > 0:
                realized -= sell_fee * matched / qty
                out["realized_pnl"] = str(realized)
            if remaining > 0 and matched == 0:
                out["realized_status"] = "UNMATCHED"
            elif remaining > 0:
                out["realized_status"] = "PARTIAL_MATCH"
            else:
                out["realized_status"] = "REALIZED"
        annotated[str(row.get("order_id"))] = out
    return [annotated.get(str(row.get("order_id")), dict(row)) for row in orders]


def _period_bucket(stamp: datetime | None, *, today: date) -> str | None:
    if stamp is None:
        return None
    day = stamp.astimezone(_KST).date()
    if day == today:
        return "today"
    if day.isocalendar()[:2] == today.isocalendar()[:2]:
        return "week"
    if (day.year, day.month) == (today.year, today.month):
        return "month"
    if day.year == today.year:
        return "year"
    return "earlier"


def convert_usd_to_krw(amount: Decimal, usdkrw: Decimal | None) -> Decimal | None:
    if usdkrw is None or usdkrw <= 0:
        return None
    return amount * usdkrw


def realized_map_to_krw(
    by_ccy: dict[str, Decimal],
    *,
    usdkrw: Decimal | None,
) -> tuple[Decimal | None, str | None]:
    """Sum native realized P&L into KRW. USD uses the supplied live rate, never a silent 0."""
    total = Decimal("0")
    saw_usd = False
    for ccy, amount in by_ccy.items():
        if ccy == "KRW":
            total += amount
        elif ccy == "USD":
            saw_usd = True
            converted = convert_usd_to_krw(amount, usdkrw)
            if converted is None:
                return None, "USD/KRW 환율이 없어 원화 합계를 만들지 않습니다."
            total += converted
        else:
            return None, f"{ccy} 는 환산 규칙이 없습니다."
    if not by_ccy:
        return Decimal("0"), None
    if saw_usd and usdkrw is None:
        return None, "USD/KRW 환율이 없어 원화 합계를 만들지 않습니다."
    return total, None


def _iso_week_key(day: date) -> str:
    iso = day.isocalendar()
    return f"{iso.year}-W{iso.week:02d}"


def build_realized_growth(
    orders: list[dict[str, Any]],
    *,
    as_of: date,
    usdkrw: Decimal | None,
) -> dict[str, Any]:
    """Cumulative realized P&L from the first fill. Flat days stay on the curve."""
    daily_native: dict[str, dict[str, Decimal]] = {}
    first: date | None = None
    for row in orders:
        stamp = order_stamp(row)
        if stamp is None:
            continue
        day = stamp.astimezone(_KST).date()
        if first is None or day < first:
            first = day
        pnl = parse_decimal(row.get("realized_pnl"))
        if pnl is None:
            continue
        ccy = str(row.get("currency") or "UNKNOWN")
        bucket = daily_native.setdefault(day.isoformat(), {})
        bucket[ccy] = bucket.get(ccy, Decimal("0")) + pnl
    if first is None:
        return {
            "status": "EMPTY",
            "first_trade": None,
            "usdkrw": None if usdkrw is None else str(usdkrw),
            "fx_basis": "CURRENT_USDKRW" if usdkrw is not None else None,
            "daily": [], "weekly": [], "monthly": [],
            "blank_reason": "체결 시각이 없어 곡선을 그리지 않습니다.",
        }

    daily: list[dict[str, Any]] = []
    weekly_acc: dict[str, dict[str, Any]] = {}
    monthly_acc: dict[str, dict[str, Any]] = {}
    cumulative = Decimal("0")
    peak = Decimal("0")
    cursor = first
    while cursor <= as_of:
        native = daily_native.get(cursor.isoformat(), {})
        day_krw, reason = realized_map_to_krw(native, usdkrw=usdkrw)
        if day_krw is None:
            return {
                "status": "INSUFFICIENT",
                "first_trade": first.isoformat(),
                "usdkrw": None if usdkrw is None else str(usdkrw),
                "fx_basis": None,
                "daily": [], "weekly": [], "monthly": [],
                "blank_reason": reason,
            }
        cumulative += day_krw
        if cumulative > peak:
            peak = cumulative
        point = {
            "date": cursor.isoformat(),
            "realized_krw": str(day_krw),
            "cumulative_krw": str(cumulative),
            "native": {ccy: str(amount) for ccy, amount in sorted(native.items())},
        }
        daily.append(point)
        week_key = _iso_week_key(cursor)
        month_key = f"{cursor.year:04d}-{cursor.month:02d}"
        for store, key in ((weekly_acc, week_key), (monthly_acc, month_key)):
            slot = store.setdefault(key, {
                "key": key, "realized_krw": Decimal("0"), "cumulative_krw": Decimal("0"),
                "start": cursor.isoformat(), "end": cursor.isoformat(),
            })
            slot["realized_krw"] += day_krw
            slot["cumulative_krw"] = cumulative
            slot["end"] = cursor.isoformat()
        cursor += timedelta(days=1)

    def series(store: dict[str, dict[str, Any]]) -> list[dict[str, Any]]:
        return [
            {
                "date": row["end"],
                "key": row["key"],
                "start": row["start"],
                "end": row["end"],
                "realized_krw": str(row["realized_krw"]),
                "cumulative_krw": str(row["cumulative_krw"]),
            }
            for row in store.values()
        ]

    return {
        "status": "READY",
        "first_trade": first.isoformat(),
        "usdkrw": None if usdkrw is None else str(usdkrw),
        "fx_basis": "CURRENT_USDKRW",
        "daily": daily,
        "weekly": series(weekly_acc),
        "monthly": series(monthly_acc),
        "blank_reason": None,
    }


def _summarize_orders(
    rows: list[dict[str, Any]],
    *,
    usdkrw: Decimal | None,
) -> dict[str, Any]:
    by_ccy: dict[str, Decimal] = {}
    realized_count = 0
    unmatched = 0
    for row in rows:
        if row.get("realized_status") == "UNMATCHED":
            unmatched += 1
        pnl = parse_decimal(row.get("realized_pnl"))
        if pnl is None:
            continue
        realized_count += 1
        ccy = str(row.get("currency") or "UNKNOWN")
        by_ccy[ccy] = by_ccy.get(ccy, Decimal("0")) + pnl
    krw, reason = realized_map_to_krw(by_ccy, usdkrw=usdkrw)
    return {
        "fill_count": len(rows),
        "realized_count": realized_count,
        "unmatched_sells": unmatched,
        "realized_pnl": {ccy: str(amount) for ccy, amount in sorted(by_ccy.items())},
        "realized_pnl_krw": None if krw is None else str(krw),
        "realized_pnl_krw_blank": reason,
    }


def build_order_history_view(
    orders: list[dict[str, Any]],
    *,
    as_of: date | None = None,
    usdkrw: Decimal | float | str | None = None,
) -> dict[str, Any]:
    """Period-bucketed fills, FIFO totals, and growth from the first fill."""
    today = as_of or datetime.now(_KST).date()
    fx = parse_decimal(usdkrw)
    annotated = annotate_realized_order_pnl(orders)
    buckets = {
        "today": [], "week": [], "month": [], "year": [], "earlier": [], "all": [],
    }
    months: dict[str, list[dict[str, Any]]] = {}
    for row in annotated:
        stamp = order_stamp(row)
        if _filled_qty(row) is None:
            continue
        row = dict(row)
        row["period"] = _period_bucket(stamp, today=today)
        day = None if stamp is None else stamp.astimezone(_KST).date()
        if day is not None:
            row["kst_date"] = day.isoformat()
            row["week_key"] = _iso_week_key(day)
            row["month_key"] = f"{day.year:04d}-{day.month:02d}"
            months.setdefault(row["month_key"], []).append(row)
        buckets["all"].append(row)
        period = row["period"]
        if period == "today":
            buckets["today"].append(row)
            buckets["week"].append(row)
            buckets["month"].append(row)
            buckets["year"].append(row)
        elif period == "week":
            buckets["week"].append(row)
            buckets["month"].append(row)
            buckets["year"].append(row)
        elif period == "month":
            buckets["month"].append(row)
            buckets["year"].append(row)
        elif period == "year":
            buckets["year"].append(row)
        elif period == "earlier":
            buckets["earlier"].append(row)

    month_catalog = []
    for key in sorted(months):
        month_catalog.append({
            "key": key,
            "summary": _summarize_orders(months[key], usdkrw=fx),
        })
    return {
        "schema_version": "toss_order_history.v1",
        "as_of": today.isoformat(),
        "usdkrw": None if fx is None else str(fx),
        "fx_source": None,
        "fx_basis": "CURRENT_USDKRW" if fx is not None else None,
        "growth": build_realized_growth(annotated, as_of=today, usdkrw=fx),
        "months": month_catalog,
        "periods": {
            name: {"items": rows, "summary": _summarize_orders(rows, usdkrw=fx)}
            for name, rows in buckets.items()
        },
    }


def pull_toss_order_history(client: Any, account_seq: int, *, max_pages: int = 5) -> list[dict[str, Any]]:
    """GET-only OPEN + CLOSED pages. Never calls modify/cancel/create."""
    collected: list[dict[str, Any]] = []
    lister = getattr(client, "list_orders", None)
    if not callable(lister):
        return collected
    open_page = lister(account_seq, status="OPEN")
    collected.extend(_orders_from_page(open_page))
    cursor: str | None = None
    for _ in range(max_pages):
        page = lister(account_seq, status="CLOSED", cursor=cursor)
        collected.extend(_orders_from_page(page))
        result = page.get("result") if isinstance(page, dict) else None
        if not isinstance(result, dict) or result.get("hasNext") is not True:
            break
        nxt = result.get("nextCursor")
        if not isinstance(nxt, str) or not nxt:
            break
        cursor = nxt
    return collected


def _orders_from_page(page: object) -> list[dict[str, Any]]:
    if not isinstance(page, dict):
        return []
    result = page.get("result")
    if not isinstance(result, dict) or not isinstance(result.get("orders"), list):
        return []
    return [row for row in result["orders"] if isinstance(row, dict)]


__all__ = [
    "advisory_action_band",
    "annotate_realized_order_pnl",
    "apply_live_quotes_to_lane",
    "apply_position_events",
    "build_order_history_view",
    "build_realized_growth",
    "classify_entry_style",
    "convert_usd_to_krw",
    "entry_review_path",
    "freeze_pending_buy_scores",
    "load_entry_reviews",
    "load_toss_orders",
    "order_stamp",
    "parse_decimal",
    "parse_toss_order",
    "pull_toss_order_history",
    "summarize_pnl_windows",
    "upsert_toss_orders",
    "write_daily_pnl_sample",
]


# ══════════════════════════════════════════════════════════════════════════════════════
# STR-1 — 실계좌 자본(NAV) 스냅샷 · 매매 외 현금흐름(입금) 원장
# ══════════════════════════════════════════════════════════════════════════════════════
# `STRATEGY.md` §1: 자본 SSOT = "토스 실계좌 예수금 + 보유 평가액, 원화 환산 통합 NAV".
# 이 절은 그 값을 **읽고·영속하고·명목자본과 대조**만 한다 — 섀도우 사이징 분모는 명목자본
# 그대로다(대표님 결정 2026-09-15). 사이징·리스크 함수는 이 절의 어떤 값도 읽지 않는다.
#
# 정직 규약(원칙 D): 결측을 0 으로 강등하지 않는다. USD 예수금 판독 실패·환율 부재·환율 stale 은
# 각각 NAV 를 **만들지 않는 사유**로 남고, 그 상태로 괴리를 계산하지 않는다.

CAPITAL_SNAPSHOT_SCHEMA = "capital_snapshot.v1"
CAPITAL_FLOW_SCHEMA = "capital_flow.v1"
CAPITAL_VIEW_SCHEMA = "capital_view.v1"
#: 매매 외 현금흐름 어휘. 입금만이 아니라 출금도 같은 원장에 남긴다 — 자본곡선 flow 조정은
#: 부호만 다른 같은 사건이고, 출금을 빼면 "왜 NAV 가 줄었나"를 사후에 복원할 수 없다.
CAPITAL_DEPOSIT = "CAPITAL_DEPOSIT"
CAPITAL_WITHDRAWAL = "CAPITAL_WITHDRAWAL"
#: 이 금액 미만의 순현금 변동은 사건으로 올리지 않는다(이자·소수점 정산 잡음). 1만원 =
#: 적립식 입금 최소 단위보다 훨씬 작고 잡음보다 크다 [prior].
CAPITAL_FLOW_MIN_KRW = Decimal("10000")
#: 환율 ``as_of`` 나이 상한(초). ``us_shadow_runner._USDKRW_MAX_AGE_SEC`` 와 같은 6시간 —
#: 금요일 종가로 월요일 NAV 를 환산하지 않는다.
CAPITAL_FX_MAX_AGE_SEC = 6 * 3600.0


def _fx_age_seconds(as_of: str | None, *, now: datetime) -> float | None:
    """환율 ``as_of``(ISO) 기준 나이(초). 파싱 불가·부재 = None(= 나이 미확인 → stale 취급)."""
    if not isinstance(as_of, str) or not as_of:
        return None
    try:
        moment = datetime.fromisoformat(as_of.replace("Z", "+00:00"))
    except ValueError:
        return None
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    return (now - moment).total_seconds()


def build_capital_snapshot(
    snapshot: Any,
    *,
    observed_at: str,
    usdkrw: Decimal | None = None,
    usdkrw_as_of: str | None = None,
) -> dict[str, Any]:
    """토스 GET 스냅샷 → ``capital_snapshot.v1``(NAV = 예수금 + 보유 평가, 원화 환산).

    NAV 는 **전 구성요소를 아는 경우에만** 만든다. USD 예수금 판독 실패(``cash.usd is None``)·
    USD 잔고가 있는데 환율 부재·환율 stale 은 ``nav_krw=None`` + 사유로 남는다(0 환산 금지).
    """
    totals = getattr(snapshot, "totals", None)
    cash = getattr(snapshot, "cash", None)
    holdings_krw = getattr(totals, "market_krw", None) if totals is not None else None
    cash_krw = getattr(cash, "krw", None) if cash is not None else None
    cash_usd = getattr(cash, "usd", None) if cash is not None else None
    now = datetime.fromisoformat(observed_at.replace("Z", "+00:00"))
    if now.tzinfo is None:
        now = now.replace(tzinfo=UTC)
    fx_age = _fx_age_seconds(usdkrw_as_of, now=now)
    fx_usable = (
        usdkrw is not None
        and usdkrw > 0
        and fx_age is not None
        and fx_age <= CAPITAL_FX_MAX_AGE_SEC
    )
    fx_status = (
        "OK" if fx_usable else ("STALE" if usdkrw is not None and usdkrw > 0 else "MISSING")
    )

    cash_usd_krw: Decimal | None = None
    nav: Decimal | None = None
    status = "OK"
    blank_reason: str | None = None
    if holdings_krw is None or cash_krw is None:
        status = "INCOMPLETE"
        blank_reason = "토스 스냅샷에 예수금 또는 보유 평가액이 없어 NAV 를 만들지 않습니다."
    elif cash_usd is None:
        status = "USD_CASH_UNKNOWN"
        blank_reason = "USD 예수금 판독 실패 — 0 으로 강등하지 않고 NAV 를 만들지 않습니다."
    elif cash_usd != 0 and not fx_usable:
        status = "FX_UNUSABLE"
        blank_reason = "USD/KRW 환율이 없거나 6시간을 넘겨 USD 예수금을 원화로 환산하지 않습니다."
    else:
        cash_usd_krw = (
            convert_usd_to_krw(cash_usd, usdkrw) if cash_usd != 0 else Decimal("0")
        )
        nav = cash_krw + cash_usd_krw + holdings_krw

    return {
        "schema_version": CAPITAL_SNAPSHOT_SCHEMA,
        "kst_date": _kst_date(observed_at),
        "observed_at": observed_at,
        "snapshot_id": getattr(snapshot, "snapshot_id", None),
        "status": status,
        "blank_reason": blank_reason,
        "nav_krw": None if nav is None else str(nav),
        "components": {
            "cash_krw": None if cash_krw is None else str(cash_krw),
            "cash_usd": None if cash_usd is None else str(cash_usd),
            "cash_usd_krw": None if cash_usd_krw is None else str(cash_usd_krw),
            "holdings_krw": None if holdings_krw is None else str(holdings_krw),
        },
        "fx": {
            "pair": "USD/KRW",
            "rate": None if usdkrw is None else str(usdkrw),
            "as_of": usdkrw_as_of,
            "age_sec": None if fx_age is None else round(fx_age, 1),
            "status": fx_status,
        },
        "position_count": len(getattr(snapshot, "positions", ()) or ()),
    }


def write_capital_snapshot(
    snapshot: Any,
    *,
    learning_dir: str | Path,
    observed_at: str,
    usdkrw: Decimal | None = None,
    usdkrw_as_of: str | None = None,
) -> tuple[Path, dict[str, Any]]:
    """오늘 자 자본 스냅샷을 덮어쓴다(하루 1파일 — 마지막 폴이 그날의 값).

    ``write_daily_pnl_sample`` 과 같은 규약이라 두 표본이 항상 같은 날짜 키를 갖는다.
    """
    payload = build_capital_snapshot(
        snapshot, observed_at=observed_at, usdkrw=usdkrw, usdkrw_as_of=usdkrw_as_of,
    )
    dest = capital_samples_dir(learning_dir) / f"{payload['kst_date']}.json"
    write_json(dest, payload)
    return dest, payload


def load_capital_snapshots(learning_dir: str | Path) -> list[dict[str, Any]]:
    """자본 스냅샷 전량(kst_date 오름차순). 부재·손상 파일은 건너뛴다(표시·측정 전용)."""
    root = capital_samples_dir(learning_dir)
    if not root.exists():
        return []
    rows: list[dict[str, Any]] = []
    for path in root.glob("*.json"):
        try:
            body = read_json_or_none(path)
        except (OSError, ValueError):
            continue
        if isinstance(body, dict) and isinstance(body.get("kst_date"), str):
            rows.append(body)
    rows.sort(key=lambda row: row["kst_date"])
    return rows


def _order_settlement_date(row: dict[str, Any]) -> str | None:
    """체결 행의 **현금 이동일**(KR 은 T+2). 없으면 None — 추정하지 않는다."""
    raw = row.get("settlement_date")
    if isinstance(raw, str) and len(raw) >= 10:
        return raw[:10]
    return None


#: 체결일 → 결제일 최대 지연(달력일). KR 현물은 T+2 **거래일**이라 연휴를 끼면 달력 4~5일까지
#: 벌어진다. 10 일은 그 최장 경우에도 여유가 있는 상한이고, 결제일이 결측인 행이 구간 밖임을
#: 판정하는 데만 쓴다(구간 안 결측은 여전히 판정 불가 = 사건 미생성).
_SETTLEMENT_LAG_MAX_DAYS = 10


def _settlement_window_verdict(
    row: dict[str, Any], *, after: str, through: str
) -> str:
    """이 체결 행이 ``(after, through]`` 결제 구간에 드는가 — ``in``·``out``·``unknown``.

    결제일이 있으면 그것으로 판정한다. 없으면 **체결일 경계**로만 판정한다: 체결 이전에 결제될
    수 없고(체결일 > through 면 구간 밖), 체결 후 :data:`_SETTLEMENT_LAG_MAX_DAYS` 를 넘겨
    결제되지도 않는다(체결일 + 상한 <= after 면 구간 밖). 그 사이면 ``unknown`` —
    추정하지 않는다.
    """
    settled = _order_settlement_date(row)
    if settled is not None:
        return "in" if after < settled <= through else "out"
    stamp = order_stamp(row)
    if stamp is None:
        return "unknown"
    filled_day = stamp.astimezone(_KST).date()
    try:
        after_day = date.fromisoformat(after)
        through_day = date.fromisoformat(through)
    except ValueError:
        return "unknown"
    if filled_day > through_day:
        return "out"
    if filled_day + timedelta(days=_SETTLEMENT_LAG_MAX_DAYS) <= after_day:
        return "out"
    return "unknown"


def settled_cash_flow_krw(
    orders: list[dict[str, Any]], *, after: str, through: str
) -> tuple[Decimal | None, str]:
    """``(after, through]`` 결제일 구간의 **매매 정산 현금흐름**(원화, 매도 plus/매수 minus).

    반환 ``(금액, basis)``. ``basis``:
      · ``settlement_date`` — 구간 판정에 쓸 결제일을 전부 읽었다(신뢰).
      · ``missing_settlement_date`` — **구간에 들 수 있는** 체결 중 결제일 없는 행이 있다 →
        금액 ``None``. 체결일로 대체 추정하지 않는다(T+2 를 당일로 읽으면 입금이 날조된다).
      · ``unsupported_currency`` — 구간 안 행이 KRW·USD 외 통화이거나 side 불명 → 금액 ``None``.

    **창 판정이 먼저다**: 결제일 결측·통화 미상을 구간 밖 행에도 적용하면 몇 달 전 한 건 때문에
    입금 탐지가 영구히 막힌다(폴러는 최근 2,000 행을 그대로 넘긴다).

    수수료·세금은 체결 금액에서 차감한다(계좌에서 실제로 빠져나간 현금과 같아야 한다).
    USD 체결은 원화 예수금을 움직이지 않으므로 합계에서 제외한다(환전은 별도 사건).
    """
    total = Decimal("0")
    for row in orders:
        filled = parse_decimal(row.get("filled_amount"))
        if filled is None or filled == 0:
            continue
        verdict = _settlement_window_verdict(row, after=after, through=through)
        if verdict == "out":
            continue
        if verdict == "unknown":
            return None, "missing_settlement_date"
        currency = str(row.get("currency") or "KRW").upper()
        if currency == "USD":
            continue          # USD 체결은 원화 예수금을 움직이지 않는다(환전은 별도 사건)
        if currency != "KRW":
            return None, "unsupported_currency"
        fees = (parse_decimal(row.get("commission")) or Decimal("0")) + (
            parse_decimal(row.get("tax")) or Decimal("0")
        )
        side = str(row.get("side") or "").upper()
        if side == "SELL":
            total += filled - fees
        elif side == "BUY":
            total -= filled + fees
        else:
            return None, "unsupported_currency"
    return total, "settlement_date"


def detect_capital_flow(
    previous: dict[str, Any] | None,
    current: dict[str, Any],
    *,
    orders: list[dict[str, Any]],
) -> tuple[dict[str, Any] | None, str]:
    """전일 스냅샷 대비 **매매로 설명되지 않는** 원화 예수금 변동 = 입금/출금 1건.

    반환 ``(사건|None, 사유)``. 사건이 없거나 판정할 수 없을 때 **왜 없는지**를 같이 돌려준다 —
    호출자(폴러 사이클 요약)가 "탐지 0"과 "판정 불가"를 구분하지 못하면 결제일 결측으로 막힌
    상태가 정상으로 보인다.

    ``순입금 = Δ예수금 minus 정산현금흐름``. 정산 귀속이 불완전하면(결제일 결측·통화 미상)
    사건을 만들지 않는다 — 모르는 것을 입금으로 적지 않는다(원칙 A).

    **환전 보류**: USD 예수금이 같이 움직였으면 원화 감소가 출금인지 환전인지 원장만으로 가를 수
    없다(토스 체결 원장에 환전 행이 없다). 그 사건은 만들지 않고 ``fx_conversion_unresolved`` 로
    남긴다 — 환전을 출금으로 적으면 자본곡선의 flow 조정이 실제 없는 자금 이동을 뺀다.
    """
    if not isinstance(previous, dict):
        return None, "no_previous_snapshot"
    prev_components = previous.get("components") or {}
    curr_components = current.get("components") or {}
    prev_cash = parse_decimal(prev_components.get("cash_krw"))
    curr_cash = parse_decimal(curr_components.get("cash_krw"))
    if prev_cash is None or curr_cash is None:
        return None, "missing_cash_krw"
    after = str(previous.get("kst_date") or "")
    through = str(current.get("kst_date") or "")
    if not after or not through or after >= through:
        return None, "invalid_window"
    settled, basis = settled_cash_flow_krw(orders, after=after, through=through)
    if settled is None:
        return None, basis
    net = (curr_cash - prev_cash) - settled
    if abs(net) < CAPITAL_FLOW_MIN_KRW:
        return None, "below_threshold"
    prev_usd = parse_decimal(prev_components.get("cash_usd"))
    curr_usd = parse_decimal(curr_components.get("cash_usd"))
    if prev_usd is None or curr_usd is None:
        return None, "missing_cash_usd"
    if curr_usd != prev_usd:
        return None, "fx_conversion_unresolved"
    return {
        "schema_version": CAPITAL_FLOW_SCHEMA,
        "flow_key": f"{after}->{through}",
        "flow_id": f"{after}->{through}#1",
        "revision": 1,
        "kind": CAPITAL_DEPOSIT if net > 0 else CAPITAL_WITHDRAWAL,
        "amount_krw": str(net),
        "from_date": after,
        "to_date": through,
        "cash_krw_before": str(prev_cash),
        "cash_krw_after": str(curr_cash),
        "settled_trade_cash_krw": str(settled),
        "attribution_basis": basis,
        "observed_at": current.get("observed_at"),
    }, basis


def _flow_key(row: dict[str, Any]) -> str:
    """사건의 날짜쌍 키(구 원장 호환: ``flow_key`` 가 없으면 ``from->to``)."""
    key = row.get("flow_key")
    if isinstance(key, str) and key:
        return key
    return f"{row.get('from_date')}->{row.get('to_date')}"


def record_capital_flow(event: dict[str, Any], *, learning_dir: str | Path) -> bool:
    """입금/출금 사건을 일자파티션 jsonl 에 기록(반환 = 새 행을 적었는가).

    멱등 키는 날짜쌍(``flow_key``)이지만 **금액까지 같을 때만** 멱등이다. 같은 날 2차 입금이
    들어오면 그 날짜쌍의 순입금 금액이 커지는데, 날짜쌍만으로 건너뛰면 원장이 1차 입금 금액에
    영원히 멈춘다. 금액이 다르면 ``revision`` 을 올린 **보정 행**을 append 하고
    :func:`load_capital_flows` 가 날짜쌍당 최신 revision 만 돌려준다(append-only upsert —
    원장 행을 고쳐 쓰지 않아 감사 흔적이 남는다).
    """
    base = capital_flow_log_path(learning_dir)
    key = _flow_key(event)
    if not key or "None" in key:
        return False
    latest: dict[str, Any] | None = None
    for row in _load_capital_flow_rows(learning_dir):
        if _flow_key(row) != key:
            continue
        if latest is None or int(row.get("revision") or 1) >= int(latest.get("revision") or 1):
            latest = row
    if latest is not None:
        if str(latest.get("amount_krw")) == str(event.get("amount_krw")):
            return False
        revision = int(latest.get("revision") or 1) + 1
        event = {
            **event,
            "revision": revision,
            "supersedes_revision": int(latest.get("revision") or 1),
        }
    else:
        revision = int(event.get("revision") or 1)
    event = {**event, "flow_key": key, "flow_id": f"{key}#{revision}"}
    append_dated_jsonl(base, dict(event))
    return True


def _load_capital_flow_rows(learning_dir: str | Path) -> list[dict[str, Any]]:
    """원장 파일의 전 행(보정 행 포함·미축약). 손상 라인은 건너뛴다."""
    base = capital_flow_log_path(learning_dir)
    rows: list[dict[str, Any]] = []
    for path in dated_log_partition_paths(base.parent, base.stem):
        try:
            text = path.read_text(encoding="utf-8")
        except OSError:
            continue
        for line in text.splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except ValueError:
                continue
            if isinstance(row, dict) and row.get("schema_version") == CAPITAL_FLOW_SCHEMA:
                rows.append(row)
    return rows


def load_capital_flows(learning_dir: str | Path, *, limit: int = 200) -> list[dict[str, Any]]:
    """입금/출금 원장(최근 우선, ``limit<=0`` = 전량) — 날짜쌍당 **최신 revision 1건**.

    보정 행이 쌓여도 합계(``deposit_total_krw``)가 같은 사건을 두 번 세지 않는다.
    """
    latest: dict[str, dict[str, Any]] = {}
    for row in _load_capital_flow_rows(learning_dir):
        key = _flow_key(row)
        kept = latest.get(key)
        if kept is None or int(row.get("revision") or 1) >= int(kept.get("revision") or 1):
            latest[key] = row
    rows = sorted(
        latest.values(), key=lambda row: str(row.get("to_date") or ""), reverse=True
    )
    return rows if limit <= 0 else rows[:limit]


def build_capital_view(
    *,
    learning_dir: str | Path,
    nominal_equity_krw: float | None,
    nominal_source: str,
    flow_limit: int = 50,
) -> dict[str, Any]:
    """``/api/capital`` 본문 — 실계좌 NAV vs 명목자본 괴리 + 입금 사건(재계산 0·판독만).

    명목자본은 이 모듈이 해소하지 않는다(자본곡선 원장이 이미 갖고 있는 값을 호출자가 주입).
    스냅샷이 없으면 ``OFFLINE``, NAV 가 없으면 스냅샷의 사유를 그대로 올린다(빈 화면 금지).
    """
    snapshots = load_capital_snapshots(learning_dir)
    latest = snapshots[-1] if snapshots else None
    flows = load_capital_flows(learning_dir, limit=flow_limit)
    body: dict[str, Any] = {
        "schema_version": CAPITAL_VIEW_SCHEMA,
        "status": "OFFLINE" if latest is None else str(latest.get("status")),
        "blank_reason": (
            "토스 자본 스냅샷이 아직 없습니다(폴러 미가동)."
            if latest is None
            else latest.get("blank_reason")
        ),
        "latest": latest,
        "sample_count": len(snapshots),
        "nominal_equity_krw": nominal_equity_krw,
        "nominal_source": nominal_source,
        "gap_krw": None,
        "gap_pct": None,
        "deposits": flows,
        "deposit_total_krw": None,
    }
    nav = parse_decimal((latest or {}).get("nav_krw"))
    if nav is not None and nominal_equity_krw is not None and nominal_equity_krw > 0:
        nominal = Decimal(str(nominal_equity_krw))
        gap = nav - nominal
        # 원 단위 2자리 고정 포맷: 명목자본은 float 라 ``str`` 이 "20000000.0" 같은 꼬리를 남기고,
        # 그 꼬리가 표면·회고 문자열 비교로 새면 같은 값이 두 표기로 보인다.
        body["gap_krw"] = f"{gap:.2f}"
        body["gap_pct"] = float(gap / nominal * 100)
    deposit_total = Decimal("0")
    for row in flows:
        amount = parse_decimal(row.get("amount_krw"))
        if amount is not None:
            deposit_total += amount
    if flows:
        body["deposit_total_krw"] = str(deposit_total)
    return body
