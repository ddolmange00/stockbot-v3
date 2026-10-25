#!/usr/bin/env python3
"""Rehearse the release's state-database migration on a scratch copy of a pre-deploy backup.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\deploy\\migrate_rehearsal.py
        [--backup C:\\stock\\backup\\pre-deploy-20261006] [--work-root C:\\stock\\tmp]
        [--log-dir C:\\stock\\logs] [--target-dir <repo>\\rust\\target] [--jobs 1] [--counts-only]

1. ``runtime.sqlite`` and ``execution.sqlite`` as the backup's ``backup_manifest.json`` names them
   (``state_db.py backup``) are copied into ``<work-root>\\migrate-rehearsal-<stamp>\\``, and each
   copy's SHA-256 must be the manifest's. The backup is only read; the state directory the
   manifest names is never opened, and a work root inside it or inside the backup is refused.
2. Row counts on the copy, read-only (``state_db.py count``): every table, largest first.
3. Unless ``--counts-only``: ``cargo test --release --locked --offline -p stock-domain --test
   migrate_rehearsal -- --ignored --nocapture --test-threads 1`` from ``<repo>\\rust`` with
   ``STOCK_MIGRATE_REHEARSAL_DIR`` = the copy (``rust/stock-domain/tests/migrate_rehearsal.rs``):
   ``stock_domain::sqlite::migrate_file`` - what the host's ``host_migrate`` stage runs - over each
   copy, one generation step at a time, then the foreign-key check and ``quick_check`` alone. One
   heavy cargo in the release profile: a debug build's bundled SQLite does not run at the
   release's speed.
   Then ``state_db.py compact`` on each migrated copy - what the deploy's step v runs right after
   the migration (checkpoint, VACUUM, checkpoint, quick_check): its seconds and bytes before and
   after, logged.
4. The copy is deleted (``shutil.rmtree``) whatever happened, and the freed size printed.

Everything printed also goes to ``<log-dir>\\migrate-rehearsal-<stamp>.log``. Exit: 0 done ·
1 refused before anything was copied · 2 the rehearsal failed · 3 an I/O step failed (the copy,
the counts, the deletion). Reads no env file and no credential.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

DATABASES = ("runtime.sqlite", "execution.sqlite")
#: The directory name the Rust rehearsal accepts (it migrates the files it is given in place).
COPY_PREFIX = "migrate-rehearsal-"
REPO = Path(__file__).resolve().parents[3]
STATE_DB = Path(__file__).resolve().with_name("state_db.py")
TEST_SOURCE = Path("rust") / "stock-domain" / "tests" / "migrate_rehearsal.rs"
CARGO_ARGS = (
    "test",
    "--release",
    "--locked",
    "--offline",
    "-p",
    "stock-domain",
    "--test",
    "migrate_rehearsal",
    "--",
    "--ignored",
    "--nocapture",
    "--test-threads",
    "1",
)
CHUNK = 8 * 1024 * 1024
GIB = 1024**3


class Log:
    def __init__(self, path: Path) -> None:
        self.path = path

    def __call__(self, line: str) -> None:
        stamped = f"{time.strftime('%Y-%m-%d %H:%M:%S')} {line}"
        print(stamped, flush=True)
        with self.path.open("a", encoding="utf-8") as handle:
            handle.write(stamped + "\n")


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while block := handle.read(CHUNK):
            digest.update(block)
    return digest.hexdigest()


def tree_bytes(root: Path) -> int:
    return sum(item.stat().st_size for item in root.rglob("*") if item.is_file())


def inside(path: Path, parent: Path) -> bool:
    return path == parent or parent in path.parents


def table_names(path: Path) -> list[str]:
    connection = sqlite3.connect(f"{path.resolve().as_uri()}?mode=ro", uri=True)
    try:
        rows = connection.execute(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'"
            " ORDER BY name"
        ).fetchall()
    finally:
        connection.close()
    return [row[0] for row in rows]


def count_rows(log: Log, copy: Path) -> None:
    names = table_names(copy)
    result = subprocess.run(
        [sys.executable, str(STATE_DB), "count", "--db", f"{copy}={','.join(names)}"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )
    if result.returncode != 0:
        raise OSError(
            f"state_db.py count {copy.name}: {result.stdout.strip()} {result.stderr.strip()}"
        )
    rows = json.loads(result.stdout)["rows"][str(copy)]
    ranked = sorted(rows.items(), key=lambda item: -(item[1] or 0))
    log(f"rows in {copy.name} ({len(ranked)} tables, read-only):")
    for name, count in ranked:
        if count:
            log(f"  {name:<40} {count:>14,}")
    empty = [name for name, count in ranked if not count]
    if empty:
        log(f"  empty: {', '.join(empty)}")


def rehearse(log: Log, work: Path, target_dir: Path, jobs: int) -> bool:
    cargo = shutil.which("cargo")
    if cargo is None:
        log("REFUSED: cargo is not on PATH")
        return False
    env = dict(os.environ)
    env["STOCK_MIGRATE_REHEARSAL_DIR"] = str(work)
    env["CARGO_TARGET_DIR"] = str(target_dir)
    env["CARGO_BUILD_JOBS"] = str(jobs)
    log(
        f"cargo {' '.join(CARGO_ARGS)} (cwd {REPO / 'rust'}, CARGO_TARGET_DIR={target_dir}, JOBS={jobs})"
    )
    started = time.monotonic()
    with subprocess.Popen(
        [cargo, *CARGO_ARGS],
        cwd=REPO / "rust",
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    ) as process:
        assert process.stdout is not None
        for line in process.stdout:
            log(f"  | {line.rstrip()}")
        code = process.wait()
    log(f"cargo exit {code} after {time.monotonic() - started:,.0f} s")
    return code == 0


def compact(log: Log, copy: Path) -> bool:
    """The deploy's step v over a migrated copy (``state_db.py compact``), logged."""
    result = subprocess.run(
        [sys.executable, str(STATE_DB), "compact", "--db", str(copy), "--wait-s", "0"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )
    try:
        doc = json.loads(result.stdout)
    except ValueError:
        doc = {"unreadable": result.stdout.strip(), "stderr": result.stderr.strip()}
    if result.returncode != 0:
        log(f"compact {copy.name} exit {result.returncode}: {json.dumps(doc)}")
        return False
    log(
        f"compact {copy.name}: {doc['bytes_before']:,} -> {doc['bytes_after']:,} bytes, free pages"
        f" {doc['freelist_pages_before']:,} -> {doc['freelist_pages_after']:,}; checkpoint"
        f" {doc['checkpoint_seconds']} s, VACUUM {doc['vacuum_seconds']} s, quick_check"
        f" {doc['quick_check']} in {doc['quick_check_seconds']} s"
    )
    return True


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="migrate_rehearsal.py", description=__doc__.split("\n")[0]
    )
    parser.add_argument("--backup", default=r"C:\stock\backup\pre-deploy-20261006")
    parser.add_argument("--work-root", default=r"C:\stock\tmp")
    parser.add_argument("--log-dir", default=r"C:\stock\logs")
    parser.add_argument("--target-dir", default=str(REPO / "rust" / "target"))
    # One job by default: on 2026-10-05 a JOBS=2 release build was cut off by the low-memory reaper.
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument(
        "--counts-only", action="store_true", help="copy, count and delete; no cargo"
    )
    args = parser.parse_args(argv)

    stamp = time.strftime("%Y%m%d-%H%M%S")
    Path(args.log_dir).mkdir(parents=True, exist_ok=True)
    log = Log(Path(args.log_dir) / f"{COPY_PREFIX}{stamp}.log")
    backup = Path(args.backup).resolve()
    work_root = Path(args.work_root).resolve()
    work = work_root / f"{COPY_PREFIX}{stamp}"
    log(f"==== migrate rehearsal {stamp}: backup {backup}, copy {work}")

    # ---- refusals before anything is copied
    manifest_path = backup / "backup_manifest.json"
    if not manifest_path.is_file():
        log(f"REFUSED: no {manifest_path}")
        return 1
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    entries = {entry["name"]: entry for entry in manifest.get("databases", [])}
    missing = [name for name in DATABASES if name not in entries]
    if missing:
        log(f"REFUSED: {manifest_path} has no {', '.join(missing)}")
        return 1
    state_dir = Path(manifest.get("state_dir", "")).resolve() if manifest.get("state_dir") else None
    if inside(work_root, backup) or (state_dir is not None and inside(work_root, state_dir)):
        log(f"REFUSED: the work root {work_root} lies inside the backup or the state directory")
        return 1
    sources = {name: Path(entries[name]["backup"]).resolve() for name in DATABASES}
    for name, source in sources.items():
        if not inside(source, backup) or not source.is_file():
            log(f"REFUSED: {name} is {source}, not a file inside {backup}")
            return 1
    if not args.counts_only and not (REPO / TEST_SOURCE).is_file():
        log(f"REFUSED: {REPO / TEST_SOURCE} is not in this checkout")
        return 1
    size = sum(source.stat().st_size for source in sources.values())
    work_root.mkdir(parents=True, exist_ok=True)
    free = shutil.disk_usage(work_root).free
    # The copy itself, and a migration journal up to the size of what it rewrites.
    if free < 2 * size + 2 * GIB:
        log(
            f"REFUSED: {free / GIB:,.1f} GiB free under {work_root}, < 2 x {size / GIB:,.1f} GiB + 2 GiB"
        )
        return 1
    if work.exists():
        log(f"REFUSED: {work} exists")
        return 1

    code = 0
    try:
        work.mkdir()
        for name, source in sources.items():
            started = time.monotonic()
            target = work / name
            shutil.copyfile(source, target)
            if sha256_of(target) != entries[name]["sha256"]:
                raise OSError(f"the copy of {source} does not match its manifest digest")
            log(
                f"copied {name} ({target.stat().st_size / GIB:,.2f} GiB, generation"
                f" {entries[name].get('user_version')}) in {time.monotonic() - started:,.0f} s; digest as the manifest"
            )
        for name in DATABASES:
            count_rows(log, work / name)
        if not args.counts_only:
            if not rehearse(log, work, Path(args.target_dir), args.jobs):
                code = 2
            else:
                for name in DATABASES:
                    if not compact(log, work / name):
                        code = 2
    except (OSError, sqlite3.Error, ValueError) as exc:
        log(f"FAILED: {type(exc).__name__}: {exc}")
        code = 3
    finally:
        if work.exists():
            freed = tree_bytes(work)
            try:
                shutil.rmtree(work)
                log(f"deleted {work}: {freed / GIB:,.2f} GiB freed")
            except OSError as exc:
                log(f"FAILED to delete {work} ({freed / GIB:,.2f} GiB): {exc} - delete it by hand")
                code = code or 3
    log(f"==== done, exit {code}; log {log.path}")
    return code


if __name__ == "__main__":
    sys.exit(main())
