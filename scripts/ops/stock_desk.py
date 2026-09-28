#!/usr/bin/env python3
"""STOCK DESK 로컬 백엔드 보장 기동 — 네이티브 앱(desktop/StockDesk.app)이 로드할 서버.

앱 실행 1회로 아래 둘을 **보장 기동**한다(이미 떠 있으면 no-op).
  ① `dashboard.app`(uvicorn :9101) — read-only 표면. data/ 파일만 읽고 KIS 키·주문 경로가 없다.
  ② 워커(`scripts/ops/stock_analysis_worker.py`) — 계정없는 quote + DART 연구 기능 **+ keyless
     요청 드레인**(포트폴리오 편입/제거 = 목표 원장 단일 writer · 워치리스트 추가/삭제 ·
     증권사 리포트 인박스[로컬 PDF]). 자격증명이 없어도 뜬다(라이브 분석만 건너뛴다 — KP-3b CR-3).

🔴 트레이드 러너(자동매매·데이터 봇)는 **앱 기동에 포함되지 않는다** — 대표님 2026-08-03 지시:
"앱 켜면 그냥 자동매매 배선 없이 그냥 나머지 기능들만 돌아가면서 내가 자동매매 앱에서 on 누르면
그제서야 자동매매 시작하게 하라고 섀도우로. 컴터 터질라하고 아직 자동매매 그렇게 안필요하고
배선만 되기만 하면 된다". 이는 구 2026-08-01 지시("앱 실행할때에는 봇을 자동으로 돌려")의 **명시
개정**이며, 러너 수명의 소유권은 데스크 화면 ON/OFF 토글(`POST /api/control/bot`)로 이관됐다.

`--with-runner` 는 그 구 동작을 보존한 **명시 opt-in**(장시간 데이터 수집을 앱 기동에 묶고 싶을
때만)이고, 켤 때의 안전 계약 4개는 그대로다(기계 검증 = `tests/unit/test_process_boundary.py::
test_web_desk_launcher_starts_the_runner_only_via_the_official_launcher`).
  1. **위임 1곳**: 러너 기동은 공식 런처(`scripts/restart_bot.sh`) 호출 한 곳뿐이다. 이 파일은 러너
     모듈을 직접 spawn 하지 않는다 — PID 원장(`.run/trade_runner.pid`)·중복 spawn 거부·즉사 감지·
     로그 로테이션은 전부 그 런처가 소유한다(이중 기동은 그쪽 2중 방어까지 통과해야 가능 = 불가).
  2. **신규 진입 기본 OFF**: 진입 정지 상태 파일이 없으면 `active=true`(진입 잠금)로 최초 1회
     배타 생성하고, 이미 있으면 값이 무엇이든 건드리지 않는다(운영자의 마지막 선택 보존 — 앱
     재실행이 ON 을 끄지 않는다). 잠금을 걸지 못하면 러너를 띄우지 않는다.
  3. **무접촉**: 주문 개방 env·비상 정지 스위치·launchd 를 읽지도 쓰지도 않는다(경로 자체가 없다).
  4. **종료 경로 없음**: 이 파일은 러너를 죽이지 않는다(앱 종료 ≠ 봇 종료). 러너 정지는 데스크
     토글이 공식 런처에 위임한다 — 이 파일에는 종료 경로가 없다.

실행:
  python3 scripts/ops/stock_desk.py --ensure                # 서버·분석 워커만(앱이 호출 — 러너 없음)
  python3 scripts/ops/stock_desk.py --restart               # 대시보드·워커 강제 교체(env/설정 반영 —
                                                            #   staleness 무관·러너 무접촉·데스크 버튼이 호출)
  python3 scripts/ops/stock_desk.py --ensure --with-runner  # 데이터 봇까지 함께(명시 opt-in)
  python3 scripts/ops/stock_desk.py                         # 서버 포그라운드 기동(로그 직접 보기)
"""
from __future__ import annotations

import argparse
import json
import os
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

try:  # canonical 호출(.venv 3.11)은 UTC alias — 시스템 python3(≤3.10) 직접 실행도 죽지 않게 호환
    from datetime import UTC
except ImportError:  # pragma: no cover — py<3.11
    from datetime import timezone as _timezone

    UTC = _timezone.utc  # noqa: UP017

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:  # 경로 SSOT(stockbot.shared.paths) 재사용 — 리터럴 복제 금지
    sys.path.insert(0, str(_REPO))

from stockbot.shared.legacy_retirement import (  # noqa: E402
    AuthorityProbeError,
    LegacyAuthorityRetired,
    rust_selected,
)
from stockbot.shared.paths import entry_pause_path  # noqa: E402
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state  # noqa: E402
from stockbot.shared.utils.process_probe import (  # noqa: E402
    any_cmdline_contains,
    configure_utf8_stdio,
    pids_with_token,
    process_alive,
    process_cmdline,
    process_started_at_utc,
    repo_python,
    spawn_detached,
    terminate_pid,
)

_HOST = "127.0.0.1"
_DEFAULT_PORT = 9101  # stockbot.surface.dashboard.app DEFAULT_PORT 와 동일(SSOT — env DASHBOARD_PORT 오버라이드)
_READY_TIMEOUT_S = 20.0
_LOCAL_STATUS_TIMEOUT_S = 2.0
_DASHBOARD_STOP_TIMEOUT_S = 5.0
_LOG_PATH = _REPO / "data" / "observe" / "stock_desk_server.log"
# 워커의 **운영 로그**. 이 파일의 소유자는 워커 프로세스다(회전 = RotatingFileHandler,
# ``stock_analysis_worker.install_rotating_worker_log``). 런처가 여기에 stdout 을 붙이면 두 핸들이
# 한 파일을 열어 Windows 가 회전(rename)을 거부한다 — 그래서 런처는 아래 spawn 로그만 붙인다.
_WORKER_LOG = _REPO / "data" / "observe" / "stock_analysis_worker.log"
# 워커가 로그를 소유하기 **전**(import 실패·즉시 크래시)의 흔적만 받는 자리. 정상 가동에서는
# 기동 배너 몇 줄로 끝나고, 그래도 무한히 자라지 않게 기동 때 크기 회전한다.
_WORKER_SPAWN_LOG = _REPO / "data" / "observe" / "stock_analysis_worker.spawn.log"
# 런처가 소유하는 로그(서버·워커 spawn·토스 폴러·토스 소비자)의 회전 임계. 넘으면 ``<name>.1`` 로 밀고
# 새 파일로 시작한다 — 지우지 않는다(직전 세대는 항상 남는다).
_LAUNCHER_LOG_MAX_BYTES = 50 * 1024 * 1024
_WORKER_SCRIPT = "scripts/ops/stock_analysis_worker.py"
_TOSS_POLLER_SCRIPT = "scripts/ops/toss_position_poller.py"
_TOSS_POLLER_LOG = _REPO / "data" / "observe" / "toss_position_poller.log"
# 폴러의 후속(원장·자본·표면 재생성)을 도는 무키 소비자. 폴러가 자격증명만 소유하도록
# 분리했기 때문에 이 둘은 **항상 같이** 떠야 한다 — 소비자가 없으면 스냅샷은 갱신되는데
# 자본 원장·데스크 표면이 멈춘다(마커는 durable 하므로 늦게 떠도 밀린 것부터 처리한다).
_TOSS_CONSUMER_SCRIPT = "scripts/ops/toss_snapshot_consumer.py"
_TOSS_CONSUMER_LOG = _REPO / "data" / "observe" / "toss_snapshot_consumer.log"
_DEFAULT_TOSS_ENV = _REPO / "env" / "toss.env"
_DEFAULT_TOSS_SALT = _REPO / "env" / "toss.salt"
_WORKER_HEALTH_WAIT_S = 2.0
_WORKER_STOP_TIMEOUT_S = 5.0
_TOSS_POLLER_STOP_TIMEOUT_S = 5.0
_WORKER_CODE_ROOTS = ("stockbot",)
# 폴러가 실제로 import 하는 것만(thin): 동기화 producer + 마커·경로 계약. 표면 writer 는
# 더 이상 폴러 프로세스에 없다 — 그쪽 소스 변경은 아래 소비자 roots 가 stale 로 잡는다.
_TOSS_POLLER_CODE_ROOTS = (
    _TOSS_POLLER_SCRIPT,
    "scripts/sync_toss_positions.py",
    "stockbot/integrations",
    "stockbot/shared",
    "stockbot/surface/surface_requests.py",
)
# 소비자는 표면 writer·원장·분석 그래프를 통째로 쓴다 → 워커와 같은 범위로 신선도를 본다.
_TOSS_CONSUMER_CODE_ROOTS = (
    _TOSS_CONSUMER_SCRIPT,
    "scripts/refresh_stock_desk.py",
    "stockbot",
)
_DASHBOARD_CODE_ROOTS = ("stockbot",)
_TRADE_ENV = _REPO / "env" / "trade.env"  # 분석 워커·러너 자격증명 — 값 미접근(경로만 전달)

