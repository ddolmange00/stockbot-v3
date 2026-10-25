#!/usr/bin/env python3
"""Runner state databases for a redeploy: backup, verify, restore, generation read, cache warm.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\deploy\\state_db.py <command> ...

    backup   --state-dir D --out-dir O --db [DIR/]NAME[=GEN] ... [--quick-check] [--copy-extra]
    verify   --manifest O\\backup_manifest.json
    restore  --manifest O\\backup_manifest.json --state-dir D --keep-current K
    generation --db PATH ...            (read-only open; prints {path: user_version})
    warm     --db PATH ...              (sequential read of each file; prints MB/s)
    count    --db PATH=TABLE[,TABLE] ... (read-only open; prints {path: {table: rows}})
    checkpoint --db PATH                (read-write open of a STOPPED database: wal_checkpoint(TRUNCATE))
    compact  --db PATH [--wait-s S]     (a STOPPED database nothing else holds open: checkpoint, VACUUM)

``backup`` uses SQLite's online backup API (``sqlite3.Connection.backup``) from a read-only
source connection, so a reader beside it (the desk) is harmless and the copy is one consistent
snapshot even in WAL mode. ``NAME=GEN`` refuses the backup unless the source carries that
``PRAGMA user_version`` (a pre-migration backup must be taken BEFORE the migration). Each copy is
read back through ``immutable=1`` (no -wal/-shm is created next to it), optionally
``PRAGMA quick_check``-ed, and its size and SHA-256 are written to ``backup_manifest.json``.
The copy's SHA-256 never equals the source's (the backup API writes the copy's own header:
the file change counter), so the live file's digest is recorded beside it as
``source_sha256`` (and a non-empty ``-wal``'s as ``source_wal_sha256``), read before and after
the copy - a source that moved in between is refused - for a resumed deploy to show the live
files unchanged since the backup.
An existing backup file is never overwritten. ``DIR/NAME`` backs up ``NAME`` from the subdirectory
``DIR`` of the state directory (execd's own, ``paper-execd``, item A): the copy and the manifest's
``name`` stay ``NAME`` (every reader keys the manifest by file name) and the entry records ``dir``,
where ``restore`` puts the file back.

``restore`` puts each backup file back byte for byte, where it was backed up from (its entry's
``dir`` under the state directory, else the state directory itself). The files it replaces (the
main file with its ``-wal``/``-shm``, i.e. the post-deploy state) are moved into
``--keep-current`` (same volume, a rename) and kept as evidence, never deleted; the copy goes
through a sibling temporary file and ``os.replace``. A process that still holds the database open
makes the move fail (Windows sharing violation): stop it first; nothing is forced.

``checkpoint`` (item A, the deploy's move of execd's ``execution.sqlite`` into its own directory)
opens one database read-write while nothing else may hold it, runs ``PRAGMA
wal_checkpoint(TRUNCATE)`` and closes it: every committed frame of its ``-wal`` is in the main
file, so that file alone is the database and one rename moves it whole. Refused when the
checkpoint reports the database busy (a reader or writer is open) or a frame left uncopied.
It prints the main file's and the ``-wal``'s SHA-256 before, the main file's after, and whether a
``-wal`` / ``-shm`` is left (empty) beside it.

``compact`` (FIX-1025 B7: the deploy step right after the migration) gives back the pages a
generation step freed - runtime generation 28 -> 29 drops the tape and journal tables, and on
2026-10-25 a copy of the installed 8.35 GB file kept 1,993,477 free pages; VACUUM took it to
179 MB in 4.4 s. Sole access first: on Windows the main file and its ``-wal`` / ``-shm`` are
opened with no sharing allowed, which fails while ANY process holds them open - an idle reader
too, which SQLite's own busy result would not show - and the holders are named (Restart
Manager). Tried again every 2 s for ``--wait-s`` (default 120) seconds, then refused. Elsewhere
only SQLite's busy result guards it. Then ``wal_checkpoint(TRUNCATE)`` (refused while busy),
``VACUUM``, ``wal_checkpoint(TRUNCATE)`` again (no ``-wal`` bytes may be left) and
``quick_check``; ``user_version`` must be what it was. It prints the seconds of each part and the
bytes before and after. Refused when the disk under the file has less than twice the live pages
plus 1 GiB free (VACUUM writes them once to its temporary copy and once through the ``-wal``).

Exit: 0 ok · 1 usage/precondition refused · 2 a check failed · 3 an I/O step failed.
Prints one JSON document on stdout. Reads no env file and no credential.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import sys
import time
from pathlib import Path

MANIFEST = "backup_manifest.json"
CHUNK = 8 * 1024 * 1024


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            block = handle.read(CHUNK)
            if not block:
                break
            digest.update(block)
    return digest.hexdigest()


def live_digests(path: Path) -> tuple[str, str | None]:
    """The live database as a resumed deploy compares it: the main file's SHA-256 and a non-empty
    ``-wal``'s (``None`` when it is absent or empty - a read-only open may leave an empty one)."""
    wal = path.with_name(path.name + "-wal")
    wal_digest = sha256_of(wal) if wal.is_file() and wal.stat().st_size else None
    return sha256_of(path), wal_digest


