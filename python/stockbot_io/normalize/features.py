"""`features.v1` 행 dict 공용 부품 — 시장 범위 feature 를 쓰는 provider 가 열 12개를 손으로 채우다
kind 와 값 열을 어긋나게 하는 일을 막는다(`plan/DAT.md` DAT-22).

행 규칙의 정본은 `rust/stock-domain/src/feature_rows.rs` 이고 lake 커밋 경계에서 다시 검사한다.
여기서 정하는 것은 표기뿐이다:

* float kind(RATIO·STAT·PROB) = ``value``, 정수 kind(PRICE·MONEY·QTY) = ``value_raw`` + ``value_scale``.
* 값이 없으면 0 이 아니라 ``None`` + 품질 ``MISSING`` 이고, 그 사유는 호출자가 ``skipped`` 에 남긴다.
* ``ts_ns`` = 값이 가리키는 순간, ``available_at_ns`` = 우리가 응답을 받은 순간(늘 ``ts_ns`` 이상).

원문 숫자 파싱은 봉 정규화의 `decimal_of`·`integer_of` 를 그대로 쓴다(같은 규칙 두 벌 금지).
"""

from __future__ import annotations

from dataclasses import dataclass, field
from decimal import Decimal
from typing import Any

from .bars import NormalizeError, decimal_of, integer_of

#: 모든 v1 feature 의 의미 판본. 산출 방식이 바뀌면 그 feature 만 올린다.
FEATURE_VERSION = "1.0.0"
MARKET_SCOPE = {"KR": "MKT:KR", "US": "MKT:US"}
FLOAT_KINDS = frozenset({"RATIO", "STAT", "PROB"})
FIXED_KINDS = frozenset({"PRICE", "MONEY", "QTY"})


@dataclass
class NormalizedFeatures:
    """정규화 결과 + 행으로 만들지 않은 항목과 사유(조용히 버리지 않는다)."""

    rows: list[dict[str, Any]] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)


def feature_row(
    market: str,
    feature_id: str,
    ts_ns: int,
    available_at_ns: int,
    *,
    kind: str,
    value: float | None = None,
    raw: int | None = None,
    scale: int | None = None,
    sample_n: int | None = 1,
    quality: str | None = None,
    version: str = FEATURE_VERSION,
) -> dict[str, Any]:
    """`features.v1` 12열 dict. 값이 없으면 `MISSING`(명시한 `quality` 가 우선). ``version`` = 그 feature 의
    산출 판본(방식이 바뀐 feature 만 올린다 — 같은 순간의 옛 판본 행은 그대로 남는다)."""
    if kind in FLOAT_KINDS:
        present = value is not None
        columns: dict[str, Any] = {"value": value, "value_raw": None, "value_scale": None}
    elif kind in FIXED_KINDS:
        present = raw is not None
        columns = {"value": None, "value_raw": raw, "value_scale": scale if present else None}
    else:
        raise NormalizeError(f"{feature_id}: 모르는 value_kind {kind!r}")
    return {
        "instrument_id": MARKET_SCOPE[market],
        "ts_ns": int(ts_ns),
        "feature_id": feature_id,
        "feature_version": version,
        "value_kind": kind,
        **columns,
        "sample_n": sample_n if present else None,
        "confidence": None,
        "available_at_ns": int(available_at_ns),
        "quality": quality or ("HEALTHY" if present else "MISSING"),
    }


def instrument_feature_row(
    instrument_id: str,
    feature_id: str,
    ts_ns: int,
    available_at_ns: int,
    *,
    kind: str,
    value: float | None = None,
    raw: int | None = None,
    scale: int | None = None,
    sample_n: int | None = 1,
    quality: str | None = None,
    version: str = FEATURE_VERSION,
) -> dict[str, Any]:
    """종목 범위(``scope=INSTRUMENT``) `features.v1` 행 — `feature_row` 와 같은 표기, ``instrument_id`` = 영구 id.

    ``feature_id`` 는 ``<묶음>__<칸>`` 이어야 그 묶음 파티션에 커밋된다(`stock_domain::lake::feature_set_of`)."""
    row = feature_row(
        "KR",
        feature_id,
        ts_ns,
        available_at_ns,
        kind=kind,
        value=value,
        raw=raw,
        scale=scale,
        sample_n=sample_n,
        quality=quality,
        version=version,
    )
    row["instrument_id"] = instrument_id
    return row


def market_feature_row(
    market: str, feature_id: str, ts_ns: int, available_at_ns: int, **kw
) -> dict[str, Any]:
    """시장 범위 행(``MKT:<M>``) — `feature_row` 의 이름 있는 별칭(오픈 데이터 수집기 표기)."""
    return feature_row(market, feature_id, ts_ns, available_at_ns, **kw)


def finite_of(text: Any, what: str) -> Decimal:
    """원문 수 → 유한 `Decimal`. `NaN`·`Infinity` 문자열도 값이 아니다."""
    value = decimal_of("" if text is None else str(text), what)
    if not value.is_finite():
        raise NormalizeError(f"{what} 가 유한수가 아니다: {text!r}")
    return value


def count_of(text: Any, what: str) -> int:
    """종목 수 같은 음이 아닌 정수."""
    value = integer_of("" if text is None else str(text), what)
    if value < 0:
        raise NormalizeError(f"{what} 가 음수다: {value}")
    return value


__all__ = [
    "FEATURE_VERSION",
    "FIXED_KINDS",
    "FLOAT_KINDS",
    "MARKET_SCOPE",
    "NormalizedFeatures",
    "count_of",
    "feature_row",
    "finite_of",
    "instrument_feature_row",
    "market_feature_row",
]