# ── 데이터 봇(트레이드 러너) opt-in 기동 상수(`--with-runner` 전용) ────────────────
# 공식 런처 = 러너 수명 단일 소유자. Windows/macOS/Linux 공통 SSOT 는 restart_bot.py.
_RUNNER_LAUNCHER = "scripts/restart_bot.py"
_RUNNER_PIDFILE = _REPO / ".run" / "trade_runner.pid"  # 그 런처가 쓰는 PID 원장(생사 판정 1차 출처)
_RUNNER_MODULE = "stockbot.app.runner"  # cmdline 신원 토큰 — spawn 아님(런처와 동일 기준)
_RUNNER_ENSURE_LOG = _REPO / "data" / "observe" / "stock_desk_runner_ensure.log"
_PROBE_TIMEOUT_S = 5.0

# 진입 정지 기본값 = 잠금(True). `--with-runner` 로 봇을 띄울 때도 운영자가 화면에서 ON 을 누르기
# 전까지 신규 진입은 잠겨 있어야 한다(파일 계약 = stockbot/risk/kill_switch.py read_pause_active).
_PAUSE_DEFAULT_ACTIVE = True
_PAUSE_DEFAULT_REASON = "auto: app-start default OFF"

# 러너 보장 기동 결정(순수 판정 — 부작용은 호출부).
_RUNNER_ALIVE = "already_running"
_RUNNER_START = "start"
_RUNNER_SKIP_DISABLED = "skip_disabled"
_RUNNER_SKIP_NO_ENV = "skip_no_trade_env"
_RUNNER_SKIP_NO_PAUSE_LOCK = "skip_pause_default_unavailable"


def _port() -> int:
    raw = os.environ.get("DASHBOARD_PORT", "")
    if raw.strip().isdigit():
        return int(raw.strip())
    return _DEFAULT_PORT


def _is_listening(port: int, timeout: float = 0.4) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.settimeout(timeout)
        return sock.connect_ex((_HOST, port)) == 0


@dataclass(frozen=True)
class DashboardRuntimeStatus:
    """Identity and code freshness self-reported by the server currently owning the Desk port."""

    pid: int | None
    stale: bool | None
    owned_root: bool
    reason: str | None = None


def _local_json(port: int, path: str) -> dict | None:
    """Read one localhost JSON endpoint.  No external host, state write or credential access."""
    try:
        request = urllib.request.Request(
            f"http://{_HOST}:{port}{path}", headers={"Accept": "application/json"},
        )
        with urllib.request.urlopen(request, timeout=_LOCAL_STATUS_TIMEOUT_S) as response:
            payload = json.loads(response.read().decode("utf-8"))
        return payload if isinstance(payload, dict) else None
    except (OSError, ValueError, urllib.error.URLError, json.JSONDecodeError):
        return None


