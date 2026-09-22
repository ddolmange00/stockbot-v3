"""W7 — 미장 CORE(장기 모아가기) **체결 원장** 계약 (반사실 · 실주문 0).

국장 ``trade/shared/contracts/core_book.py`` 의 미장 자매다. 계약 형상(저널 = SSOT · 스냅샷 =
파생 재생 · ``fill_count`` 좌표 · MISSING≠UNREADABLE · fail-loud 재생)과 **필드 이름을 그대로**
쓰고, 통화(USD)·비용 모델(``us_cost_model``)·수량 단위만 미장 것이다.

## 왜 ``us_shadow_book`` 을 확장하지 않고 별도 원장인가

``UsShadowPosition`` 은 **stop 을 필수로 요구**하고 수량이 1R 리스크 예산에서 파생되며
(``us_trade/manage/us_shadow_book.py``), 관리 격자 전체(TP1/TP2/본전/트레일/time-stop)가 그 stop 을
분모로 돈다. CORE 는 종목별 하드 스탑을 두지 않는 자본 버킷이라(국장 설계 §KP ⑦ · Kaminski-Lo
명제 1 — 준랜덤워크 + 양의 드리프트면 stopping premium 이 음수) 두 계약이 양립하지 않는다: CORE
체결을 shadow book 에 넣으려면 없는 스탑을 지어내야 하고 그러면 관리 사다리가 CORE 보유를 한 달
안에 잘라낸다. 국장이 같은 이유로 원장을 나눈 판정을 그대로 승계한다.

**이 모듈에 stop·1R·손절가 필드가 없는 것은 누락이 아니라 계약이다.**

## 원장 구조

  · ``us_core_fills.jsonl`` = append-only 체결 저널. **SSOT**.
  · ``us_core_book.json``   = 보유 스냅샷(종목·수량·평균취득가·마지막 체결일). 저널을 재생하면
    언제든 다시 만들 수 있고(:func:`rebuild_us_core_book_from_fills`) 그래서 부분 커밋(저널 append
    직후 크래시)에서 자기 치유가 성립한다.

스냅샷은 재생에 쓴 저널 줄 수(``fill_count``)를 각인한다 — 그 수가 저널보다 작으면 "사건은 났는데
투영이 아직"이므로 소비자가 재생·재저장한다.

**관측 마크는 여기 없다.** 스냅샷이 저널의 순수 재생이어야 같은 ``fill_count`` 재생이 항상 같은
payload 가 되고(멱등 계약), 관측값을 섞으면 그 계약이 매 틱 깨진다. 마크는 형제 관측 파일
(``us_core_status.json`` — :func:`trade.shared.paths.us_core_status_path`)이 소유한다.

## 실주문 0

여기 남는 것은 **반사실(shadow) 체결**이다. 이 모듈은 주문 경로(``us_trade.execute``·KIS order
client)를 import 하지 않고, 파티션(mode)이 ``counterfactual`` 인 것이 그 사실의 기계적 표시다.

## 이 모듈이 ``stockbot/shared/contracts/`` 에 사는 이유 (us_trade 가 아니라)

국장 형제(``core_book.py``)와 **같은 자리**다. 이유는 대칭 미학이 아니라 소비자 경계다:

  · 이 계약의 소비자가 실행 계층 하나가 아니다 — 집행(``us_trade/manage/us_core_rebalance.py``)과
    **read-only 대시보드**(``dashboard/us_shadow_perf_reader.py``)가 같은 계약을 읽어야 하는데,
    대시보드는 ``us_trade`` 실행 계층을 import 할 수 없다(``tests/unit/test_us_shadow_perf_reader.py
    ::test_reader_imports_only_the_pure_us_strategy_registry``). us_trade 안에 두면 소비자가
    JSON 을 손으로 다시 파싱하게 되고, 그 순간 원장 계약의 주인이 둘이 된다.
  · 같은 이유로 US **스크린** 계약도 이미 여기 산다(``core_screen.py`` 가 KR/US 를 함께 담는다).
    스크린과 원장이 서로 다른 계층에 흩어지면 CORE 한 레인의 계약이 두 계층에 쪼개진다.

기저 규율은 지킨다: 이 모듈은 ``trade.shared`` 안만 import 하고 상위 레이어·``us_trade`` 를 절대
import 하지 않는다(``tests/unit/test_layer_boundary.py``).

## 시장 범위 (US·USD 전용)

수량은 **정수 주**, 금액은 **달러**다. 소수 주(fractional share)는 이 모델에 없다 —
``us_shadow_book`` 이 이미 정수 주로만 체결하므로 두 장부의 수량 단위를 갈라놓지 않는다.
"""
from __future__ import annotations

import json
import math
import re
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.markets.us.us_cost_model import (
    DEFAULT_US_COST,
    UsCostModel,
    buy_cost_usd,
    sell_cost_usd,
)
from stockbot.shared.contracts.portfolio_ledger import journal_write_lock
from stockbot.shared.paths import us_core_book_path, us_core_fills_path, us_core_status_path
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    append_jsonl,
    read_json_state,
    write_json,
)


class UsCoreBookError(ValueError):
    """미장 CORE 체결 원장 계약 위반. 조용한 강등 대신 항상 fail-loud."""


US_CORE_FILL_SCHEMA = "us_core_fill.v1"
US_CORE_BOOK_SCHEMA = "us_core_book.v1"
# 레인 실행 영수증(관측 파일 — 원장 아님). payload 생산자 = stockbot/shared/manage/us_core_rebalance.py.
US_CORE_STATUS_SCHEMA = "us_core_status.v1"

# run 파티션 모드 allowlist — 국장 ``CORE_BOOK_MODES`` 와 같은 집합의 사본이다.
US_CORE_BOOK_MODES = frozenset({"live", "paper", "counterfactual"})

SIDE_BUY = "BUY"
SIDE_SELL = "SELL"
US_CORE_SIDES = frozenset({SIDE_BUY, SIDE_SELL})