def _uri(path: Path, mode: str) -> str:
    return f"{path.resolve().as_uri()}?{mode}"


def user_version(path: Path, *, immutable: bool) -> int:
    connection = sqlite3.connect(_uri(path, "immutable=1" if immutable else "mode=ro"), uri=True)
    try:
        return int(connection.execute("PRAGMA user_version").fetchone()[0])
    finally:
        connection.close()


def quick_check(path: Path) -> str:
    connection = sqlite3.connect(_uri(path, "immutable=1"), uri=True)
    try:
        rows = connection.execute("PRAGMA quick_check").fetchall()
    finally:
        connection.close()
    return "ok" if rows == [("ok",)] else "; ".join(str(row[0]) for row in rows[:10])


def emit(document: dict, code: int) -> int:
    print(json.dumps(document, indent=2, ensure_ascii=False))
    return code


def cmd_backup(args: argparse.Namespace) -> int:
    state = Path(args.state_dir)
    out = Path(args.out_dir)
    wanted: list[tuple[str, int | None]] = []
    folders: dict[str, str] = {}
    for item in args.db:
        spec, _, gen = item.partition("=")
        folder, _, name = spec.replace("\\", "/").rpartition("/")
        if name in folders:
            return emit({"refused": f"{name} named twice"}, 1)
        folders[name] = folder
        wanted.append((name, int(gen) if gen else None))
    out.mkdir(parents=True, exist_ok=True)
    manifest_path = out / MANIFEST
    if manifest_path.exists():
        return emit({"refused": f"{manifest_path} exists; a backup is never overwritten"}, 1)
    for name, _ in wanted:
        if (out / name).exists():
            return emit({"refused": f"{out / name} exists; a backup is never overwritten"}, 1)
        if not (state / folders[name] / name).is_file():
            return emit({"refused": f"{state / folders[name] / name} is missing"}, 1)
    # Generation guard before any byte is copied.
    generations = {}
    for name, expected in wanted:
        found = user_version(state / folders[name] / name, immutable=False)
        generations[name] = found
        if expected is not None and found != expected:
            return emit(
                {
                    "refused": f"{name} carries user_version {found}, expected {expected} "
                    "(a pre-migration backup must be taken before the migration)",
                    "generations": generations,
                },
                1,
            )
    entries = []
    for name, _ in wanted:
        source = state / folders[name] / name
        target = out / name
        source_digests = live_digests(source)
        started = time.monotonic()
        src = sqlite3.connect(_uri(source, "mode=ro"), uri=True)
        dst = sqlite3.connect(str(target))
        try:
            src.backup(dst)
        finally:
            dst.close()
            src.close()
        backup_s = time.monotonic() - started
        if live_digests(source) != source_digests:
            return emit({"failed": f"{name} changed while it was copied (a writer is running)"}, 2)
        entry = {
            "name": name,
            "source": str(source),
            "source_size": source.stat().st_size,
            "source_sha256": source_digests[0],
            "source_wal_sha256": source_digests[1],
            "backup": str(target),
            "size": target.stat().st_size,
            "user_version": user_version(target, immutable=True),
            "backup_seconds": round(backup_s, 1),
        }
        if folders[name]:
            entry["dir"] = folders[name]
        if entry["user_version"] != generations[name]:
            return emit({"failed": f"{name}: backup generation differs from source", "entry": entry}, 2)
        if args.quick_check:
            started = time.monotonic()
            entry["quick_check"] = quick_check(target)
            entry["quick_check_seconds"] = round(time.monotonic() - started, 1)
            if entry["quick_check"] != "ok":
                return emit({"failed": f"{name}: quick_check of the backup failed", "entry": entry}, 2)
        entry["sha256"] = sha256_of(target)
        entries.append(entry)
    extras = []
    if args.copy_extra:
        extra_dir = out / "extra"
        extra_dir.mkdir(exist_ok=True)
        for path in sorted(state.iterdir()):
            if not path.is_file():
                continue
            if ".sqlite" in path.name or path.suffix == ".lock":
                continue
            shutil.copy2(path, extra_dir / path.name)
            extras.append({"name": path.name, "size": path.stat().st_size})
    document = {
        "schema": "stockbot.deploy_state_backup.v1",
        "state_dir": str(state),
        "created_at_unix": int(time.time()),
        "databases": entries,
        "extra_files": extras,
    }
    manifest_path.write_text(json.dumps(document, indent=2, ensure_ascii=False), encoding="utf-8")
    document["manifest"] = str(manifest_path)
    return emit(document, 0)


