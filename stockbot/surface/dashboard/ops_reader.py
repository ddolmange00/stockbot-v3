"""운영 상태 reader — OS 프로세스·pidfile·heartbeat·코드 신선도 교차검증(read-only).

프로세스 소유권은 모듈 토큰만으로 확정하지 않는다. argv 안의 프로젝트 절대경로 또는
프로세스 cwd가 이 프로젝트 루트와 일치해야만 STOCKBOT_V3 프로세스로 채택한다.

``runtime`` 구획(SH-8.14-B)은 "**지금 누가·언제부터·어떤 코드로** 돌고 있나"에 답한다.
2026-07-22 실사고: 대시보드 프로세스가 19시간 낡은 코드로 떠 있어 새로 추가한 ``/progress``
라우트가 계속 404 였는데 아무도 몰랐다(코드가 아니라 프로세스가 낡은 것). 같은 병이 러너에도
있었다. 그래서 기동 시각과 소스 최종 수정 시각을 비교해 **재기동 필요**를 화면이 직접 말한다.

식별 규율(오인 방지):
  - 대시보드 자기 자신 = ``os.getpid()`` — 자기 PID 는 추정할 필요가 없는 1차 출처다.
  - 러너 = 런처가 쓴 ``.run/trade_runner.pid``(``scripts/restart_bot.py`` 소유) 1차 출처.
    프로세스 전역 이름만으로 채택하지 않는다 — 다른 프로젝트의 동명 프로세스를 오인한다.
  - pidfile 의 PID 가 살아 있어도 argv 가 해당 모듈이 아니면 채택하지 않는다(PID 재사용 방어).
  - 어느 단계든 확인 실패는 ``None`` + 사유 문자열이다. 모르는 것을 정상으로 강등하지 않는다.
"""
from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

_ROLES: dict[str, str] = {
    "trade_runner": "stockbot.app.runner",
    "dashboard": "stockbot.surface.dashboard.app",
    "analysis_worker": "scripts/ops/stock_analysis_worker.py",
    "discord": "stockbot.surface.discord.main",
}
_PIDFILE_ROLES: dict[str, str] = {
    "trade_runner": "trade_runner",
    "discord_bot": "discord",
}
# 역할별 "이 프로세스를 이루는 소스 트리". 기동 이후 이 트리가 바뀌었으면 그 프로세스는 옛 코드다.
# 대시보드는 템플릿(.html)도 코드다 — 실사고의 /progress 는 라우트+템플릿 동시 추가였다.
_CODE_TREES: dict[str, tuple[str, ...]] = {
    # stockbot.surface.dashboard.app imports application/contracts/US portfolio modules at process start.  Watching
    # only dashboard/ let a fresh HTML template sit on top of stale imported trade Python.
    "dashboard": ("stockbot",),
    "trade_runner": ("stockbot",),
    "analysis_worker": ("scripts/ops", "stockbot/application", "stockbot/shared"),
}
_CODE_SUFFIXES = (".py", ".html")
# W9 워치독이 **매 주기** 덮어쓰는 생존 스탬프. 생산자 = ``scripts/ops/stock_analysis_worker.py``
# 의 ``_RUNNER_WATCHDOG_STAMP``(그 파일은 패키지가 아니라 스크립트라 import 하면 모듈 초기화가
# 함께 돌아간다 — read-only 표면에서 실행 부작용을 만들지 않으려 값만 미러한다).
_RUNNER_WATCHDOG_STAMP_FILENAME = "runner_watchdog_refresh.json"
# 재기동 breaker 회계. 소유자 = ``stockbot/app/runtime/runtime_watchdog.py``(order-path 라
# 대시보드는 import 금지 — test_process_boundary). 파일명만 미러하고 판정은 하지 않는다.
_RUNTIME_WATCHDOG_BREAKER_FILENAME = "runtime_watchdog.json"


def _finite_number(value: Any) -> float | None:
    """유한 수치면 float, 아니면 None(NaN/inf/비수치가 JSON 응답을 깨지 않게)."""
    if isinstance(value, bool):
        return None
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if number == number and number not in (float("inf"), float("-inf")) else None
_SKIP_DIRS = frozenset({"__pycache__", "node_modules"})
# ``ps -o etime`` 형식 = ``[[dd-]hh:]mm:ss``.
_ETIME_RE = re.compile(r"^(?:(?:(\d+)-)?(\d+):)?(\d+):(\d+)$")


