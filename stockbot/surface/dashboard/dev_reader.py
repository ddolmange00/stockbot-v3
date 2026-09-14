"""운영/개발 상태 reader — 러너 PID 생사 + 로그 테일 (read-only·localhost 전용).

owner 2026-07-19: "어떤 PID 에서 가동 중인지 + 실시간 터미널 로그를 보는 개발 페이지".
소스 = scripts/restart_bot.py 가 관리하는 실물: ``.run/<name>.pid`` + ``logs/<name>.log``.
표시 전용(프로세스 제어 0 — start/stop 은 스크립트 소관·웹에서 조작 불가 = 안전 경계).

- 생사 판정 = process alive + cmdline 에 모듈 토큰 존재(restart_bot 의 stale-PID
  재사용 방어 미러 — PID 재사용을 "가동 중"으로 오표시하지 않음).
- 로그 테일 = 화이트리스트 이름만(경로 주입 차단), 파일 끝에서 역방향 seek(대형 로그 안전).
- 시크릿 방어(defense-in-depth): 로그는 설계상 시크릿-세이프(httpx 로거 음소거 등)지만
  표시 직전 토큰류 패턴을 한 번 더 마스킹한다.
"""
from __future__ import annotations

import os
import re
import time
from pathlib import Path
from typing import Any

from stockbot.shared.utils.process_probe import process_alive, process_cmdline

# restart_bot DAEMONS 미러(name → cmdline 식별 모듈 토큰). 화이트리스트 = 경로 주입 차단 SSOT.
_DAEMONS: dict[str, str] = {
    "trade_runner": "stockbot.app.runner",
    "discord_bot": "stockbot.surface.discord.main",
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


def _format_uptime(started_at_epoch: float, *, now_epoch: float | None = None) -> str:
    elapsed = max(0, int((time.time() if now_epoch is None else now_epoch) - started_at_epoch))
    days, remainder = divmod(elapsed, 86_400)
    hours, remainder = divmod(remainder, 3_600)
    minutes, seconds = divmod(remainder, 60)
    clock = f"{hours:02d}:{minutes:02d}:{seconds:02d}"
    return f"{days}-{clock}" if days else clock


class DevStatusReader:
    """`.run/*.pid` + `logs/*.log` 직독(read-only). root = 프로젝트 루트."""

    def __init__(self, root: str | Path) -> None:
        self._root = Path(root)
        self._run_dir = self._root / ".run"
        self._log_dir = self._root / "logs"

    # ------------------------------------------------------------------ helpers
    def _proc_row(self, name: str, module: str) -> dict[str, Any]:
        pf = self._run_dir / f"{name}.pid"
        pid: int | None = None
        try:
            pid = int(pf.read_text(encoding="utf-8").strip())
        except (OSError, ValueError):
            pid = None
        alive = False
        cmd = None
        etime = None
        if pid is not None and process_alive(pid):
            cmd = process_cmdline(pid)
            # stale-PID 재사용 방어(restart_bot 미러): 살아있어도 우리 모듈이 아니면 not-ours.
            alive = bool(cmd and module in cmd)
            if alive:
                try:
                    import psutil

                    etime = _format_uptime(psutil.Process(pid).create_time())
                except Exception:
                    etime = None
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
            # 데스크 재기동 버튼(POST /api/control/restart)의 교체 완료 판정용 — 화면이 이 pid 가
            # 바뀌는 것을 보고 새 프로세스로 재접속한다(포트 재청취만으로는 구/신 프로세스 구분 불가).
            "pid": os.getpid(),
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
