"""KP-3d — core(장기 적립) **체결 원장** 계약.

## 왜 별도 원장인가 (설계 확정 — ``flow_V2/PLAN.md`` §KP-3 ①)

shadow book 의 :class:`~trade.manage.models.Position` 계약은 **stop 을 필수로 요구**하고(수량도 1R
리스크 예산에서 파생된다) 부분 감축·증액 함수가 없다. 반면 설계 §KP ⑦ 은 core 에 **종목별 하드
스탑을 금지**한다 — Kaminski-Lo 명제 1(준랜덤워크 + 양의 드리프트면 stopping premium 이 항상 음수).
두 계약은 양립할 수 없다: core 체결을 shadow book 에 넣으려면 없는 스탑을 지어내야 하고, 그것은
"손절 없는 장기 보유"라는 설계 자체를 뒤집는다. 그래서 core 는 자기 원장을 갖는다.

이 모듈에 **stop·1R·손절가 필드가 없는 것은 누락이 아니라 계약**이다. 나중에 누가 추가하려 하면
위 문단을 먼저 읽어야 한다(§KP ⑦ 을 바꾸는 결정이지 필드 하나를 더하는 일이 아니다).

## 원장 구조 (저널 = SSOT · 스냅샷 = 파생)

  · ``core_fills.jsonl`` = append-only 체결 저널. **이것이 SSOT 다.**
  · ``core_book.json``   = 현재 보유 스냅샷(종목·수량·평균취득가·마지막 체결일). 저널을 재생하면
    언제든 다시 만들 수 있고(:func:`rebuild_core_book_from_fills`), 그래서 부분 커밋(저널 append
    직후 크래시)에서 자기 치유가 성립한다 — KP-3b 목표 원장의
    ``rebuild_target_set_from_journal`` 과 같은 관례다.

스냅샷은 재생에 쓴 저널 줄 수(``fill_count``)를 각인한다. 그 수가 저널보다 작으면 "사건은 났는데
투영이 아직"이므로 소비자(집행기)가 재생·재저장한다. revision 대신 줄 수를 쓰는 이유 = 체결은
목표처럼 개정 번호를 갖지 않고 **단조 증가하는 사실의 나열**이기 때문이다.

## 실주문 0

이 원장에 남는 것은 **반사실(shadow) 체결**이다. 브로커에 나간 주문이 아니고, 이 모듈은 주문 경로
(``trade.execute``·``trade.risk``)를 import 하지 않는다. 파티션(mode)이 ``counterfactual`` 인 것이
그 사실의 기계적 표시다.

## 시장 범위 (KR·KRW 전용)

수량은 **정수 주**, 금액은 **원**이다(``portfolio_ledger`` 와 같은 범위 — 미장 목표는 ``us_flow``
별도 트랙). 심볼 포맷은 강제하지 않는다(우선주·ETN·스팩까지 전수 확인하지 않았으므로 정규식으로
좁히면 정당한 종목이 거부된다 — 원칙 A).
"""
from __future__ import annotations

import json
import math
import re
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.markets.kr.cost_model import DEFAULT_KR_COST, KrCostModel
from stockbot.shared.contracts.portfolio_ledger import journal_write_lock
from stockbot.shared.market_freshness import MARK_STALE_AFTER_SECONDS
from stockbot.shared.paths import core_book_path, core_fills_path, marks_path
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    append_jsonl,
    read_json_state,
    write_json,
)


class CoreBookError(ValueError):
    """core 체결 원장 계약 위반. 조용한 강등 대신 항상 fail-loud."""


CORE_FILL_SCHEMA = "core_fill.v1"
CORE_BOOK_SCHEMA = "core_book.v1"

# run 파티션 모드 allowlist — ``portfolio_ledger.LEDGER_MODES`` 와 **같은 집합의 사본**이다.
# 두 원장이 같은 파티션 디렉토리를 쓰므로 허용 모드가 갈리면 한쪽만 열리는 파티션이 생긴다
# (값 드리프트는 ``tests/unit/test_core_book.py`` 의 lock 이 portfolio_ledger 를 직접 import 해 잡는다).
CORE_BOOK_MODES = frozenset({"live", "paper", "counterfactual"})

SIDE_BUY = "BUY"
SIDE_SELL = "SELL"
CORE_SIDES = frozenset({SIDE_BUY, SIDE_SELL})

# 판독 결과(MISSING ≠ UNREADABLE — 손상을 "보유 없음"으로 강등하면 원장이 조용히 리셋된다).
CORE_BOOK_PRESENT = "PRESENT"
CORE_BOOK_MISSING = "MISSING"
CORE_BOOK_UNREADABLE = "UNREADABLE"

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_MONTH_RE = re.compile(r"^\d{4}-\d{2}$")

# 수량 회계 허용오차(주). 수량은 정수라 원래 오차가 없지만, 금액 항등식(평균취득가 × 수량)은 부동
# 소수라 마지막 자리에서 흔들린다 — 그 잡음으로 계약을 거부하지 않되 의미 있는 어긋남은 잡는다.
_KRW_EPSILON = 1e-6


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. 검증기 (전부 fail-loud)
# ══════════════════════════════════════════════════════════════════════════════════════

def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise CoreBookError(f"{name} must be a non-empty string, got {value!r}")
    return value


def _symbol(value: object, name: str) -> str:
    """심볼. 앞뒤 공백은 **조용히 다듬지 않고 거부**(``portfolio_ledger._symbol`` 동형 규약) —
    normalize 하면 ``"005930 "`` 과 ``"005930"`` 이 서로 다른 보유 키로 갈라진다."""
    text = _text(value, name)
    if text != text.strip():
        raise CoreBookError(
            f"{name} must not have leading/trailing whitespace, got {value!r} "
            "(조용한 normalize 금지 — 같은 종목이 두 키로 갈라진다)"
        )
    return text