# 판독 결과(MISSING ≠ UNREADABLE — 손상을 "보유 없음"으로 강등하면 원장이 조용히 리셋된다).
US_CORE_BOOK_PRESENT = "PRESENT"
US_CORE_BOOK_MISSING = "MISSING"
US_CORE_BOOK_UNREADABLE = "UNREADABLE"

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_MONTH_RE = re.compile(r"^\d{4}-\d{2}$")

# 비용 정합 허용오차(USD). 저장 반올림 + 부동소수 잡음을 덮되 의미 있는 오차는 잡는다.
# 국장(_COST_TOLERANCE_KRW = 0.01원 = 명목의 ~1e-8)보다 **작은 절대값**을 쓰는 이유 = 통화 단위가
# 달라서다: $0.01 은 $1,000 명목의 1e-5 라 KR 대비 느슨하다. TAF(주당 $0.000195)가 이 스케일에
# 살아 있어야 하므로 $0.0005 로 좁힌다.
_COST_TOLERANCE_USD = 0.0005


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. 검증기 (전부 fail-loud) — 국장 core_book 과 같은 규약. 값 복사이지 import 가 아니다:
#    ``stockbot.shared.contracts.core_book`` 은 ``KrCostModel`` 을 끌고 오고 그 모듈은 us_trade 에
#    금지된 KR 전용 커널이다(tests/unit/test_us_layer_boundary.py — 원화 수수료·증권거래세가 달러
#    체결에 침묵 적용되는 함정 차단). 드리프트는 tests/unit/test_us_core_book.py 가 KR 원본을 직접
#    읽어 잠근다.
# ══════════════════════════════════════════════════════════════════════════════════════

def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise UsCoreBookError(f"{name} must be a non-empty string, got {value!r}")
    return value


def _symbol(value: object, name: str) -> str:
    """심볼. 앞뒤 공백은 **조용히 다듬지 않고 거부** — normalize 하면 같은 종목이 두 키로 갈라진다."""
    text = _text(value, name)
    if text != text.strip():
        raise UsCoreBookError(
            f"{name} must not have leading/trailing whitespace, got {value!r} "
            "(조용한 normalize 금지 — 같은 종목이 두 키로 갈라진다)"
        )
    return text


def _number(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise UsCoreBookError(f"{name} must be a number, got {value!r}")
    out = float(value)
    if not math.isfinite(out):
        raise UsCoreBookError(f"{name} must be finite, got {value!r}")
    return out


def _positive(value: object, name: str) -> float:
    out = _number(value, name)
    if out <= 0.0:
        raise UsCoreBookError(f"{name} must be > 0, got {value!r}")
    return out


def _non_negative(value: object, name: str) -> float:
    out = _number(value, name)
    if out < 0.0:
        raise UsCoreBookError(f"{name} must be >= 0, got {value!r}")
    return out


def _int_qty(value: object, name: str, *, minimum: int) -> int:
    if isinstance(value, bool) or not isinstance(value, int):
        raise UsCoreBookError(f"{name} must be an integer number of shares, got {value!r}")
    if value < minimum:
        raise UsCoreBookError(f"{name} must be >= {minimum}, got {value!r}")
    return value


def _utc_stamp(value: object, name: str) -> str:
    """tz-aware ISO-8601 → **UTC 정규화 canonical isoformat**. naive 는 거부."""
    text = _text(value, name)
    try:
        stamp = datetime.fromisoformat(text)
    except ValueError as exc:
        raise UsCoreBookError(f"{name} must be an ISO-8601 timestamp, got {value!r}") from exc
    if stamp.tzinfo is None:
        raise UsCoreBookError(f"{name} must be timezone-aware, got {value!r}")
    return stamp.astimezone(UTC).isoformat()


def _calendar_date(value: object, name: str) -> str:
    """``YYYY-MM-DD`` 달력일. 거래일 여부는 검증하지 않는다(휴장 달력 주입 없음)."""
    text = _text(value, name)
    if _DATE_RE.fullmatch(text) is None:
        raise UsCoreBookError(f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}")
    try:
        datetime.strptime(text, "%Y-%m-%d")
    except ValueError as exc:
        raise UsCoreBookError(
            f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}"
        ) from exc
    return text


def _mode(value: object, name: str) -> str:
    text = _text(value, name)
    if text not in US_CORE_BOOK_MODES:
        raise UsCoreBookError(f"{name} must be one of {sorted(US_CORE_BOOK_MODES)}, got {value!r}")
    return text


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 비용·체결가 (한 다리 = 편도)
# ══════════════════════════════════════════════════════════════════════════════════════

def us_leg_cost_usd(
    side: str, price_usd: float, qty: int, model: UsCostModel = DEFAULT_US_COST
) -> float:
    """체결 한 다리의 **명시 비용**(USD). 매수 = 위탁수수료 · 매도 = 수수료 + SEC fee + TAF.

    산식 SSOT 는 ``trade/shared/quant/us_cost_model`` 의 :func:`buy_cost_usd`/:func:`sell_cost_usd`
    다(여기서 rate 를 다시 적지 않는다 — 요율이 갈리면 shadow 체결과 측정이 서로를 반박한다).
    국장 ``leg_cost_krw`` 와 달리 **명목이 아니라 (가격, 수량)** 을 받는 이유 = TAF 가 주당 요금이라
    명목만으로는 계산할 수 없기 때문이다(per-trade cap 도 체결 단위로 적용된다).

    슬리피지는 여기 없다 — :func:`apply_us_slippage` 로 **체결가에 내재**된다(이중 계상 금지).
    """
    if side not in US_CORE_SIDES:
        raise UsCoreBookError(f"side must be one of {sorted(US_CORE_SIDES)}, got {side!r}")
    price = _positive(price_usd, "price_usd")
    shares = _int_qty(qty, "qty", minimum=1)
    if side == SIDE_BUY:
        return buy_cost_usd(price, shares, model)
    return sell_cost_usd(price, shares, model)


