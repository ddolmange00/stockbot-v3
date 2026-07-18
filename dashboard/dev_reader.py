"""운영/개발 상태 reader — 러너 PID 생사 + 로그 테일 (read-only·localhost 전용).

owner 2026-07-19: "어떤 PID 에서 가동 중인지 + 실시간 터미널 로그를 보는 개발 페이지".
소스 = scripts/restart_bot.sh 가 관리하는 실물: ``.run/<name>.pid`` + ``logs/<name>.log``.
표시 전용(프로세스 제어 0 — start/stop 은 스크립트 소관·웹에서 조작 불가 = 안전 경계).

- 생사 판정 = os.kill(pid, 0) + ps command 에 모듈 토큰 존재(restart_bot 의 stale-PID
  재사용 방어 미러 — PID 재사용을 "가동 중"으로 오표시하지 않음).
- 로그 테일 = 화이트리스트 이름만(경로 주입 차단), 파일 끝에서 역방향 seek(대형 로그 안전).
- 시크릿 방어(defense-in-depth): 로그는 설계상 시크릿-세이프(httpx 로거 음소거 등)지만
  표시 직전 토큰류 패턴을 한 번 더 마스킹한다.
"""
from __future__ import annotations

import os
import re
import subprocess
from pathlib import Path
from typing import Any

# restart_bot.sh DAEMONS 미러(name → ps 식별 모듈 토큰). 화이트리스트 = 경로 주입 차단 SSOT.
_DAEMONS: dict[str, str] = {
    "trade_runner": "trade.infra.runner",
    "discord_bot": "surface.discord.main",
}
_MAX_TAIL_LINES = 1000
# 시크릿류 마스킹(defense-in-depth): key=value 형태의 토큰성 값. 로그 설계가 1차 방어선이고
# 이건 표시층 2차 방어 — 과잉 마스킹(가격/수량 오염)을 피하려 키 이름 매칭일 때만.
_REDACT = re.compile(
    r"(?i)\b(appkey|appsecret|app_key|app_secret|secret|token|authorization|password|api_key)"
    r"\b(['\"]?\s*[:=]\s*)(['\"]?)([^\s'\",}]{6,})",
)


def _redact(line: str) -> str:
    return _REDACT.sub(lambda m: f"{m.group(1)}{m.group(2)}{m.group(3)}***", line)


class DevStatusReader:
    """`.run/*.pid` + `logs/*.log` 직독(read-only). root = 프로젝트 루트."""

    def __init__(self, root: str | Path) -> None:
        self._root = Path(root)
        self._run_dir = self._root / ".run"
        self._log_dir = self._root / "logs"

    # ------------------------------------------------------------------ helpers
    def _ps_field(self, pid: int, field: str) -> str | None:
        try:
            out = subprocess.run(
                ["ps", "-p", str(pid), "-o", f"{field}="],
                capture_output=True, text=True, timeout=2.0, check=False,
            )
            s = out.stdout.strip()
            return s or None
        except Exception:
            return None

    def _proc_row(self, name: str, module: str) -> dict[str, Any]:
        pf = self._run_dir / f"{name}.pid"
        pid: int | None = None
        try:
            pid = int(pf.read_text().strip())
        except (OSError, ValueError):
            pid = None
        alive = False
        cmd = None
        etime = None
        if pid is not None:
            try:
                os.kill(pid, 0)
                cmd = self._ps_field(pid, "command")
                # stale-PID 재사용 방어(restart_bot 미러): 살아있어도 우리 모듈이 아니면 not-ours.
                alive = bool(cmd and module in cmd)
                if alive:
                    etime = self._ps_field(pid, "etime")
            except (ProcessLookupError, PermissionError):
                alive = False
        logf = self._log_dir / f"{name}.log"
        try:
            st = logf.stat()
            log_size, log_mtime = st.st_size, st.st_mtime
        except OSError:
            log_size, log_mtime = None, None
        return {
            "name": name, "module": module, "pid": pid, "alive": alive,
            "uptime": etime, "command": _redact(cmd) if cmd else None,
            "log_file": str(logf), "log_size": log_size, "log_mtime": log_mtime,
        }

    # ------------------------------------------------------------------ public
    def status(self) -> dict[str, Any]:
        return {
            "processes": [self._proc_row(n, m) for n, m in _DAEMONS.items()],
            "root": str(self._root),
        }

    def log_tail(self, name: str, lines: int = 200) -> dict[str, Any]:
        """logs/<name>.log 의 마지막 N줄(역방향 seek·화이트리스트 이름만). 부재 = honest blank."""
        if name not in _DAEMONS:
            return {"name": name, "error": "unknown daemon name", "lines": []}
        n = max(1, min(int(lines), _MAX_TAIL_LINES))
        path = self._log_dir / f"{name}.log"
        try:
            with path.open("rb") as f:
                f.seek(0, os.SEEK_END)
                size = f.tell()
                block = 8192
                data = b""
                while size > 0 and data.count(b"\n") <= n:
                    step = min(block, size)
                    size -= step
                    f.seek(size)
                    data = f.read(step) + data
                    if size == 0:
                        break
                text = data.decode("utf-8", errors="replace")
        except OSError as exc:
            return {"name": name, "error": f"log unreadable: {exc}", "lines": []}
        tail = [_redact(ln) for ln in text.splitlines()[-n:]]
        return {"name": name, "error": None, "lines": tail, "path": str(path)}


__all__ = ["DevStatusReader"]