def load_manifest(path: Path) -> dict:
    document = json.loads(path.read_text(encoding="utf-8"))
    if document.get("schema") != "stockbot.deploy_state_backup.v1":
        raise ValueError(f"{path} is not a stockbot.deploy_state_backup.v1 manifest")
    return document


def cmd_verify(args: argparse.Namespace) -> int:
    manifest = load_manifest(Path(args.manifest))
    results = []
    ok = True
    for entry in manifest["databases"]:
        backup = Path(entry["backup"])
        found = sha256_of(backup) if backup.is_file() else None
        match = found == entry["sha256"]
        ok &= match
        results.append({"name": entry["name"], "backup": str(backup), "sha256_match": match})
    return emit({"verified": ok, "databases": results}, 0 if ok else 2)


def cmd_restore(args: argparse.Namespace) -> int:
    manifest = load_manifest(Path(args.manifest))
    state = Path(args.state_dir)
    keep = Path(args.keep_current)
    if keep.exists() and any(keep.iterdir()):
        return emit({"refused": f"{keep} exists and is not empty; name a new --keep-current"}, 1)
    results = []
    for entry in manifest["databases"]:
        backup = Path(entry["backup"])
        if not backup.is_file() or sha256_of(backup) != entry["sha256"]:
            return emit({"failed": f"{backup} is missing or no longer matches its manifest digest"}, 2)
    for entry in manifest["databases"]:
        name = entry["name"]
        home = state / entry["dir"] if entry.get("dir") else state
        target = home / name
        backup = Path(entry["backup"])
        wal = home / f"{name}-wal"
        if (
            target.is_file()
            and target.stat().st_size == entry["size"]
            and not (wal.exists() and wal.stat().st_size)
            and sha256_of(target) == entry["sha256"]
        ):
            results.append({"name": name, "restored": False, "reason": "already identical"})
            continue
        temporary = home / f".{name}.restore-tmp"
        try:
            # The files being replaced are the post-deploy state: moved aside whole (main file and
            # its -wal/-shm together, on the same volume, so nothing is copied), never deleted.
            keep.mkdir(parents=True, exist_ok=True)
            home.mkdir(parents=True, exist_ok=True)
            for suffix in ("", "-wal", "-shm"):
                current = home / f"{name}{suffix}"
                if current.exists():
                    os.replace(current, keep / current.name)
            shutil.copyfile(backup, temporary)
            with temporary.open("rb+") as handle:
                os.fsync(handle.fileno())
            os.replace(temporary, target)
        except OSError as exc:
            if temporary.exists():
                temporary.unlink()
            return emit({"failed": f"{name}: {type(exc).__name__}: {exc}", "done": results}, 3)
        found = sha256_of(target)
        if found != entry["sha256"]:
            return emit({"failed": f"{name}: restored bytes differ from the backup", "done": results}, 2)
        results.append(
            {"name": name, "restored": True, "user_version": user_version(target, immutable=False)}
        )
    return emit({"restored": results}, 0)