def _parse_etime(raw: str | None) -> float | None:
    """``ps -o etime`` → 경과 초. 형식이 안 맞으면 None(지어내지 않는다).

    ``lstart`` 대신 ``etime`` 을 쓰는 이유 = lstart 는 로케일 의존 문자열이라 파싱이 깨지지만
    etime 은 숫자 형식이 고정이다. 기동시각 = (실 시계 now) - etime.
    """
    match = _ETIME_RE.match((raw or "").strip())
    if not match:
        return None
    days, hours, minutes, seconds = (int(g) if g else 0 for g in match.groups())
    return float(days * 86400 + hours * 3600 + minutes * 60 + seconds)


def _sensitive_name(raw: str) -> bool:
    name = raw.lstrip("-").replace("-", "_").lower()
    return (
        name in {"authorization", "password", "secret", "token", "key"}
        or name.endswith(("_password", "_secret", "_token", "_key"))
    )


def _run_command(argv: list[str]) -> subprocess.CompletedProcess[str]:
    """고정 실행파일·shell=False·2초 제한의 조회 전용 명령 경계.

    Windows에는 ``ps``/``lsof``가 없으므로 기존 내부 argv 계약을 psutil로 에뮬레이션한다.
    """
    if os.name == "nt" and argv and argv[0] == "/bin/ps":
        return _windows_ps(argv)
    if os.name == "nt" and argv and argv[0] == "/usr/sbin/lsof":
        return _windows_lsof(argv)
    return subprocess.run(
        argv, capture_output=True, text=True, timeout=2.0, check=False,
    )


def _completed(
    argv: list[str], returncode: int, stdout: str = "", stderr: str = ""
) -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess(argv, returncode, stdout=stdout, stderr=stderr)


def _windows_ps(argv: list[str]) -> subprocess.CompletedProcess[str]:
    import psutil

    if "-axo" in argv:
        rows: list[str] = []
        for proc in psutil.process_iter(attrs=["pid", "cmdline"]):
            try:
                parts = proc.info.get("cmdline") or []
                if parts:
                    rows.append(f"{int(proc.info['pid'])} {' '.join(parts)}")
            except (psutil.Error, KeyError, TypeError, ValueError):
                continue
        return _completed(argv, 0, "\n".join(rows) + ("\n" if rows else ""))
    try:
        pid = int(argv[argv.index("-p") + 1])
        proc = psutil.Process(pid)
    except (ValueError, IndexError, psutil.Error):
        return _completed(argv, 1)
    if "command=" in argv:
        try:
            return _completed(argv, 0, " ".join(proc.cmdline()) + "\n")
        except psutil.Error:
            return _completed(argv, 1)
    try:
        started = datetime.fromtimestamp(proc.create_time(), tz=UTC)
    except psutil.Error:
        return _completed(argv, 1)
    elapsed = max(0, int((datetime.now(UTC) - started).total_seconds()))
    days, rem = divmod(elapsed, 86400)
    hours, rem = divmod(rem, 3600)
    minutes, seconds = divmod(rem, 60)
    etime = (
        f"{days}-{hours:02d}:{minutes:02d}:{seconds:02d}"
        if days
        else f"{hours:02d}:{minutes:02d}:{seconds:02d}"
    )
    return _completed(argv, 0, f"{etime} {started.isoformat()}\n")


def _windows_lsof(argv: list[str]) -> subprocess.CompletedProcess[str]:
    import psutil

    try:
        pid = int(argv[argv.index("-p") + 1])
        cwd = psutil.Process(pid).cwd()
    except (ValueError, IndexError, psutil.Error):
        return _completed(argv, 1)
    return _completed(argv, 0, f"p{pid}\nfcwd\nn{cwd}\n")


def _proc_uptime(pid: int) -> dict[str, Any]:
    """PID 기동시각·경과시간. 플랫폼 호환 조회 경계를 통한다."""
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
        out["error"] = "프로세스 조회 결과 없음"
        return out
    parts = line.split(None, 1)
    out["etime"] = parts[0] if parts else None
    out["started_at"] = parts[1].strip() if len(parts) > 1 else None
    out["liveness"] = "ALIVE"
    return out


def _argv_summary(command: str, *, limit: int = 240) -> str:
    """argv를 짧게 표시하되 토큰성 플래그 값은 노출하지 않는다."""
    try:
        parts = shlex.split(command, posix=os.name != "nt")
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
        parts = shlex.split(command, posix=os.name != "nt")
    except ValueError:
        parts = command.split()
    return any(parts[i] == "-m" and parts[i + 1] == module for i in range(len(parts) - 1))


