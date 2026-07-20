"""운영 상태 reader — OS 프로세스·pidfile·heartbeat 교차검증(read-only).

프로세스 소유권은 모듈 토큰만으로 확정하지 않는다. argv 안의 프로젝트 절대경로 또는
프로세스 cwd가 이 프로젝트 루트와 일치해야만 STOCKBOT_V3 프로세스로 채택한다.
"""
from __future__ import annotations

import json
import re
import shlex
import subprocess
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

_ROLES: dict[str, str] = {
    "trade_runner": "trade.infra.runner",
    "dashboard": "dashboard.app",
    "discord": "surface.discord.main",
}
_PIDFILE_ROLES: dict[str, str] = {
    "trade_runner": "trade_runner",
    "discord_bot": "discord",
}


def _sensitive_name(raw: str) -> bool:
    name = raw.lstrip("-").replace("-", "_").lower()
    return (
        name in {"authorization", "password", "secret", "token", "key"}
        or name.endswith(("_password", "_secret", "_token", "_key"))
    )


def _run_command(argv: list[str]) -> subprocess.CompletedProcess[str]:
    """고정 실행파일·shell=False·2초 제한의 조회 전용 명령 경계."""
    return subprocess.run(
        argv, capture_output=True, text=True, timeout=2.0, check=False,
    )


def _proc_uptime(pid: int) -> dict[str, Any]:
    """PID 기동시각·경과시간. CRYPTO_PROJECT의 검증된 고정 argv 패턴 이식."""
    out: dict[str, Any] = {
        "etime": None, "started_at": None, "liveness": "UNKNOWN", "error": None,
    }
    try:
        res = _run_command(["/bin/ps", "-p", str(int(pid)), "-o", "etime=,lstart="])
    except (OSError, subprocess.SubprocessError, ValueError) as exc:
        out["error"] = str(exc)
        return out
    line = (res.stdout or "").strip()
    if not line:
        out["liveness"] = "DEAD"
        out["error"] = "ps 출력 없음(프로세스 없음)"
        return out
    parts = line.split(None, 1)
    out["etime"] = parts[0] if parts else None
    out["started_at"] = parts[1].strip() if len(parts) > 1 else None
    out["liveness"] = "ALIVE"
    return out


def _argv_summary(command: str, *, limit: int = 240) -> str:
    """argv를 짧게 표시하되 토큰성 플래그 값은 노출하지 않는다."""
    try:
        parts = shlex.split(command)
    except ValueError:
        parts = command.split()
    safe: list[str] = []
    redact_next = False
    for part in parts:
        if redact_next:
            safe.append("***")
            redact_next = False
            continue
        key = part.split("=", 1)[0]
        if _sensitive_name(key):
            if "=" in part:
                safe.append(f"{key}=***")
            else:
                safe.append(part)
                redact_next = True
            continue
        safe.append(part)
    text = " ".join(safe)
    return text if len(text) <= limit else f"{text[: limit - 1]}…"


def _has_module(command: str, module: str) -> bool:
    """단순 문자열 언급이 아니라 Python ``-m <module>`` 실행 argv만 채택한다."""
    try:
        parts = shlex.split(command)
    except ValueError:
        parts = command.split()
    return any(parts[i] == "-m" and parts[i + 1] == module for i in range(len(parts) - 1))


