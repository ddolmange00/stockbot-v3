"""Validation and loading for the versioned external-context policy."""

from __future__ import annotations

import json
import math
from collections.abc import Mapping
from pathlib import Path
from typing import Any

_AUTHORITIES = frozenset({
    "OBSERVE_ONLY", "SHADOW_DECISION", "PAPER_DECISION", "LIVE_DECISION",
})


def validate_external_context_policy(source: Mapping[str, Any]) -> dict[str, Any]:
    policy = dict(source)
    if policy.get("schema") != "external_context_policy.v1":
        raise ValueError("external context policy schema mismatch")
    if str(policy.get("authority") or "") not in _AUTHORITIES:
        raise ValueError("unknown external context authority")
    version = policy.get("version")
    # The version is stamped into every bundle identity and decision record, so it is required
    # (non-empty string) rather than optional — a missing key used to raise KeyError downstream.
    if not isinstance(version, str) or not version.strip():
        raise ValueError("external context policy version must be a non-empty string")
    groups = policy.get("groups")
    if not isinstance(groups, Mapping) or not groups:
        raise ValueError("external context policy groups are required")
    total = 0.0
    normalized: dict[str, dict[str, Any]] = {}
    for name, raw in sorted(groups.items()):
        if not isinstance(raw, Mapping):
            raise ValueError(f"group policy must be an object: {name}")
        weight = float(raw.get("weight"))
        if not math.isfinite(weight) or weight < 0:
            raise ValueError(f"group weight must be finite and non-negative: {name}")
        total += weight
        normalized[str(name)] = {
            "weight": weight,
            "mandatory_for_entry": bool(raw.get("mandatory_for_entry", False)),
        }
    if total <= 0:
        raise ValueError("external context group weights sum to zero")
    minimum = float(policy.get("min_entry_coverage"))
    if not math.isfinite(minimum) or not 0 <= minimum <= 1:
        raise ValueError("min_entry_coverage must be between 0 and 1")
    llm_limit = float(policy.get("llm_max_abs_delta"))
    if not math.isfinite(llm_limit) or llm_limit < 0:
        raise ValueError("llm_max_abs_delta must be finite and non-negative")
    policy["version"] = version.strip()
    policy["groups"] = normalized
    policy["min_entry_coverage"] = minimum
    policy["llm_max_abs_delta"] = llm_limit
    return policy


def load_external_context_policy(path: str | Path) -> dict[str, Any]:
    raw = json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError("external context policy must be an object")
    return validate_external_context_policy(raw)


__all__ = ["load_external_context_policy", "validate_external_context_policy"]
