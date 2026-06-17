from __future__ import annotations

import importlib.util
from pathlib import Path


_REPO = Path(__file__).resolve().parents[2]


def _load_root_main():
    spec = importlib.util.spec_from_file_location("stockbot_root_main", _REPO / "main.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_root_main_builds_discord_and_trader_commands_without_mode_flags():
    mod = _load_root_main()

    commands = mod.build_child_commands(python="python")

    assert commands == [
        ["python", "-m", "v3_discord.main"],
        ["python", "-m", "v3_trader.main"],
    ]
    assert "--system-mode" not in commands[1]


def test_discord_cli_defaults_to_discord_env_file():
    from v3_discord.main import _parse_args

    args = _parse_args([])

    assert args.env_file == "env/discord.env"
