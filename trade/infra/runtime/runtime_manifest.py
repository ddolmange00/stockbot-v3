"""Atomic authority describing which runner instance is intentionally active."""
from __future__ import annotations

import subprocess
from dataclasses import asdict, dataclass, field, replace
from datetime import UTC, datetime
from pathlib import Path

from trade.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json
from trade.shared.utils.time_utils import utc_now_iso

SCHEMA = "active_runtime.v1"
DESIRED_RUNNING = "running"
DESIRED_STOPPED = "stopped"
_DESIRED_STATES = frozenset({DESIRED_RUNNING, DESIRED_STOPPED})


def process_started_at_utc(pid: int) -> str | None:
    """Read the OS process start identity so a reused PID is never accepted."""
    if pid < 1:
        return None
    try:
        completed = subprocess.run(
            ["/bin/ps", "-p", str(pid), "-o", "lstart="],
            capture_output=True,
            check=False,
            text=True,
            timeout=3.0,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    raw = completed.stdout.strip()
    if completed.returncode != 0 or not raw:
        return None
    try:
        local_start = datetime.strptime(raw, "%a %b %d %H:%M:%S %Y").replace(
            tzinfo=datetime.now().astimezone().tzinfo
        )
    except ValueError:
        return None
    return local_start.astimezone(UTC).isoformat()


@dataclass(frozen=True)
class RuntimeManifest:
    schema: str
    mode: str
    boot_id: str
    pid: int
    process_started_at_utc: str
    started_at_utc: str
    desired_state: str
    expected_loops: tuple[str, ...]
    expected_threads: tuple[str, ...]
    generation: int
    updated_at_utc: str
    components: dict[str, str] = field(default_factory=dict)

    def to_dict(self) -> dict[str, object]:
        raw = asdict(self)
        raw["expected_loops"] = list(self.expected_loops)
        raw["expected_threads"] = list(self.expected_threads)
        return raw

    @classmethod
    def from_dict(cls, raw: object) -> RuntimeManifest:
        if not isinstance(raw, dict):
            raise ValueError("runtime manifest must be an object")
        manifest = cls(
            schema=str(raw["schema"]),
            mode=str(raw["mode"]),
            boot_id=str(raw["boot_id"]),
            pid=int(raw["pid"]),
            process_started_at_utc=str(raw["process_started_at_utc"]),
            started_at_utc=str(raw["started_at_utc"]),
            desired_state=str(raw["desired_state"]),
            expected_loops=tuple(str(v) for v in raw["expected_loops"]),
            expected_threads=tuple(str(v) for v in raw["expected_threads"]),
            generation=int(raw["generation"]),
            updated_at_utc=str(raw["updated_at_utc"]),
            components=(
                {str(k): str(v) for k, v in raw.get("components", {}).items()}
                if isinstance(raw.get("components", {}), dict) else {}
            ),
        )
        if manifest.schema != SCHEMA:
            raise ValueError("unsupported runtime manifest schema")
        if manifest.mode not in ("shadow", "live"):
            raise ValueError("invalid runtime mode")
        if not manifest.boot_id or manifest.pid < 1 or manifest.generation < 1:
            raise ValueError("invalid runtime identity")
        if not manifest.process_started_at_utc or not manifest.started_at_utc:
            raise ValueError("missing runtime start identity")
        if manifest.desired_state not in _DESIRED_STATES:
            raise ValueError("invalid desired state")
        if not manifest.expected_loops:
            raise ValueError("expected_loops must not be empty")
        return manifest


def runtime_manifest_path(state_root: str | Path) -> Path:
    return Path(state_root).resolve() / "active_runtime.json"


def read_runtime_manifest(state_root: str | Path) -> RuntimeManifest | None:
    try:
        raw = read_json_or_none(runtime_manifest_path(state_root))
        if raw is None:
            return None
        return RuntimeManifest.from_dict(raw)
    except (KeyError, TypeError, ValueError, *JSON_STATE_READ_ERRORS):
        return None


def write_runtime_running(
    state_root: str | Path,
    *,
    mode: str,
    boot_id: str,
    pid: int,
    process_started_at_utc: str,
    expected_loops: tuple[str, ...],
    expected_threads: tuple[str, ...],
    now_utc: str | None = None,
) -> RuntimeManifest:
    prior = read_runtime_manifest(state_root)
    now = now_utc or utc_now_iso()
    manifest = RuntimeManifest(
        schema=SCHEMA,
        mode=mode,
        boot_id=boot_id,
        pid=pid,
        process_started_at_utc=process_started_at_utc,
        started_at_utc=now,
        desired_state=DESIRED_RUNNING,
        expected_loops=tuple(expected_loops),
        expected_threads=tuple(expected_threads),
        generation=(prior.generation + 1 if prior is not None else 1),
        updated_at_utc=now,
        components=dict.fromkeys(expected_threads, "running"),
    )
    RuntimeManifest.from_dict(manifest.to_dict())
    write_json(runtime_manifest_path(state_root), manifest.to_dict())
    return manifest


def mark_runtime_stopped(
    state_root: str | Path, *, boot_id: str, now_utc: str | None = None
) -> RuntimeManifest | None:
    prior = read_runtime_manifest(state_root)
    if prior is None or prior.boot_id != boot_id:
        return None
    stopped = replace(
        prior,
        desired_state=DESIRED_STOPPED,
        updated_at_utc=now_utc or utc_now_iso(),
    )
    write_json(runtime_manifest_path(state_root), stopped.to_dict())
    return stopped


def update_runtime_component(
    state_root: str | Path,
    *,
    pid: int,
    component: str,
    status: str,
    now_utc: str | None = None,
) -> RuntimeManifest | None:
    prior = read_runtime_manifest(state_root)
    if prior is None or prior.pid != pid or component not in prior.expected_threads:
        return None
    components = dict(prior.components)
    components[component] = status
    updated = replace(prior, components=components, updated_at_utc=now_utc or utc_now_iso())
    write_json(runtime_manifest_path(state_root), updated.to_dict())
    return updated
