"""Versioned policy provenance for separating tuning cohorts."""
from __future__ import annotations

import hashlib
import json
import os
import re
from collections.abc import Mapping
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json
from stockbot.shared.utils.env_loader import Settings

SCHEMA = "policy_lineage.v1"
_FILENAME = "active_policy_lineage.json"
_TRIAL_RE = re.compile(r"\A[A-Za-z0-9._-]+\Z")
_SENSITIVE_KEY_PARTS = (
    "SECRET",
    "TOKEN",
    "PASSWORD",
    "PASSWD",
    "ACCOUNT",
    "APP_KEY",
    "API_KEY",
    "WEBHOOK",
    "CHAT_ID",
    "CLIENT_ID",
)


class PolicyLineageError(RuntimeError):
    """An existing policy identity is corrupt or a new identity is unsafe."""


# Directories that are never policy source: vendored/installed dependencies and
# build output. They are pruned *before* descent — the desk's ``node_modules``
# alone holds hundreds of thousands of ``.js``/``.json`` files, and walking it
# turned every fingerprint into a quarter-hour of I/O.
_FINGERPRINT_PRUNE = frozenset({
    "node_modules", "__pycache__", ".venv", "venv", "dist", "build", "target",
    ".svelte-kit", ".git", ".pytest_cache", ".mypy_cache", ".ruff_cache",
})
_FINGERPRINT_SUFFIXES = frozenset({".py", ".json", ".yaml", ".yml", ".html", ".js", ".css"})


def current_code_fingerprint(root: str | Path | None = None) -> str:
    repo_root = Path(root).resolve() if root is not None else Path(__file__).resolve().parents[3]
    digest = hashlib.sha256()
    seen = 0
    for relative_root in ("stockbot", "scripts"):
        source_root = repo_root / relative_root
        if not source_root.exists():
            continue
        for directory, dirnames, filenames in os.walk(source_root):
            # Deterministic order and no descent into pruned trees.
            dirnames[:] = sorted(name for name in dirnames if name not in _FINGERPRINT_PRUNE)
            for filename in sorted(filenames):
                path = Path(directory) / filename
                if path.suffix not in _FINGERPRINT_SUFFIXES or not path.is_file():
                    continue
                try:
                    payload = path.read_bytes()
                except OSError as exc:
                    raise PolicyLineageError(f"cannot fingerprint source file {path}") from exc
                relative = path.relative_to(repo_root).as_posix().encode("utf-8")
                digest.update(len(relative).to_bytes(4, "big"))
                digest.update(relative)
                digest.update(len(payload).to_bytes(8, "big"))
                digest.update(payload)
                seen += 1
    if seen == 0:
        raise PolicyLineageError(f"no policy source files found under {repo_root}")
    return f"source-v1-{digest.hexdigest()}"


@dataclass(frozen=True)
class PolicyLineage:
    version: str
    config_hash: str
    code_fingerprint: str
    trial_id: str
    effective_at: str

    def to_dict(self) -> dict[str, str]:
        return {
            "schema": SCHEMA,
            "version": self.version,
            "config_hash": self.config_hash,
            "code_fingerprint": self.code_fingerprint,
            "trial_id": self.trial_id,
            "effective_at": self.effective_at,
        }

    @classmethod
    def from_dict(cls, raw: object) -> PolicyLineage:
        if not isinstance(raw, dict) or raw.get("schema") != SCHEMA:
            raise PolicyLineageError("unsupported policy lineage schema")
        try:
            lineage = cls(
                version=str(raw["version"]),
                config_hash=str(raw["config_hash"]),
                code_fingerprint=str(raw["code_fingerprint"]),
                trial_id=str(raw["trial_id"]),
                effective_at=str(raw["effective_at"]),
            )
        except KeyError as exc:
            raise PolicyLineageError(f"missing policy lineage field: {exc.args[0]}") from exc
        if not lineage.version.startswith("policy-v1-"):
            raise PolicyLineageError("invalid policy version")
        if len(lineage.config_hash) != 64 or any(c not in "0123456789abcdef" for c in lineage.config_hash):
            raise PolicyLineageError("invalid policy config hash")
        if not lineage.code_fingerprint:
            raise PolicyLineageError("missing code fingerprint")
        if not _TRIAL_RE.fullmatch(lineage.trial_id):
            raise PolicyLineageError("invalid trial id")
        try:
            parsed = datetime.fromisoformat(lineage.effective_at.replace("Z", "+00:00"))
        except ValueError as exc:
            raise PolicyLineageError("invalid policy effective_at") from exc
        if parsed.tzinfo is None:
            raise PolicyLineageError("policy effective_at must be timezone-aware")
        return lineage