class OpsReader:
    """서로 독립적인 구획으로 운영 진실을 조립한다. 어떤 쓰기도 수행하지 않는다."""

    def __init__(
        self,
        root: str | Path,
        *,
        state_dir: str | Path,
        now_fn: Callable[[], datetime] | None = None,
    ) -> None:
        self._root = Path(root).resolve()
        self._state_dir = Path(state_dir)
        self._run_dir = self._root / ".run"
        self._now = now_fn or (lambda: datetime.now(UTC))

    def _proc_cwd(self, pid: int) -> tuple[str | None, str | None]:
        try:
            res = _run_command([
                "/usr/sbin/lsof", "-a", "-p", str(int(pid)), "-d", "cwd", "-Fn",
            ])
        except (OSError, subprocess.SubprocessError, ValueError) as exc:
            return None, str(exc)
        for line in (res.stdout or "").splitlines():
            if line.startswith("n") and len(line) > 1:
                return line[1:], None
        return None, "cwd 조회 불가"

    def _ownership(self, command: str, cwd: str | None) -> dict[str, Any]:
        root = str(self._root)
        cwd_match = False
        if cwd:
            try:
                cwd_match = Path(cwd).resolve() == self._root
            except OSError:
                cwd_match = False
        try:
            tokens = shlex.split(command)
        except ValueError:
            tokens = command.split()
        argv_match = any(token == root or token.startswith(f"{root}/") for token in tokens)
        evidence = []
        if cwd_match:
            evidence.append("cwd")
        if argv_match:
            evidence.append("argv_project_path")
        return {
            "matched": bool(evidence),
            "evidence": evidence,
            "cwd": cwd,
            "project_root": root,
        }

    def _processes(self) -> dict[str, Any]:
        roles = [{"role": role, "module": module, "duplicate": False, "processes": []}
                 for role, module in _ROLES.items()]
        by_role = {row["role"]: row for row in roles}
        rejected: list[dict[str, Any]] = []
        observed_pids: set[int] = set()
        try:
            res = _run_command(["/bin/ps", "-axo", "pid=,command="])
            if res.returncode != 0:
                raise OSError((res.stderr or "ps 조회 실패").strip())
        except (OSError, subprocess.SubprocessError) as exc:
            return {
                "available": False, "reason": str(exc), "roles": roles,
                "rejected": [], "observed_pids": [],
            }

        for raw in (res.stdout or "").splitlines():
            match = re.match(r"\s*(\d+)\s+(.+)$", raw)
            if not match:
                continue
            pid, command = int(match.group(1)), match.group(2)
            observed_pids.add(pid)
            matched_roles = [
                (role, module) for role, module in _ROLES.items()
                if _has_module(command, module)
            ]
            if not matched_roles:
                continue
            cwd, cwd_error = self._proc_cwd(pid)
            ownership = self._ownership(command, cwd)
            if not ownership["matched"]:
                rejected.append({
                    "pid": pid, "roles": [r for r, _ in matched_roles],
                    "argv_summary": _argv_summary(command), "ownership": ownership,
                    "reason": cwd_error or "프로젝트 경로 소유권 근거 없음",
                })
                continue
            uptime = _proc_uptime(pid)
            for role, module in matched_roles:
                by_role[role]["processes"].append({
                    "pid": pid,
                    "alive": True if uptime["liveness"] == "ALIVE" else (
                        False if uptime["liveness"] == "DEAD" else None
                    ),
                    "liveness": uptime["liveness"],
                    "started_at": uptime["started_at"],
                    "etime": uptime["etime"],
                    "argv_summary": _argv_summary(command),
                    "module": module,
                    "ownership": ownership,
                    "error": uptime["error"],
                })
        for row in roles:
            row["processes"].sort(key=lambda item: item["pid"])
            row["duplicate"] = sum(p["liveness"] == "ALIVE" for p in row["processes"]) >= 2
        return {
            "available": True, "reason": None, "roles": roles,
            "rejected": rejected, "observed_pids": sorted(observed_pids),
        }

    @staticmethod
    def _owned_by_pid(processes: dict[str, Any]) -> dict[int, dict[str, Any]]:
        return {
            proc["pid"]: {"role": role["role"], **proc}
            for role in processes["roles"]
            for proc in role["processes"] if proc["liveness"] == "ALIVE"
        }

    @staticmethod
    def _accepted_by_pid(processes: dict[str, Any]) -> dict[int, dict[str, Any]]:
        return {
            proc["pid"]: {"role": role["role"], **proc}
            for role in processes["roles"] for proc in role["processes"]
        }

    def _pidfiles(self, processes: dict[str, Any]) -> dict[str, Any]:
        rows: list[dict[str, Any]] = []
        try:
            paths = sorted(self._run_dir.glob("*.pid"))
        except OSError as exc:
            return {"available": False, "reason": str(exc), "rows": [], "orphans": []}
        owned = self._owned_by_pid(processes) if processes["available"] else {}
        accepted = self._accepted_by_pid(processes) if processes["available"] else {}
        referenced: set[int] = set()
        for path in paths:
            name = path.stem
            try:
                pid = int(path.read_text(encoding="utf-8").strip())
                error = None
            except (OSError, ValueError) as exc:
                pid, error = None, str(exc)
            expected_role = _PIDFILE_ROLES.get(name)
            found = None
            if expected_role is None:
                status = "UNSUPPORTED"
            elif pid is not None and processes["available"]:
                proc = accepted.get(pid)
                if proc is not None and proc["role"] == expected_role:
                    found = True if proc["liveness"] == "ALIVE" else (
                        False if proc["liveness"] == "DEAD" else None
                    )
                else:
                    found = False
                if found is True:
                    referenced.add(pid)
                status = "MATCHED" if found is True else "STALE" if found is False else "UNKNOWN"
            else:
                status = "UNKNOWN"
            if pid is None and expected_role is not None:
                status = "INVALID"
            rows.append({
                "name": name, "role": expected_role, "pid": pid,
                "status": status, "process_found": found, "error": error,
            })
        orphans = []
        if processes["available"]:
            orphans = [
                {"role": proc["role"], "pid": pid, "argv_summary": proc["argv_summary"]}
                for pid, proc in sorted(owned.items())
                if pid not in referenced and proc["role"] in {"trade_runner", "discord"}
            ]
        reason = None if processes["available"] else "프로세스 구획 미확인으로 정합 판정 불가"
        return {"available": True, "reason": reason, "rows": rows, "orphans": orphans}


    def _expected_loops(self) -> dict[str, bool]:
        """루프별 기대 가동 여부(surface_snapshot 의 system.loops[*].expected 직독·재계산 0).

        expected 의 SSOT 는 surface_export(모드→루프 집합)다. 대시보드가 TRADE_MODE 를 다시 해석하면
        이원화된다 — 스냅샷을 그대로 읽는다. 부재·손상은 fail-soft(빈 dict → 소비자가 '판정 불가').
        """
        try:
            raw = json.loads(
                (self._root / "data" / "observe" / "surface_snapshot.json").read_text(encoding="utf-8")
            )
            loops = ((raw.get("system") or {}).get("loops") or {})
            return {
                name: bool(v.get("expected"))
                for name, v in loops.items()
                if isinstance(v, dict) and v.get("expected") is not None
            }
        except (OSError, ValueError, json.JSONDecodeError, AttributeError):
            return {}

    def _heartbeats(self, processes: dict[str, Any]) -> dict[str, Any]:
        rows: list[dict[str, Any]] = []
        errors: list[str] = []
        try:
            paths = sorted(self._state_dir.glob("heartbeat_*.json"))
        except OSError as exc:
            return {"available": False, "reason": str(exc), "rows": []}
        owned = self._owned_by_pid(processes) if processes["available"] else {}
        rejected_pids = {row["pid"] for row in processes.get("rejected", [])}
        observed_pids = set(processes.get("observed_pids", []))
        accepted_dead_pids = {
            proc["pid"] for role in processes.get("roles", [])
            for proc in role.get("processes", []) if proc["liveness"] == "DEAD"
        }
        accepted_unknown_pids = {
            proc["pid"] for role in processes.get("roles", [])
            for proc in role.get("processes", []) if proc["liveness"] == "UNKNOWN"
        }
        now = self._now()
        if now.tzinfo is None:
            now = now.replace(tzinfo=UTC)
        expected_by_loop = self._expected_loops()
        for path in paths:
            try:
                raw = json.loads(path.read_text(encoding="utf-8"))
                if not isinstance(raw, dict):
                    raise ValueError("JSON object 아님")
            except (OSError, ValueError, json.JSONDecodeError) as exc:
                errors.append(f"{path.name}: {exc}")
                rows.append({
                    "file": path.name, "loop": path.stem.removeprefix("heartbeat_"),
                    "reported_status": None, "pid": None, "at_utc": None,
                    "age_seconds": None, "liveness": "UNKNOWN", "error": str(exc),
                })
                continue
            pid_raw = raw.get("pid")
            try:
                pid = int(pid_raw)
            except (TypeError, ValueError):
                pid = None
            at_utc = raw.get("at_utc") if isinstance(raw.get("at_utc"), str) else None
            age = None
            if at_utc:
                try:
                    stamped = datetime.fromisoformat(at_utc.replace("Z", "+00:00"))
                    if stamped.tzinfo is None:
                        stamped = stamped.replace(tzinfo=UTC)
                    age = (now - stamped).total_seconds()
                except ValueError:
                    errors.append(f"{path.name}: at_utc 해석 불가")
            if not processes["available"] or pid is None:
                liveness = "UNKNOWN"
            elif pid in owned and owned[pid]["role"] == "trade_runner":
                liveness = "ALIVE"
            elif pid in accepted_dead_pids:
                liveness = "DEAD"
            elif pid in accepted_unknown_pids:
                liveness = "UNKNOWN"
            elif pid in owned or pid in rejected_pids or pid in observed_pids:
                liveness = "FOREIGN"
            else:
                liveness = "DEAD"
            _loop_name = raw.get("loop") or path.stem.removeprefix("heartbeat_")
            rows.append({
                "file": path.name,
                "loop": _loop_name,
                # 현재 TRADE_MODE 에서 이 루프가 돌아야 하는가(surface_export 의 loops.expected SSOT).
                # shadow 모드에서 order 루프는 expected=False — 그 루프의 죽은 heartbeat 는 **구 모드
                # 잔재이지 사고가 아니다**. 이 구분이 없으면 영구 CRITICAL 이 떠서 경보를 무시하는
                # 습관이 생기고, 정작 진짜 사고 때 못 본다(2026-07-21 owner 화면에서 실제 발생).
                # None = 판정 불가(스냅샷 부재/손상) → 소비자가 보수적으로 다룬다.
                "expected": expected_by_loop.get(_loop_name),
                "reported_status": raw.get("status"),
                "pid": pid,
                "at_utc": at_utc,
                "age_seconds": age,
                "liveness": liveness,
                "error": None,
            })
        return {"available": True, "reason": "; ".join(errors) or None, "rows": rows}

    def _runner_boot(self, processes: dict[str, Any], heartbeats: dict[str, Any]) -> dict[str, Any]:
        if not processes["available"]:
            return {"available": False, "reason": "프로세스 구획 미확인", "rows": []}
        runners = [
            proc for row in processes["roles"] if row["role"] == "trade_runner"
            for proc in row["processes"] if proc["liveness"] == "ALIVE"
        ]
        hb_by_pid: dict[int, list[str]] = {}
        for hb in heartbeats.get("rows", []):
            if isinstance(hb.get("pid"), int) and hb.get("at_utc"):
                hb_by_pid.setdefault(hb["pid"], []).append(hb["at_utc"])
        rows = [{
            "pid": proc["pid"],
            "os_started_at": proc["started_at"],
            "os_etime": proc["etime"],
            # heartbeat 파일은 매 pulse마다 덮어쓰므로 역사적 최초 stamp를 복원할 수 없다.
            # 현재 파일의 최신 stamp를 최초라고 속이지 않고 별도 이름으로 보존한다.
            "heartbeat_first_at": None,
            "heartbeat_latest_at": max(hb_by_pid.get(proc["pid"], []), default=None),
            "heartbeat_first_reason": "heartbeat 파일이 최신 stamp로 덮어써져 최초 시각 복원 불가",
            "source_priority": ["ps_lstart", "heartbeat_latest_at"],
        } for proc in runners]
        return {
            "available": bool(rows),
            "reason": None if rows else "실행 중인 trade runner 없음",
            "rows": rows,
        }

    def snapshot(self) -> dict[str, Any]:
        processes = self._processes()
        pidfiles = self._pidfiles(processes)
        heartbeats = self._heartbeats(processes)
        return {
            "schema_version": "ops_status.v1",
            "generated_at_utc": self._now().isoformat(),
            "processes": processes,
            "pidfiles": pidfiles,
            "heartbeats": heartbeats,
            "runner_boot": self._runner_boot(processes, heartbeats),
            "launchd": {
                "available": False,
                "reason": "현재 운영 정책에서 launchctl 조회가 금지되어 미확인",
                "jobs": [],
            },
        }


__all__ = ["OpsReader", "_proc_uptime"]
