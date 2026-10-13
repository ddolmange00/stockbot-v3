#!/usr/bin/env python3
"""수집기 단독 감독 — 러너(stockctl) 없이 ``stock-stream`` 하나만 띄워 데스크 실시간 분봉·호가를 살린다.

    <python> scripts/ops/collector_standalone.py [--state-dir C:/stock/state] \\
        [--stockctl-config C:/stock/deploy/stockctl.toml] [--child collector|broker_view] [--log …]

왜: 데스크가 종목을 열면 ``ui_demand.v1`` 을 내고, 수집기의 live watch 가 그 종목의 오늘 분봉·형성 중 봉·호가를
``live_view.v2.sqlite`` 에 채운다(`rust/stock-stream/src/collector.rs` "The desk"; v2 = 국장 10단계 호가, 2026-10-08 — 옛
``live_view.v1.sqlite`` 는 읽히지 않고 남는다). 수집기는 stockctl 의 자식이라
러너를 내린 동안(Shadow 전, 대표님 2026-10-06 단독 기동 승인)에는 이 길이 끊긴다. stockctl 에는 수집기만 띄우는
명령이 없다.

하는 일:

1. 인자 = ``stockctl deploy init`` 이 만든 ``stockctl.toml`` 의 ``[collector]`` exe·args 그대로(손으로 옮겨 적지
   않는다 — 재배포가 바꾸면 따라간다). 첫 인자 = 상태 폴더(stockctl 이 자식을 띄우는 방식). ``--rest-tape`` 와
   그것 없이는 수집기가 거부하는 값 붙은 인자(``--ranks <목록>``, ``--tape-keys <n>``)를 뺀다: 테이프는 러너의
   ``bars_rest`` 이고 러너 수요(``hot_demand.v1``)가 없으면 대상도 없다. env 파일은 경로만
   넘기고 이 스크립트는 읽지 않는다(수집기 자신이 ``KIS_QUOTE_*`` 우선·계좌 변수 거부로 주문 불능을 지킨다).
2. 수집기는 stdin 이 닫히면(감독자 없음) 정리하고 끝난다. 그래서 stdin 파이프를 쥐고, 60초마다
   ``{"request":"HEALTH"}`` 를 보내며, stdout·stderr 를 로그에 시각과 함께 적는다. 이 프로세스가 죽으면 파이프가
   닫혀 수집기도 열린 초를 닫고 커밋한 뒤 끝난다.
3. **stockctl 이 돌면 물러난다.** stockctl 은 자기가 기록한 수집기만 거두므로, 둘이 같이 돌면 웹소켓 세션과 lake
   writer 가 둘이 된다. ``stockctl.owner.json`` 의 pid 가 살아 있는 stockctl.exe 면(감독 중 — `health`·`deploy init` 같은
   단발 명령은 아니다) 수집기에 ``STOP`` 을 보내고(120초 뒤 강제 종료) stockctl 이
   사라질 때까지 기다린다. 시작 때 다른 ``stock-stream.exe`` 가 이미 돌면 띄우지 않는다.
4. 수집기가 끝나면 다시 띄운다 — 10초부터 두 배씩 최대 5분. 10분 동안 5번 끝나면 30분 쉰다.

5. 끄기 = 상태 폴더에 ``collector-standalone.stop`` 을 만든다(``register-collector-standalone.ps1 -Stop``): 수집기에
   ``STOP`` 을 보내고 파일을 지우고 끝난다. 예약 작업 종료는 stock-launch·cmd 만 끝내고 이 프로세스는 남는다
   (2026-10-06 실측) — 이 프로세스가 죽으면 파이프가 닫혀 수집기는 정리 종료한다.

6. ``--child broker_view`` = 같은 방식으로 토스 계좌 읽기(``stock-broker-view``, stockctl ``[broker_view]`` 인자 그대로,
   빼는 인자 없음 — 읽기 전용, 주문 0). 러너를 내린 동안 데스크 계좌 화면의 토스 관측이 멈추지 않게 한다(10-04 22:49
   이후 STALE, 2026-10-06 점검). 정지 파일 ``broker-view-standalone.stop`` · 로그 ``broker-view-standalone.log``.

종료코드: 0 = 정지 파일로 끝남 · 1 = 설정 파일·인자 문제.
판단 권한 0 · 주문 능력 0 · 예약 작업을 등록하지 않는다(등록 = ``C:/stock/bin/register-collector-standalone.ps1``).
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import threading
import time
import tomllib
from collections import deque
from datetime import datetime
from pathlib import Path
from typing import NamedTuple

HEALTH_EVERY_S = 60
POLL_S = 5
STOP_GRACE_S = 120
BACKOFF_FIRST_S = 10
BACKOFF_MAX_S = 300
FLAP_WINDOW_S = 600
FLAP_COUNT = 5
FLAP_REST_S = 1800
LOG_MAX_BYTES = 64 * 1024 * 1024
LOG_KEEP = 3
REPEAT_QUIET_S = 600


class Child(NamedTuple):
    """stockctl 이 띄우는 비-§1 자식 하나: ``stockctl.toml`` 의 절, 프로세스 이름, 빼는 인자, 로그·정지 파일 이름,
    값과 함께 빼는 인자(``--ranks <목록>`` 처럼 바로 뒤 값까지)."""

    section: str
    image: str
    dropped: tuple[str, ...]
    name: str
    dropped_with_value: tuple[str, ...] = ()


CHILDREN = {
    # ``--ranks``·``--tape-keys`` 는 REST 테이프 위에서만 돈다 — 테이프를 빼면 수집기가 그 둘을 거부한다.
    "collector": Child(
        "collector", "stock-stream.exe", ("--rest-tape",), "collector", ("--ranks", "--tape-keys")
    ),
    "broker_view": Child("broker_view", "stock-broker-view.exe", (), "broker-view"),
}


class Log:
    """시각 붙인 줄 로그, 크기 넘으면 돌린다(``.1`` ~ ``.{LOG_KEEP}``)."""

    def __init__(self, path: Path) -> None:
        self.path = path
        self.lock = threading.Lock()
        path.parent.mkdir(parents=True, exist_ok=True)

    def write(self, line: str) -> None:
        stamp = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
        with self.lock:
            try:
                if self.path.exists() and self.path.stat().st_size >= LOG_MAX_BYTES:
                    for i in range(LOG_KEEP, 0, -1):
                        older = self.path.with_name(f"{self.path.name}.{i}")
                        newer = (
                            self.path.with_name(f"{self.path.name}.{i - 1}") if i > 1 else self.path
                        )
                        if newer.exists():
                            newer.replace(older)
                with self.path.open("a", encoding="utf-8") as fh:
                    fh.write(f"{stamp} {line.rstrip()}\n")
            except OSError as error:
                print(f"{stamp} log write failed: {error}: {line.rstrip()}", file=sys.stderr)


def child_command(config: Path, state_dir: Path, child: Child) -> list[str]:
    with config.open("rb") as fh:
        doc = tomllib.load(fh)
    section = doc.get(child.section)
    if (
        not isinstance(section, dict)
        or not section.get("exe")
        or not isinstance(section.get("args"), list)
    ):
        raise SystemExit(f"{config}: [{child.section}] exe/args 가 없다")
    args = stripped_args([str(a) for a in section["args"]], child)
    return [str(section["exe"]), str(state_dir), *args]


def stripped_args(args: list[str], child: Child) -> list[str]:
    """``args`` 에서 ``child.dropped`` 를, ``child.dropped_with_value`` 는 바로 뒤 값과 함께 뺀다."""
    kept: list[str] = []
    skip_value = False
    for arg in args:
        if skip_value:
            skip_value = False
            continue
        if arg in child.dropped:
            continue
        if arg in child.dropped_with_value:
            skip_value = True
            continue
        kept.append(arg)
    return kept


def running(image: str, pid: int | None = None) -> list[int]:
    """그 이름(과 pid)의 프로세스 pid 들(tasklist CSV)."""
    filters = ["/FI", f"IMAGENAME eq {image}"]
    if pid is not None:
        filters += ["/FI", f"PID eq {pid}"]
    out = subprocess.run(
        ["tasklist", *filters, "/FO", "CSV", "/NH"],
        capture_output=True,
        creationflags=subprocess.CREATE_NO_WINDOW,
    ).stdout.decode("ascii", "replace")  # 콘솔 코드페이지(cp949) 안내문 — 이미지 이름·pid 는 ASCII
    pids = []
    for row in out.splitlines():
        cells = [c.strip('"') for c in row.split('","')]
        if len(cells) > 1 and cells[0].lower() == image.lower() and cells[1].isdigit():
            pids.append(int(cells[1]))
    return pids


def stockctl_supervising(state_dir: Path) -> bool:
    """``stockctl start`` 가 이 상태 폴더를 쥐고 있나 — owner 기록의 pid 가 살아 있는 stockctl.exe 인가.

    이름만 보지 않는다: 감시기의 ``stockctl health``·아침 ``stockctl deploy init`` 도 stockctl.exe 다.
    """
    try:
        pid = int(
            json.loads((state_dir / "stockctl.owner.json").read_text(encoding="utf-8"))["pid"]
        )
    except (OSError, ValueError, KeyError, TypeError):
        return False
    return bool(running("stockctl.exe", pid))


def pump(stream, log: Log, tag: str) -> None:
    """줄을 로그에 옮긴다. 시각을 뺀 내용이 같은 줄은 ``REPEAT_QUIET_S`` 안에 한 번만(러너가 남긴 지난 수요의
    거래소 미상 종목이 2초마다 같은 ERROR 를 낸다 — 2026-10-06 실측). stdout 스냅숏은 커밋마다 나오므로 상태
    (lifecycle·collector_state·fault)가 바뀔 때와 ``HEALTH_EVERY_S`` 마다만 적는다."""
    seen: dict[str, float] = {}
    last_snapshot = (None, -float(HEALTH_EVERY_S))
    for raw in iter(stream.readline, b""):
        line = raw.decode("utf-8", "replace")
        now = time.monotonic()
        if tag == "out" and line.startswith("{"):
            try:
                doc = json.loads(line)
                state = (
                    doc.get("lifecycle_state"),
                    doc.get("collector_state"),
                    str(doc.get("fault")),
                )
            except ValueError:
                state = None
            if (
                state is not None
                and state == last_snapshot[0]
                and now - last_snapshot[1] < HEALTH_EVERY_S
            ):
                continue
            last_snapshot = (state, now)
            log.write(f"[{tag}] {line}")
            continue
        head, _, rest = line.partition(" ")
        key = rest if head[:1].isdigit() else line
        if now - seen.get(key, -REPEAT_QUIET_S) < REPEAT_QUIET_S:
            continue
        if len(seen) > 10_000:
            seen.clear()
        seen[key] = now
        log.write(f"[{tag}] {line}")


def send(proc: subprocess.Popen, request: str) -> bool:
    try:
        proc.stdin.write(f'{{"request":"{request}"}}\n'.encode())
        proc.stdin.flush()
        return True
    except OSError:
        return False


def stop(proc: subprocess.Popen, log: Log, why: str, name: str) -> None:
    log.write(f"stop {name} pid {proc.pid}: {why}")
    send(proc, "STOP")
    try:
        code = proc.wait(timeout=STOP_GRACE_S)
        log.write(f"{name} exited {code} after STOP")
    except subprocess.TimeoutExpired:
        proc.kill()
        log.write(f"{name} did not stop in {STOP_GRACE_S} s - killed")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--state-dir", type=Path, default=Path("C:/stock/state"))
    parser.add_argument(
        "--stockctl-config", type=Path, default=Path("C:/stock/deploy/stockctl.toml")
    )
    parser.add_argument("--child", choices=sorted(CHILDREN), default="collector")
    parser.add_argument(
        "--log", type=Path, default=None, help="기본 C:/stock/logs/<이름>-standalone.log"
    )
    opts = parser.parse_args(argv)
    child = CHILDREN[opts.child]

    log = Log(opts.log or Path(f"C:/stock/logs/{child.name}-standalone.log"))
    try:
        command = child_command(opts.stockctl_config, opts.state_dir, child)
    except (OSError, tomllib.TOMLDecodeError) as error:
        log.write(f"config unreadable: {error}")
        return 1
    log.write(
        f"supervisor pid {os.getpid()} up; {child.name} = {command[0]} (args from {opts.stockctl_config} [{child.section}], minus {child.dropped} and {child.dropped_with_value} with their values)"
    )

    stop_file = opts.state_dir / f"{child.name}-standalone.stop"

    def stop_requested() -> bool:
        if not stop_file.exists():
            return False
        stop_file.unlink(missing_ok=True)
        log.write(f"{stop_file} found - supervisor exits")
        return True

    def rest(seconds: float) -> bool:
        """``seconds`` 동안 쉰다; 그 사이 정지 파일이 생기면 True."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if stop_requested():
                return True
            time.sleep(min(POLL_S, max(0.0, end - time.monotonic())))
        return False

    exits: deque[float] = deque()
    backoff = BACKOFF_FIRST_S
    while True:
        if stop_requested():
            return 0
        if stockctl_supervising(opts.state_dir):
            log.write(f"stockctl is running - it owns the {child.name}; waiting")
            while stockctl_supervising(opts.state_dir):
                if rest(30):
                    return 0
            log.write("stockctl gone")
        others = running(child.image)
        if others:
            log.write(
                f"another {child.image} is running ({others}) - not starting a second; retry in 60 s"
            )
            if rest(60):
                return 0
            continue

        proc = subprocess.Popen(
            command,
            cwd=str(opts.state_dir),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        log.write(f"{child.name} started pid {proc.pid}")
        threading.Thread(target=pump, args=(proc.stdout, log, "out"), daemon=True).start()
        threading.Thread(target=pump, args=(proc.stderr, log, "err"), daemon=True).start()
        started = time.monotonic()
        last_health = 0.0
        while proc.poll() is None:
            if stockctl_supervising(opts.state_dir):
                stop(proc, log, "stockctl started", child.name)
                break
            if stop_requested():
                stop(proc, log, "stop file", child.name)
                return 0
            if time.monotonic() - last_health >= HEALTH_EVERY_S:
                send(proc, "HEALTH")
                last_health = time.monotonic()
            time.sleep(POLL_S)
        code = proc.wait()
        log.write(f"{child.name} pid {proc.pid} ended with {code}")
        if stockctl_supervising(opts.state_dir):
            continue

        now = time.monotonic()
        if now - started > BACKOFF_MAX_S:
            backoff = BACKOFF_FIRST_S
        exits.append(now)
        while exits and now - exits[0] > FLAP_WINDOW_S:
            exits.popleft()
        if len(exits) >= FLAP_COUNT:
            log.write(f"{len(exits)} exits in {FLAP_WINDOW_S} s - resting {FLAP_REST_S} s")
            exits.clear()
            if rest(FLAP_REST_S):
                return 0
            backoff = BACKOFF_FIRST_S
            continue
        log.write(f"restart in {backoff} s")
        if rest(backoff):
            return 0
        backoff = min(backoff * 2, BACKOFF_MAX_S)


if __name__ == "__main__":
    sys.exit(main())
