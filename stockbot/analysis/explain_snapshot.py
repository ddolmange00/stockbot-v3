"""Explicit, trade-inert explanation requests over a bounded surface snapshot whitelist."""
from __future__ import annotations

import hashlib
import json
import time
import uuid
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.time_utils import utc_now_iso

PROMPT = (
    "주어진 STOCK DESK 사실만 간결하게 설명하라. 사실을 추가하거나 매수, 매도, 주문, 확률을 "
    "만들지 말고 결손과 stale 상태를 명시하라. 이 출력은 설명이며 거래 신호가 아니다."
)
_ALLOWED_SECTIONS = (
    "generated_at_utc", "market_briefs", "candidates", "scenarios", "positions",
    "performance", "system",
)
_SECRET_FRAGMENTS = ("secret", "token", "password", "appkey", "app_key", "account")
_MAX_INPUT_BYTES = 32_000
_MAX_OUTPUT_CHARS = 4_000
Generator = Callable[[str, str, str], str | None]


def _digest(value: str) -> str:
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


def _redact(value: object, *, depth: int = 0) -> object:
    if depth > 8:
        return "[DEPTH_LIMIT]"
    if isinstance(value, dict):
        return {
            str(key): _redact(item, depth=depth + 1)
            for key, item in value.items()
            if not any(fragment in str(key).lower() for fragment in _SECRET_FRAGMENTS)
        }
    if isinstance(value, list):
        return [_redact(item, depth=depth + 1) for item in value[:100]]
    if isinstance(value, str):
        return value[:500]
    if value is None or isinstance(value, (bool, int, float)):
        return value
    return str(value)[:500]


def _bounded_input(snapshot: dict[str, Any]) -> str:
    whitelisted = {
        key: _redact(snapshot[key]) for key in _ALLOWED_SECTIONS if key in snapshot
    }
    encoded = json.dumps(
        whitelisted, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False,
    )
    while len(encoded.encode("utf-8")) > _MAX_INPUT_BYTES:
        largest = max(
            (key for key in whitelisted if key != "generated_at_utc"),
            key=lambda key: len(json.dumps(whitelisted[key], ensure_ascii=False)),
            default=None,
        )
        if largest is None:
            return encoded.encode("utf-8")[:_MAX_INPUT_BYTES].decode("utf-8", errors="ignore")
        whitelisted[largest] = "[SIZE_LIMIT]"
        encoded = json.dumps(
            whitelisted, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
            allow_nan=False,
        )
    return encoded


def _deterministic_brief(snapshot: dict[str, Any]) -> str:
    candidates = snapshot.get("candidates") if isinstance(snapshot.get("candidates"), dict) else {}
    scenarios = snapshot.get("scenarios") if isinstance(snapshot.get("scenarios"), dict) else {}
    positions = snapshot.get("positions") if isinstance(snapshot.get("positions"), dict) else {}
    system = snapshot.get("system") if isinstance(snapshot.get("system"), dict) else {}
    candidate_count = candidates.get("count")
    if not isinstance(candidate_count, int):
        items = candidates.get("items")
        candidate_count = len(items) if isinstance(items, list) else 0
    watching = scenarios.get("watching")
    position_rows = positions.get("rows")
    return (
        f"기준시각 {snapshot.get('generated_at_utc') or '미관측'}. "
        f"후보 {candidate_count}개, 감시 시나리오 {len(watching) if isinstance(watching, list) else 0}개, "
        f"포지션 {len(position_rows) if isinstance(position_rows, list) else 0}개. "
        f"모드 {system.get('mode') or '미관측'}. 모델 설명을 사용할 수 없어 저장된 사실만 요약했습니다."
    )


@dataclass(frozen=True)
class ExplanationReceipt:
    request_id: str
    requested_at_utc: str
    requested_by: str
    status: str
    model: str
    prompt_digest: str
    input_digest: str
    duration_ms: int
    failure_kind: str | None
    text: str
    source_snapshot_at_utc: str | None
    trade_inert: bool = True

    def to_dict(self) -> dict[str, Any]:
        return {"schema": "snapshot_explanation_receipt.v1", **self.__dict__}

    @classmethod
    def from_dict(cls, raw: object) -> ExplanationReceipt:
        if not isinstance(raw, dict) or raw.get("schema") != "snapshot_explanation_receipt.v1":
            raise ValueError("unsupported explanation receipt schema")
        return cls(**{key: value for key, value in raw.items() if key != "schema"})


class ExplanationStore:
    def __init__(self, state_root: str | Path) -> None:
        self.root = Path(state_root).resolve() / "explanations" / "receipts"

    def record(self, receipt: ExplanationReceipt) -> ExplanationReceipt:
        path = self.root / f"{receipt.request_id}.json"
        if read_json_or_none(path) is not None:
            raise ValueError("explanation request_id conflict")
        write_json(path, receipt.to_dict())
        return receipt

    def all_receipts(self) -> tuple[ExplanationReceipt, ...]:
        if not self.root.exists():
            return ()
        rows = [
            ExplanationReceipt.from_dict(read_json_or_none(path))
            for path in sorted(self.root.glob("*.json"))
        ]
        return tuple(sorted(rows, key=lambda row: (row.requested_at_utc, row.request_id)))


def explain_snapshot(
    state_root: str | Path,
    snapshot: dict[str, Any],
    *,
    requested_by: str,
    model: str,
    generator: Generator | None = None,
    now_utc: str | None = None,
) -> ExplanationReceipt:
    if not isinstance(snapshot, dict):
        raise TypeError("snapshot must be an object")
    requested_at = now_utc or utc_now_iso()
    facts = _bounded_input(snapshot)
    started = time.monotonic()
    status = "FALLBACK"
    failure_kind: str | None = "MODEL_UNAVAILABLE"
    text: str | None = None
    if generator is not None:
        try:
            generated = generator(model, PROMPT, facts)
            if isinstance(generated, str) and generated.strip():
                text = generated.strip()[:_MAX_OUTPUT_CHARS]
                status = "COMPLETED"
                failure_kind = None
            else:
                failure_kind = "EMPTY_RESPONSE"
        except Exception as exc:
            failure_kind = type(exc).__name__
    if text is None:
        text = _deterministic_brief(snapshot)
    receipt = ExplanationReceipt(
        request_id=f"explain-{uuid.uuid4().hex}",
        requested_at_utc=requested_at,
        requested_by=requested_by,
        status=status,
        model=model,
        prompt_digest=_digest(PROMPT),
        input_digest=_digest(facts),
        duration_ms=max(0, round((time.monotonic() - started) * 1000)),
        failure_kind=failure_kind,
        text=text,
        source_snapshot_at_utc=(
            str(snapshot["generated_at_utc"]) if snapshot.get("generated_at_utc") else None
        ),
    )
    return ExplanationStore(state_root).record(receipt)


__all__ = ["PROMPT", "ExplanationReceipt", "ExplanationStore", "explain_snapshot"]