def _number(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise CoreBookError(f"{name} must be a number, got {value!r}")
    out = float(value)
    if not math.isfinite(out):
        raise CoreBookError(f"{name} must be finite, got {value!r}")
    return out


def _positive(value: object, name: str) -> float:
    out = _number(value, name)
    if out <= 0.0:
        raise CoreBookError(f"{name} must be > 0, got {value!r}")
    return out


def _non_negative(value: object, name: str) -> float:
    out = _number(value, name)
    if out < 0.0:
        raise CoreBookError(f"{name} must be >= 0, got {value!r}")
    return out


def _int_qty(value: object, name: str, *, minimum: int) -> int:
    """정수 주 수량. bool·실수·음수는 거부(KR 현물은 소수 주 거래가 없다)."""
    if isinstance(value, bool) or not isinstance(value, int):
        raise CoreBookError(f"{name} must be an integer number of shares, got {value!r}")
    if value < minimum:
        raise CoreBookError(f"{name} must be >= {minimum}, got {value!r}")
    return value


def _utc_stamp(value: object, name: str) -> str:
    """tz-aware ISO-8601 → **UTC 정규화 canonical isoformat**(``portfolio_ledger._utc_stamp`` 동형).

    naive 는 거부(어느 시각인지 복원 불가) · 원문 오프셋을 그대로 두면 문자열 정렬 소비자가
    시간순을 잘못 읽는다(``+09:00`` 과 ``+00:00`` 이 섞이는 순간).
    """
    text = _text(value, name)
    try:
        stamp = datetime.fromisoformat(text)
    except ValueError as exc:
        raise CoreBookError(f"{name} must be an ISO-8601 timestamp, got {value!r}") from exc
    if stamp.tzinfo is None:
        raise CoreBookError(f"{name} must be timezone-aware, got {value!r}")
    return stamp.astimezone(UTC).isoformat()


def _calendar_date(value: object, name: str) -> str:
    """``YYYY-MM-DD`` 달력일. 거래일 여부는 검증하지 않는다(휴장 달력 주입 없음)."""
    text = _text(value, name)
    if _DATE_RE.fullmatch(text) is None:
        raise CoreBookError(f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}")
    try:
        datetime.strptime(text, "%Y-%m-%d")
    except ValueError as exc:
        raise CoreBookError(
            f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}"
        ) from exc
    return text


def _mode(value: object, name: str) -> str:
    text = _text(value, name)
    if text not in CORE_BOOK_MODES:
        raise CoreBookError(f"{name} must be one of {sorted(CORE_BOOK_MODES)}, got {value!r}")
    return text


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 비용 (한 다리 = 편도)
# ══════════════════════════════════════════════════════════════════════════════════════

def leg_cost_krw(side: str, notional_krw: float, model: KrCostModel = DEFAULT_KR_COST) -> float:
    """체결 한 다리의 **명시 비용**(원) = 수수료 + (매도면) 증권거래세.

    슬리피지는 여기 없다 — 그것은 **체결가에 내재**되기 때문이다(집행기가 관측가에 붙여 체결가를
    만든다). 여기서 또 빼면 이중 계상이고, 그 규약은 ``cost_model.realized_costs_krw`` 의 주석과
    같다(round-trip 이 아니라 한 다리라서 함수를 나눴을 뿐 rate 소스는 하나다).

    KR 실측(``DEFAULT_KR_COST``): 매수 0.015% · 매도 0.215%(수수료 0.015 + 증권거래세 0.20).
    """
    if side not in CORE_SIDES:
        raise CoreBookError(f"side must be one of {sorted(CORE_SIDES)}, got {side!r}")
    notional = _non_negative(notional_krw, "notional_krw")
    commission = (model.commission_rate_pct / 100.0) * notional
    tax = (model.tax_rate_pct / 100.0) * notional if side == SIDE_SELL else 0.0
    return commission + tax