def apply_us_slippage(
    price_usd: float, side: str, model: UsCostModel = DEFAULT_US_COST
) -> float:
    """관측가 → 체결가(불리한 방향 슬리피지). 매수는 위로, 매도는 아래로.

    CORE 리밸런스는 **시장가 성격**(그날 첫 정규장 관측가로 담는다)이라 양 다리 모두 슬리피지를
    문다 — ``us_shadow_book`` 의 limit 진입(슬리피지 0)과 다른 점이며, 그것이 이 함수가 따로
    있는 이유다. rate 소스는 같은 ``UsCostModel`` 하나다(이원화 금지).
    """
    if side not in US_CORE_SIDES:
        raise UsCoreBookError(f"side must be one of {sorted(US_CORE_SIDES)}, got {side!r}")
    price = _positive(price_usd, "price_usd")
    frac = model.slippage_pct() / 100.0
    return price * (1.0 + frac) if side == SIDE_BUY else price * (1.0 - frac)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 체결 1건
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreFill:
    """미장 CORE 체결 1건(반사실). **stop·1R 필드가 없다** — 모듈 docstring §왜 별도 원장인가.

    ``reason``/``target_frac``/``current_frac`` 은 이 체결을 낳은 리밸런스 결정의 **echo** 다
    (재계산이 아니라 복사). 나중에 "왜 샀나"를 되짚을 때 결정 좌표가 원장 안에 있어야 스크린
    스냅샷 없이도 성립한다. 국장 ``CoreFill`` 의 ``proposed_frac`` 은 여기 없다 — 미장 CORE 는
    등가중 목표를 그대로 집행하므로 "제안 비중"과 "목표 비중"이 같은 값이고, 항상 같은 값을 두 칸에
    적으면 판독자가 둘이 다를 수 있다고 오해한다(빈 필드를 만들지 않는다).

    ``screen_asof``/``screen_rank`` = 이 체결을 지시한 스크린 스냅샷의 등재 거래일과 순위. **look-ahead
    감사의 1차 근거**다: ``screen_asof < trade_date`` 가 원장 안에서 직접 확인돼야 "미래 정보로
    담았나"를 사후에 판정할 수 있다(계약 강제 = :meth:`__post_init__`).

    ``cost_usd`` = 이 다리의 수수료(+매도면 SEC fee·TAF). 슬리피지는 ``price_usd`` 에 내재.
    """

    symbol: str
    side: str
    qty: int
    price_usd: float
    cost_usd: float
    asof_utc: str
    trade_date: str
    reason: str
    mode: str
    target_frac: float | None = None
    current_frac: float | None = None
    screen_asof: str | None = None
    screen_rank: int | None = None
    note: str | None = None
    # 결정적 체결 id(``<trade_date>-<symbol>-<seq>``) — 재실행 dedup 의 근거(uuid 면 재실행마다
    # 새 값이라 판정 불가). ``seq`` = 그 거래일·그 종목의 몇 번째 체결인가(0부터).
    fill_id: str | None = None

    def __post_init__(self) -> None:
        _symbol(self.symbol, "fill.symbol")
        if self.side not in US_CORE_SIDES:
            raise UsCoreBookError(
                f"fill.side must be one of {sorted(US_CORE_SIDES)}, got {self.side!r}"
            )
        _int_qty(self.qty, "fill.qty", minimum=1)
        _positive(self.price_usd, "fill.price_usd")
        _non_negative(self.cost_usd, "fill.cost_usd")
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "fill.asof_utc"))
        _calendar_date(self.trade_date, "fill.trade_date")
        _text(self.reason, "fill.reason")
        _mode(self.mode, "fill.mode")
        for field_name in ("target_frac", "current_frac"):
            value = getattr(self, field_name)
            if value is not None:
                _non_negative(value, f"fill.{field_name}")
        if self.screen_asof is not None:
            _calendar_date(self.screen_asof, "fill.screen_asof")
            if self.screen_asof >= self.trade_date:
                raise UsCoreBookError(
                    f"fill.screen_asof({self.screen_asof}) 는 fill.trade_date"
                    f"({self.trade_date}) 보다 **앞서야** 한다 — 같은 날·미래 스크린으로 담은 "
                    "체결은 look-ahead 다(등재 세션의 종가로 만든 순위를 그날 담을 수 없다)."
                )
        if self.screen_rank is not None:
            _int_qty(self.screen_rank, "fill.screen_rank", minimum=1)
        if self.note is not None:
            _text(self.note, "fill.note")
        if self.fill_id is not None:
            _text(self.fill_id, "fill.fill_id")
            expected_prefix = f"{self.trade_date}-{self.symbol}-"
            if not self.fill_id.startswith(expected_prefix):
                raise UsCoreBookError(
                    f"fill.fill_id must start with {expected_prefix!r}, got {self.fill_id!r} — "
                    "id 가 거래일·종목과 어긋나면 재실행 dedup 판정이 무의미해진다"
                )
        # ⚠️ 비용 정합(``cost_usd`` ↔ 비용 모델)은 여기서 검사하지 **않는다** — 요율이 개정되면 구
        # 체결의 비용이 현행 모델과 다른 것이 정상이고, 파싱 단계에서 막으면 과거 원장이 통째로
        # 판독 불가가 된다. 검증은 **쓰는 순간**(:func:`append_us_core_fill`)에만 건다.

    @property
    def notional_usd(self) -> float:
        """체결 금액(비용 제외) = 수량 × 체결가."""
        return self.qty * self.price_usd

    @property
    def cash_delta_usd(self) -> float:
        """이 체결이 현금에 미친 영향(매수 = 음수, 매도 = 양수). 비용은 언제나 현금을 줄인다."""
        gross = -self.notional_usd if self.side == SIDE_BUY else self.notional_usd
        return gross - self.cost_usd

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": US_CORE_FILL_SCHEMA,
            "symbol": self.symbol,
            "side": self.side,
            "qty": self.qty,
            "price_usd": self.price_usd,
            "cost_usd": self.cost_usd,
            "asof_utc": self.asof_utc,
            "trade_date": self.trade_date,
            "reason": self.reason,
            "mode": self.mode,
            "target_frac": self.target_frac,
            "current_frac": self.current_frac,
            "screen_asof": self.screen_asof,
            "screen_rank": self.screen_rank,
            "note": self.note,
            "fill_id": self.fill_id,
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsCoreFill:
        if not isinstance(raw, dict):
            raise UsCoreBookError("us core fill must be an object")
        schema = raw.get("schema")
        if schema != US_CORE_FILL_SCHEMA:
            raise UsCoreBookError(
                f"us core fill schema must be {US_CORE_FILL_SCHEMA!r}, got {schema!r}"
            )
        unknown = set(raw) - set(cls.__dataclass_fields__) - {"schema"}
        if unknown:
            raise UsCoreBookError(f"us core fill has unknown fields: {sorted(unknown)}")
        return cls(
            symbol=raw.get("symbol"),            # type: ignore[arg-type]  # __post_init__ 이 검증
            side=raw.get("side"),                # type: ignore[arg-type]
            qty=raw.get("qty"),                  # type: ignore[arg-type]
            price_usd=raw.get("price_usd"),      # type: ignore[arg-type]
            cost_usd=raw.get("cost_usd"),        # type: ignore[arg-type]
            asof_utc=raw.get("asof_utc"),        # type: ignore[arg-type]
            trade_date=raw.get("trade_date"),    # type: ignore[arg-type]
            reason=raw.get("reason"),            # type: ignore[arg-type]
            mode=raw.get("mode"),                # type: ignore[arg-type]
            target_frac=raw.get("target_frac"),
            current_frac=raw.get("current_frac"),
            screen_asof=raw.get("screen_asof"),
            screen_rank=raw.get("screen_rank"),
            note=raw.get("note"),
            fill_id=raw.get("fill_id"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 보유 / 스냅샷
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreHolding:
    """CORE 보유 1건. 스탑도 목표비중도 여기 없다 — 보유는 **사실**이고 목표는 스크린이 소유한다."""

    symbol: str
    qty: int
    avg_cost_usd: float
    last_fill_date: str

    def __post_init__(self) -> None:
        _symbol(self.symbol, "holding.symbol")
        _int_qty(self.qty, "holding.qty", minimum=1)
        _positive(self.avg_cost_usd, "holding.avg_cost_usd")
        _calendar_date(self.last_fill_date, "holding.last_fill_date")

    @property
    def cost_basis_usd(self) -> float:
        """취득원가 합(= 평균취득가 × 수량). 비용(수수료)은 평균취득가에 포함돼 있다."""
        return self.avg_cost_usd * self.qty

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "qty": self.qty,
            "avg_cost_usd": self.avg_cost_usd,
            "last_fill_date": self.last_fill_date,
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsCoreHolding:
        if not isinstance(raw, dict):
            raise UsCoreBookError("us core holding must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise UsCoreBookError(f"us core holding has unknown fields: {sorted(unknown)}")
        return cls(
            symbol=raw.get("symbol"),                    # type: ignore[arg-type]
            qty=raw.get("qty"),                          # type: ignore[arg-type]
            avg_cost_usd=raw.get("avg_cost_usd"),        # type: ignore[arg-type]
            last_fill_date=raw.get("last_fill_date"),    # type: ignore[arg-type]
        )


@dataclass(frozen=True)
class UsCoreBook:
    """CORE 보유 스냅샷 = 저널을 ``fill_count`` 줄까지 재생한 결과(순수 파생 · 관측 마크 없음)."""

    mode: str
    asof_utc: str
    fill_count: int
    holdings: tuple[UsCoreHolding, ...] = ()
    realized_net_usd: float = 0.0

    def __post_init__(self) -> None:
        _mode(self.mode, "us_core_book.mode")
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "us_core_book.asof_utc"))
        _int_qty(self.fill_count, "us_core_book.fill_count", minimum=0)
        _number(self.realized_net_usd, "us_core_book.realized_net_usd")
        if not isinstance(self.holdings, tuple):
            raise UsCoreBookError("us_core_book.holdings must be a tuple")
        symbols = []
        for index, holding in enumerate(self.holdings):
            if not isinstance(holding, UsCoreHolding):
                raise UsCoreBookError(f"us_core_book.holdings[{index}] must be a UsCoreHolding")
            symbols.append(holding.symbol)
        if len(set(symbols)) != len(symbols):
            duplicates = sorted({s for s in symbols if symbols.count(s) > 1})
            raise UsCoreBookError(
                f"us_core_book has duplicate symbols {duplicates} — 한 종목의 보유는 하나뿐이다"
            )

    def by_symbol(self) -> dict[str, UsCoreHolding]:
        return {h.symbol: h for h in self.holdings}

    @property
    def cost_basis_usd(self) -> float:
        return math.fsum(h.cost_basis_usd for h in self.holdings)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": US_CORE_BOOK_SCHEMA,
            "mode": self.mode,
            "asof_utc": self.asof_utc,
            "fill_count": self.fill_count,
            "realized_net_usd": self.realized_net_usd,
            "holdings": [h.to_dict() for h in self.holdings],
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsCoreBook:
        if not isinstance(raw, dict):
            raise UsCoreBookError("us core book must be an object")
        schema = raw.get("schema")
        if schema != US_CORE_BOOK_SCHEMA:
            raise UsCoreBookError(
                f"us core book schema must be {US_CORE_BOOK_SCHEMA!r}, got {schema!r}"
            )
        unknown = set(raw) - set(cls.__dataclass_fields__) - {"schema"}
        if unknown:
            raise UsCoreBookError(f"us core book has unknown fields: {sorted(unknown)}")
        # 🔴 ``holdings``·``realized_net_usd`` 는 **필수**다. 부재를 0/빈 값으로 강등하면 "보유가
        # 없다"와 "보유 블록이 사라졌다"가 같은 스냅샷으로 읽히고, 그 위에서 재생·저장하면 사라진
        # 보유가 원장에서 영구 확정된다(원칙 D). 부재는 손상이므로 판독 불가로 올린다.
        for required in ("holdings", "realized_net_usd"):
            if raw.get(required) is None:
                raise UsCoreBookError(
                    f"us core book requires {required!r} — 부재를 0·빈 보유로 강등하지 않는다"
                    "(사라진 보유가 재생으로 영구 확정된다)"
                )
        holdings = raw.get("holdings")
        if not isinstance(holdings, list):
            raise UsCoreBookError("us core book holdings must be an array")
        return cls(
            mode=raw.get("mode"),                # type: ignore[arg-type]
            asof_utc=raw.get("asof_utc"),        # type: ignore[arg-type]
            fill_count=raw.get("fill_count"),    # type: ignore[arg-type]
            holdings=tuple(UsCoreHolding.from_dict(item) for item in holdings),
            realized_net_usd=raw.get("realized_net_usd"),   # type: ignore[arg-type]
        )


@dataclass(frozen=True)
class UsCoreBookRead:
    """스냅샷 판독 결과. ``MISSING``(첫 체결 전 = 정상)과 ``UNREADABLE``(손상)을 구분한다."""

    status: str
    path: Path
    book: UsCoreBook | None = None
    error: str | None = None

    @property
    def present(self) -> bool:
        return self.status == US_CORE_BOOK_PRESENT


@dataclass(frozen=True)
class UsCoreFillLog:
    """저널 판독 결과. ``error`` 가 있으면 ``fills`` 는 신뢰 대상이 아니다(부분 파싱 금지)."""

    fills: tuple[UsCoreFill, ...] = ()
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

def _validate_leg_cost(fill: UsCoreFill, model: UsCostModel = DEFAULT_US_COST) -> None:
    """``cost_usd`` 가 현행 비용 모델 산출과 맞는지 — **쓰는 순간에만** 검증(fail-loud).

    틀린 비용은 조용히 퍼진다: 매수면 취득가에 얹혀 평단을 오염시키고, 매도면 실현손익에 그대로
    들어간다. 판독에는 걸지 않는다(요율 개정 후 구 체결이 통째로 판독 불가가 되면 원장을 잃는다).
    """
    expected = us_leg_cost_usd(fill.side, fill.price_usd, fill.qty, model)
    if abs(fill.cost_usd - expected) > _COST_TOLERANCE_USD:
        raise UsCoreBookError(
            f"fill.cost_usd {fill.cost_usd} 가 비용 모델 산출 {expected:.6f} 와 다르다"
            f"({fill.side} {fill.qty}주 × {fill.price_usd}) — 잘못된 비용은 평단·실현손익을 조용히 "
            "오염시키므로 원장에 쓰지 않는다. 비용은 us_leg_cost_usd 로 계산해 넣는다."
        )


def append_us_core_fill(fill: UsCoreFill, *, ledger_dir: str | Path) -> Path:
    """체결을 저널에 append(줄단위 JSON). 파티션은 ``fill.mode`` 가 정한다.

    체결은 append-only 이며 **수정·삭제 API 를 제공하지 않는다** — 정정이 필요하면 반대 방향 체결을
    새로 남긴다. write 구간에는 국장 저널과 **같은** advisory ``flock``(``journal_write_lock``)을
    건다: 겹친 append 가 한 줄을 반으로 가르면 그 저널은 "파일 중간 손상"으로 전량 신뢰 불가가 되고
    집행·회계가 함께 멈춘다.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    if not isinstance(fill, UsCoreFill):
        raise UsCoreBookError("append_us_core_fill requires a UsCoreFill")
    _validate_leg_cost(fill)
    path = us_core_fills_path(ledger_dir, mode=fill.mode)
    with journal_write_lock(path):
        append_jsonl(path, fill.to_dict())
    return path


def next_us_fill_id(fills: Iterable[UsCoreFill], *, trade_date: str, symbol: str) -> str:
    """``<trade_date>-<symbol>-<seq>`` 결정적 체결 id. ``seq`` = 그 날·그 종목의 다음 순번(0부터)."""
    _calendar_date(trade_date, "trade_date")
    _symbol(symbol, "symbol")
    used = sum(
        1 for f in fills
        if isinstance(f, UsCoreFill) and f.trade_date == trade_date and f.symbol == symbol
    )
    return f"{trade_date}-{symbol}-{used}"


def load_us_core_fills(*, mode: str, ledger_dir: str | Path) -> UsCoreFillLog:
    """체결 저널 판독. 유효한 ``mode`` 에 대해서는 raise 하지 않는다(무효 mode = 호출자 버그).

    줄 파싱을 직접 한다(공용 ``read_jsonl`` 위임 아님) — 그 함수는 한 줄이라도 깨지면 전체를 예외로
    던지는데, append-only 저널에서 가장 흔한 손상은 **마지막 줄의 절단**(write 중 프로세스 사망)이고
    그때 앞의 온전한 체결 이력을 통째로 잃으면 안 된다(국장 ``load_core_fills`` 와 같은 규칙).
    """
    _mode(mode, "mode")
    path = us_core_fills_path(ledger_dir, mode=mode)
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return UsCoreFillLog()
    except (OSError, ValueError) as exc:
        return UsCoreFillLog(error=f"US core 체결 저널 읽기 실패({path}): {type(exc).__name__}")

    lines = text.splitlines()
    last_index = len(lines) - 1
    fills: list[UsCoreFill] = []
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
            return UsCoreFillLog(
                error=(
                    f"US core 체결 저널 {path}:{index + 1} 줄 JSON 손상 — 파일 중간이 깨졌다"
                    "(절단으로는 생길 수 없다). 전량을 신뢰할 수 없어 부분 파싱하지 않는다."
                )
            )
        try:
            fill = UsCoreFill.from_dict(row)
        except UsCoreBookError:
            malformed += 1
            continue
        if fill.mode != mode:
            mismatched += 1
            continue
        fills.append(fill)
    return UsCoreFillLog(fills=tuple(fills), malformed=malformed, mode_mismatch=mismatched)


def load_us_core_book(*, mode: str, ledger_dir: str | Path) -> UsCoreBookRead:
    """보유 스냅샷 판독. 유효한 ``mode`` 에 대해서는 raise 하지 않는다."""
    _mode(mode, "mode")
    path = us_core_book_path(ledger_dir, mode=mode)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return UsCoreBookRead(status=US_CORE_BOOK_MISSING, path=path)
    if raw is JsonStateRead.UNREADABLE:
        return UsCoreBookRead(
            status=US_CORE_BOOK_UNREADABLE, path=path,
            error=f"US core 보유 스냅샷 손상/판독 불가({path}).",
        )
    try:
        book = UsCoreBook.from_dict(raw)
    except UsCoreBookError as exc:
        return UsCoreBookRead(
            status=US_CORE_BOOK_UNREADABLE, path=path,
            error=f"US core 보유 스냅샷 계약 위반({path}): {exc}",
        )
    if book.mode != str(mode):
        return UsCoreBookRead(
            status=US_CORE_BOOK_UNREADABLE, path=path,
            error=(
                f"US core 보유 스냅샷의 mode 가 파티션과 다르다({path}): "
                f"파일={book.mode!r} 요청={mode!r}"
            ),
        )
    return UsCoreBookRead(status=US_CORE_BOOK_PRESENT, path=path, book=book)


def save_us_core_book(book: UsCoreBook, *, ledger_dir: str | Path) -> Path:
    """보유 스냅샷을 atomic 저장. ``fill_count`` 후퇴와 손상 덮어쓰기는 거부한다.

    저널이 SSOT 이고 이 파일은 그 파생 투영이라, ``fill_count`` 가 뒤로 가면 이미 반영된 체결이
    스냅샷에서 사라진다. 같은 ``fill_count`` 는 **완전히 같은 payload 일 때만** 재저장을 허용한다
    (멱등) — 같은 줄 수인데 내용이 다르면 둘 중 하나가 틀린 것이고(재생기 변경·손상·다른 파티션
    혼입), 조용히 덮어쓰면 어느 쪽이 진실인지 영원히 알 수 없다.
    ⚠️ 비교에서 ``asof_utc`` 는 제외한다 — 재생 시각은 값이 아니라 관측 스탬프다.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    if not isinstance(book, UsCoreBook):
        raise UsCoreBookError("save_us_core_book requires a UsCoreBook")
    existing = load_us_core_book(mode=book.mode, ledger_dir=ledger_dir)
    if existing.status == US_CORE_BOOK_UNREADABLE:
        raise UsCoreBookError(
            f"{existing.error} 새 보유로 덮어쓰지 않는다(과거 유실 방지) — 수리 후 재저장."
        )
    if existing.book is not None:
        if book.fill_count < existing.book.fill_count:
            raise UsCoreBookError(
                "us_core_book fill_count 후퇴 금지: "
                f"기존 {existing.book.fill_count} → 신규 {book.fill_count}"
            )
        if book.fill_count == existing.book.fill_count and (
            _payload_without_stamp(book) != _payload_without_stamp(existing.book)
        ):
            raise UsCoreBookError(
                f"같은 fill_count({book.fill_count})에 다른 보유를 저장할 수 없다 — 같은 저널을 "
                "재생했는데 결과가 다르다는 뜻이다(재생기 변경·손상 의심). 저널을 다시 읽어 확인한다."
            )
    write_json(existing.path, book.to_dict())
    return existing.path


def _payload_without_stamp(book: UsCoreBook) -> dict[str, Any]:
    """멱등 비교용 payload — 관측 스탬프(``asof_utc``) 제외."""
    payload = book.to_dict()
    payload.pop("asof_utc", None)
    return payload


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 저널 재생 (순수 — 저장은 호출자 몫)
# ══════════════════════════════════════════════════════════════════════════════════════

def _calendar_days_between(start_date: str, end_date: str) -> int:
    """두 ``YYYY-MM-DD`` 사이 달력일 수(음수 없음). 거래일 수가 아니다(휴장 달력 미주입)."""
    start = datetime.strptime(_calendar_date(start_date, "start_date"), "%Y-%m-%d")
    end = datetime.strptime(_calendar_date(end_date, "end_date"), "%Y-%m-%d")
    return max(0, (end - start).days)


@dataclass(frozen=True)
class UsCoreRealizedLeg:
    """청산 1건(전량·부분 무관)의 실현 결과 — 회전 1회의 손익 좌표.

    CORE 에는 스톱이 없어 R 이 정의되지 않으므로(모듈 docstring) **금액과 기간**만 싣는다.
    ``holding_days`` = 첫 매수 거래일 → 이 매도 거래일의 달력일 수(거래일 수가 아니다 — 휴장
    달력을 이 계층에 주입하지 않는다. 라벨이 그 사실을 말한다).
    """

    symbol: str
    sell_trade_date: str
    qty: int
    realized_net_usd: float
    first_buy_date: str
    holding_days: int


def _replay_us_core_fills(
    fills: Iterable[UsCoreFill], *, mode: str
) -> tuple[
    dict[str, tuple[int, float, str]], float, int, str | None, list[UsCoreRealizedLeg]
]:
    """저널 재생의 **단일 회계 엔진**. → (보유, 실현합, 줄수, 최신스탬프, 청산 leg 들).

    보유 스냅샷(:func:`rebuild_us_core_book_from_fills`)과 청산 leg 목록
    (:func:`us_core_realized_legs`)이 **같은 이 함수**를 쓴다 — 두 산출이 각자 재생하면 화면의
    "슬리브 실현손익 합"과 "원장 realized"가 조용히 갈린다(같은 사실의 출처가 둘). 잠금 =
    ``tests/unit/test_us_core_book.py`` 의 항등식(Σleg.realized == book.realized_net_usd).
    """
    _mode(mode, "mode")
    holdings: dict[str, tuple[int, float, str]] = {}     # symbol -> (qty, cost_total, last_date)
    first_buy: dict[str, str] = {}                       # symbol -> 현재 보유의 최초 매수 거래일
    legs: list[UsCoreRealizedLeg] = []
    realized = 0.0
    count = 0
    latest_stamp: str | None = None
    for index, fill in enumerate(fills, start=1):
        if not isinstance(fill, UsCoreFill):
            raise UsCoreBookError(f"fills[{index}] must be a UsCoreFill, got {type(fill).__name__}")
        if fill.mode != mode:
            raise UsCoreBookError(
                f"#{index} {fill.symbol}: 다른 파티션 체결({fill.mode!r})이 섞여 있다(요청 {mode!r}) — "
                "서로 다른 원장을 하나로 재구성할 수 없다"
            )
        count += 1
        if latest_stamp is None or fill.asof_utc > latest_stamp:
            latest_stamp = fill.asof_utc
        qty, cost_total, _last = holdings.get(fill.symbol, (0, 0.0, fill.trade_date))
        if fill.side == SIDE_BUY:
            if qty <= 0:
                # 새 보유의 시작 — 전량 청산 후 재편입이면 보유 기간이 여기서 다시 센다.
                first_buy[fill.symbol] = fill.trade_date
            holdings[fill.symbol] = (
                qty + fill.qty,
                cost_total + fill.notional_usd + fill.cost_usd,
                fill.trade_date,
            )
            continue
        if qty <= 0:
            raise UsCoreBookError(
                f"#{index} {fill.symbol}: 보유가 없는데 매도 체결이 기록됐다 — 저널이 자기모순이라 "
                "자동 재구성하지 않는다"
            )
        if fill.qty > qty:
            raise UsCoreBookError(
                f"#{index} {fill.symbol}: 보유 {qty}주를 넘는 매도 {fill.qty}주 — 저널이 자기모순이라 "
                "자동 재구성하지 않는다"
            )
        avg_cost = cost_total / qty
        leg_realized = fill.notional_usd - avg_cost * fill.qty - fill.cost_usd
        realized += leg_realized
        opened = first_buy.get(fill.symbol, fill.trade_date)
        legs.append(UsCoreRealizedLeg(
            symbol=fill.symbol,
            sell_trade_date=fill.trade_date,
            qty=fill.qty,
            realized_net_usd=round(leg_realized, 4),
            first_buy_date=opened,
            holding_days=_calendar_days_between(opened, fill.trade_date),
        ))
        remaining = qty - fill.qty
        if remaining == 0:
            holdings.pop(fill.symbol, None)
            first_buy.pop(fill.symbol, None)
        else:
            holdings[fill.symbol] = (remaining, avg_cost * remaining, fill.trade_date)
    return holdings, realized, count, latest_stamp, legs


def rebuild_us_core_book_from_fills(
    fills: Iterable[UsCoreFill], *, mode: str, asof_utc: str | None = None
) -> UsCoreBook:
    """체결 저널(SSOT) → 보유 스냅샷 **재구성**. 순수 계산 — I/O 0(저장은 호출자 몫).

    회계 규약(국장 ``rebuild_core_book_from_fills`` 와 동일):
      · 매수 = 수량 가산 · 평균취득가 = ``(기존 원가 + 체결금액 + 비용) / 새 수량``. 비용을 취득가에
        얹어야 "현금에서 나간 만큼이 자산 원가"라는 항등식이 성립한다.
      · 매도 = 수량 차감 · **평균취득가는 그대로**. 실현손익 =
        ``체결금액 - 평균취득가 × 수량 - 비용`` 을 ``realized_net_usd`` 에 누적한다.
      · 수량이 0 이 되면 보유에서 제거한다(0주 보유 행을 남기지 않는다).

    **fail-loud 지점**(추측 복원 금지): 파티션(mode) 혼입 · 보유 없는 종목의 매도 · 보유 수량을
    넘는 매도. 전부 원장이 자기모순이라는 뜻이고, 조용히 0 으로 접으면 그 순간 보유가 사라진다.
    """
    holdings, realized, count, latest_stamp, _legs = _replay_us_core_fills(fills, mode=mode)
    return UsCoreBook(
        mode=mode,
        asof_utc=asof_utc or latest_stamp or datetime.now(UTC).isoformat(),
        fill_count=count,
        holdings=tuple(
            UsCoreHolding(
                symbol=symbol,
                qty=qty,
                avg_cost_usd=round(cost_total / qty, 6),
                last_fill_date=last_date,
            )
            for symbol, (qty, cost_total, last_date) in sorted(holdings.items())
        ),
        realized_net_usd=round(realized, 4),
    )


def us_core_realized_legs(
    fills: Iterable[UsCoreFill], *, mode: str
) -> tuple[UsCoreRealizedLeg, ...]:
    """저널 → 청산 leg 들(회전 1회당 실현 금액·보유 기간). 순수 계산 — I/O 0.

    :func:`rebuild_us_core_book_from_fills` 와 **같은 재생 엔진**을 쓰므로
    ``Σ leg.realized_net_usd`` 는 그 스냅샷의 ``realized_net_usd`` 와 반올림 오차 안에서 같다
    (성과 화면이 원장과 다른 실현손익을 말하지 않는다).
    """
    _, _realized, _count, _stamp, legs = _replay_us_core_fills(fills, mode=mode)
    return tuple(legs)


def monthly_traded_notional_usd(
    fills: Iterable[UsCoreFill], *, year_month: str
) -> tuple[float, float]:
    """그 달의 (매수 금액, 매도 금액) 합 — **US CORE 원장 기준**(USD).

    회전율의 분자를 만드는 함수다. ⚠️ shadow 단타 book 의 체결을 넣지 말 것 — 다른 book 의
    회전율로 CORE 를 판정하게 된다. 귀속 기준은 체결의 **거래일**(``trade_date``)이다: UTC 스탬프로
    나누면 미 동부 오전 체결이 같은 날 UTC 라도 월 경계에서 어긋날 수 있다.
    """
    if not isinstance(year_month, str) or _MONTH_RE.fullmatch(year_month) is None:
        raise UsCoreBookError(f"year_month must be YYYY-MM, got {year_month!r}")
    bought = 0.0
    sold = 0.0
    for fill in fills:
        if not isinstance(fill, UsCoreFill):
            raise UsCoreBookError(f"fills must be UsCoreFill, got {type(fill).__name__}")
        if fill.trade_date[:7] != year_month:
            continue
        if fill.side == SIDE_BUY:
            bought += fill.notional_usd
        else:
            sold += fill.notional_usd
    return round(bought, 4), round(sold, 4)


def us_core_holdings_value_usd(
    book: UsCoreBook | None, marks: Mapping[str, float] | None = None
) -> tuple[dict[str, float], float, int]:
    """CORE 보유 → ``({symbol: 시가평가}, 취득원가 합, 마크 없는 보유 수)``.

    평가 폴백은 국장 ``core_holdings_value_by_symbol`` 과 **같은 사다리**다: 마크가 있으면
    마크 × 수량, 없으면 취득원가. 취득가 폴백이라 "마크 없는 보유의 미실현 = 0" 이 성립한다
    (없는 가격을 지어내지 않고, 그 사실은 세 번째 반환값이 센다).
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
        cost = holding.cost_basis_usd
        cost_total += cost
        if mark is None:
            unmarked += 1
            values[holding.symbol] = cost
        else:
            values[holding.symbol] = float(mark) * holding.qty
    return values, cost_total, unmarked


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 영수증(관측 — 원장 아님). 파서만 여기 산다: 소비자가 집행 레인(stockbot/shared/manage/
#    us_core_rebalance.py)과 read-only 대시보드 둘이고, 대시보드는 us_trade 를 import 할 수 없다.
#    payload 를 **만드는** 쪽은 레인이 소유한다(관측 내용은 레인 사건이다).
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreStatus:
    """마지막 실행의 관측. **회계 판정 근거로 쓰지 않는다**(보유·손익의 권위는 저널·스냅샷)."""

    last_run_date: str | None = None
    last_status: str | None = None
    last_rebalance_month: str | None = None
    last_run_at_utc: str | None = None
    # 직전 실행이 **미완의 리밸런스**였는가 = (due 였는데 completed 가 아니다). 하루 1회 게이트가
    # 이 사실을 봐야 "마크 하나 없던 첫 틱"이 그날 전체를 잠그지 않는다.
    last_rebalance_due: bool = False
    last_rebalance_completed: bool = False
    marks: Mapping[str, Mapping[str, Any]] = field(default_factory=dict)
    payload: Mapping[str, Any] = field(default_factory=dict)


def load_us_core_status(*, mode: str, ledger_dir: str | Path) -> UsCoreStatus:
    """영수증 판독 — never raises. 부재·손상은 빈 상태(관측 파일이라 fail-closed 대상이 아니다).

    ⚠️ 손상을 빈 상태로 접는 것이 안전한 이유: 이 파일이 없으면 그 달의 리밸런스를 **한 번 더**
    시도하게 되는데, 목표와 보유가 같으면 행동이 0 이고 다르면 그것이 정당한 리밸런스다(체결
    중복은 fill_id dedup 과 "보유 있으면 매수 안 함" 규칙이 막는다). 반대로 원장(저널)의 손상은
    절대 접지 않는다 — 그것은 집행을 멈춰야 하는 사실이다.
    """
    path = us_core_status_path(ledger_dir, mode=mode)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return UsCoreStatus()
    if raw.get("schema") != US_CORE_STATUS_SCHEMA:
        return UsCoreStatus()
    marks = raw.get("marks")
    return UsCoreStatus(
        last_run_date=raw.get("trading_date") if isinstance(raw.get("trading_date"), str) else None,
        last_status=raw.get("status") if isinstance(raw.get("status"), str) else None,
        last_rebalance_month=(
            raw.get("last_rebalance_month")
            if isinstance(raw.get("last_rebalance_month"), str) else None
        ),
        last_run_at_utc=raw.get("asof_utc") if isinstance(raw.get("asof_utc"), str) else None,
        last_rebalance_due=raw.get("rebalance_due") is True,
        last_rebalance_completed=raw.get("rebalance_completed") is True,
        marks=marks if isinstance(marks, dict) else {},
        payload=raw,
    )


__all__ = [
    "SIDE_BUY",
    "SIDE_SELL",
    "US_CORE_BOOK_MISSING",
    "US_CORE_BOOK_MODES",
    "US_CORE_BOOK_PRESENT",
    "US_CORE_BOOK_SCHEMA",
    "US_CORE_BOOK_UNREADABLE",
    "US_CORE_FILL_SCHEMA",
    "US_CORE_SIDES",
    "US_CORE_STATUS_SCHEMA",
    "UsCoreBook",
    "UsCoreBookError",
    "UsCoreBookRead",
    "UsCoreFill",
    "UsCoreFillLog",
    "UsCoreHolding",
    "UsCoreRealizedLeg",
    "UsCoreStatus",
    "append_us_core_fill",
    "apply_us_slippage",
    "load_us_core_book",
    "load_us_core_fills",
    "load_us_core_status",
    "monthly_traded_notional_usd",
    "next_us_fill_id",
    "rebuild_us_core_book_from_fills",
    "save_us_core_book",
    "us_core_holdings_value_usd",
    "us_core_realized_legs",
    "us_leg_cost_usd",
]