def public_config_hash(
    settings: Settings, applied_policy: Mapping[str, object] | None = None
) -> str:
    """설정 지문 — env(비밀 제외) + **적용 정책값**(``applied_policy``).

    Persist only the digest, never raw settings.  Excluding secret-bearing keys avoids turning a
    low-entropy token/account value into an offline comparison oracle.  All other env values are
    deliberately included: an unknown new trading knob must split cohorts by default rather than
    be silently omitted from an allowlist.

    ``applied_policy`` (2026-09-07 L1-4): env 문자열이 아니라 **실제로 작용한 임계**다. 유동성
    하한은 이제 월별 재교정 원장(데이터)에서 오고 참여율 상한은 env 미지정 시 코드 기본값이라,
    env 만 해싱하면 잣대가 바뀌어도 같은 코호트로 묶여 성과 비교가 오염된다. 이 값이 바뀌면
    지문이 갈리는 것은 **의도된 코호트 분리**다. None/빈 매핑 = 구 지문과 동일(하위호환).
    호출부가 만든다(계층 규칙 — 이 base 모듈은 코어 provider 를 import 하지 않는다:
    ``trade.observe.providers.krx_universe.applied_liquidity_policy``).
    """
    public: dict[str, object] = {
        key: settings.get(key, "") or ""
        for key in sorted(settings.keys())
        if not any(part in key.upper() for part in _SENSITIVE_KEY_PARTS)
    }
    if applied_policy:
        # 예약 키 하나로 감싸 env 키와 절대 충돌하지 않게 한다(env 이름은 대문자·이 키는 소문자).
        public["__applied_policy__"] = {
            str(k): applied_policy[k] for k in sorted(applied_policy)
        }
    canonical = json.dumps(public, sort_keys=True, separators=(",", ":"), ensure_ascii=True)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def resolve_policy_lineage(
    settings: Settings,
    state_root: str | Path,
    *,
    code_fingerprint: str,
    now_iso: str,
    trial_id: str | None = None,
    applied_policy: Mapping[str, object] | None = None,
) -> PolicyLineage:
    """활성 정책 계보 확정/승계. ``applied_policy`` = :func:`public_config_hash` 참조(L1-4)."""
    if not code_fingerprint:
        raise PolicyLineageError("code_fingerprint must not be empty")
    try:
        parsed_now = datetime.fromisoformat(now_iso.replace("Z", "+00:00"))
    except ValueError as exc:
        raise PolicyLineageError("now_iso must be an ISO timestamp") from exc
    if parsed_now.tzinfo is None:
        raise PolicyLineageError("now_iso must be timezone-aware")
    if trial_id is not None and not _TRIAL_RE.fullmatch(trial_id):
        raise PolicyLineageError("trial_id must be a safe non-empty slug")

    root = Path(state_root)
    path = root / _FILENAME
    config_hash = public_config_hash(settings, applied_policy)
    if path.exists():
        try:
            prior_raw = read_json_or_none(path)
            prior = PolicyLineage.from_dict(prior_raw)
        except (*JSON_STATE_READ_ERRORS, PolicyLineageError, KeyError, TypeError, ValueError) as exc:
            raise PolicyLineageError("existing policy lineage is corrupt") from exc
        if (
            prior.config_hash == config_hash
            and prior.code_fingerprint == code_fingerprint
            and (trial_id is None or prior.trial_id == trial_id)
        ):
            return prior

    trial_seed = trial_id or "baseline"
    identity = hashlib.sha256(
        f"{code_fingerprint}\n{config_hash}\n{trial_seed}".encode()
    ).hexdigest()[:16]
    version = f"policy-v1-{identity}"
    lineage = PolicyLineage(
        version=version,
        config_hash=config_hash,
        code_fingerprint=code_fingerprint,
        trial_id=trial_id or f"baseline-{identity}",
        effective_at=now_iso,
    )
    PolicyLineage.from_dict(lineage.to_dict())
    root.mkdir(parents=True, exist_ok=True)
    write_json(path, lineage.to_dict())
    return lineage
