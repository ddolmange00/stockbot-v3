#!/usr/bin/env python3
"""One-shot: the per-date core screen files → the analysis lake (CLEAN-5, 2026-10-04).

    <python> scripts/ops/migrate_core_screens.py [--observe-dir data/observe]
        [--us-observe-dir data/us/observe] [--analysis-root data/lake/analysis] [--apply]

Until 2026-10-04 the core screens were one JSON file per market and session
(``<observe>/core_screen/KR_<date>.json`` ≈ 2.5 MB, ``<us observe>/core_screen/US_<date>.json`` ≈ 4.7 MB);
since then they live in the analysis lake (``core_screen`` + ``core_screen_rows``,
``stockbot.shared.contracts.core_screen``). This tool reads every old file through the contract
(``read_core_screen_snapshot``), stores it with the same writer the producers use
(``save_core_screen_snapshot``) and reads it back — a file whose lake document is not its own
``to_dict()`` is reported as a failure. A session the lake already holds with the same document is
left alone; one it holds with another document is **not** overwritten (the lake's is the newer
producer's) and is reported.

Default is a dry run: nothing is written, every file is read and checked. ``--apply`` writes. The old
files are only read — deleting them is the owner's decision (``scripts/ops`` never deletes data).

Exit: 0 = every readable file is (or would be) in the lake · 1 = a file could not be read or did not
round-trip · 3 = the lake refused a write.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.shared.contracts.core_screen import (  # noqa: E402
    CORE_SCREEN_PRESENT,
    read_core_screen,
    read_core_screen_snapshot,
    save_core_screen_snapshot,
)


def old_files(observe_dir: Path, market: str) -> list[Path]:
    directory = observe_dir / "core_screen"
    if not directory.is_dir():
        return []
    return sorted(directory.glob(f"{market}_????-??-??.json"))


def migrate(
    files: list[tuple[str, Path]], analysis_root: Path, *, apply: bool
) -> tuple[dict[str, int], list[str]]:
    counts = {"files": 0, "written": 0, "would_write": 0, "already": 0, "conflict": 0, "failed": 0}
    notes: list[str] = []
    for market, path in files:
        counts["files"] += 1
        read = read_core_screen_snapshot(path)
        if read.status != CORE_SCREEN_PRESENT or read.snapshot is None:
            counts["failed"] += 1
            notes.append(f"{path.name}: {read.status} {read.error}".rstrip())
            continue
        snapshot = read.snapshot
        if snapshot.market != market:
            counts["failed"] += 1
            notes.append(f"{path.name}: market {snapshot.market} in a {market} file")
            continue
        held = read_core_screen(market, snapshot.trading_date, analysis_root=analysis_root)
        if held.status == CORE_SCREEN_PRESENT and held.snapshot is not None:
            if held.snapshot.to_dict() == snapshot.to_dict():
                counts["already"] += 1
            else:
                counts["conflict"] += 1
                notes.append(f"{path.name}: the lake holds another screen for {snapshot.trading_date} — kept")
            continue
        if not apply:
            counts["would_write"] += 1
            continue
        save_core_screen_snapshot(snapshot, analysis_root=analysis_root)
        back = read_core_screen(market, snapshot.trading_date, analysis_root=analysis_root)
        if back.snapshot is None or back.snapshot.to_dict() != snapshot.to_dict():
            counts["failed"] += 1
            notes.append(f"{path.name}: the lake document is not the file's ({back.status} {back.error})")
            continue
        counts["written"] += 1
    return counts, notes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--observe-dir", default=str(_REPO / "data" / "observe"))
    parser.add_argument("--us-observe-dir", default=str(_REPO / "data" / "us" / "observe"))
    parser.add_argument("--analysis-root", default=str(_REPO / "data" / "lake" / "analysis"))
    parser.add_argument("--apply", action="store_true", help="write (default: dry run)")
    args = parser.parse_args(argv)
    files = [("KR", p) for p in old_files(Path(args.observe_dir), "KR")]
    files += [("US", p) for p in old_files(Path(args.us_observe_dir), "US")]
    try:
        counts, notes = migrate(files, Path(args.analysis_root), apply=args.apply)
    except (RuntimeError, OSError) as exc:
        print(f"[migrate_core_screens] lake refused: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 3
    print(json.dumps({"apply": args.apply, **counts}, ensure_ascii=False))
    for note in notes:
        print(f"  {note}")
    return 1 if counts["failed"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