def _python_command(command: str) -> bool:
    """Only classify Python processes; shell commands may merely mention our module names."""
    try:
        parts = shlex.split(command, posix=os.name != "nt")
    except ValueError:
        parts = command.split()
    if not parts:
        return False
    executable = Path(parts[0].strip("\"'")).name.casefold()
    return executable.startswith("python")


def _has_script(command: str, script: str) -> bool:
    if not _python_command(command):
        return False
    normalized = command.replace("\\", "/").casefold()
    return script.replace("\\", "/").casefold() in normalized


def _matches_role(command: str, role: str, identity: str) -> bool:
    """Recognise canonical daemons plus equivalent dashboard/worker launch forms.

    The desktop launcher uses ``python -m dashboard.app``.  Isolated Uvicorn launches can use
    ``python -c '... from stockbot.surface.dashboard.app import create_app ...'`` and are exactly the kind of
    forgotten process this diagnostic must surface.  Ownership is still proven separately by
    project cwd/argv, so a same-named process from another checkout is not adopted.
    """
    if role == "analysis_worker":
        return _has_script(command, identity)
    if _has_module(command, identity):
        return True
    if role == "dashboard" and _python_command(command):
        lowered = command.casefold()
        return "stockbot.surface.dashboard.app" in lowered and "uvicorn" in lowered
    return False


def _proc_parent_pid(pid: int) -> int | None:
    """Best-effort parent PID used only to fold Windows venv proxy chains."""
    try:
        import psutil

        parent = int(psutil.Process(int(pid)).ppid())
        return parent if parent > 0 else None
    except (ValueError, TypeError, psutil.Error):
        return None


def _proc_listen_ports(pid: int) -> list[int]:
    """Read-only TCP LISTEN ports for one process; access denial remains an honest blank."""
    try:
        import psutil

        rows = psutil.Process(int(pid)).net_connections(kind="tcp")
    except (ValueError, TypeError, psutil.Error):
        return []
    ports = {
        int(conn.laddr.port)
        for conn in rows
        if conn.status == psutil.CONN_LISTEN and conn.laddr
    }
    return sorted(ports)