def apply_slippage(price_krw: float, side: str, model: KrCostModel = DEFAULT_KR_COST) -> float:
    """관측가 → 체결가(불리한 방향 슬리피지). 매수는 위로, 매도는 아래로.

    ``shadow_broker.PaperBroker.market_fill_price`` 와 **같은 방향·같은 rate 소스**(``KrCostModel``)를
    쓰되 그 클래스를 import 하지 않는다 — 그것은 order-path(``trade.execute``) 이고 core 집행은
    주문 능력을 갖지 않는다(호가 격자 정렬은 여기서 하지 않는다: core 는 하루 1회 적립이라 tick
    정렬의 이득보다 order-path 결합의 위험이 크다).
    """
    if side not in CORE_SIDES:
        raise CoreBookError(f"side must be one of {sorted(CORE_SIDES)}, got {side!r}")
    price = _positive(price_krw, "price_krw")
    frac = model.slippage_pct() / 100.0
    return price * (1.0 + frac) if side == SIDE_BUY else price * (1.0 - frac)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 체결 1건
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class CoreFill:
    """core 체결 1건(반사실). **stop·1R 필드가 없다** — 모듈 docstring §왜 별도 원장인가.

    ``reason``/``target_frac``/``proposed_frac``/``current_frac`` 은 이 체결을 낳은
    :class:`~trade.risk.portfolio_rebalance.RebalanceProposal` 의 **echo** 다(재계산이 아니라 복사).
    나중에 "왜 샀나"를 되짚을 때 제안 좌표가 원장 안에 있어야 plan 파일 없이도 성립한다.

    ``cost_krw`` = 이 다리의 수수료 + (매도면) 증권거래세(:func:`leg_cost_krw`). 슬리피지는
    ``price_krw`` 에 이미 내재돼 있다(:func:`apply_slippage`).
    """

    symbol: str
    side: str
    qty: int
    price_krw: float
    cost_krw: float
    asof_utc: str
    trade_date: str
    reason: str
    mode: str
    target_frac: float | None = None
    proposed_frac: float | None = None
    current_frac: float | None = None
    note: str | None = None
    # 결정적 체결 id(``<trade_date>-<symbol>-<seq>``) — 재실행 dedup 의 **근거**다. 마커가 유실돼
    # 같은 거래일이 다시 돌아도 이 id 로 "이미 기록한 체결"을 판정할 수 있다(uuid 면 재실행마다
    # 새 값이라 판정이 불가능하다). ``seq`` 는 그 거래일·그 종목의 몇 번째 체결인가(0부터).
    # optional 인 이유 = 이 필드 도입 전에 쓰인 줄과의 하위호환(구 줄은 None).
    fill_id: str | None = None

    def __post_init__(self) -> None:
        _symbol(self.symbol, "fill.symbol")
        if self.side not in CORE_SIDES:
            raise CoreBookError(
                f"fill.side must be one of {sorted(CORE_SIDES)}, got {self.side!r}"
            )
        _int_qty(self.qty, "fill.qty", minimum=1)
        _positive(self.price_krw, "fill.price_krw")
        _non_negative(self.cost_krw, "fill.cost_krw")
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "fill.asof_utc"))
        _calendar_date(self.trade_date, "fill.trade_date")
        _text(self.reason, "fill.reason")
        _mode(self.mode, "fill.mode")
        for field_name in ("target_frac", "proposed_frac", "current_frac"):
            value = getattr(self, field_name)
            if value is not None:
                _non_negative(value, f"fill.{field_name}")
        if self.note is not None:
            _text(self.note, "fill.note")
        if self.fill_id is not None:
            _text(self.fill_id, "fill.fill_id")
            expected_prefix = f"{self.trade_date}-{self.symbol}-"
            if not self.fill_id.startswith(expected_prefix):
                raise CoreBookError(
                    f"fill.fill_id must start with {expected_prefix!r}, got {self.fill_id!r} — "
                    "id 가 거래일·종목과 어긋나면 재실행 dedup 판정이 무의미해진다"
                )
        # ⚠️ 비용 정합(``cost_krw`` ↔ 비용 모델)은 여기서 검사하지 **않는다** — 세율이 개정되면 구
        # 체결의 비용이 현행 모델과 다른 것이 **정상**이고, 그것을 파싱 단계에서 막으면 과거 원장이
        # 통째로 판독 불가가 된다. 검증은 **쓰는 순간**(:func:`append_core_fill`)에만 건다.

    @property
    def notional_krw(self) -> float:
        """체결 금액(비용 제외) = 수량 × 체결가."""
        return self.qty * self.price_krw

    @property
    def cash_delta_krw(self) -> float:
        """이 체결이 현금에 미친 영향(매수 = 음수, 매도 = 양수). 비용은 언제나 현금을 줄인다."""
        gross = -self.notional_krw if self.side == SIDE_BUY else self.notional_krw
        return gross - self.cost_krw

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": CORE_FILL_SCHEMA,
            "symbol": self.symbol,
            "side": self.side,
            "qty": self.qty,
            "price_krw": self.price_krw,
            "cost_krw": self.cost_krw,
            "asof_utc": self.asof_utc,
            "trade_date": self.trade_date,
            "reason": self.reason,
            "mode": self.mode,
            "target_frac": self.target_frac,
            "proposed_frac": self.proposed_frac,
            "current_frac": self.current_frac,
            "note": self.note,
            "fill_id": self.fill_id,
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreFill:
        if not isinstance(raw, dict):
            raise CoreBookError("core fill must be an object")
        schema = raw.get("schema")
        if schema != CORE_FILL_SCHEMA:
            raise CoreBookError(f"core fill schema must be {CORE_FILL_SCHEMA!r}, got {schema!r}")
        unknown = set(raw) - set(cls.__dataclass_fields__) - {"schema"}
        if unknown:
            raise CoreBookError(f"core fill has unknown fields: {sorted(unknown)}")
        return cls(
            symbol=raw.get("symbol"),            # type: ignore[arg-type]  # __post_init__ 이 검증
            side=raw.get("side"),                # type: ignore[arg-type]
            qty=raw.get("qty"),                  # type: ignore[arg-type]
            price_krw=raw.get("price_krw"),      # type: ignore[arg-type]
            cost_krw=raw.get("cost_krw"),        # type: ignore[arg-type]
            asof_utc=raw.get("asof_utc"),        # type: ignore[arg-type]
            trade_date=raw.get("trade_date"),    # type: ignore[arg-type]
            reason=raw.get("reason"),            # type: ignore[arg-type]
            mode=raw.get("mode"),                # type: ignore[arg-type]
            target_frac=raw.get("target_frac"),
            proposed_frac=raw.get("proposed_frac"),
            current_frac=raw.get("current_frac"),
            note=raw.get("note"),
            fill_id=raw.get("fill_id"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 보유 / 스냅샷
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class CoreHolding:
    """core 보유 1건. 스탑도 목표비중도 여기 없다 — 보유는 **사실**이고 목표는 다른 원장이 소유한다."""

    symbol: str
    qty: int
    avg_cost_krw: float
    last_fill_date: str

    def __post_init__(self) -> None:
        _symbol(self.symbol, "holding.symbol")
        _int_qty(self.qty, "holding.qty", minimum=1)
        _positive(self.avg_cost_krw, "holding.avg_cost_krw")
        _calendar_date(self.last_fill_date, "holding.last_fill_date")

    @property
    def cost_basis_krw(self) -> float:
        """취득원가 합(= 평균취득가 × 수량). 비용(수수료·세금)은 평균취득가에 포함돼 있다."""
        return self.avg_cost_krw * self.qty

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "qty": self.qty,
            "avg_cost_krw": self.avg_cost_krw,
            "last_fill_date": self.last_fill_date,
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreHolding:
        if not isinstance(raw, dict):
            raise CoreBookError("core holding must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise CoreBookError(f"core holding has unknown fields: {sorted(unknown)}")
        return cls(
            symbol=raw.get("symbol"),                    # type: ignore[arg-type]
            qty=raw.get("qty"),                          # type: ignore[arg-type]
            avg_cost_krw=raw.get("avg_cost_krw"),        # type: ignore[arg-type]
            last_fill_date=raw.get("last_fill_date"),    # type: ignore[arg-type]
        )


@dataclass(frozen=True)
class CoreBook:
    """core 보유 스냅샷 = 저널을 ``fill_count`` 줄까지 재생한 결과.

    ``fill_count`` 는 revision 을 대신한다(체결은 개정되지 않고 쌓이기만 한다). 저널 줄 수보다
    작으면 스냅샷이 뒤처진 것이므로 소비자가 재생·재저장한다 — 저널 append 와 스냅샷 save 사이의
    크래시 창이 다음 실행에서 스스로 닫힌다(KP-3b 자가 치유 관례).
    """

    mode: str
    asof_utc: str
    fill_count: int
    holdings: tuple[CoreHolding, ...] = ()
    realized_net_krw: float = 0.0

    def __post_init__(self) -> None:
        _mode(self.mode, "core_book.mode")
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "core_book.asof_utc"))
        _int_qty(self.fill_count, "core_book.fill_count", minimum=0)
        _number(self.realized_net_krw, "core_book.realized_net_krw")
        if not isinstance(self.holdings, tuple):
            raise CoreBookError("core_book.holdings must be a tuple")
        symbols = []
        for index, holding in enumerate(self.holdings):
            if not isinstance(holding, CoreHolding):
                raise CoreBookError(f"core_book.holdings[{index}] must be a CoreHolding")
            symbols.append(holding.symbol)
        if len(set(symbols)) != len(symbols):
            duplicates = sorted({s for s in symbols if symbols.count(s) > 1})
            raise CoreBookError(
                f"core_book has duplicate symbols {duplicates} — 한 종목의 보유는 하나뿐이다"
            )

    def by_symbol(self) -> dict[str, CoreHolding]:
        return {h.symbol: h for h in self.holdings}

    @property
    def cost_basis_krw(self) -> float:
        return math.fsum(h.cost_basis_krw for h in self.holdings)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": CORE_BOOK_SCHEMA,
            "mode": self.mode,
            "asof_utc": self.asof_utc,
            "fill_count": self.fill_count,
            "realized_net_krw": self.realized_net_krw,
            "holdings": [h.to_dict() for h in self.holdings],
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreBook:
        if not isinstance(raw, dict):
            raise CoreBookError("core book must be an object")
        schema = raw.get("schema")
        if schema != CORE_BOOK_SCHEMA:
            raise CoreBookError(f"core book schema must be {CORE_BOOK_SCHEMA!r}, got {schema!r}")
        unknown = set(raw) - set(cls.__dataclass_fields__) - {"schema"}
        if unknown:
            raise CoreBookError(f"core book has unknown fields: {sorted(unknown)}")
        # 🔴 ``holdings``·``realized_net_krw`` 는 **필수**다. 부재를 0/빈 값으로 강등하면
        # "보유가 없다"와 "보유 블록이 사라졌다"가 같은 스냅샷으로 읽히고, 그 위에서 집행기가
        # 재생·저장하면 사라진 보유가 원장에서 영구 확정된다(원칙 D — unknown 을 0 으로 강등 금지).
        # 부재는 손상이므로 판독 불가로 올린다(``load_core_book`` 이 UNREADABLE 로 감싼다).
        for required in ("holdings", "realized_net_krw"):
            if raw.get(required) is None:
                raise CoreBookError(
                    f"core book requires {required!r} — 부재를 0·빈 보유로 강등하지 않는다"
                    "(사라진 보유가 재생으로 영구 확정된다)"
                )
        holdings = raw.get("holdings")
        if not isinstance(holdings, list):
            raise CoreBookError("core book holdings must be an array")
        return cls(
            mode=raw.get("mode"),                # type: ignore[arg-type]
            asof_utc=raw.get("asof_utc"),        # type: ignore[arg-type]
            fill_count=raw.get("fill_count"),    # type: ignore[arg-type]
            holdings=tuple(CoreHolding.from_dict(item) for item in holdings),
            realized_net_krw=raw.get("realized_net_krw"),   # type: ignore[arg-type]
        )


@dataclass(frozen=True)
class CoreBookRead:
    """스냅샷 판독 결과. ``MISSING``(첫 체결 전 = 정상)과 ``UNREADABLE``(손상)을 구분한다."""

    status: str
    path: Path
    book: CoreBook | None = None
    error: str | None = None

    @property
    def present(self) -> bool:
        return self.status == CORE_BOOK_PRESENT


@dataclass(frozen=True)
class CoreFillLog:
    """저널 판독 결과. ``error`` 가 있으면 ``fills`` 는 신뢰 대상이 아니다(부분 파싱 금지).

    ``malformed`` = 계약 위반이거나 JSON 이 깨진 줄 수(crash-tail 절단 포함) ·
    ``mode_mismatch`` = 요청 파티션과 다른 ``fill.mode`` 줄 수(fills 에서 제외하고 센다).
    """

    fills: tuple[CoreFill, ...] = ()
    malformed: int = 0
    mode_mismatch: int = 0
    error: str | None = None

    @property
    def trustworthy(self) -> bool:
        """이 판독으로 보유·회전율을 계산해도 되나. 하나라도 못 읽었으면 False(fail-closed)."""
        return self.error is None and not self.malformed and not self.mode_mismatch


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 영속
# ══════════════════════════════════════════════════════════════════════════════════════

# 비용 정합 허용오차(원). 저장 반올림(4자리) + 부동소수 잡음을 덮되, 의미 있는 오차(원 단위)는 잡는다.
_COST_TOLERANCE_KRW = 0.01


def _validate_leg_cost(fill: CoreFill, model: KrCostModel = DEFAULT_KR_COST) -> None:
    """``cost_krw`` 가 현행 비용 모델 산출과 맞는지 — **쓰는 순간에만** 검증(fail-loud).

    틀린 비용은 조용히 퍼진다: 매수면 취득가에 얹혀 평단을 오염시키고, 매도면 실현손익에 그대로
    들어간다. 둘 다 나중에 되짚기 어려우므로 원장에 들어가기 전에 막는다.
    ⚠️ 판독(:meth:`CoreFill.from_dict`)에는 걸지 않는다 — 세율 개정 후 구 체결이 통째로 판독 불가가
    되면 원장을 잃는다(모듈 §비용 주석).
    """
    expected = leg_cost_krw(fill.side, fill.notional_krw, model)
    if abs(fill.cost_krw - expected) > _COST_TOLERANCE_KRW:
        raise CoreBookError(
            f"fill.cost_krw {fill.cost_krw} 가 비용 모델 산출 {expected:.4f} 와 다르다"
            f"({fill.side} {fill.qty}주 × {fill.price_krw}) — 잘못된 비용은 평단·실현손익을 조용히 "
            "오염시키므로 원장에 쓰지 않는다. 비용은 leg_cost_krw 로 계산해 넣는다."
        )


def append_core_fill(fill: CoreFill, *, ledger_dir: str | Path | None = None) -> Path:
    """체결을 저널에 append(줄단위 JSON). 파티션은 ``fill.mode`` 가 정한다.

    ``append_jsonl`` = 저장소 공용 append 관례(portfolio_events·trade_events 형제)로 per-record
    fsync 는 하지 않는다. 체결은 append-only 이며 **수정·삭제 API 를 제공하지 않는다** — 정정이
    필요하면 반대 방향 체결을 새로 남긴다.

    **2-writer 방어**: ``portfolio_events`` 와 같은 advisory ``flock`` 을 write 구간에 건다. 지금은
    러너 집행기 하나만 쓰지만, 겹친 append 가 한 줄을 반으로 가르면 그 저널은 "파일 중간 손상"으로
    전량 신뢰 불가가 되고 집행·회계가 함께 멈춘다 — 비용이 락 하나이므로 미리 건다(락 실패 =
    경고 후 append 진행. 사실 기록 > 손상 확률 축소).

    **비용 검증**: :func:`_validate_leg_cost` 로 ``cost_krw`` 가 현행 모델과 맞는지 확인한다.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    if not isinstance(fill, CoreFill):
        raise CoreBookError("append_core_fill requires a CoreFill")
    _validate_leg_cost(fill)
    path = core_fills_path(ledger_dir, mode=fill.mode)
    with journal_write_lock(path):
        append_jsonl(path, fill.to_dict())
    return path


def next_fill_id(fills: Iterable[CoreFill], *, trade_date: str, symbol: str) -> str:
    """``<trade_date>-<symbol>-<seq>`` 결정적 체결 id. ``seq`` = 그 날·그 종목의 다음 순번(0부터).

    이 id 가 결정적이어야 재실행 dedup 이 성립한다 — 마커가 유실돼 같은 거래일이 다시 돌아도
    "이미 기록한 체결"을 id 로 판정할 수 있다(uuid 는 재실행마다 달라 판정 불가).
    """
    _calendar_date(trade_date, "trade_date")
    _symbol(symbol, "symbol")
    used = sum(
        1 for f in fills
        if isinstance(f, CoreFill) and f.trade_date == trade_date and f.symbol == symbol
    )
    return f"{trade_date}-{symbol}-{used}"


def load_core_fills(*, mode: str, ledger_dir: str | Path | None = None) -> CoreFillLog:
    """체결 저널 판독. 유효한 ``mode`` 에 대해서는 raise 하지 않는다(무효 mode = 호출자 버그).

    줄 파싱을 직접 한다(공용 ``read_jsonl`` 위임 아님) — 그 함수는 한 줄이라도 깨지면 전체를 예외로
    던지는데, append-only 저널에서 가장 흔한 손상은 **마지막 줄의 절단**(write 중 프로세스 사망)이고
    그때 앞의 온전한 체결 이력을 통째로 잃으면 안 된다(``load_ledger_events`` 와 같은 규칙).
    """
    _mode(mode, "mode")
    path = core_fills_path(ledger_dir, mode=mode)
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return CoreFillLog()
    except (OSError, ValueError) as exc:
        return CoreFillLog(error=f"core 체결 저널 읽기 실패({path}): {type(exc).__name__}")

    lines = text.splitlines()
    last_index = len(lines) - 1
    fills: list[CoreFill] = []
    malformed = 0
    mismatched = 0
    for index, line in enumerate(lines):
        stripped = line.strip()
        if not stripped:
            continue
        try:
            row = json.loads(stripped)
        except ValueError:
            if index == last_index and not text.endswith("\n"):
                malformed += 1          # crash-tail: 개행 없이 끝난 마지막 줄 = 절단
                continue
            return CoreFillLog(
                error=(
                    f"core 체결 저널 {path}:{index + 1} 줄 JSON 손상 — 파일 중간이 깨졌다"
                    "(절단으로는 생길 수 없다). 전량을 신뢰할 수 없어 부분 파싱하지 않는다."
                )
            )
        try:
            fill = CoreFill.from_dict(row)
        except CoreBookError:
            malformed += 1
            continue
        if fill.mode != mode:
            mismatched += 1
            continue
        fills.append(fill)
    return CoreFillLog(fills=tuple(fills), malformed=malformed, mode_mismatch=mismatched)


def load_core_book(*, mode: str, ledger_dir: str | Path | None = None) -> CoreBookRead:
    """보유 스냅샷 판독. 유효한 ``mode`` 에 대해서는 raise 하지 않는다."""
    _mode(mode, "mode")
    path = core_book_path(ledger_dir, mode=mode)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return CoreBookRead(status=CORE_BOOK_MISSING, path=path)
    if raw is JsonStateRead.UNREADABLE:
        return CoreBookRead(
            status=CORE_BOOK_UNREADABLE, path=path,
            error=f"core 보유 스냅샷 손상/판독 불가({path}).",
        )
    try:
        book = CoreBook.from_dict(raw)
    except CoreBookError as exc:
        return CoreBookRead(
            status=CORE_BOOK_UNREADABLE, path=path,
            error=f"core 보유 스냅샷 계약 위반({path}): {exc}",
        )
    if book.mode != str(mode):
        return CoreBookRead(
            status=CORE_BOOK_UNREADABLE, path=path,
            error=(
                f"core 보유 스냅샷의 mode 가 파티션과 다르다({path}): "
                f"파일={book.mode!r} 요청={mode!r}"
            ),
        )
    return CoreBookRead(status=CORE_BOOK_PRESENT, path=path, book=book)


def save_core_book(book: CoreBook, *, ledger_dir: str | Path | None = None) -> Path:
    """보유 스냅샷을 atomic 저장. ``fill_count`` 후퇴와 손상 덮어쓰기는 거부한다.

    저널이 SSOT 이고 이 파일은 그 파생 투영이라, ``fill_count`` 가 뒤로 가면(재생한 줄 수가 줄면)
    이미 반영된 체결이 스냅샷에서 사라진다.

    같은 ``fill_count`` 는 **완전히 같은 payload 일 때만** 재저장을 허용한다(멱등). 같은 줄 수인데
    내용이 다르면 둘 중 하나가 틀린 것이고(재생기 변경·손상·다른 파티션 혼입), 조용히 덮어쓰면 어느
    쪽이 진실인지 영원히 알 수 없다 — ``portfolio_ledger.save_target_set`` 의 revision 규약과 동형이다
    (그쪽은 revision, 이쪽은 fill_count 가 "이 투영이 어느 사실까지 반영했나"의 좌표다).
    ⚠️ 비교에서 ``asof_utc`` 는 제외한다 — 재생 시각은 값이 아니라 관측 스탬프라, 그것까지 비교하면
    결정적 재생이 매번 "다른 내용"이 된다.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    if not isinstance(book, CoreBook):
        raise CoreBookError("save_core_book requires a CoreBook")
    existing = load_core_book(mode=book.mode, ledger_dir=ledger_dir)
    if existing.status == CORE_BOOK_UNREADABLE:
        raise CoreBookError(
            f"{existing.error} 새 보유로 덮어쓰지 않는다(과거 유실 방지) — 수리 후 재저장."
        )
    if existing.book is not None:
        if book.fill_count < existing.book.fill_count:
            raise CoreBookError(
                "core_book fill_count 후퇴 금지: "
                f"기존 {existing.book.fill_count} → 신규 {book.fill_count}"
            )
        if book.fill_count == existing.book.fill_count and (
            _payload_without_stamp(book) != _payload_without_stamp(existing.book)
        ):
            raise CoreBookError(
                f"같은 fill_count({book.fill_count})에 다른 보유를 저장할 수 없다 — 같은 저널을 "
                "재생했는데 결과가 다르다는 뜻이다(재생기 변경·손상 의심). 저널을 다시 읽어 확인한다."
            )
    write_json(existing.path, book.to_dict())
    return existing.path


def _payload_without_stamp(book: CoreBook) -> dict[str, Any]:
    """멱등 비교용 payload — 관측 스탬프(``asof_utc``) 제외."""
    payload = book.to_dict()
    payload.pop("asof_utc", None)
    return payload


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 저널 재생 (순수 — 저장은 호출자 몫)
# ══════════════════════════════════════════════════════════════════════════════════════

def rebuild_core_book_from_fills(
    fills: Iterable[CoreFill], *, mode: str, asof_utc: str | None = None
) -> CoreBook:
    """체결 저널(SSOT) → 보유 스냅샷 **재구성**. 순수 계산 — I/O 0(저장은 호출자 몫).

    회계 규약:
      · 매수 = 수량 가산 · 평균취득가 = ``(기존 원가 + 체결금액 + 비용) / 새 수량``. 비용(수수료)을
        취득가에 얹는 것이 표준이며, 그래야 "현금에서 나간 만큼이 자산 원가"라는 항등식이 성립한다.
      · 매도 = 수량 차감 · **평균취득가는 그대로**(취득가는 남은 주식의 것이다). 실현손익 =
        ``체결금액 - 평균취득가 × 수량 - 비용`` 을 ``realized_net_krw`` 에 누적한다.
      · 수량이 0 이 되면 보유에서 제거한다(0주 보유 행을 남기지 않는다).

    **fail-loud 지점**(추측 복원 금지 — 저널이 스스로 일관될 때만 재생한다):
      · 파티션(mode) 혼입 · 보유 없는 종목의 매도 · 보유 수량을 넘는 매도.
    이것들은 원장이 자기모순이라는 뜻이고, 조용히 0 으로 접으면 그 순간 보유가 사라진다.
    """
    _mode(mode, "mode")
    holdings: dict[str, tuple[int, float, str]] = {}     # symbol -> (qty, cost_total, last_date)
    realized = 0.0
    count = 0
    latest_stamp = None
    for index, fill in enumerate(fills, start=1):
        if not isinstance(fill, CoreFill):
            raise CoreBookError(f"fills[{index}] must be a CoreFill, got {type(fill).__name__}")
        if fill.mode != mode:
            raise CoreBookError(
                f"#{index} {fill.symbol}: 다른 파티션 체결({fill.mode!r})이 섞여 있다(요청 {mode!r}) — "
                "서로 다른 원장을 하나로 재구성할 수 없다"
            )
        count += 1
        if latest_stamp is None or fill.asof_utc > latest_stamp:
            latest_stamp = fill.asof_utc
        qty, cost_total, _last = holdings.get(fill.symbol, (0, 0.0, fill.trade_date))
        if fill.side == SIDE_BUY:
            holdings[fill.symbol] = (
                qty + fill.qty,
                cost_total + fill.notional_krw + fill.cost_krw,
                fill.trade_date,
            )
            continue
        if qty <= 0:
            raise CoreBookError(
                f"#{index} {fill.symbol}: 보유가 없는데 매도 체결이 기록됐다 — 저널이 자기모순이라 "
                "자동 재구성하지 않는다"
            )
        if fill.qty > qty:
            raise CoreBookError(
                f"#{index} {fill.symbol}: 보유 {qty}주를 넘는 매도 {fill.qty}주 — 저널이 자기모순이라 "
                "자동 재구성하지 않는다"
            )
        avg_cost = cost_total / qty
        realized += fill.notional_krw - avg_cost * fill.qty - fill.cost_krw
        remaining = qty - fill.qty
        if remaining == 0:
            holdings.pop(fill.symbol, None)
        else:
            holdings[fill.symbol] = (remaining, avg_cost * remaining, fill.trade_date)
    return CoreBook(
        mode=mode,
        asof_utc=asof_utc or latest_stamp or datetime.now(UTC).isoformat(),
        fill_count=count,
        holdings=tuple(
            CoreHolding(
                symbol=symbol,
                qty=qty,
                avg_cost_krw=round(cost_total / qty, 6),
                last_fill_date=last_date,
            )
            for symbol, (qty, cost_total, last_date) in sorted(holdings.items())
        ),
        realized_net_krw=round(realized, 4),
    )


def monthly_traded_notional_krw(
    fills: Iterable[CoreFill], *, year_month: str
) -> tuple[float, float]:
    """그 달의 (매수 금액, 매도 금액) 합 — **core 원장 기준**(원).

    회전율 캡(``portfolio_rebalance.CORE_MONTHLY_TURNOVER_CAP_FRAC``)의 분자를 만드는 함수다.
    ⚠️ shadow 단타 book 의 체결을 넣지 말 것 — 다른 book 의 회전율로 core 를 판정하게 된다
    (그 경고는 ``portfolio_rebalance.monthly_turnover_from_closed_trades`` 의 docstring 과 같은 이유다).

    귀속 기준은 체결의 **거래일**(``trade_date``)이다. UTC 스탬프로 나누면 KST 오전 체결이 전날로
    귀속돼 월 경계에서 어긋난다.
    """
    if not isinstance(year_month, str) or _MONTH_RE.fullmatch(year_month) is None:
        raise CoreBookError(f"year_month must be YYYY-MM, got {year_month!r}")
    bought = 0.0
    sold = 0.0
    for fill in fills:
        if not isinstance(fill, CoreFill):
            raise CoreBookError(f"fills must be CoreFill, got {type(fill).__name__}")
        if fill.trade_date[:7] != year_month:
            continue
        if fill.side == SIDE_BUY:
            bought += fill.notional_krw
        else:
            sold += fill.notional_krw
    return round(bought, 4), round(sold, 4)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 라이브 마크 판독 (집행·회계·표시가 같은 가격을 본다)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class LiveMark:
    """관측가 1건 + 그 나이. ``stale`` 이면 값은 있지만 집행에 쓰지 않는다(표시는 나이와 함께)."""

    symbol: str
    price_krw: float
    asof_utc: str | None
    age_seconds: float | None
    stale: bool


def read_live_marks(
    state_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    max_age_seconds: float = MARK_STALE_AFTER_SECONDS,
) -> dict[str, LiveMark]:
    """``marks.json``(observe 루프 producer) → ``{symbol: LiveMark}``. never raises.

    이 판독기가 여기 사는 이유 = **core 집행(체결가)·회계(시가평가)·표시(데스크)가 같은 마크를
    봐야** 하기 때문이다. 각자 파일을 따로 읽으면 같은 종목의 가격이 화면과 원장에서 갈린다.
    나이 판정 임계는 ``market_freshness.MARK_STALE_AFTER_SECONDS`` 하나를 쓴다(표면 export 와 동일).

    부재·손상 → ``{}``(빈 마크 = "관측 없음"이고 그 사실은 소비자가 사유로 표기한다). 나이를 알 수
    없는 항목(``at`` 결손)은 **stale 로 본다** — 모르는 나이를 신선으로 강등하지 않는다.
    """
    raw = read_json_state(marks_path(state_dir))
    if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return {}
    marks = raw.get("marks")
    if not isinstance(marks, dict):
        return {}
    moment = now if now is not None else datetime.now(UTC)
    out: dict[str, LiveMark] = {}
    for symbol, entry in marks.items():
        if not isinstance(entry, dict) or not isinstance(symbol, str) or not symbol:
            continue
        price = entry.get("price")
        if isinstance(price, bool) or not isinstance(price, (int, float)):
            continue
        value = float(price)
        if not math.isfinite(value) or value <= 0.0:
            continue
        at = entry.get("at")
        age = _age_seconds(at, moment)
        out[symbol] = LiveMark(
            symbol=symbol,
            price_krw=value,
            asof_utc=at if isinstance(at, str) and at else None,
            age_seconds=age,
            stale=age is None or age > max_age_seconds,
        )
    return out


def _age_seconds(stamp: object, now: datetime) -> float | None:
    """ISO-8601 → 경과 초. 파싱 불가·naive·미래는 None(모름 — 신선으로 위장하지 않는다)."""
    if not isinstance(stamp, str) or not stamp:
        return None
    try:
        parsed = datetime.fromisoformat(stamp.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        return None
    delta = (now - parsed).total_seconds()
    return delta if delta >= 0.0 else None


def core_holdings_value_by_symbol(
    book: CoreBook | None, marks: Mapping[str, float] | None = None
) -> tuple[dict[str, float], float, int]:
    """core 보유 → ``({symbol: 시가평가}, 취득원가 합, 마크 없는 보유 수)``.

    평가 폴백은 저장소 공용 규약과 **같은 사다리**다: 마크가 있으면 마크 × 수량, 없으면 취득원가
    (``avg_cost_krw × qty``). 취득가 폴백은 gross 노출 게이트의 ``last_seen→entry`` 폴백과 같은 값이라
    "마크 없는 보유의 미실현 = 0" 이 성립한다(없는 가격을 지어내지 않는다).
    """
    if book is None:
        return {}, 0.0, 0
    source = marks or {}
    values: dict[str, float] = {}
    cost_total = 0.0
    unmarked = 0
    for holding in book.holdings:
        mark = source.get(holding.symbol)
        if isinstance(mark, bool) or not isinstance(mark, (int, float)) or not math.isfinite(
            float(mark)
        ) or float(mark) <= 0.0:
            mark = None
        cost = holding.cost_basis_krw
        cost_total += cost
        if mark is None:
            unmarked += 1
            values[holding.symbol] = cost
        else:
            values[holding.symbol] = float(mark) * holding.qty
    return values, cost_total, unmarked


@dataclass(frozen=True)
class MergedHoldings:
    """종목별 보유 평가액 — **합산과 sleeve 분해를 함께** 들고 있는 한 벌.

    합산(:attr:`total`)이 필요한 곳과 분해가 필요한 곳이 다르다:

      · **드리프트·집중도·현금** = ``total`` — 포트폴리오 비중은 종목 단위이고, 같은 종목을 단타로
        들고 있으면 그만큼 이미 노출돼 있으므로 core 적립은 대기해야 한다(중복 노출 방지).
      · **승자 트림(§KP ③)** = ``core`` — 트림은 **core 자산의 처분**이다. 합산 비중이 15% 를 넘었어도
        그 초과가 단타 몫이면 core 를 팔 이유가 없고(단타 몫의 처분은 단타 관리 루프가 소유한다),
        core 만으로 15% 를 넘겼을 때 비로소 §③ 승자 보호 규칙의 상한이 걸린다.

    두 축이 비대칭인 것이 설계다: **매수 억제는 합산 기준(보수적)·감축은 core 기준(소유권)**.
    한 축으로 뭉개면 단타가 크게 든 종목의 core 를 팔거나(소유권 침범), 단타 노출을 무시하고 core 를
    더 사게 된다(중복 노출).
    """

    total: dict[str, float]
    satellite: dict[str, float]
    core: dict[str, float]


def _validated_values(part: Mapping[str, float] | None, label: str) -> dict[str, float]:
    """보유맵 1개 검증 — 음수·비수치·비유한은 **fail-loud**(``compute_drift`` 규약 대칭).

    조용히 건너뛰면 그 종목의 평가액이 통째로 빠진 합계가 나오고, 그 합계로 비중을 내면 다른 종목이
    그만큼 부풀려진다(원칙 D — unknown 을 0 으로 강등 금지). ``compute_drift`` 도 음수 보유가치를
    "파싱 오류"로 보고 거부하므로 같은 자를 쓴다.
    """
    out: dict[str, float] = {}
    for symbol, value in (part or {}).items():
        if not isinstance(symbol, str) or not symbol:
            raise CoreBookError(f"{label} 보유맵 키가 심볼 문자열이 아니다: {symbol!r}")
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise CoreBookError(f"{label}[{symbol}] must be a number, got {value!r}")
        amount = float(value)
        if not math.isfinite(amount):
            raise CoreBookError(f"{label}[{symbol}] must be finite, got {value!r}")
        if amount < -_KRW_EPSILON:
            raise CoreBookError(
                f"{label}[{symbol}] must be >= 0, got {value!r} — 음수 보유가치는 파싱 오류다"
            )
        out[symbol] = max(0.0, amount)
    return out


def merge_position_values(
    satellite: Mapping[str, float] | None = None,
    core: Mapping[str, float] | None = None,
) -> MergedHoldings:
    """satellite + core 보유맵 → :class:`MergedHoldings`(합산 + 분해 · 심볼 오름차순).

    이 함수가 존재하는 이유 = 드리프트·집중도·집행이 "보유"를 각자 정의하면 같은 화면에서 서로 다른
    비중이 나오기 때문이다(§7-8③ SSOT). 분해를 함께 내보내는 이유는 :class:`MergedHoldings` 문서 참조
    (트림은 core 축·매수 억제는 합산 축).
    """
    sat = _validated_values(satellite, "satellite")
    cor = _validated_values(core, "core")
    total: dict[str, float] = {}
    for part in (sat, cor):
        for symbol, amount in part.items():
            total[symbol] = total.get(symbol, 0.0) + amount
    return MergedHoldings(
        total={symbol: total[symbol] for symbol in sorted(total)},
        satellite={symbol: sat[symbol] for symbol in sorted(sat)},
        core={symbol: cor[symbol] for symbol in sorted(cor)},
    )


__all__ = [
    "CORE_BOOK_MISSING",
    "CORE_BOOK_MODES",
    "CORE_BOOK_PRESENT",
    "CORE_BOOK_SCHEMA",
    "CORE_BOOK_UNREADABLE",
    "CORE_FILL_SCHEMA",
    "CORE_SIDES",
    "SIDE_BUY",
    "SIDE_SELL",
    "CoreBook",
    "CoreBookError",
    "CoreBookRead",
    "CoreFill",
    "CoreFillLog",
    "CoreHolding",
    "LiveMark",
    "MergedHoldings",
    "append_core_fill",
    "apply_slippage",
    "core_holdings_value_by_symbol",
    "leg_cost_krw",
    "load_core_book",
    "load_core_fills",
    "merge_position_values",
    "monthly_traded_notional_krw",
    "next_fill_id",
    "read_live_marks",
    "rebuild_core_book_from_fills",
    "save_core_book",
]