def cmd_generation(args: argparse.Namespace) -> int:
    found = {}
    for item in args.db:
        path = Path(item)
        found[str(path)] = user_version(path, immutable=False) if path.is_file() else None
    return emit({"generations": found}, 0)


def cmd_warm(args: argparse.Namespace) -> int:
    results = []
    for item in args.db:
        path = Path(item)
        started = time.monotonic()
        total = 0
        with path.open("rb") as handle:
            while True:
                block = handle.read(CHUNK)
                if not block:
                    break
                total += len(block)
        seconds = time.monotonic() - started
        results.append(
            {
                "path": str(path),
                "bytes": total,
                "seconds": round(seconds, 1),
                "mb_per_s": round(total / 1e6 / seconds, 1) if seconds else None,
            }
        )
    return emit({"warmed": results}, 0)


def cmd_count(args: argparse.Namespace) -> int:
    found: dict[str, dict[str, int | None]] = {}
    for item in args.db:
        name, _, tables = item.partition("=")
        path = Path(name)
        rows: dict[str, int | None] = {}
        connection = sqlite3.connect(_uri(path, "mode=ro"), uri=True)
        try:
            for table in filter(None, tables.split(",")):
                exists = connection.execute(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", (table,)
                ).fetchone()
                rows[table] = (
                    int(connection.execute(f'SELECT count(*) FROM "{table}"').fetchone()[0])
                    if exists
                    else None
                )
        finally:
            connection.close()
        found[str(path)] = rows
    return emit({"rows": found}, 0)


def cmd_checkpoint(args: argparse.Namespace) -> int:
    path = Path(args.db)
    if not path.is_file():
        return emit({"refused": f"{path} is missing"}, 1)
    wal = path.with_name(path.name + "-wal")
    shm = path.with_name(path.name + "-shm")
    before_sha, before_wal = live_digests(path)
    started = time.monotonic()
    connection = sqlite3.connect(str(path), timeout=0, isolation_level=None)
    try:
        busy, log_frames, copied = connection.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()
        journal = connection.execute("PRAGMA journal_mode").fetchone()[0]
    finally:
        connection.close()
    document = {
        "path": str(path),
        "journal_mode": journal,
        "busy": busy,
        "wal_frames": log_frames,
        "checkpointed": copied,
        "seconds": round(time.monotonic() - started, 1),
        "before_sha256": before_sha,
        "before_wal_sha256": before_wal,
        "after_sha256": sha256_of(path),
        "wal_left_bytes": wal.stat().st_size if wal.exists() else None,
        "shm_left": shm.exists(),
    }
    if busy != 0 or (log_frames not in (-1, 0) and copied != log_frames):
        return emit({"failed": "the checkpoint did not complete (busy, or frames left)", **document}, 2)
    if document["wal_left_bytes"]:
        return emit({"failed": "a non-empty -wal is left beside the database", **document}, 2)
    return emit(document, 0)


GIB = 1024**3
#: Windows ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION: another handle is open on the file.
_HELD_ERRORS = (32, 33)


def held_open(paths: list[Path]) -> list[str]:
    """The files of ``paths`` some process holds open. Windows: an open that allows no sharing
    fails while any other handle is open (an idle SQLite reader too). Elsewhere: none known."""
    if sys.platform != "win32":
        return []
    import ctypes
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    create = kernel32.CreateFileW
    create.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        ctypes.c_void_p,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.HANDLE,
    ]
    create.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    invalid = wintypes.HANDLE(-1).value
    generic_read, open_existing = 0x80000000, 3
    held = []
    for path in paths:
        if not path.exists():
            continue
        handle = create(str(path), generic_read, 0, None, open_existing, 0, None)
        if handle is None or handle == invalid:
            error = ctypes.get_last_error()
            if error in _HELD_ERRORS:
                held.append(str(path))
                continue
            raise OSError(error, f"CreateFileW {path}: Windows error {error}")
        kernel32.CloseHandle(handle)
    return held