class OpsReader:
    """서로 독립적인 구획으로 운영 진실을 조립한다. 어떤 쓰기도 수행하지 않는다."""

    def __init__(
        self,
        root: str | Path,
        *,
        state_dir: str | Path,
        observe_dir: str | Path | None = None,
        now_fn: Callable[[], datetime] | None = None,
        self_pid: int | None = None,
    ) -> None:
        self._root = Path(root).resolve()
        self._state_dir = Path(state_dir)
        # W9 워치독 원장·스탬프가 사는 곳. None 이면 경로 SSOT 의 기본(``DATA_OBSERVE_DIR``)을
        # 그대로 쓴다 — 여기서 state_dir 옆으로 추측하지 않는다(경로 날조 금지).
        self._observe_dir = Path(observe_dir) if observe_dir is not None else None
        self._run_dir = self._root / ".run"
        self._now = now_fn or (lambda: datetime.now(UTC))
        self._self_pid = os.getpid() if self_pid is None else int(self_pid)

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
        root_norm = root.replace("\\", "/").casefold()
        cwd_match = False
        if cwd:
            try:
                cwd_match = Path(cwd).resolve() == self._root
            except OSError:
                cwd_match = False
        try:
            tokens = shlex.split(command, posix=os.name != "nt")
        except ValueError:
            tokens = command.split()
        argv_match = any(
            (norm := token.strip("\"'").replace("\\", "/").casefold()) == root_norm
            or norm.startswith(f"{root_norm}/")
            for token in tokens
        )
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
                raise OSError((res.stderr or "프로세스 조회 실패").strip())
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
                if _matches_role(command, role, module)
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
            parent_pid = _proc_parent_pid(pid)
            listen_ports = _proc_listen_ports(pid)
            for role, module in matched_roles:
                by_role[role]["processes"].append({
                    "pid": pid,
                    "parent_pid": parent_pid,
                    "alive": True if uptime["liveness"] == "ALIVE" else (
                        False if uptime["liveness"] == "DEAD" else None
                    ),
                    "liveness": uptime["liveness"],
                    "started_at": uptime["started_at"],
                    "etime": uptime["etime"],
                    "argv_summary": _argv_summary(command),
                    "module": module,
                    "ownership": ownership,
                    "listen_ports": listen_ports,
                    "error": uptime["error"],
                })
        for row in roles:
            row["processes"].sort(key=lambda item: item["pid"])
            by_pid = {proc["pid"]: proc for proc in row["processes"]}
            groups: dict[int, list[dict[str, Any]]] = {}
            for proc in row["processes"]:
                root_pid = proc["pid"]
                seen = {root_pid}
                parent = proc.get("parent_pid")
                while parent in by_pid and parent not in seen:
                    root_pid = int(parent)
                    seen.add(root_pid)
                    parent = by_pid[root_pid].get("parent_pid")
                proc["instance_id"] = root_pid
                groups.setdefault(root_pid, []).append(proc)
            instances: list[dict[str, Any]] = []
            for instance_id, members in sorted(groups.items()):
                member_pids = sorted(proc["pid"] for proc in members)
                current = self._self_pid in member_pids
                candidates = [proc for proc in members if proc["listen_ports"]]
                primary = next(
                    (proc for proc in members if proc["pid"] == self._self_pid),
                    candidates[-1] if candidates else members[-1],
                )
                liveness = (
                    "ALIVE" if any(proc["liveness"] == "ALIVE" for proc in members)
                    else "UNKNOWN" if any(proc["liveness"] == "UNKNOWN" for proc in members)
                    else "DEAD"
                )
                ports = sorted({port for proc in members for port in proc["listen_ports"]})
                for proc in members:
                    proc["member_pids"] = member_pids
                    proc["current_instance"] = current
                instances.append({
                    "instance_id": instance_id,
                    "primary_pid": primary["pid"],
                    "member_pids": member_pids,
                    "current": current,
                    "residual": row["role"] == "dashboard" and not current,
                    "liveness": liveness,
                    "started_at": primary["started_at"],
                    "etime": primary["etime"],
                    "listen_ports": ports,
                    "argv_summary": primary["argv_summary"],
                    "ownership": primary["ownership"],
                })
            alive_instances = [item for item in instances if item["liveness"] == "ALIVE"]
            row["instances"] = instances
            row["instance_count"] = len(alive_instances)
            # A Windows venv executable may remain as the direct parent of the real interpreter.
            # That is one launch chain, not two independent app instances.
            row["duplicate"] = len(alive_instances) >= 2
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
                    referenced.update(proc.get("member_pids") or [pid])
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

    def _diagnosis(
        self, processes: dict[str, Any], runtime: dict[str, Any]
    ) -> dict[str, Any]:
        """Small, typed verdict for the current desktop app; detail remains in raw sections."""
        if not processes.get("available"):
            return {
                "status": "UNKNOWN",
                "summary": "OS 프로세스 조회 실패",
                "issues": [{
                    "severity": "WARNING", "code": "PROCESS_SCAN_UNAVAILABLE",
                    "detail": processes.get("reason") or "프로세스 조회 실패",
                }],
            }
        roles = {row["role"]: row for row in processes.get("roles", [])}
        issues: list[dict[str, str]] = []
        dashboard = roles.get("dashboard", {})
        dashboards = [
            item for item in dashboard.get("instances", []) if item["liveness"] == "ALIVE"
        ]
        current = [item for item in dashboards if item.get("current")]
        residual = [item for item in dashboards if item.get("residual")]
        if not current:
            issues.append({
                "severity": "WARNING", "code": "CURRENT_DASHBOARD_UNCORRELATED",
                "detail": "이 응답을 만든 대시보드 PID를 OS 실행 체인과 연결하지 못했습니다.",
            })
        if residual:
            rendered = ", ".join(
                f"PID {'→'.join(str(pid) for pid in row['member_pids'])}"
                + (f" (port {','.join(str(p) for p in row['listen_ports'])})"
                   if row["listen_ports"] else "")
                for row in residual
            )
            issues.append({
                "severity": "CRITICAL", "code": "RESIDUAL_DASHBOARD",
                "detail": f"현재 앱 외 대시보드 실행 체인이 남아 있습니다: {rendered}",
            })
        workers = [
            item for item in roles.get("analysis_worker", {}).get("instances", [])
            if item["liveness"] == "ALIVE"
        ]
        if not workers:
            issues.append({
                "severity": "WARNING", "code": "ANALYSIS_WORKER_STOPPED",
                "detail": "종목 분석 워커가 실행 중이지 않습니다.",
            })
        elif len(workers) > 1:
            issues.append({
                "severity": "CRITICAL", "code": "DUPLICATE_ANALYSIS_WORKER",
                "detail": f"종목 분석 워커 실행 체인이 {len(workers)}개입니다.",
            })
        for role in roles.values():
            if role.get("duplicate") and role.get("role") != "dashboard":
                issues.append({
                    "severity": "CRITICAL", "code": "DUPLICATE_PROCESS",
                    "detail": f"{role['role']} 실행 체인이 {role['instance_count']}개입니다.",
                })
        for row in runtime.get("rows", []):
            role = row.get("role")
            if role == "dashboard" and (row.get("code") or {}).get("stale") is True:
                issues.append({
                    "severity": "WARNING", "code": "DASHBOARD_CODE_STALE",
                    "detail": (row.get("code") or {}).get("stale_reason") or "대시보드 재기동 필요",
                })
            if role == "analysis_worker" and (row.get("code") or {}).get("stale") is True:
                issues.append({
                    "severity": "WARNING", "code": "ANALYSIS_WORKER_CODE_STALE",
                    "detail": (
                        (row.get("code") or {}).get("stale_reason")
                        or "종목 분석 워커 재기동 필요"
                    ),
                })
        status = (
            "CRITICAL" if any(item["severity"] == "CRITICAL" for item in issues)
            else "WARNING" if issues else "OK"
        )
        summary = {
            "OK": "프로세스 실행 상태 정상",
            "WARNING": "확인이 필요한 프로세스 상태가 있습니다",
            "CRITICAL": "중복·잔존 프로세스가 있습니다",
        }[status]
        return {
            "status": status,
            "summary": summary,
            "issues": issues,
            "dashboard_instances": len(dashboards),
            "analysis_worker_instances": len(workers),
            "runner_instances": roles.get("trade_runner", {}).get("instance_count", 0),
        }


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

    # ── W9 러너 워치독(관측 전용) ───────────────────────────────────────────────
    def _read_json_file(self, path: Path) -> tuple[dict[str, Any] | None, str | None]:
        """JSON object 직독 — 부재는 (None, None), 손상은 (None, 사유)로 구분해 돌려준다."""
        try:
            raw = json.loads(path.read_text(encoding="utf-8"))
        except FileNotFoundError:
            return None, None
        except (OSError, ValueError, json.JSONDecodeError) as exc:
            return None, f"{path.name}: {exc}"
        return (raw, None) if isinstance(raw, dict) else (None, f"{path.name}: JSON object 아님")

    def _watchdog_last_event(self) -> tuple[dict[str, Any] | None, str | None]:
        """워치독 원장의 **마지막 행**. 일자 파티션이 아니라 단일 append 파일이다 —
        경로 SSOT(``trade.shared.paths.runner_watchdog_log_path``) docstring 이 "언제부터 러너가
        없었나를 한 파일에서 이어 읽어야 해서" 파티션을 두지 않는다고 못박는다.

        원장은 **사건과 상태 전이만** 담는다(생산자 ``_runner_watchdog_should_log``) — 매 주기의
        생존 증거는 아래 스탬프가 갖는다. 그래서 둘을 따로 읽고 화면에 따로 말한다.
        """
        from stockbot.shared.paths import runner_watchdog_log_path

        path = runner_watchdog_log_path(self._observe_dir)
        try:
            lines = [line for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
        except FileNotFoundError:
            return None, None
        except OSError as exc:
            return None, f"{path.name}: {exc}"
        if not lines:
            return None, None
        try:
            row = json.loads(lines[-1])
        except (ValueError, json.JSONDecodeError) as exc:
            return None, f"{path.name}: 마지막 행 판독 불가({exc})"
        return (row, None) if isinstance(row, dict) else (None, f"{path.name}: 마지막 행이 object 아님")

    def _runner_watchdog(self) -> dict[str, Any]:
        """워커 ``desk-runner-watchdog`` 슬롯의 마지막 판정 — 러너가 죽었을 때도 읽히는 축.

        읽는 것 3개(전부 read-only): ①매 주기 스탬프(``runner_watchdog_refresh.json``) = "워치독이
        살아서 보고 있나" ②사건 원장 마지막 행 = "마지막으로 무슨 판정이 났나" ③breaker 회계
        (``<state>/runtime_watchdog.json``) = "재기동을 몇 번 시도하고 멈췄나".

        원장·스탬프가 없는 것은 사고가 아니라 **슬롯 미가동 또는 첫 검사 전**이다 — 그 사실을
        ``blank_reason`` 으로 말하고 정상으로 강등하지 않는다.
        """
        from stockbot.shared.paths import DATA_OBSERVE_DIR

        observe = Path(self._observe_dir) if self._observe_dir is not None else Path(DATA_OBSERVE_DIR)
        stamp, stamp_error = self._read_json_file(observe / _RUNNER_WATCHDOG_STAMP_FILENAME)
        event, ledger_error = self._watchdog_last_event()
        breaker_raw, breaker_error = self._read_json_file(
            self._state_dir / _RUNTIME_WATCHDOG_BREAKER_FILENAME
        )
        # 마지막 점검 시각은 **스탬프가 1차 출처**다(매 주기 갱신). 스탬프가 없을 때만 원장의
        # 사건 시각으로 내려가고, 그때는 그 값이 "마지막 점검"이 아니라 "마지막 사건"임을
        # source 로 밝힌다(같은 칸에 다른 뜻을 조용히 넣지 않는다).
        latest = stamp if isinstance(stamp, dict) else event
        source = "refresh_stamp" if isinstance(stamp, dict) else ("event_ledger" if event else None)
        last_check_at = None
        if isinstance(stamp, dict):
            last_check_at = stamp.get("checked_at_utc") or stamp.get("at_utc")
        elif isinstance(event, dict):
            last_check_at = event.get("at_utc")
        errors = [msg for msg in (stamp_error, ledger_error, breaker_error) if msg]
        breaker = {
            "halted": breaker_raw.get("halted") if isinstance(breaker_raw, dict) else None,
            "attempts_in_window": (
                len(breaker_raw.get("attempts") or []) if isinstance(breaker_raw, dict) else None
            ),
            "last_result": breaker_raw.get("last_result") if isinstance(breaker_raw, dict) else None,
            "updated_at_utc": (
                breaker_raw.get("updated_at_utc") if isinstance(breaker_raw, dict) else None
            ),
            "blank_reason": (
                None if isinstance(breaker_raw, dict)
                else (breaker_error or "재기동 breaker 회계 파일 없음 — 재기동을 시도한 적이 없음")
            ),
        }
        if latest is None:
            return {
                "available": False,
                "source": None,
                "last_check_at": None,
                "verdict": None,
                "reason": None,
                "window": None,
                "runner_alive": None,
                "heartbeat_age_sec": None,
                "check_interval_sec": None,
                "last_event_at": None,
                "breaker": breaker,
                "errors": errors,
                "blank_reason": (
                    "; ".join(errors) if errors
                    else "워커 watchdog 슬롯 미가동 또는 첫 검사 전"
                ),
            }
        return {
            "available": True,
            "source": source,
            "last_check_at": last_check_at if isinstance(last_check_at, str) else None,
            "verdict": latest.get("action") if isinstance(latest.get("action"), str) else None,
            "reason": latest.get("reason") if isinstance(latest.get("reason"), str) else None,
            "window": latest.get("window") if isinstance(latest.get("window"), str) else None,
            "runner_alive": (
                latest.get("runner_alive") if isinstance(latest.get("runner_alive"), bool) else None
            ),
            "heartbeat_age_sec": _finite_number(latest.get("heartbeat_age_sec")),
            "check_interval_sec": _finite_number(
                stamp.get("check_interval_sec") if isinstance(stamp, dict) else None
            ),
            # 사건 원장의 마지막 행 시각 — 스탬프(매 주기)와 달리 "상태가 마지막으로 바뀐 때"다.
            "last_event_at": (
                event.get("at_utc") if isinstance(event, dict)
                and isinstance(event.get("at_utc"), str) else None
            ),
            "breaker": breaker,
            "errors": errors,
            "blank_reason": "; ".join(errors) or None,
        }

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

    # ── runtime 구획(SH-8.14-B): 누가·언제부터·어떤 코드로 ────────────────────────────
    def _proc_command(self, pid: int) -> str | None:
        """PID 의 argv. 조회 불가 = None(살아있음을 곧 '우리 프로세스'로 승격하지 않기 위함)."""
        try:
            res = _run_command(["/bin/ps", "-p", str(int(pid)), "-o", "command="])
        except (OSError, subprocess.SubprocessError, ValueError):
            return None
        return (res.stdout or "").strip() or None

    def _pidfile_pid(self, name: str) -> tuple[int | None, str | None]:
        """런처(``scripts/restart_bot.py``)가 쓴 ``.run/<name>.pid`` 직독 = 1차 출처."""
        path = self._run_dir / f"{name}.pid"
        try:
            return int(path.read_text(encoding="utf-8").strip()), None
        except FileNotFoundError:
            return None, f"{path.name} 없음 — 런처가 띄운 프로세스 아님(또는 미가동)"
        except (OSError, ValueError) as exc:
            return None, f"{path.name} 판독 불가: {exc}"

    def _newest_source(self, trees: tuple[str, ...]) -> dict[str, Any]:
        """감시 트리에서 가장 최근에 수정된 소스 파일. 트리 부재는 사유로 남긴다."""
        newest_file: str | None = None
        newest_mtime: float | None = None
        missing: list[str] = []
        for tree in trees:
            base = self._root / tree
            if not base.is_dir():
                missing.append(tree)
                continue
            for dirpath, dirnames, filenames in os.walk(base):
                dirnames[:] = [
                    d for d in dirnames if d not in _SKIP_DIRS and not d.startswith(".")
                ]
                for filename in filenames:
                    if not filename.endswith(_CODE_SUFFIXES):
                        continue
                    path = Path(dirpath) / filename
                    try:
                        mtime = path.stat().st_mtime
                    except OSError:
                        continue
                    if newest_mtime is None or mtime > newest_mtime:
                        newest_mtime, newest_file = mtime, path.relative_to(self._root).as_posix()
        reason = None
        if not trees:
            reason = "감시 대상 소스 트리 미정의"
        elif newest_mtime is None:
            reason = f"소스 파일 없음(트리: {', '.join(trees)})"
        return {
            "trees": list(trees),
            "missing_trees": missing,
            "newest_file": newest_file,
            "newest_mtime_utc": (
                datetime.fromtimestamp(newest_mtime, UTC).isoformat()
                if newest_mtime is not None else None
            ),
            "_newest_mtime_epoch": newest_mtime,
            "reason": reason,
        }

    def _runtime_row(
        self, role: str, *, pid: int | None, pid_source: str, module: str,
        pid_error: str | None = None, self_process: bool = False,
    ) -> dict[str, Any]:
        """한 프로세스의 신원·기동시각·코드 신선도. 모든 미확인은 사유와 함께 남는다.

        ``self_process`` = 이 코드를 **실행 중인** 프로세스(``os.getpid()``). 자기 자신은 정의상
        살아 있고 정의상 우리 것이므로 argv 모듈 대조를 하지 않는다 — 자기 PID 에 그 검사를 걸면
        기동 방식(uvicorn CLI 등)이 ``-m dashboard.app`` 이 아닐 때 "내가 내가 아니다"라는 거짓
        판정이 나온다. 모듈 대조는 **남의 PID**(pidfile 경유)에서 PID 재사용을 막는 장치다.
        """
        # etime 은 **실 시계** 기준 경과라 주입 시계(now_fn)로 빼면 기동시각이 틀어진다.
        # now_fn 은 heartbeat 나이 계산용 테스트 seam이지 OS 경과시간의 기준이 아니다.
        wall_now = datetime.now(UTC)
        alive: bool | None = None
        etime: str | None = None
        started_at: str | None = None
        started_epoch: float | None = None
        reason: str | None = pid_error
        if pid is not None:
            uptime = _proc_uptime(pid)
            etime = uptime["etime"]
            if self_process:
                # 실행 중이므로 생사 판정에 ps 가 필요 없다. ps 는 기동시각(etime)에만 쓴다.
                alive = True
                if uptime["liveness"] != "ALIVE":
                    reason = uptime["error"] or "ps 조회 실패 — 기동시각만 미확인(가동은 확실)"
            elif uptime["liveness"] == "ALIVE":
                command = self._proc_command(pid)
                if command is None:
                    reason = "ps argv 조회 불가 — 모듈 동일성 미확인"
                elif _matches_role(command, role, module):
                    alive = True
                else:
                    alive = False
                    reason = (
                        f"PID {pid} 는 {module} 프로세스가 아니다 "
                        "— PID 재사용이거나 pidfile 이 stale"
                    )
            elif uptime["liveness"] == "DEAD":
                alive = False
                reason = uptime["error"] or "프로세스 없음"
            else:
                reason = uptime["error"] or "생사 미확인"
            if alive:
                elapsed = _parse_etime(etime)
                if elapsed is None:
                    reason = reason or f"etime 형식 미상({etime!r}) — 기동시각 계산 불가"
                else:
                    started_epoch = wall_now.timestamp() - elapsed
                    started_at = datetime.fromtimestamp(started_epoch, UTC).isoformat()
        code = self._newest_source(_CODE_TREES.get(role, ()))
        newest_epoch = code.pop("_newest_mtime_epoch")
        stale: bool | None = None
        stale_reason: str | None = None
        if started_epoch is None:
            stale_reason = reason or "기동시각 미확인 — 신선도 판정 불가"
        elif newest_epoch is None:
            stale_reason = code["reason"] or "소스 최종 수정시각 미확인 — 신선도 판정 불가"
        else:
            stale = newest_epoch > started_epoch
            if stale:
                behind = timedelta(seconds=round(newest_epoch - started_epoch))
                stale_reason = (
                    f"기동 후 소스가 바뀌었다({code['newest_file']} 가 기동보다 {behind} 나중) "
                    "— 재기동해야 이 코드가 실제로 돈다"
                )
        return {
            "role": role,
            "pid": pid,
            "pid_source": pid_source,
            "module": module,
            "alive": alive,
            "etime": etime,
            "started_at_utc": started_at,
            "reason": reason,
            "code": {**code, "stale": stale, "stale_reason": stale_reason},
        }

    def _runtime(self, processes: dict[str, Any]) -> dict[str, Any]:
        """대시보드·분석 워커·런처 관리 러너의 신원·기동·코드 신선도."""
        runner_pid, runner_error = self._pidfile_pid("trade_runner")
        process_roles = {
            row.get("role"): row for row in processes.get("roles", [])
            if isinstance(row, dict)
        }
        worker_instances = [
            row for row in process_roles.get("analysis_worker", {}).get("instances", [])
            if row.get("liveness") == "ALIVE"
        ]
        worker_pid: int | None = None
        worker_error: str | None = None
        if len(worker_instances) == 1:
            value = worker_instances[0].get("primary_pid")
            worker_pid = value if isinstance(value, int) and value > 0 else None
            if worker_pid is None:
                worker_error = "분석 워커 PID를 확정하지 못했습니다."
        elif len(worker_instances) > 1:
            worker_error = f"분석 워커 실행 체인이 {len(worker_instances)}개라 PID를 확정하지 않습니다."
        else:
            worker_error = "실행 중인 분석 워커가 없습니다."
        # 다른 구획과 같은 계약(available/reason/rows). 이 구획은 자기 PID 를 항상 알 수 있으므로
        # 구획 자체는 늘 available 이고, 확인 못 한 것은 **행 단위** reason 으로 내려간다.
        return {
            "available": True,
            "reason": None,
            "rows": [
                self._runtime_row(
                    "dashboard", pid=self._self_pid, module="stockbot.surface.dashboard.app",
                    pid_source="os.getpid() — 이 응답을 만든 대시보드 프로세스 자신",
                    self_process=True,
                ),
                self._runtime_row(
                    "analysis_worker", pid=worker_pid,
                    module="scripts/ops/stock_analysis_worker.py",
                    pid_source="OS 프로세스 스캔 + 프로젝트 cwd/argv 소유권",
                    pid_error=worker_error,
                ),
                self._runtime_row(
                    "trade_runner", pid=runner_pid, module="stockbot.app.runner",
                    pid_source=".run/trade_runner.pid — 런처(restart_bot.py) 기록",
                    pid_error=runner_error,
                ),
            ],
        }

    def snapshot(self) -> dict[str, Any]:
        processes = self._processes()
        pidfiles = self._pidfiles(processes)
        heartbeats = self._heartbeats(processes)
        runtime = self._runtime(processes)
        return {
            "schema_version": "ops_status.v2",
            "generated_at_utc": self._now().isoformat(),
            "processes": processes,
            "pidfiles": pidfiles,
            "heartbeats": heartbeats,
            "runtime": runtime,
            "diagnosis": self._diagnosis(processes, runtime),
            "runner_boot": self._runner_boot(processes, heartbeats),
            # W9: 러너가 죽었을 때도 읽히는 축 — 워커가 직접 쓴 파일이라 러너 스냅샷과 독립이다.
            "runner_watchdog": self._runner_watchdog(),
            "launchd": {
                "available": False,
                "reason": "현재 운영 정책에서 launchctl 조회가 금지되어 미확인",
                "jobs": [],
            },
        }


__all__ = ["OpsReader", "_parse_etime", "_proc_uptime"]