def _dashboard_runtime_status(port: int) -> DashboardRuntimeStatus:
    """Compare the exact local port owner's OS start time with the checkout source mtimes.

    Port-open alone is not readiness: a detached server can stay alive after source changes while
    ``desk.html`` is served fresh from disk, producing a new-looking UI over an old API process.
    The light ``/api/dev/status`` root proves checkout ownership.  PID and start time come directly
    from the process listening on the requested localhost port, because ``/api/ops`` performs a full
    process/heartbeat scan and can exceed the launcher's bounded status timeout.  Unknown or
    ambiguous identity always fails closed (never terminate an arbitrary process on the same port).
    """
    dev = _local_json(port, "/api/dev/status")
    root_text = dev.get("root") if isinstance(dev, dict) else None
    try:
        owned_root = isinstance(root_text, str) and Path(root_text).resolve() == _REPO.resolve()
    except OSError:
        owned_root = False
    if not owned_root:
        return DashboardRuntimeStatus(
            None, None, False,
            "9101 서버의 저장소 소유권을 확인하지 못해 자동 재기동하지 않습니다.",
        )
    listeners = _dashboard_listener_pids(port)
    if len(listeners) != 1:
        return DashboardRuntimeStatus(
            None, None, True,
            f"이 저장소의 stockbot.surface.dashboard.app 포트 소유 PID를 하나로 확정하지 못했습니다({listeners}).",
        )
    pid = listeners[0]
    raw_started = process_started_at_utc(pid)
    newest_mtime, newest_file = _newest_dashboard_source()
    if raw_started is None or newest_mtime is None:
        return DashboardRuntimeStatus(
            pid, None, True, "대시보드 OS 기동시각 또는 소스 수정시각을 확인하지 못했습니다.",
        )
    try:
        started_epoch = datetime.fromisoformat(raw_started.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return DashboardRuntimeStatus(pid, None, True, f"대시보드 기동시각 형식 오류({raw_started!r}).")
    stale = newest_mtime > started_epoch
    reason = None
    if stale:
        behind = datetime.fromtimestamp(newest_mtime, UTC) - datetime.fromtimestamp(
            started_epoch, UTC,
        )
        reason = f"기동 후 {newest_file} 소스가 바뀌었습니다(기동보다 {behind} 나중)."
    return DashboardRuntimeStatus(pid, stale, True, reason)


def _stop_stale_dashboard(status: DashboardRuntimeStatus, port: int, *, force: bool = False) -> bool:
    """Stop only the exact stale ``dashboard.app`` process that self-reported on our local port.

    ``force=True``(``--restart``): staleness 게이트만 우회한다 — 소스 mtime 으로는 안 잡히는 변경
    (env 절대경로·설정)도 운영자가 명시 재기동할 수 있게. **신원 검사(owned_root·단일 PID·cmdline)는
    전부 그대로다** — 어떤 모드에서도 이 저장소의 dashboard.app 이 아닌 프로세스에는 신호를 보내지
    않는다.
    """
    pid = status.pid
    if not status.owned_root or pid is None or (status.stale is not True and not force):
        return False
    command = process_cmdline(pid) or ""
    if "stockbot.surface.dashboard.app" not in command:
        print(
            f"stale dashboard PID {pid} identity mismatch — no signal (cmd={command[:160]!r})",
            file=sys.stderr,
        )
        return False
    label = "restart requested" if force and status.stale is not True else "stale"
    print(f"{label} stock desk server (PID={pid}) — loading current code")
    terminate_pid(pid, force=False)
    deadline = time.monotonic() + _DASHBOARD_STOP_TIMEOUT_S
    while time.monotonic() < deadline:
        if not process_alive(pid) and not _is_listening(port):
            return True
        time.sleep(0.1)
    # Re-check identity immediately before escalation; a reused PID must never receive a signal.
    if process_alive(pid) and "stockbot.surface.dashboard.app" in (process_cmdline(pid) or ""):
        terminate_pid(pid, force=True)
    deadline = time.monotonic() + _DASHBOARD_STOP_TIMEOUT_S
    while time.monotonic() < deadline:
        if not _is_listening(port):
            return True
        time.sleep(0.1)
    return False


def _python() -> str:
    # 컷오버 뒤에는 저장소 .venv 인터프리터가 legacy 로 집계된다(README 컷오버 2단계: 읽기 전용
    # 소비자는 legacy 트리 **밖** 인터프리터에서만) — 이 런처를 띄운 바깥 인터프리터를 그대로 쓴다.
    if _legacy_retired()[0]:
        return sys.executable
    return repo_python(_REPO, fallback=sys.executable)


def _rotate_oversize_log(path: Path, max_bytes: int = _LAUNCHER_LOG_MAX_BYTES) -> None:
    """기동 때 크기 회전 — ``<name>`` 이 임계를 넘었으면 ``<name>.1`` 로 밀고 새로 시작한다.

    런처가 여는 로그는 분리 프로세스의 stdout 에 **직접 붙는 fd** 라 실행 중에는 회전할 수
    없다(Windows 는 열린 핸들을 가진 파일을 rename 하지 못한다). 회전할 수 있는 유일한 시점이
    기동 직전이라 여기서 한다. 실패해도 기동은 계속한다 — 로그 정리가 데스크를 막으면 안 된다.
    """
    try:
        if not path.exists() or path.stat().st_size <= max_bytes:
            return
        os.replace(path, path.with_name(path.name + ".1"))
    except OSError as exc:
        print(f"log rotate skipped ({path.name}): {exc!r}", file=sys.stderr)


def _start_detached(port: int) -> None:
    """stockbot.surface.dashboard.app 을 분리 프로세스로 기동(앱 셸이 죽어도 서버 유지). 표면 = 주문 능력 0."""
    _LOG_PATH.parent.mkdir(parents=True, exist_ok=True)
    _rotate_oversize_log(_LOG_PATH)
    env = dict(os.environ)
    env.setdefault("DASHBOARD_PORT", str(port))
    log = open(_LOG_PATH, "ab", buffering=0)  # noqa: SIM115
    log.write(f"\n=== stock_desk server start {time.strftime('%Y-%m-%d %H:%M:%S')} ===\n".encode())
    spawn_detached(
        [_python(), "-m", "stockbot.surface.dashboard.app"],  # surface only — no stockbot.app
        cwd=_REPO, env=env, stdout=log, stderr=log,
    )


def _wait_ready(port: int, timeout: float = _READY_TIMEOUT_S) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if _is_listening(port):
            return True
        time.sleep(0.25)
    return False


@dataclass(frozen=True)
class WorkerRuntimeStatus:
    """Exact checkout ownership and code freshness for the long-lived research worker."""

    running: bool
    pids: tuple[int, ...] = ()
    stale: bool | None = None
    owned_root: bool = False
    reason: str | None = None


def _worker_running() -> bool:
    """Cross-platform: cmdline token match (pgrep -f equivalent via process_probe)."""
    return any(any_cmdline_contains(token) for token in _worker_identity_tokens())


def _worker_identity_tokens() -> tuple[str, ...]:
    """Relative worker argv in POSIX and Windows separator forms (deduplicated)."""
    return tuple(dict.fromkeys((
        _WORKER_SCRIPT,
        _WORKER_SCRIPT.replace("\\", "/"),
        _WORKER_SCRIPT.replace("/", "\\"),
    )))


def _process_cwd(pid: int) -> Path | None:
    """Best-effort cwd used only to avoid signalling a worker from another checkout."""
    try:
        import psutil

        return Path(psutil.Process(pid).cwd()).resolve()
    except Exception:
        return None


def _process_listen_ports(pid: int) -> tuple[int, ...]:
    """Read-only TCP LISTEN ports for one process; access denial stays an honest blank."""
    try:
        import psutil

        rows = psutil.Process(pid).net_connections(kind="tcp")
        return tuple(sorted({
            int(row.laddr.port)
            for row in rows
            if row.status == psutil.CONN_LISTEN and row.laddr
        }))
    except Exception:
        return ()


def _dashboard_listener_pids(port: int) -> tuple[int, ...]:
    """Exact ``stockbot.surface.dashboard.app`` listeners owned by this checkout, excluding venv proxy parents."""
    candidates = set(pids_with_token("stockbot.surface.dashboard.app"))
    return tuple(sorted(
        pid for pid in candidates
        if _process_cwd(pid) == _REPO.resolve()
        and "stockbot.surface.dashboard.app" in (process_cmdline(pid) or "")
        and port in _process_listen_ports(pid)
    ))


def _newest_source(
    roots: tuple[str, ...], *, suffixes: tuple[str, ...],
) -> tuple[float | None, str | None]:
    newest_mtime: float | None = None
    newest_file: str | None = None
    for root in (_REPO / name for name in roots):
        paths = (root,) if root.is_file() else root.rglob("*") if root.is_dir() else ()
        for path in paths:
            if not path.is_file() or path.suffix not in suffixes:
                continue
            if "__pycache__" in path.parts or any(part.startswith(".") for part in path.parts):
                continue
            try:
                mtime = path.stat().st_mtime
            except OSError:
                continue
            if newest_mtime is None or mtime > newest_mtime:
                newest_mtime = mtime
                try:
                    newest_file = path.relative_to(_REPO).as_posix()
                except ValueError:
                    newest_file = str(path)
    return newest_mtime, newest_file


def _newest_dashboard_source() -> tuple[float | None, str | None]:
    return _newest_source(_DASHBOARD_CODE_ROOTS, suffixes=(".py", ".html"))


def _newest_worker_source() -> tuple[float | None, str | None]:
    """Newest Python source imported by the worker (cache/build trees excluded)."""
    return _newest_source(
        (_WORKER_SCRIPT, *_WORKER_CODE_ROOTS), suffixes=(".py",),
    )


def _worker_runtime_status() -> WorkerRuntimeStatus:
    """Identify this checkout's worker and compare OS start time with source mtimes."""
    candidates = sorted({
        pid
        for token in _worker_identity_tokens()
        for pid in pids_with_token(token)
    })
    if not candidates:
        return WorkerRuntimeStatus(False)
    owned = tuple(pid for pid in candidates if _process_cwd(pid) == _REPO.resolve())
    if not owned:
        return WorkerRuntimeStatus(
            True, tuple(candidates), None, False,
            "분석 워커 명령은 보이지만 이 저장소 소유권을 확인하지 못했습니다.",
        )
    started_epochs: list[float] = []
    for pid in owned:
        raw = process_started_at_utc(pid)
        if not raw:
            continue
        try:
            stamp = datetime.fromisoformat(raw)
            started_epochs.append(stamp.timestamp())
        except ValueError:
            continue
    newest_mtime, newest_file = _newest_worker_source()
    if not started_epochs or newest_mtime is None:
        return WorkerRuntimeStatus(
            True, owned, None, True,
            "분석 워커 기동시각 또는 소스 수정시각을 확인하지 못했습니다.",
        )
    # A Windows venv redirector and its real interpreter form one chain.  The oldest member is the
    # conservative import boundary: if source is newer than it, restart the whole exact chain.
    stale = newest_mtime > min(started_epochs)
    reason = (
        f"기동 후 {newest_file} 소스가 바뀌었습니다."
        if stale else None
    )
    return WorkerRuntimeStatus(True, owned, stale, True, reason)


def _stop_stale_worker(status: WorkerRuntimeStatus, *, force: bool = False) -> bool:
    """Stop only the stale worker chain proven to belong to this checkout.

    ``force=True``(``--restart``): staleness 게이트만 우회 — 신원 검사(스크립트 토큰·cwd)는 불변.
    """
    if (
        not status.running or not status.owned_root or not status.pids
        or (status.stale is not True and not force)
    ):
        return False
    targets: list[int] = []
    for pid in status.pids:
        command = (process_cmdline(pid) or "").replace("\\", "/")
        if _WORKER_SCRIPT.replace("\\", "/") not in command or _process_cwd(pid) != _REPO.resolve():
            print(
                f"stale analysis worker PID {pid} identity mismatch — no signal",
                file=sys.stderr,
            )
            return False
        targets.append(pid)
    print(f"stale analysis worker detected (PID={','.join(map(str, targets))}) — loading current code")
    for pid in targets:
        terminate_pid(pid, force=False)
    deadline = time.monotonic() + _WORKER_STOP_TIMEOUT_S
    while time.monotonic() < deadline:
        if all(not process_alive(pid) for pid in targets):
            return True
        time.sleep(0.1)
    for pid in targets:
        command = (process_cmdline(pid) or "").replace("\\", "/")
        if (
            process_alive(pid)
            and _WORKER_SCRIPT.replace("\\", "/") in command
            and _process_cwd(pid) == _REPO.resolve()
        ):
            terminate_pid(pid, force=True)
    deadline = time.monotonic() + _WORKER_STOP_TIMEOUT_S
    while time.monotonic() < deadline:
        if all(not process_alive(pid) for pid in targets):
            return True
        time.sleep(0.1)
    return False


def _ensure_worker(*, force: bool = False) -> bool:
    """워커(연구 기능 + keyless 요청 드레인)를 자동 기동 — 자동매매와 무관하고 주문 경로가 없다.

    🔴 **자격증명 유무로 기동을 막지 않는다**(2026-08-04 KP-3b 수리 · CR-3): 이 워커는 라이브
    분석(quote+DART, creds 필요) **외에** creds 가 전혀 필요 없는 드레인 둘을 소유한다 —
    포트폴리오 편입/제거(목표 원장 단일 writer)와 워치리스트 추가/삭제. 구 코드는 ``env/trade.env``
    가 없으면 워커 자체를 안 띄웠고, 그러면 그 두 요청이 **영원히 PENDING** 으로 남아 사용자에게는
    버튼이 먹통으로 보였다(요청은 저장되는데 아무도 적용하지 않는다). creds 부재는 워커 안에서
    분석 드레인만 건너뛰는 것으로 처리하고(``_analysis_creds_present``), 여기서는 그 사실만 고지한다.

    이중 기동은 cmdline 선검사 + 워커 자신의 배타 락(2중)이 막는다 — 선검사가 OSError 로
    실패해 False 를 돌려줘도 두 번째 프로세스는 락을 못 잡고 즉시 종료한다.
    """
    if _worker_running():
        runtime = _worker_runtime_status()
        if not runtime.running:
            pass  # 선검사 직후 종료된 경합 — 아래에서 새 워커를 기동한다.
        elif runtime.stale is True or (force and runtime.owned_root):
            if not _stop_stale_worker(runtime, force=force):
                print(
                    "stale analysis worker could not be safely stopped — see app System status",
                    file=sys.stderr,
                )
                return False
        else:
            suffix = f" — {runtime.reason}" if runtime.stale is None and runtime.reason else ""
            print(f"analysis worker already running{suffix}")
            return True
    if not _TRADE_ENV.exists():
        print("analysis worker: trade env(자격증명) 없음 → 라이브 종목분석은 불가하지만 "
              "편입/제거·워치리스트 드레인을 위해 기동합니다", file=sys.stderr)
    _WORKER_SPAWN_LOG.parent.mkdir(parents=True, exist_ok=True)
    _rotate_oversize_log(_WORKER_SPAWN_LOG)
    # 워커는 기동 직후 자기 로그(_WORKER_LOG)를 회전 핸들러로 소유한다 — 이 fd 가 받는 것은
    # 그 전에 죽은 경우의 traceback 뿐이다(아래 실패 경로가 그것을 되읽는다).
    log = open(_WORKER_SPAWN_LOG, "ab", buffering=0)  # noqa: SIM115
    log.write(f"\n=== analysis worker spawn {time.strftime('%Y-%m-%d %H:%M:%S')} ===\n".encode())
    proc = spawn_detached(
        [_python(), str((_REPO / _WORKER_SCRIPT).resolve())],
        cwd=_REPO, stdout=log, stderr=log,
    )
    time.sleep(_WORKER_HEALTH_WAIT_S)
    if proc.poll() is not None:
        print(
            f"analysis worker exited during startup (exit={proc.returncode}) — "
            f"see {_WORKER_SPAWN_LOG} / {_WORKER_LOG}",
            file=sys.stderr,
        )
        try:
            for line in _WORKER_SPAWN_LOG.read_text(
                encoding="utf-8", errors="replace",
            ).splitlines()[-20:]:
                print(f"  {line}", file=sys.stderr)
        except OSError:
            pass
        return False
    print("analysis worker started (read-only · quote+DART · portfolio admissions · no order)")
    return True


def _script_identity_tokens(script: str) -> tuple[str, ...]:
    """cmdline 신원 토큰(플랫폼별 경로 구분자 변형 포함) — 토스 폴러·소비자 공통."""
    return tuple(dict.fromkeys((
        script,
        script.replace("\\", "/"),
        script.replace("/", "\\"),
    )))


def _script_running(script: str) -> bool:
    return any(any_cmdline_contains(token) for token in _script_identity_tokens(script))


def _toss_poller_identity_tokens() -> tuple[str, ...]:
    return _script_identity_tokens(_TOSS_POLLER_SCRIPT)


def _toss_poller_running() -> bool:
    return _script_running(_TOSS_POLLER_SCRIPT)


def _toss_consumer_running() -> bool:
    return _script_running(_TOSS_CONSUMER_SCRIPT)


def _toss_credentials_ready() -> bool:
    return _DEFAULT_TOSS_ENV.is_file() and _DEFAULT_TOSS_SALT.is_file()


@dataclass(frozen=True)
class TossPollerRuntimeStatus:
    """Exact checkout ownership and source freshness for a long-lived Toss child process."""

    running: bool
    pids: tuple[int, ...] = ()
    stale: bool | None = None
    owned_root: bool = False
    reason: str | None = None


def _newest_toss_poller_source() -> tuple[float | None, str | None]:
    """Newest Python source imported by the credentialed poller (thin graph — no surface writer)."""
    return _newest_source(_TOSS_POLLER_CODE_ROOTS, suffixes=(".py",))


def _newest_toss_consumer_source() -> tuple[float | None, str | None]:
    """Newest Python source imported by the keyless follow-up consumer, incl. the surface writer."""
    return _newest_source(_TOSS_CONSUMER_CODE_ROOTS, suffixes=(".py",))


def _script_runtime_status(
    script: str,
    newest_source: Callable[[], tuple[float | None, str | None]],
    *,
    label: str,
) -> TossPollerRuntimeStatus:
    """Identify this checkout's child and compare its start time with imported source mtimes."""
    candidates = sorted({
        pid
        for token in _script_identity_tokens(script)
        for pid in pids_with_token(token)
    })
    if not candidates:
        return TossPollerRuntimeStatus(False)
    owned = tuple(pid for pid in candidates if _process_cwd(pid) == _REPO.resolve())
    if not owned:
        return TossPollerRuntimeStatus(
            True, tuple(candidates), None, False,
            f"{label} 명령은 보이지만 이 저장소 소유권을 확인하지 못했습니다.",
        )
    started_epochs: list[float] = []
    for pid in owned:
        raw = process_started_at_utc(pid)
        if not raw:
            continue
        try:
            started_epochs.append(datetime.fromisoformat(raw).timestamp())
        except ValueError:
            continue
    newest_mtime, newest_file = newest_source()
    if not started_epochs or newest_mtime is None:
        return TossPollerRuntimeStatus(
            True, owned, None, True,
            f"{label} 기동시각 또는 소스 수정시각을 확인하지 못했습니다.",
        )
    stale = newest_mtime > min(started_epochs)
    reason = f"기동 후 {newest_file} 소스가 바뀌었습니다." if stale else None
    return TossPollerRuntimeStatus(True, owned, stale, True, reason)


def _toss_poller_runtime_status() -> TossPollerRuntimeStatus:
    return _script_runtime_status(
        _TOSS_POLLER_SCRIPT, _newest_toss_poller_source, label="토스 폴러",
    )


def _toss_consumer_runtime_status() -> TossPollerRuntimeStatus:
    return _script_runtime_status(
        _TOSS_CONSUMER_SCRIPT, _newest_toss_consumer_source, label="토스 소비자",
    )


def _stop_stale_script(
    script: str, status: TossPollerRuntimeStatus, *, label: str, force: bool = False,
) -> bool:
    """Stop only a stale chain proven to belong to this checkout.

    ``force=True``(``--stop``): staleness 게이트만 우회 — 신원 검사(스크립트 토큰·cwd)는 불변.
    """
    if (
        not status.running or not status.owned_root or not status.pids
        or (status.stale is not True and not force)
    ):
        return False
    script_token = script.replace("\\", "/")
    targets: list[int] = []
    for pid in status.pids:
        command = (process_cmdline(pid) or "").replace("\\", "/")
        if script_token not in command or _process_cwd(pid) != _REPO.resolve():
            print(
                f"stale {label} PID {pid} identity mismatch — no signal",
                file=sys.stderr,
            )
            return False
        targets.append(pid)
    print(f"stale {label} detected (PID={','.join(map(str, targets))}) — loading current code")
    for pid in targets:
        terminate_pid(pid, force=False)
    deadline = time.monotonic() + _TOSS_POLLER_STOP_TIMEOUT_S
    while time.monotonic() < deadline:
        if all(not process_alive(pid) for pid in targets):
            return True
        time.sleep(0.1)
    for pid in targets:
        command = (process_cmdline(pid) or "").replace("\\", "/")
        if process_alive(pid) and script_token in command and _process_cwd(pid) == _REPO.resolve():
            terminate_pid(pid, force=True)
    deadline = time.monotonic() + _TOSS_POLLER_STOP_TIMEOUT_S
    while time.monotonic() < deadline:
        if all(not process_alive(pid) for pid in targets):
            return True
        time.sleep(0.1)
    return False


def _stop_stale_toss_poller(status: TossPollerRuntimeStatus, *, force: bool = False) -> bool:
    return _stop_stale_script(_TOSS_POLLER_SCRIPT, status, label="toss poller", force=force)


def _stop_stale_toss_consumer(status: TossPollerRuntimeStatus, *, force: bool = False) -> bool:
    return _stop_stale_script(_TOSS_CONSUMER_SCRIPT, status, label="toss consumer", force=force)


def _ensure_toss_child(
    *,
    label: str,
    argv: list[str],
    log_path: Path,
    running: Callable[[], bool],
    status: Callable[[], TossPollerRuntimeStatus],
    stop: Callable[[TossPollerRuntimeStatus], bool],
    ready_message: str,
) -> bool:
    """Boot one long-lived Toss child, replacing only a proven-stale instance of this checkout."""
    if running():
        runtime = status()
        if not runtime.running:
            pass  # 선검사 직후 종료된 경합 — 아래에서 새로 기동한다.
        elif runtime.stale is True:
            if not stop(runtime):
                print(
                    f"stale {label} could not be safely stopped — see app System status",
                    file=sys.stderr,
                )
                return False
        else:
            suffix = f" — {runtime.reason}" if runtime.stale is None and runtime.reason else ""
            print(f"{label} already running{suffix}")
            return True
    log_path.parent.mkdir(parents=True, exist_ok=True)
    _rotate_oversize_log(log_path)
    log = log_path.open("ab")
    log.write(f"\n=== {label} start {time.strftime('%Y-%m-%d %H:%M:%S')} ===\n".encode())
    proc = spawn_detached(argv, cwd=str(_REPO), stdout=log, stderr=log)
    time.sleep(0.4)
    if proc.poll() is not None:
        print(
            f"{label} exited during startup (exit={proc.returncode}) — see {log_path}",
            file=sys.stderr,
        )
        return False
    print(ready_message)
    return True


def _ensure_toss_poller() -> bool:
    """Start the isolated Toss poller only when dedicated 0600 files already exist."""
    if not _toss_credentials_ready():
        print("toss poller: env/toss.env 또는 salt 없음 → 내 계좌는 NOT_WIRED")
        return True
    return _ensure_toss_child(
        label="toss poller",
        argv=[
            _python(), str(_REPO / _TOSS_POLLER_SCRIPT),
            "--env-file", str(_DEFAULT_TOSS_ENV),
            "--salt-file", str(_DEFAULT_TOSS_SALT),
            "--account-seq", "1",
        ],
        log_path=_TOSS_POLLER_LOG,
        running=_toss_poller_running,
        status=_toss_poller_runtime_status,
        stop=_stop_stale_toss_poller,
        ready_message="toss poller started (GET-only holdings · no order)",
    )


def _ensure_toss_consumer() -> bool:
    """Start the keyless follow-up consumer alongside the poller (same credential gate, no key).

    자격증명이 없으면 스냅샷 자체가 생기지 않으므로 소비자도 띄우지 않는다 — 둘은 한 쌍이다.
    """
    if not _toss_credentials_ready():
        return True
    return _ensure_toss_child(
        label="toss consumer",
        argv=[_python(), str(_REPO / _TOSS_CONSUMER_SCRIPT)],
        log_path=_TOSS_CONSUMER_LOG,
        running=_toss_consumer_running,
        status=_toss_consumer_runtime_status,
        stop=_stop_stale_toss_consumer,
        ready_message="toss consumer started (keyless · ledger·capital·desk refresh)",
    )


# ── 데이터 봇(트레이드 러너) opt-in 기동 ──────────────────────────────────────────
@dataclass(frozen=True)
class RunnerDecision:
    """러너 보장 기동 판정 결과. ``action`` = 위 ``_RUNNER_*`` 상수 중 하나."""

    action: str
    message: str
    problem: bool = False  # True 면 stderr(사유를 정직하게 노출) — 데스크 자체는 계속 뜬다


def decide_runner_action(
    *,
    runner_enabled: bool,
    runner_alive: bool,
    trade_env_exists: bool,
    pause_default_locked: bool,
) -> RunnerDecision:
    """러너를 띄울지 순수 판정(부작용 0 — 프로세스·파일 접근 없음).

    순서에 의미가 있다: ①``--with-runner`` 미지정(=기본)은 어떤 판정보다 앞선다 ②살아있으면
    무조건 no-op (이중 기동 금지 — 위임 런처의 2중 방어보다 먼저 우리가 멈춘다) ③자격증명
    부재는 러너만 건너뛴다(데스크는 계속 뜬다) ④진입 잠금 기본값을 세우지 못했으면 띄우지
    않는다 (잠금 없이 봇을 켜는 것보다 안 켜는 쪽이 안전 방향).
    """
    if not runner_enabled:
        return RunnerDecision(
            _RUNNER_SKIP_DISABLED,
            "trade runner not started (기본 — 데스크 화면의 자동매매 ON 이 기동한다)",
        )
    if runner_alive:
        return RunnerDecision(_RUNNER_ALIVE, "trade runner already running")
    if not trade_env_exists:
        return RunnerDecision(
            _RUNNER_SKIP_NO_ENV,
            "trade runner NOT started — trade env(자격증명) 없음 → 실시간 데이터 수집 불가",
            problem=True,
        )
    if not pause_default_locked:
        return RunnerDecision(
            _RUNNER_SKIP_NO_PAUSE_LOCK,
            "trade runner NOT started — 진입 정지 기본값을 세우지 못했다(잠금 없이 기동하지 않음)",
            problem=True,
        )
    return RunnerDecision(_RUNNER_START, "starting trade runner via " + _RUNNER_LAUNCHER)


def read_pid(pidfile: Path) -> int | None:
    """PID 원장 판독 — 부재·비정형·읽기 실패는 전부 None(지어내지 않는다)."""
    try:
        raw = pidfile.read_text(encoding="utf-8").strip()
    except (OSError, ValueError):
        return None
    try:
        pid = int(raw)
    except ValueError:
        return None
    return pid if pid > 0 else None


def command_is_runner(command: str | None) -> bool:
    """ps 커맨드라인이 정말 러너인가(PID 재사용·탈취 방어 — 런처 ``_pid_ours`` 와 동일 기준)."""
    return bool(command) and _RUNNER_MODULE in (command or "")


def runner_alive(
    pidfile: Path,
    trade_env: Path,
    *,
    ps_lookup: Callable[[int], str | None] | None = None,
    pgrep_lookup: Callable[[Path], bool] | None = None,
) -> bool:
    """러너 생사 판정 — 공식 런처 ``is_running`` + 중복 spawn 거부와 같은 2단 기준.

    ① PID 원장의 PID 가 살아 있고 그 argv 가 러너인가(죽은 PID 는 cmdline 이 없다).
    ② PID 파일이 유실된 경우까지 잡는 2차 확인(모듈+env cmdline 토큰).
    두 조회 모두 주입 가능(테스트는 실제 프로세스를 띄우지 않는다).
    """
    ps_lookup = ps_lookup or _ps_command
    pgrep_lookup = pgrep_lookup or _pgrep_runner
    pid = read_pid(pidfile)
    if pid is not None and command_is_runner(ps_lookup(pid)):
        return True
    return pgrep_lookup(trade_env)


def ensure_entry_pause_default(path: Path, *, now_iso: str | None = None) -> str:
    """진입 정지 파일이 **없을 때만** 기본 OFF(active=true)로 생성. 반환 = created | preserved.

    배타 생성(임시파일 완전 기록 → ``os.link``)이라 ①대시보드 토글과 경합해도 기존 파일을 덮지
    않고 ②reader 가 부분 파일을 보지 않는다. 손상 파일도 '존재'이므로 건드리지 않는다(손상은
    리더가 보수적으로 paused 로 읽고 화면에 드러난다).
    """
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        return "preserved"
    payload = {
        "active": _PAUSE_DEFAULT_ACTIVE,
        "reason": _PAUSE_DEFAULT_REASON,
        "at": now_iso or datetime.now(UTC).isoformat(),
    }
    tmp = path.with_name(f"{path.name}.desk-init.{os.getpid()}.tmp")
    try:
        tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        try:
            os.link(tmp, path)
        except FileExistsError:  # 경합 — 상대가 먼저 만들었다. 덮지 않는다.
            return "preserved"
    finally:
        tmp.unlink(missing_ok=True)
    return "created"


def _trade_env() -> Path:
    """러너 자격증명 파일 경로 — 공식 런처와 같은 해석(``TRADE_ENV`` 오버라이드 → 기본)."""
    raw = os.environ.get("TRADE_ENV", "").strip()
    return Path(raw) if raw else _TRADE_ENV


def _ps_command(pid: int) -> str | None:
    """PID 의 커맨드라인(조회 전용). 죽었거나 조회 실패면 None."""
    return process_cmdline(int(pid))


def _pgrep_runner(trade_env: Path) -> bool:
    """PID 원장이 유실된 경우의 2차 확인 — 공식 런처의 중복 spawn 거부와 동일 패턴(조회 전용)."""
    env_s = str(trade_env)
    if any_cmdline_contains(_RUNNER_MODULE) and any_cmdline_contains(env_s):
        return True
    alt = env_s.replace("\\", "/")
    return bool(
        alt != env_s
        and any_cmdline_contains(_RUNNER_MODULE)
        and any_cmdline_contains(alt)
    )


def _append_ensure_log(text: str) -> None:
    """판정 사유를 durable 로그에 남긴다 — 앱(.app)에서 띄우면 stdout 이 어디에도 보이지 않으므로,
    "왜 봇이 안 떴나"를 화면 밖에서도 확인할 수 있어야 한다(조용한 실패 금지)."""
    try:
        _RUNNER_ENSURE_LOG.parent.mkdir(parents=True, exist_ok=True)
        with open(_RUNNER_ENSURE_LOG, "a", encoding="utf-8") as fh:
            fh.write(f"{time.strftime('%Y-%m-%d %H:%M:%S')} {text}\n")
    except OSError as exc:  # 로그 실패가 기동 판정을 죽이지 않는다(사유는 stderr 로)
        print(f"runner ensure log write failed: {exc!r}", file=sys.stderr)


def delegate_runner_start(trade_env: Path) -> None:
    """공식 런처에 기동을 위임(분리 세션·비대기 — 앱 로딩을 막지 않는다).

    ``DISCORD_ENV`` 를 파일이 아닌 경로로 주면 그 런처는 discord 표면을 건너뛴다(문서화된 동작:
    "env 파일 없음 → 건너뜀"). 이 경로가 보장하는 것은 **데이터 봇**이고, 외부 표면(discord
    게이트웨이 접속·브리핑 발송)은 대표님이 별도로 켜는 채널이라 여기서 띄우지 않는다.

    호출자 2곳(둘 다 이 함수를 부를 뿐 러너 모듈을 직접 spawn 하지 않는다 — 위임 1곳 계약):
      ① :func:`_ensure_runner` — 앱 기동 ``--with-runner`` opt-in.
      ② W9 러너 워치독 슬롯(``scripts/ops/stock_analysis_worker.py``) — 가동 요구 창에서 러너가
         죽어 있을 때의 자동 재기동. 그 슬롯도 종료 능력은 없다(기동 위임뿐).
    """
    _RUNNER_ENSURE_LOG.parent.mkdir(parents=True, exist_ok=True)
    log = open(_RUNNER_ENSURE_LOG, "ab", buffering=0)  # noqa: SIM115
    log.write(f"\n=== runner ensure {time.strftime('%Y-%m-%d %H:%M:%S')} ===\n".encode())
    env = dict(os.environ)
    env["TRADE_ENV"] = str(trade_env)
    env["DISCORD_ENV"] = os.devnull  # 표면은 이 경로에서 기동하지 않는다(위 도크스트링)
    # argv 리터럴에 restart_bot 토큰이 보여야 정적 가드가 위임 1곳을 확인한다.
    spawn_detached(
        [_python(), _RUNNER_LAUNCHER, "start"],
        cwd=_REPO, env=env, stdout=log, stderr=log,
    )


def _ensure_runner(*, enabled: bool) -> RunnerDecision:
    """데이터 봇 opt-in 기동(`--with-runner`). 실패해도 데스크는 계속 뜬다(반환값은 보고·테스트용)."""
    if not enabled:
        decision = decide_runner_action(
            runner_enabled=False, runner_alive=False,
            trade_env_exists=False, pause_default_locked=False,
        )
        print(decision.message)
        return decision

    trade_env = _trade_env()
    pause_file = _REPO / entry_pause_path()  # 상대 기본이면 저장소 기준, 절대 오버라이드면 그대로
    try:
        pause_state = ensure_entry_pause_default(pause_file)
        pause_locked = True
    except OSError as exc:
        print(f"entry pause default write failed: {exc!r}", file=sys.stderr)
        pause_state, pause_locked = "failed", False

    decision = decide_runner_action(
        runner_enabled=True,
        runner_alive=runner_alive(_RUNNER_PIDFILE, trade_env),
        trade_env_exists=trade_env.is_file(),
        pause_default_locked=pause_locked,
    )
    if pause_state == "created":
        print(f"entry pause default written (신규 진입 잠금 · 자동매매 OFF): {pause_file}")
    elif pause_state == "preserved":
        print(f"entry pause state preserved (운영자의 마지막 선택 유지): {pause_file}")
    print(decision.message, file=sys.stderr if decision.problem else sys.stdout)
    _append_ensure_log(f"pause={pause_state} decision={decision.action} — {decision.message}")
    if decision.action == _RUNNER_START:
        delegate_runner_start(trade_env)
        print(f"runner start delegated — 결과 로그: {_RUNNER_ENSURE_LOG}")
    return decision


def ensure(port: int, *, with_runner: bool = False, force_restart: bool = False) -> int:
    """데스크 서버 + 분석 워커 보장 기동. 러너는 명시 opt-in 일 때만(기본 = 미기동).

    ``force_restart``(``--restart``): 살아 있는 대시보드·분석 워커를 **staleness 무관** 안전
    식별 후 교체한다 — 소스 mtime 으로 안 잡히는 변경(env·설정) 반영용. 신원 검사는 그대로이며
    러너는 여기서 절대 죽이지 않는다(계약 4 — 러너 수명 = 화면 ON/OFF 토글 소유).
    """
    listening = _is_listening(port)
    if listening:
        runtime = _dashboard_runtime_status(port)
        if runtime.stale is True or (force_restart and runtime.owned_root):
            if not _stop_stale_dashboard(runtime, port, force=force_restart):
                print(
                    "stale stock desk server could not be safely stopped — see app System status",
                    file=sys.stderr,
                )
                return 1
            listening = False
        elif runtime.stale is None:
            print(f"stock desk code freshness unknown — {runtime.reason}", file=sys.stderr)
    if listening:
        print(f"stock desk server already up on {_HOST}:{port}")
    else:
        print(f"starting stock desk server on {_HOST}:{port} (read-only)…")
        _start_detached(port)
        if not _wait_ready(port):
            print(f"server did not become ready within {_READY_TIMEOUT_S:.0f}s — see {_LOG_PATH}",
                  file=sys.stderr)
            return 1
        print(f"ready: http://{_HOST}:{port}/desk")
    retired, why = _legacy_retired()
    if retired:
        # 컷오버 뒤(rust-authority.v1 · runtime.sqlite · execution.sqlite 중 하나라도 있음) 분석 워커와
        # legacy 러너는 되살리지 않는다 — 재부팅 뒤 구 daemon 자동 기동 = PLATFORM-100 95 FAIL, 그리고
        # 워커가 떠 있으면 `stockctl start` 가 legacy_daemon_detected 로 거부한다(README 컷오버 1단계).
        print(f"legacy authority retired ({why}) — analysis worker and legacy runner are not started")
        _append_ensure_log(f"ensure: worker/runner skipped — legacy authority retired ({why})")
    elif not _ensure_worker(force=force_restart):  # 연구 기능(분석) — 계정없는 quote + DART
        return 1
    _ensure_toss_poller()  # 토스 조회 폴러(자격증명 단독 소유) — 키 파일 없으면 no-op
    _ensure_toss_consumer()  # 그 스냅샷의 무키 후속(원장·자본·표면) — 폴러와 한 쌍
    if not retired:
        _ensure_runner(enabled=with_runner)  # 데이터 봇 — 기본 미기동(화면 ON 토글이 소유)
    return 0


def _legacy_retired() -> tuple[bool, str]:
    """Rust 권한이 선택됐는지 — 판독 불가도 '선택됨'(안전측: legacy daemon 을 띄우지 않는다)."""
    try:
        return (True, "rust authority selected") if rust_selected() else (False, "")
    except (AuthorityProbeError, LegacyAuthorityRetired) as exc:
        return True, f"authority probe failed closed: {type(exc).__name__}"


def stop(port: int) -> int:
    """데스크 백엔드(대시보드 서버·분석 워커·토스 폴러·토스 소비자)를 내린다 — ``--ensure`` 의 역.

    커맨더센터 '대시보드 끄기' 위임 경로(2026-09-05). 종료 대상은 ``--restart`` 와 같은 안전
    신원 식별(저장소 소유·cmdline·cwd)을 통과한 프로세스뿐이고, **러너(자동매매)는 어떤 경우에도
    건드리지 않는다**(계약 4 — 러너 수명 = ``/api/control/bot`` 토글 소유). 신원을 확정하지 못한
    프로세스는 사유를 내고 그대로 둔다(남의 프로세스에 신호를 보내지 않는다).
    """
    rc = 0
    if _is_listening(port):
        runtime = _dashboard_runtime_status(port)
        if not runtime.owned_root or runtime.pid is None:
            print(f"stock desk server on :{port} 신원 미확정 — 건드리지 않음 ({runtime.reason})",
                  file=sys.stderr)
            rc = 1
        elif _stop_stale_dashboard(runtime, port, force=True):
            print("stock desk server stopped")
        else:
            print("stock desk server did not stop in time", file=sys.stderr)
            rc = 1
    else:
        print(f"stock desk server not running on :{port}")
    if _worker_running():
        worker = _worker_runtime_status()
        if not worker.running:
            print("analysis worker already gone")
        elif _stop_stale_worker(worker, force=True):
            print("analysis worker stopped")
        else:
            print(f"analysis worker 신원 미확정 — 건드리지 않음 ({worker.reason})", file=sys.stderr)
            rc = 1
    else:
        print("analysis worker not running")
    if _toss_poller_running():
        poller = _toss_poller_runtime_status()
        if not poller.running:
            print("toss poller already gone")
        elif _stop_stale_toss_poller(poller, force=True):
            print("toss poller stopped")
        else:
            print(f"toss poller 신원 미확정 — 건드리지 않음 ({poller.reason})", file=sys.stderr)
            rc = 1
    else:
        print("toss poller not running")
    if _toss_consumer_running():
        consumer = _toss_consumer_runtime_status()
        if not consumer.running:
            print("toss consumer already gone")
        elif _stop_stale_toss_consumer(consumer, force=True):
            print("toss consumer stopped")
        else:
            print(f"toss consumer 신원 미확정 — 건드리지 않음 ({consumer.reason})", file=sys.stderr)
            rc = 1
    else:
        print("toss consumer not running")
    print("runner untouched — 자동매매 수명은 /api/control/bot 토글이 소유합니다")
    return rc


def foreground(port: int) -> int:
    env = dict(os.environ)
    env.setdefault("DASHBOARD_PORT", str(port))
    return subprocess.call([_python(), "-m", "stockbot.surface.dashboard.app"], cwd=str(_REPO), env=env)


def _last_toggle_left_entries_open(pause_file: Path) -> tuple[bool, str]:
    """``entry_pause.json`` 판독(런처 전용·주문 능력 0 — ``trade.risk`` 를 import 하지 않는다).

    (열림 여부, 사유). 부재 = 운영자가 켠 기록 없음 → 닫힘. 손상·비-bool = 잠김으로 본다(fail-safe —
    ``trade/risk/kill_switch.read_pause_active`` 와 같은 방향). active False 만 열림.
    """
    if not pause_file.exists():
        return False, "운영자가 자동매매를 켠 기록(entry_pause.json)이 없습니다"
    state = read_json_state(pause_file)
    if state is JsonStateRead.UNREADABLE or not isinstance(state, dict):
        return False, "토글 기록이 손상돼 잠김으로 봅니다"
    active = state.get("active")
    if not isinstance(active, bool):
        return False, "토글 기록의 active 가 bool 이 아니라 잠김으로 봅니다"
    return (not active), ("마지막 토글이 ON(진입 개방)" if not active else "마지막 토글이 OFF(진입 잠금)")


def boot(port: int) -> int:
    """로그온 자동 기동(owner 2026-09-07 승인 — 09-07 08:26 PC 종료로 국장 세션이 통째로 비었던 실사고).

    데스크(대시보드·워커·토스 폴러)는 항상 보장하고, **러너는 운영자의 마지막 토글이 ON 이었을 때만**
    올린다. 그 의도의 영속 원장 = ``entry_pause.json``(데스크 ON = 진입 개방(active False) · OFF =
    진입 잠금(active True)). 파일 부재 = 운영자가 한 번도 켠 적 없음 = 안 올린다(안전 방향). 손상 =
    ``read_pause_active`` 가 잠김으로 읽어 역시 안 올린다. 별도 intent 파일을 만들지 않는 이유 = 같은
    사실의 두 번째 출처를 두지 않기 위해서다.
    """
    rc = ensure(port, with_runner=False)
    if rc != 0:
        return rc
    retired, why = _legacy_retired()
    if retired:
        print(f"boot: 러너 미기동 — legacy 권한 은퇴({why}); Rust 스택은 stockctl 이 소유")
        _append_ensure_log(f"boot: runner skipped — legacy authority retired ({why})")
        return 0
    pause_file = _REPO / entry_pause_path()
    open_, why = _last_toggle_left_entries_open(pause_file)
    if not open_:
        print(f"boot: 러너 미기동 — {why}")
        _append_ensure_log(f"boot: runner skipped — {why}")
        return 0
    print(f"boot: {why} — 러너를 올립니다")
    _append_ensure_log(f"boot: {why} — ensuring runner")
    _ensure_runner(enabled=True)
    return 0


def main(argv: list[str] | None = None) -> int:
    configure_utf8_stdio()
    p = argparse.ArgumentParser(
        description="STOCK DESK 로컬 백엔드 보장 기동(자동매매 러너는 화면 ON 토글이 소유)")
    p.add_argument("--ensure", action="store_true",
                   help="이미 떠 있으면 즉시 종료, 없으면 백그라운드 기동 후 준비 대기")
    p.add_argument("--with-runner", action="store_true",
                   help="데이터 봇(트레이드 러너)까지 함께 보장 기동(명시 opt-in — 신규 진입은 잠금)")
    p.add_argument("--no-runner", action="store_true",
                   help="하위호환 no-op — 러너 미기동이 이제 기본값이다(구 호출부 보호용)")
    p.add_argument("--restart", action="store_true",
                   help="살아 있는 대시보드·분석 워커를 staleness 무관 안전 교체(env/설정 반영용 — "
                        "러너는 건드리지 않음). --ensure 를 함의한다")
    p.add_argument("--boot", action="store_true",
                   help="로그온 자동 기동: 데스크 보장 + 마지막 토글이 ON(진입 개방)이었으면 러너까지")
    p.add_argument("--toss-only", action="store_true",
                   help="토스 조회 폴러·스냅샷 소비자만 보장 기동(대시보드 9101 없음) — 새 Rust 데스크(9120)의 "
                        "계좌 페이지가 읽는 실계좌 스냅샷·손익 표본 생산자만 남긴다(2026-09-28 대표님: 구 데스크 퇴역)")
    p.add_argument("--stop", action="store_true",
                   help="대시보드 서버·분석 워커·토스 폴러를 안전 신원 식별로 내린다(러너 무접촉 — "
                        "커맨더센터 '대시보드 끄기' 위임 경로)")
    args = p.parse_args(argv)
    port = _port()
    if args.stop:
        return stop(port)
    # Retired (owner, 2026-09-28): the Rust desk (9120) replaced the dashboard (9101) and stock-broker-view (under
    # stockctl) replaced the Toss poller/consumer. Nothing here starts any more — a launch from anywhere (another
    # session, an old shortcut) would put an interpreter of this repository back on the machine, which the Rust
    # runner's cutover inventory refuses as a legacy daemon (2026-09-29 01:25: its boot was refused that way).
    print("stock_desk: retired — the Rust desk (9120) and stock-broker-view replace it; only --stop is served")
    return 0
    if args.toss_only:
        _ensure_toss_poller()
        _ensure_toss_consumer()
        return 0
    if args.boot:
        return boot(port)
    # 하위호환: 구 호출부의 `--no-runner` 는 기본값과 같은 뜻이라 무시한다. 두 플래그가 함께
    # 오면 안전 방향(미기동)이 이긴다 — 의도가 상충할 때 봇을 켜지 않는 쪽이 보수적이다.
    with_runner = args.with_runner and not args.no_runner
    if args.ensure or args.restart:
        return ensure(port, with_runner=with_runner, force_restart=args.restart)
    return foreground(port)


if __name__ == "__main__":
    raise SystemExit(main())