def holders(paths: list[str]) -> list[str]:
    """The processes holding ``paths`` as Windows Restart Manager names them ("name pid N");
    empty when it cannot say (the refusal stands either way)."""
    if sys.platform != "win32" or not paths:
        return []
    try:
        import ctypes
        from ctypes import wintypes

        class UniqueProcess(ctypes.Structure):
            _fields_ = [("pid", wintypes.DWORD), ("start", wintypes.FILETIME)]

        class ProcessInfo(ctypes.Structure):
            _fields_ = [
                ("process", UniqueProcess),
                ("app", wintypes.WCHAR * 256),
                ("service", wintypes.WCHAR * 64),
                ("app_type", wintypes.DWORD),
                ("status", wintypes.ULONG),
                ("session", wintypes.DWORD),
                ("restartable", wintypes.BOOL),
            ]

        rm = ctypes.WinDLL("rstrtmgr")
        session = wintypes.DWORD()
        key = ctypes.create_unicode_buffer(33)
        if rm.RmStartSession(ctypes.byref(session), 0, key) != 0:
            return []
        try:
            files = (wintypes.LPCWSTR * len(paths))(*paths)
            if rm.RmRegisterResources(session, len(paths), files, 0, None, 0, None) != 0:
                return []
            room = 32
            infos = (ProcessInfo * room)()
            needed, count, reasons = wintypes.UINT(), wintypes.UINT(room), wintypes.DWORD()
            code = rm.RmGetList(
                session, ctypes.byref(needed), ctypes.byref(count), infos, ctypes.byref(reasons)
            )
            if code == 234:  # ERROR_MORE_DATA
                return [f"{needed.value} processes"]
            if code != 0:
                return []
            return [
                f"{infos[i].app or '?'} pid {infos[i].process.pid}"
                for i in range(min(count.value, room))
            ]
        finally:
            rm.RmEndSession(session)
    except (OSError, AttributeError, ValueError):
        return []


