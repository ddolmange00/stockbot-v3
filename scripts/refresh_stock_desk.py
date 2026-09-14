#!/usr/bin/env python3
"""Credential-free one-shot rebuild of the STOCK DESK surface snapshot."""
from __future__ import annotations

import argparse
import json
import sys
from datetime import UTC, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.shared.paths import surface_snapshot_path  # noqa: E402
from stockbot.shared.utils.env_loader import Settings  # noqa: E402
from stockbot.surface.surface_export import (  # noqa: E402
    SurfaceWriterActiveError,
    export_surface_snapshot,
)


def refresh_once(
    *,
    state_dir: str | Path,
    observe_dir: str | Path,
    ledger_dir: str | Path,
    learning_dir: str | Path,
    trade_mode: str,
    now: datetime | None = None,
) -> Path:
    """Reproject durable stores only; no env file, provider, or network enrichment."""
    settings = Settings(
        {
            "DATA_STATE_DIR": str(state_dir),
            "DATA_OBSERVE_DIR": str(observe_dir),
            "DATA_LEDGER_DIR": str(ledger_dir),
            "DATA_LEARNING_DIR": str(learning_dir),
            "TRADE_MODE": trade_mode,
            "KIS_ENV": "paper",
            "SCAN_MARKET": "KR",
        },
        source="credential-free CLI arguments",
    )
    output = surface_snapshot_path(observe_dir)
    return export_surface_snapshot(
        settings,
        now=(now or datetime.now(UTC)),
        dest=output,
        allow_network_enrichment=False,
        archive_market_brief=False,
        require_inactive_writer=True,
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Rebuild STOCK DESK from durable local stores")
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--observe-dir", default="data/observe")
    parser.add_argument("--ledger-dir", default="data/ledger")
    parser.add_argument("--learning-dir", default="data/learning")
    parser.add_argument("--trade-mode", choices=("shadow", "live"), default="shadow")
    args = parser.parse_args(argv)
    try:
        output = refresh_once(
            state_dir=args.state_dir,
            observe_dir=args.observe_dir,
            ledger_dir=args.ledger_dir,
            learning_dir=args.learning_dir,
            trade_mode=args.trade_mode,
        )
    except SurfaceWriterActiveError:
        print(json.dumps({
            "status": "DEFERRED_ACTIVE_WRITER",
            "network_enrichment": False,
            "credential_source": None,
            "market_brief_archive": False,
        }))
        return 0
    print(json.dumps({
        "status": "REFRESHED",
        "surface_snapshot": str(output),
        "network_enrichment": False,
        "credential_source": None,
        "market_brief_archive": False,
    }))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())


__all__ = ["main", "refresh_once"]
