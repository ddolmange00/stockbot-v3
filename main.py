"""STOCKBOT V3 manual launcher.

Running this file starts the two long-lived application processes the operator needs:
Discord UI/commands and the trader loop. launchd remains disabled; this is the manual entrypoint.
"""
from __future__ import annotations

import argparse
import subprocess
import sys
import time
from collections.abc import Sequence


def build_child_commands(*, python: str = sys.executable) -> list[list[str]]:
    """Return the child commands for the app launcher.

    Defaults live inside each module: ``v3_discord.main`` uses env/discord.env and
    ``v3_trader.main`` uses env/trader.paper.env with paper execution as the trader default.
    """
    return [
        [python, "-m", "v3_discord.main"],
        [python, "-m", "v3_trader.main"],
    ]


def _terminate_all(processes: Sequence[subprocess.Popen[object]]) -> None:
    for proc in processes:
        if proc.poll() is None:
            proc.terminate()
    deadline = time.monotonic() + 10.0
    for proc in processes:
        remaining = max(0.0, deadline - time.monotonic())
        if proc.poll() is None:
            try:
                proc.wait(timeout=remaining)
            except subprocess.TimeoutExpired:
                proc.kill()
    for proc in processes:
        if proc.poll() is None:
            proc.wait()


def run_children(
    commands: Sequence[Sequence[str]],
    *,
    popen: type[subprocess.Popen[object]] = subprocess.Popen,
    poll_interval_sec: float = 1.0,
) -> int:
    processes: list[subprocess.Popen[object]] = []
    try:
        for command in commands:
            processes.append(popen(list(command)))
        while True:
            for proc in processes:
                rc = proc.poll()
                if rc is not None:
                    _terminate_all(processes)
                    return int(rc)
            time.sleep(poll_interval_sec)
    except KeyboardInterrupt:
        _terminate_all(processes)
        return 130
    except Exception:
        _terminate_all(processes)
        raise


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Start STOCKBOT V3 Discord and trader processes together"
    )
    parser.add_argument(
        "--python",
        default=sys.executable,
        help="Python executable used for child processes",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    return run_children(build_child_commands(python=args.python))


if __name__ == "__main__":
    raise SystemExit(main())