def cmd_compact(args: argparse.Namespace) -> int:
    path = Path(args.db)
    if not path.is_file():
        return emit({"refused": f"{path} is missing"}, 1)
    wal = path.with_name(path.name + "-wal")
    files = [path, wal, path.with_name(path.name + "-shm")]
    started = time.monotonic()
    deadline = started + max(args.wait_s, 0.0)
    while True:
        held = held_open(files)
        if not held or time.monotonic() >= deadline:
            break
        time.sleep(2)
    waited = round(time.monotonic() - started, 1)
    if held:
        return emit(
            {
                "refused": "held open by another process - stop it first (nothing was changed)",
                "path": str(path),
                "held": held,
                "holders": holders(held),
                "waited_seconds": waited,
            },
            1,
        )
    document: dict[str, object] = {
        "path": str(path),
        "waited_seconds": waited,
        "bytes_before": path.stat().st_size,
        "wal_bytes_before": wal.stat().st_size if wal.exists() else 0,
    }
    connection = sqlite3.connect(str(path), timeout=0, isolation_level=None)
    try:
        version = int(connection.execute("PRAGMA user_version").fetchone()[0])
        page_size = int(connection.execute("PRAGMA page_size").fetchone()[0])
        pages = int(connection.execute("PRAGMA page_count").fetchone()[0])
        free_pages = int(connection.execute("PRAGMA freelist_count").fetchone()[0])
        live = (pages - free_pages) * page_size
        disk_free = shutil.disk_usage(path.parent).free
        document.update(
            user_version=version,
            journal_mode=connection.execute("PRAGMA journal_mode").fetchone()[0],
            page_size=page_size,
            pages_before=pages,
            freelist_pages_before=free_pages,
            disk_free_bytes=disk_free,
        )
        if disk_free < 2 * live + GIB:
            return emit(
                {"refused": "less than 2 x the live pages + 1 GiB free on the disk", **document}, 1
            )
        mark = time.monotonic()
        busy, frames, copied = connection.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()
        document["checkpoint_seconds"] = round(time.monotonic() - mark, 1)
        if busy != 0 or (frames not in (-1, 0) and copied != frames):
            return emit(
                {
                    "failed": "the first checkpoint did not complete (busy, or frames left)",
                    **document,
                },
                2,
            )
        mark = time.monotonic()
        connection.execute("VACUUM")
        document["vacuum_seconds"] = round(time.monotonic() - mark, 1)
        mark = time.monotonic()
        busy, frames, copied = connection.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()
        document["checkpoint_after_seconds"] = round(time.monotonic() - mark, 1)
        mark = time.monotonic()
        rows = connection.execute("PRAGMA quick_check").fetchall()
        document["quick_check"] = (
            "ok" if rows == [("ok",)] else "; ".join(str(row[0]) for row in rows[:10])
        )
        document["quick_check_seconds"] = round(time.monotonic() - mark, 1)
        version_after = int(connection.execute("PRAGMA user_version").fetchone()[0])
        document["pages_after"] = int(connection.execute("PRAGMA page_count").fetchone()[0])
        document["freelist_pages_after"] = int(
            connection.execute("PRAGMA freelist_count").fetchone()[0]
        )
    finally:
        connection.close()
    document["bytes_after"] = path.stat().st_size
    document["wal_bytes_after"] = wal.stat().st_size if wal.exists() else 0
    document["seconds"] = round(time.monotonic() - started, 1)
    if busy != 0 or (frames not in (-1, 0) and copied != frames) or document["wal_bytes_after"]:
        return emit({"failed": "the closing checkpoint left -wal bytes", **document}, 2)
    if version_after != version:
        return emit({"failed": f"user_version moved {version} -> {version_after}", **document}, 2)
    if document["quick_check"] != "ok":
        return emit({"failed": "quick_check after VACUUM failed", **document}, 2)
    return emit(document, 0)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="state_db.py", description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    backup = sub.add_parser("backup")
    backup.add_argument("--state-dir", required=True)
    backup.add_argument("--out-dir", required=True)
    backup.add_argument(
        "--db", action="append", required=True, help="[DIR/]NAME or [DIR/]NAME=GENERATION"
    )
    backup.add_argument("--quick-check", action="store_true")
    backup.add_argument("--copy-extra", action="store_true", help="also copy the small non-SQLite files")
    verify = sub.add_parser("verify")
    verify.add_argument("--manifest", required=True)
    restore = sub.add_parser("restore")
    restore.add_argument("--manifest", required=True)
    restore.add_argument("--state-dir", required=True)
    restore.add_argument(
        "--keep-current",
        required=True,
        help="new directory (same volume) the replaced files are moved into, kept as evidence",
    )
    generation = sub.add_parser("generation")
    generation.add_argument("--db", action="append", required=True)
    warm = sub.add_parser("warm")
    warm.add_argument("--db", action="append", required=True)
    count = sub.add_parser("count")
    count.add_argument("--db", action="append", required=True, help="PATH=TABLE[,TABLE...]")
    checkpoint = sub.add_parser("checkpoint")
    checkpoint.add_argument("--db", required=True)
    compact = sub.add_parser("compact")
    compact.add_argument("--db", required=True)
    compact.add_argument(
        "--wait-s", type=float, default=120.0, help="how long another holder may take to let go"
    )
    args = parser.parse_args(argv)
    try:
        return {
            "backup": cmd_backup,
            "verify": cmd_verify,
            "restore": cmd_restore,
            "generation": cmd_generation,
            "warm": cmd_warm,
            "count": cmd_count,
            "checkpoint": cmd_checkpoint,
            "compact": cmd_compact,
        }[args.command](args)
    except (OSError, sqlite3.Error, ValueError) as exc:
        return emit({"error": f"{type(exc).__name__}: {exc}"}, 3)


if __name__ == "__main__":
    sys.exit(main())
