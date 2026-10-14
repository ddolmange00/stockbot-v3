#!/usr/bin/env python3
"""Replay comparison: the tag 96f3731d4 against the restructure, decision rows of one recorded day.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 scripts\\research\\replay_compare.py <command> ...

Design: ``docs/research/2026-10-14-replay-compare-design.md`` (sections cited as "design §n").
The harness is ``rust/stock-host/tests/shadow_replay.rs``; this tool prepares what it reads,
reads what it leaves, and compares two arms. One code path for every arm.

fingerprint  --config CFG --out FILE
    Path and content SHA-256 of every lake ``CURRENT`` file under the roots the shadow config
    names (design §5-1 step 0). Generation directories are not entered.

prepare      --run P|L|A --arm tag|new|new2 --repo TREE [--commit SHA]
             --deploy-config CFG --operator TOML --from T --until T [--pilot-minutes N]
             [--step-ms 1000] --out-root DIR --work-root DIR
             [--base DIR] [--live-state DIR --live-copy-approved]
             [--rehearsal-log FILE | --rehearsal-target-dir DIR]
             [--harness-exe EXE --stockctl EXE] [--retire STRATEGY_ID ...] [--no-activate]
    The arm's config pair (design §4): the deployed ``boot.json`` with only
    ``runtime.session_revision`` recomputed from the arm commit's five parts as
    ``composition/boot.rs`` ``session_revision`` does (CRLF read as LF), the deployed
    ``shadow_config.json`` with its boot reference re-pinned, ``runner.derivations.setup_priority``
    taken from the arm commit's ``strategies/capital/setup_priority.v2.json`` (else ``.v1.json``)
    and ``paper`` removed. Every change is recorded before/after in ``run_meta.json``.
    The arm's state copy: run P copies a ``state_db.py backup`` directory (``--base``) file by
    file, each copy's SHA-256 the manifest's (``migrate_rehearsal.py`` step 1), and requires the
    ``migrate_rehearsal.py`` check of that backup (``--rehearsal-log`` of a passing run, or
    ``--rehearsal-target-dir`` to run it); run L takes the base from ``state_db.py backup`` of the
    stopped live state (``--live-state`` with ``--live-copy-approved``: the lead's approval) into
    ``<work-root>/L/base`` once, then copies it the same way. Kill switch, kill scopes, leases
    and the inherited lots of the copy are recorded. Then, every arm alike: the arm's harness
    (``--harness-exe``) migrates the copy to its generation, and every row of an account the arm's
    config does not declare (KR-PAPER-1 once ``paper`` is removed) is removed from the copy — lots,
    orders, intents, execution and reconcile rows (``PURGE``), history and control kept (``KEEP``),
    per-table counts recorded, refused if an unclassified table holds such rows. A ``new``/``new2``
    arm whose copy still holds lots then runs ``stockctl lots migrate-memory --runtime`` (the new
    build's one-time lot-memory conversion; ``--at-ns`` = window start - 60 s when its ``--help``
    lists it, else the lease set-back fallback) and records its report. Run A prepares
    the config pair for an empty state only. Nothing is written under a live root, the base or the
    live state (``rehearse.ps1``'s live-reference refusal).

extract      --run-dir DIR [--delete-state]
    ``decisions.parquet`` (design §5 schema, rows read as a stream, ``runner_journal`` bodies never
    read in Python), ``digests.json`` (design §5-2 (b)) and ``extract.json``. ``--delete-state``
    removes the arm's state copy afterwards (only a directory this tool prepared).

compare      --tag DIR --new DIR --boundaries STAGE-BOUNDARIES.md --intended TOML --manual TOML
             --fingerprint-before FILE --fingerprint-after FILE --out DIR
    Design §5-1: preconditions, matching, roots and consequents, labels. ``diff.parquet`` and
    ``summary.json``. Exit 0 = no UNEXPLAINED, 1 = some, 2 = refused (a precondition or a label
    id the boundaries table does not hold).

determinism  --a DIR --b DIR [--out FILE]
    Design §5-2: the two runs' decision rows (all columns but ``arm``), observer rows and table
    digests. Exit 0 = identical, 1 = not.

Reads no env file and no credential. Exit codes otherwise: 2 refused, 3 an I/O step failed.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time
import tomllib
from collections import defaultdict
from pathlib import Path
from typing import Any, Iterable, Iterator
from zoneinfo import ZoneInfo

import pyarrow as pa
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
DEPLOY_SCRIPTS = REPO / "scripts" / "ops" / "deploy"
STATE_DB = DEPLOY_SCRIPTS / "state_db.py"
MIGRATE_REHEARSAL = DEPLOY_SCRIPTS / "migrate_rehearsal.py"
sys.path.insert(0, str(DEPLOY_SCRIPTS))
import migrate_rehearsal as _rehearsal  # noqa: E402  (sha256_of, inside: the same checks)

NS = 1_000_000_000
GIB = 1024**3
RUNTIME_DB = "runtime.sqlite"
EXECUTION_DB = "execution.sqlite"
OBSERVER_DB = "observer.sqlite"
META = "run_meta.json"
DECISIONS = "decisions.parquet"
DIGESTS = "digests.json"
EXTRACT = "extract.json"
TAG_COMMIT = "96f3731d4"
#: ``composition/boot.rs`` ``session_revision``: the parts, in order.
SESSION_PARTS = (
    "rust/stock-data/src/calendar/mod.rs",
    "rust/stock-data/src/calendar/session.rs",
    "rust/stock-data/src/calendar/trading_days.rs",
    "rust/stock-data/src/calendar/us_rules.rs",
    "rust/Cargo.lock",
)
SETUP_PRIORITY_FILES = (
    "strategies/capital/setup_priority.v2.json",
    "strategies/capital/setup_priority.v1.json",
)
#: Never written into (``rehearse.ps1`` live references, ``AGENTS.md`` §2).
LIVE_ROOTS = (
    Path(r"C:\stock\state"),
    Path(r"C:\stock\backup"),
    Path(r"C:\stock\deploy"),
    Path(r"C:\stock\etc"),
    REPO / "data" / "state",
)
#: Config keys whose value is a lake (or lake input) the replay reads.
LAKE_KEYS = {"lake_root", "analysis_lake", "features_lake", "acc_inputs", "root"}
MARKET_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
#: ``stock_domain::market::MarketId::price_scale``.
MARKET_PRICE_SCALE = {"KR": 0, "US": 4}
#: The harness's lease claims start this far before the window (``shadow_replay.rs``).
LEASE_LEAD_NS = 60 * NS


class Refused(Exception):
    """A precondition does not hold: nothing further is done (exit 2)."""


# ── small helpers ────────────────────────────────────────────────────────────


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return _rehearsal.sha256_of(path)


def canonical(value: Any) -> str:
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def emit(document: dict, code: int) -> int:
    print(json.dumps(document, indent=2, ensure_ascii=False))
    return code


def write_json(path: Path, document: Any) -> None:
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(json.dumps(document, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(temporary, path)


def read_json(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def instant_ns(text: str) -> int:
    moment = dt.datetime.fromisoformat(text)
    if moment.tzinfo is None:
        raise Refused(f"{text}: an instant needs its UTC offset (RFC 3339)")
    whole = moment.replace(microsecond=0)
    return int(whole.timestamp()) * NS + moment.microsecond * 1000


def rfc3339(ns: int, like: str) -> str:
    offset = dt.datetime.fromisoformat(like).tzinfo
    return dt.datetime.fromtimestamp(ns // NS, tz=offset).isoformat()


def resolved(path: Path | str) -> Path:
    return Path(path).resolve()


def inside(path: Path, parent: Path) -> bool:
    return _rehearsal.inside(resolved(path), resolved(parent))


def guard_writable(name: str, path: Path, also: Iterable[Path] = ()) -> None:
    """A path this tool writes into: never under a live root, the base or the live state."""
    for root in (*LIVE_ROOTS, *also):
        if inside(path, root):
            raise Refused(f"{name} {path} lies under {root}: this tool writes only into its own copies")


def ro(path: Path) -> sqlite3.Connection:
    connection = sqlite3.connect(f"{resolved(path).as_uri()}?mode=ro", uri=True)
    connection.row_factory = None
    return connection


def table_exists(connection: sqlite3.Connection, name: str) -> bool:
    return (
        connection.execute(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", (name,)
        ).fetchone()
        is not None
    )


def git(repo: Path, *args: str) -> bytes:
    result = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, check=False)
    if result.returncode != 0:
        raise Refused(f"git {' '.join(args)} in {repo}: {result.stderr.decode('utf-8', 'replace').strip()}")
    return result.stdout


def git_has(repo: Path, commit: str, path: str) -> bool:
    return (
        subprocess.run(
            ["git", "-C", str(repo), "cat-file", "-e", f"{commit}:{path}"],
            capture_output=True,
            check=False,
        ).returncode
        == 0
    )


def lf(data: bytes) -> bytes:
    """``content_revision``'s reading of one part: every CRLF as LF, a lone CR kept."""
    return data.replace(b"\r\n", b"\n")


# ── fingerprint ──────────────────────────────────────────────────────────────


def lake_roots(document: Any) -> list[Path]:
    found: set[Path] = set()

    def walk(node: Any, key: str | None) -> None:
        if isinstance(node, dict):
            for child_key, child in node.items():
                walk(child, child_key)
        elif isinstance(node, list):
            for child in node:
                walk(child, key)
        elif isinstance(node, str) and key in LAKE_KEYS and Path(node).is_absolute():
            found.add(resolved(node))

    walk(document, None)
    roots = sorted(found, key=lambda p: str(p).lower())
    return [root for root in roots if not any(other != root and inside(root, other) for other in roots)]


def current_files(root: Path) -> Iterator[tuple[str, Path]]:
    """Every ``CURRENT`` below ``root``; generation, staging and lock directories not entered."""
    stack = [root]
    while stack:
        directory = stack.pop()
        try:
            entries = sorted(os.scandir(directory), key=lambda e: e.name)
        except OSError as exc:
            raise OSError(f"{directory}: {exc}") from exc
        for entry in entries:
            if entry.is_dir(follow_symlinks=False):
                if entry.name.startswith(("_", ".", "gen-")):
                    continue
                stack.append(Path(entry.path))
            elif entry.name == "CURRENT":
                yield Path(entry.path).relative_to(root).as_posix(), Path(entry.path)


def fingerprint(config: Path) -> dict:
    document = read_json(config)
    roots = lake_roots(document)
    entries: dict[str, dict[str, str]] = {}
    lines = []
    for root in roots:
        files: dict[str, str] = {}
        if root.is_file():
            files["."] = sha256_file(root)
        elif root.is_dir():
            for relative, path in current_files(root):
                files[relative] = sha256_bytes(path.read_bytes())
        else:
            files["."] = "MISSING"
        entries[str(root)] = files
        lines.extend(f"{root}|{relative}|{digest}" for relative, digest in sorted(files.items()))
    return {
        "schema": "replay_compare.fingerprint.v1",
        "config": str(resolved(config)),
        "config_sha256": sha256_file(config),
        "roots": [str(root) for root in roots],
        "files": sum(len(files) for files in entries.values()),
        "digest": sha256_bytes("\n".join(lines).encode("utf-8")),
        "entries": entries,
    }


def cmd_fingerprint(args: argparse.Namespace) -> int:
    out = Path(args.out)
    guard_writable("--out", out)
    if out.exists():
        raise Refused(f"{out} exists; a fingerprint is never overwritten")
    started = time.monotonic()
    document = fingerprint(Path(args.config))
    document["seconds"] = round(time.monotonic() - started, 1)
    out.parent.mkdir(parents=True, exist_ok=True)
    write_json(out, document)
    return emit({k: document[k] for k in ("roots", "files", "digest", "seconds")}, 0)


# ── prepare ──────────────────────────────────────────────────────────────────


def session_revision(repo: Path, commit: str) -> tuple[str, list[dict]]:
    """``composition/boot.rs`` ``session_revision`` of ``commit``: the five parts, each read
    with CRLF as LF, concatenated, SHA-256. The build tree's own files must be those bytes too —
    the binary compiled the tree (``include_bytes!``), not the commit."""
    joined = bytearray()
    parts = []
    for part in SESSION_PARTS:
        committed = lf(git(repo, "show", f"{commit}:{part}"))
        tree_file = repo / part
        if not tree_file.is_file() or lf(tree_file.read_bytes()) != committed:
            raise Refused(f"{tree_file} is not {commit}'s {part}: build the arm from a clean commit")
        joined += committed
        parts.append({"part": part, "sha256_lf": sha256_bytes(committed)})
    return sha256_bytes(bytes(joined)), parts


def setup_priority_of(repo: Path, commit: str) -> tuple[str, bytes]:
    for candidate in SETUP_PRIORITY_FILES:
        if git_has(repo, commit, candidate):
            data = git(repo, "show", f"{commit}:{candidate}")
            tree_file = repo / candidate
            if not tree_file.is_file() or lf(tree_file.read_bytes()) != lf(data):
                raise Refused(f"{tree_file} is not {commit}'s {candidate}")
            return candidate, data
    raise Refused(f"{commit} holds neither {' nor '.join(SETUP_PRIORITY_FILES)}")


def priority_rows(table: Any) -> dict[str, dict]:
    rows = {}
    for row in (table or {}).get("rows", []):
        key = f"{row.get('package')}|{row.get('setup')}|{row.get('timing')}"
        rows[key] = row
    return rows


def priority_difference(deployed: Any, arm: Any) -> dict:
    """Which columns of which rows differ — reported, never assumed to be ``pm`` alone."""
    before, after = priority_rows(deployed), priority_rows(arm)
    fields: set[str] = set()
    changed = 0
    for key in before.keys() & after.keys():
        differing = {
            name
            for name in before[key].keys() | after[key].keys()
            if before[key].get(name) != after[key].get(name)
        }
        if differing:
            changed += 1
            fields |= differing
    top = {
        name
        for name in (deployed or {}).keys() | (arm or {}).keys()
        if name != "rows" and (deployed or {}).get(name) != (arm or {}).get(name)
    }
    return {
        "rows_changed": changed,
        "fields_changed": sorted(fields),
        "document_fields_changed": sorted(top),
        "rows_only_deployed": sorted(before.keys() - after.keys()),
        "rows_only_arm": sorted(after.keys() - before.keys()),
    }


def sans_pm(table: Any) -> str:
    rows = [{k: v for k, v in row.items() if k != "pm"} for row in (table or {}).get("rows", [])]
    rows.sort(key=lambda row: canonical(row))
    return sha256_bytes(canonical(rows).encode("utf-8"))


SESSION_REVISION = re.compile(rb'("session_revision"\s*:\s*")([0-9a-f]{64})(")')


def rewrite_boot(data: bytes, revision: str) -> tuple[bytes, str]:
    matches = SESSION_REVISION.findall(data)
    if len(matches) != 1:
        raise Refused(f"boot.json holds {len(matches)} session_revision pins, not one")
    before = matches[0][1].decode("ascii")
    rewritten = SESSION_REVISION.sub(lambda m: m.group(1) + revision.encode("ascii") + m.group(3), data)
    if json.loads(rewritten)["runtime"]["session_revision"] != revision:
        raise Refused("boot.json: the rewritten pin does not read back")
    return rewritten, before


def operator_members(operator: Path) -> list[dict]:
    document = tomllib.loads(operator.read_text(encoding="utf-8"))
    sources = document.get("paths", {}).get("packages", [])
    if not sources:
        raise Refused(f"{operator}: paths.packages names no strategy source")
    members = []
    for source in sources:
        path = Path(source)
        identity = tomllib.loads(path.read_text(encoding="utf-8")).get("identity", {})
        members.append(
            {
                "source": str(path),
                "member": f"{identity.get('strategy_id')}@{identity.get('version')}",
                "sha256": sha256_file(path),
            }
        )
    return members


def config_sans_arm_keys(document: dict) -> str:
    """The config without the three places an arm changes (design §3 (a)–(c))."""
    copy = json.loads(json.dumps(document))
    copy.pop("boot", None)
    copy.pop("paper", None)
    copy.get("runner", {}).get("derivations", {}).pop("setup_priority", None)
    return sha256_bytes(canonical(copy).encode("utf-8"))


def read_manifest(base: Path) -> tuple[dict, dict[str, dict]]:
    manifest_path = base / "backup_manifest.json"
    if not manifest_path.is_file():
        raise Refused(f"no {manifest_path}: the base is a state_db.py backup directory")
    manifest = read_json(manifest_path)
    if manifest.get("schema") != "stockbot.deploy_state_backup.v1":
        raise Refused(f"{manifest_path} is not a stockbot.deploy_state_backup.v1 manifest")
    entries = {entry["name"]: entry for entry in manifest.get("databases", [])}
    for name in (RUNTIME_DB, EXECUTION_DB):
        if name not in entries:
            raise Refused(f"{manifest_path} names no {name}")
    for name, entry in entries.items():
        source = resolved(entry["backup"])
        if not inside(source, base) or not source.is_file():
            raise Refused(f"{name} is {source}, not a file inside {base}")
    return manifest, entries


def copy_base(base: Path, entries: dict[str, dict], state: Path) -> list[dict]:
    """``migrate_rehearsal.py`` step 1: each file copied, its SHA-256 the manifest's."""
    copied = []
    state.mkdir(parents=True)
    for name, entry in sorted(entries.items()):
        started = time.monotonic()
        target = state / name
        shutil.copyfile(resolved(entry["backup"]), target)
        digest = sha256_file(target)
        if digest != entry["sha256"]:
            raise OSError(f"the copy of {entry['backup']} does not match its manifest digest")
        copied.append(
            {
                "name": name,
                "sha256": digest,
                "bytes": target.stat().st_size,
                "user_version": entry.get("user_version"),
                "seconds": round(time.monotonic() - started, 1),
            }
        )
    return copied


def ensure_rehearsal(args: argparse.Namespace, base: Path, run_out: Path, work_root: Path) -> dict:
    """Run P: the ``migrate_rehearsal.py`` check of the base is required (design §9 q7)."""
    evidence_path = run_out / "rehearsal.json"
    if evidence_path.is_file():
        evidence = read_json(evidence_path)
        if resolved(evidence["backup"]) == resolved(base) and evidence.get("exit") == 0:
            return evidence
        raise Refused(f"{evidence_path} is not a passing rehearsal of {base}")
    if args.rehearsal_log:
        log = Path(args.rehearsal_log)
    elif args.rehearsal_target_dir:
        before = set(run_out.glob("migrate-rehearsal-*.log"))
        result = subprocess.run(
            [
                sys.executable,
                "-X",
                "utf8",
                str(MIGRATE_REHEARSAL),
                "--backup",
                str(base),
                "--work-root",
                str(work_root),
                "--log-dir",
                str(run_out),
                "--target-dir",
                args.rehearsal_target_dir,
            ],
            check=False,
        )
        logs = sorted(set(run_out.glob("migrate-rehearsal-*.log")) - before)
        if result.returncode != 0 or not logs:
            raise Refused(f"migrate_rehearsal.py exit {result.returncode}: run P needs a passing rehearsal")
        log = logs[-1]
    else:
        raise Refused("run P needs --rehearsal-log (a passing migrate_rehearsal.py run of --base) or --rehearsal-target-dir")
    text = log.read_text(encoding="utf-8")
    named = re.search(r"==== migrate rehearsal \S+: backup (.+?), copy ", text)
    if not named or resolved(named.group(1)) != resolved(base):
        raise Refused(f"{log} is not a rehearsal of {base}")
    # A --counts-only run logs no cargo line: only a run whose migration passed is evidence.
    if "==== done, exit 0;" not in text or not re.search(r"cargo exit 0 after", text):
        raise Refused(f"{log} is not a passing rehearsal (cargo exit 0, done exit 0)")
    evidence = {"backup": str(resolved(base)), "log": str(resolved(log)), "log_sha256": sha256_file(log), "exit": 0}
    write_json(evidence_path, evidence)
    return evidence


def make_live_base(args: argparse.Namespace, base: Path) -> dict:
    """Run L: one ``state_db.py backup`` of the stopped live state (backup API, read-only source)."""
    if not args.live_state or not args.live_copy_approved:
        raise Refused(
            f"{base} does not exist: run L makes it from --live-state with --live-copy-approved "
            "(the lead's approval; the stack stopped)"
        )
    live = resolved(args.live_state)
    guard_writable("the L base", base, also=(live,))
    # execution.sqlite is execd's, in its own paper-execd once deploy step p moved it there (item A): state_db.py backs
    # it up from that folder under its own name, so the copy and the manifest's name stay execution.sqlite.
    execution = f"paper-execd/{EXECUTION_DB}" if (live / "paper-execd" / EXECUTION_DB).is_file() else EXECUTION_DB
    names = [RUNTIME_DB, execution] + (["human.sqlite"] if (live / "human.sqlite").is_file() else [])
    command = [sys.executable, "-X", "utf8", str(STATE_DB), "backup", "--state-dir", str(live), "--out-dir", str(base), "--quick-check"]
    for name in names:
        command += ["--db", name]
    result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", check=False)
    if result.returncode != 0:
        raise Refused(f"state_db.py backup exit {result.returncode}: {result.stdout.strip()} {result.stderr.strip()}")
    return json.loads(result.stdout)


def inspect_copy(state: Path) -> dict:
    """Read-only facts of the arm's copy before any migration: generations, kill, leases, lots."""
    found: dict[str, Any] = {}
    for name in (RUNTIME_DB, EXECUTION_DB):
        connection = ro(state / name)
        try:
            found[name] = {
                "user_version": connection.execute("PRAGMA user_version").fetchone()[0],
                "writer_lease": [
                    dict(zip(("writer", "pid", "lease_token", "acquired_at_ns", "heartbeat_ns"), row))
                    for row in connection.execute(
                        "SELECT writer, pid, lease_token, acquired_at_ns, heartbeat_ns FROM writer_lease ORDER BY lease_id"
                    )
                ]
                if table_exists(connection, "writer_lease")
                else None,
            }
            if name == RUNTIME_DB:
                found["kill_switch"] = [
                    dict(zip(("account_id", "engaged", "reason", "engaged_at_unix_s", "actor"), row))
                    for row in connection.execute(
                        "SELECT account_id, engaged, reason, engaged_at_unix_s, actor FROM kill_switch ORDER BY account_id"
                    )
                ] if table_exists(connection, "kill_switch") else "table absent"
                found["kill_scopes"] = [
                    dict(zip(("account_id", "scope_kind", "scope_id", "engaged", "reason", "updated_at_ns"), row))
                    for row in connection.execute(
                        "SELECT account_id, scope_kind, scope_id, engaged, reason, updated_at_ns FROM kill_scopes "
                        "ORDER BY account_id, scope_kind, scope_id"
                    )
                ] if table_exists(connection, "kill_scopes") else "table absent"
                found["lots"] = [
                    dict(zip(("position_id", "account_id", "instrument_id", "lot_id", "phase"), row))
                    for row in connection.execute(
                        "SELECT position_id, account_id, instrument_id, lot_id, json_extract(state_json, '$.phase') "
                        "FROM position_state ORDER BY position_id"
                    )
                ] if table_exists(connection, "position_state") else []
                found["open_positions"] = connection.execute("SELECT count(*) FROM open_positions").fetchone()[0] if table_exists(connection, "open_positions") else None
        finally:
            connection.close()
    return found


def lease_rows(path: Path) -> list[tuple]:
    connection = ro(path)
    try:
        return list(connection.execute("SELECT lease_id, writer, pid, lease_token, acquired_at_ns, heartbeat_ns FROM writer_lease ORDER BY lease_id"))
    finally:
        connection.close()


def run_logged(command: list[str], env: dict, cwd: Path, log: Path) -> int:
    with log.open("w", encoding="utf-8") as handle:
        handle.write(f"$ {' '.join(command)}\n")
        handle.flush()
        result = subprocess.run(command, env=env, cwd=cwd, stdout=handle, stderr=subprocess.STDOUT, check=False)
    return result.returncode


def harness_base_env() -> dict:
    return {key: value for key, value in os.environ.items() if not key.startswith("SHADOW_REPLAY_")}


def migrate_copy(args: argparse.Namespace, state: Path, out_dir: Path, from_text: str) -> dict:
    """The harness's migration step on the arm's copy (``SHADOW_REPLAY_MIGRATE_ONLY``): both files
    to that arm build's generations, leases claimed and released at the window's start - 60 s.
    Every later step on the copy reads the arm's own schema."""
    if not args.harness_exe:
        raise Refused("an inherited state needs --harness-exe (the arm's harness migrates the copy first)")
    env = harness_base_env()
    env.update({"SHADOW_REPLAY_BASE": str(state), "SHADOW_REPLAY_FROM": from_text, "SHADOW_REPLAY_MIGRATE_ONLY": "1"})
    log = out_dir / "migrate_only.log"
    code = run_logged([args.harness_exe, "--ignored", "--nocapture", "--test-threads", "1"], env, state.parent, log)
    if code != 0:
        raise Refused(f"the harness's migration step exit {code} (see {log})")
    generations = {}
    for name in (RUNTIME_DB, EXECUTION_DB):
        connection = ro(state / name)
        try:
            generations[name] = connection.execute("PRAGMA user_version").fetchone()[0]
        finally:
            connection.close()
    return {"harness": str(resolved(args.harness_exe)), "harness_sha256": sha256_file(Path(args.harness_exe)),
            "log": str(log), "generations_after": generations}


# ---- accounts the arm's config does not declare (de 10-14, ACCOUNT_GATES_MISSING)
#
# Boot loads every position_state row; a manage call touching a lot of an account the config
# does not declare (KR-PAPER-1 once `paper` is removed) fails the whole call
# (ACCOUNT_GATES_MISSING), the Shadow lots in it included. Such an account's state is removed
# from the arm's copy. The tables come from the DDL (rust/stock-domain/migrations: runtime.sql,
# runtime_execution.sql, runtime_lot_actions.sql, execution_chain.sql, lifecycle.sql,
# manage_hold_record.sql, runtime_nav_point.sql, runtime_control.sql, kill_scopes.sql,
# valuation.sql, execution.sql, execd_execution.sql). A row belongs to the account by
#   account  its own `account_id` column
#   intent   an intent of the account (`execution_intents.account_id`, either file)
#   order    an order of the account (`orders.account_id`, execution.sqlite)
# Deleted, children before parents (the FKs: execution_events / execution_reservations /
# execution_would_submits / execution_broker_submits -> execution_intents, execution_shadow_results
# -> execution_would_submits, fills -> orders):
PURGE: dict[str, list[tuple[str, str, str]]] = {
    RUNTIME_DB: [
        ("execution_events", "intent", "intent_id"),        # execution_chain.sql
        ("execution_reservations", "intent", "intent_id"),  # runtime_execution.sql
        ("open_orders", "account", "account_id"),           # runtime.sql
        ("pending_buys", "account", "account_id"),          # runtime.sql
        ("capital_reservations", "account", "account_id"),  # runtime.sql
        ("execution_intents", "account", "account_id"),     # execution_chain.sql
        ("execution_truth", "account", "account_id"),       # execution_chain.sql
        ("execution_lot_events", "account", "account_id"),  # runtime_execution.sql
        ("execution_lot_actions", "account", "account_id"), # runtime_lot_actions.sql
        ("strategy_instance_ownership", "account", "account_id"),  # runtime.sql
        ("open_positions", "account", "account_id"),        # runtime.sql
        ("position_state", "account", "account_id"),        # lifecycle.sql
        ("execution_accounts", "account", "account_id"),    # runtime_execution.sql (the ledger row)
    ],
    EXECUTION_DB: [
        ("execution_shadow_results", "intent", "intent_id"),  # execd_execution.sql
        ("execution_would_submits", "intent", "intent_id"),   # execd_execution.sql
        ("execution_broker_submits", "account", "account_id"),  # execd_execution.sql
        ("execution_events", "intent", "intent_id"),          # execution_chain.sql
        ("fills", "account", "account_id"),                   # execution.sql
        ("idempotency_keys", "order", "order_id"),            # execution.sql
        ("execution_reconcile", "account", "account_id"),     # execution.sql
        ("orders", "account", "account_id"),                  # execution.sql
        ("execution_intents", "account", "account_id"),       # execution_chain.sql
        ("execution_truth", "account", "account_id"),         # execution_chain.sql
    ],
}
#: Account-keyed tables kept as they are, and why: history and control no boot step loads into a
#: lot's management. Their rows of the removed accounts are counted in run_meta.json.
KEEP: dict[str, dict[str, str]] = {
    RUNTIME_DB: {
        "decision_run": "decision tape history; the journal's CARRY names open runs (deleting one breaks the replay of the journal)",
        "decision_tape_link": "decision tape history (by run_id)",
        "decision_tape_seal": "decision tape history (by run_id)",
        "capital_allocation": "arbitration history, append-only",
        "manage_hold_record": "hold records, append-only history",
        "runtime_nav_point": "daily NAV history, append-only",
        "human_account_control": "operator control revision of the account",
        "human_runtime_receipts": "operator command audit, append-only",
        "human_execution_handoffs": "operator command audit chain",
        "human_handoff_resolutions": "operator command audit chain",
        "kill_switch": "operator kill state of the account",
        "kill_scopes": "operator kill scopes of the account",
    },
    EXECUTION_DB: {},
}
LINK_COLUMNS = ("intent_id", "order_id", "position_id", "lot_id")


def columns_of(connection: sqlite3.Connection, table: str) -> list[str]:
    return [row[1] for row in connection.execute(f'PRAGMA table_info("{table}")')]


def tables_of(connection: sqlite3.Connection) -> list[str]:
    return [row[0] for row in connection.execute(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")]


def purge_absent_accounts(state: Path, declared: set[str]) -> dict:
    """Removes, from the arm's copy only, every lot, order, intent, execution and reconcile row of
    an account the arm's config does not declare (PURGE above), one transaction per file. The
    tables' delete-refusing triggers are dropped and re-created with their stored text inside that
    transaction (checked identical before the commit); the foreign keys are checked before the
    commit. Refused: an account-keyed table that is neither purged nor kept (KEEP) holding a row of
    such an account, or a row that names one of its intents, orders or lots."""
    for name in (RUNTIME_DB, EXECUTION_DB):
        guard_writable("the absent-account purge", state / name)
    absent: set[str] = set()
    intents: set[str] = set()
    orders: set[str] = set()
    lots: set[str] = set()
    positions: set[str] = set()
    for name in (RUNTIME_DB, EXECUTION_DB):
        connection = ro(state / name)
        try:
            for table in tables_of(connection):
                if "account_id" in columns_of(connection, table):
                    absent.update(row[0] for row in connection.execute(f'SELECT DISTINCT account_id FROM "{table}"')
                                  if row[0] is not None and row[0] not in declared)
        finally:
            connection.close()
    report: dict[str, Any] = {"declared": sorted(declared), "absent": sorted(absent)}
    if not absent:
        report["purged"] = "nothing: every account in the copy is declared"
        return report
    marks = ",".join("?" * len(absent))
    accounts = sorted(absent)
    for name in (RUNTIME_DB, EXECUTION_DB):
        connection = ro(state / name)
        try:
            present = tables_of(connection)
            if "execution_intents" in present:
                intents.update(r[0] for r in connection.execute(
                    f"SELECT intent_id FROM execution_intents WHERE account_id IN ({marks})", accounts))
            if "orders" in present:
                orders.update(r[0] for r in connection.execute(
                    f"SELECT order_id FROM orders WHERE account_id IN ({marks})", accounts))
            if "position_state" in present:
                for position_id, lot_id in connection.execute(
                        f"SELECT position_id, lot_id FROM position_state WHERE account_id IN ({marks})", accounts):
                    positions.add(position_id)
                    lots.add(lot_id)
            if "open_positions" in present:
                positions.update(r[0] for r in connection.execute(
                    f"SELECT position_id FROM open_positions WHERE account_id IN ({marks})", accounts))
        finally:
            connection.close()
    owned = {"intent": intents, "order": orders}
    report.update({"intents": len(intents), "orders": len(orders), "lots": sorted(lots)})
    for name in (RUNTIME_DB, EXECUTION_DB):
        path = state / name
        connection = sqlite3.connect(str(path), isolation_level=None)
        try:
            connection.execute("PRAGMA foreign_keys = ON")
            connection.execute("PRAGMA recursive_triggers = ON")
            fk_before = connection.execute("PRAGMA foreign_key_check").fetchall()
            present = set(tables_of(connection))
            purged_tables = {table for table, _, _ in PURGE[name]}
            kept_rows: dict[str, int] = {}
            # Classification first: nothing is deleted while an account row is unclassified.
            for table in sorted(present):
                cols = columns_of(connection, table)
                belongs = []
                if "account_id" in cols:
                    belongs.append((f"account_id IN ({marks})", accounts))
                for column, ids in (("intent_id", intents), ("order_id", orders), ("position_id", positions), ("lot_id", lots)):
                    if column in cols and ids:
                        id_list = sorted(ids)
                        belongs.append((f"{column} IN ({','.join('?' * len(id_list))})", id_list))
                if not belongs:
                    continue
                where = " OR ".join(clause for clause, _ in belongs)
                values = [value for _, group in belongs for value in group]
                count = connection.execute(f'SELECT count(*) FROM "{table}" WHERE {where}', values).fetchone()[0]
                if not count:
                    continue
                if table in purged_tables:
                    continue
                if table in KEEP[name]:
                    kept_rows[table] = count
                    continue
                raise Refused(f"{name}.{table} holds {count} row(s) of the undeclared account(s) {accounts} "
                              "and is neither purged nor kept: classify it (replay_compare.py PURGE/KEEP) first")
            connection.execute("BEGIN IMMEDIATE")
            try:
                deleted: dict[str, int] = {}
                triggers: list[tuple[str, str]] = []
                for table, how, column in PURGE[name]:
                    if table not in present:
                        continue
                    ids = accounts if how == "account" else sorted(owned[how])
                    if not ids:
                        deleted[table] = 0
                        continue
                    table_triggers = [
                        (trigger, sql) for trigger, sql in connection.execute(
                            "SELECT name, sql FROM sqlite_master WHERE type = 'trigger' AND tbl_name = ? ORDER BY name", (table,))
                        if re.search(r"\b(BEFORE|AFTER|INSTEAD\s+OF)\s+DELETE\b", sql, re.IGNORECASE)
                    ]
                    for trigger, sql in table_triggers:
                        # Only the immutability refusals are set aside; a delete trigger that does
                        # anything else would be skipped work, not a refusal.
                        if "RAISE(" not in sql.upper().replace(" ", ""):
                            raise Refused(f"{name}.{table}: the delete trigger {trigger} is not a refusal: {sql[:200]}")
                    for trigger, _ in table_triggers:
                        connection.execute(f'DROP TRIGGER "{trigger}"')
                    cursor = connection.execute(
                        f'DELETE FROM "{table}" WHERE "{column}" IN ({",".join("?" * len(ids))})', ids)
                    deleted[table] = cursor.rowcount
                    for trigger, sql in table_triggers:
                        connection.execute(sql)
                        again = connection.execute(
                            "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?", (trigger,)).fetchone()
                        if not again or again[0] != sql:
                            raise Refused(f"{name}: the trigger {trigger} did not come back as it was")
                    triggers.extend((trigger, table) for trigger, _ in table_triggers)
                fk_after = connection.execute("PRAGMA foreign_key_check").fetchall()
                if sorted(map(tuple, fk_after)) != sorted(map(tuple, fk_before)):
                    raise Refused(f"{name}: the purge changed the foreign-key check: {fk_after[:5]}")
                connection.execute("COMMIT")
            except BaseException:
                connection.execute("ROLLBACK")
                raise
            report[name] = {"deleted": deleted, "kept_rows_of_absent_accounts": kept_rows,
                            "delete_triggers_recreated": [f"{table}.{trigger}" for trigger, table in triggers],
                            "foreign_key_violations_before": len(fk_before)}
        finally:
            connection.close()
    return report


def convert_lot_memory(args: argparse.Namespace, state: Path, out_dir: Path, from_ns: int) -> dict:
    """The new build's one-time lot-memory conversion, after the migration and the purge.
    The command stamps its lease and the rows it rewrites at ``--at-ns`` (window start - 60 s,
    the replay's first scripted claim) when it has that flag (``--help``); without it, it runs on the
    machine clock, and a released lease it left heartbeating after that instant would refuse the
    replay's scripted claim (``LeasePolicy::age_ns``), so such a row is set back on the copy —
    the fallback, recorded."""
    if not args.stockctl:
        raise Refused("a new arm whose copy holds lots needs --stockctl (lots migrate-memory)")
    runtime = state / RUNTIME_DB
    at_ns = from_ns - LEASE_LEAD_NS
    probe = subprocess.run(
        [args.stockctl, "lots", "migrate-memory", "--help"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", env=harness_base_env(), check=False,
    )
    supports_at = "--at-ns" in (probe.stdout + probe.stderr)
    command = [args.stockctl, "lots", "migrate-memory", "--runtime", str(runtime)]
    if supports_at:
        command += ["--at-ns", str(at_ns)]
    before = lease_rows(runtime)
    result = subprocess.run(
        command,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=harness_base_env(),
        check=False,
    )
    (out_dir / "migrate_memory.stdout.json").write_text(result.stdout, encoding="utf-8")
    (out_dir / "migrate_memory.stderr.log").write_text(result.stderr, encoding="utf-8")
    if result.returncode != 0:
        raise Refused(f"stockctl lots migrate-memory exit {result.returncode}: {result.stderr.strip()[:400]}")
    try:
        report: Any = json.loads(result.stdout)
    except json.JSONDecodeError:
        report = {"unparsed_stdout": result.stdout}
    after = lease_rows(runtime)
    rewound = []
    limit = at_ns
    earlier = {row[0]: row for row in before}
    # The replay's first scripted claim is at `limit`: a heartbeat at or before it is admitted.
    moved = [row for row in after if row[5] > limit]
    if moved and supports_at:
        raise Refused(f"lots migrate-memory --at-ns {at_ns} left a lease heartbeat after it: {moved}")
    if moved:
        guard_writable("the lease rewind", runtime)
        connection = sqlite3.connect(str(runtime))
        try:
            with connection:
                for lease_id, writer, pid, token, acquired, heartbeat in moved:
                    if pid != 0:
                        raise Refused(f"lots migrate-memory left the {writer} lease held (pid {pid})")
                    old = earlier.get(lease_id)
                    restore = (old[4], old[5]) if old and old[5] <= limit else (limit - NS, limit - NS)
                    connection.execute(
                        "UPDATE writer_lease SET acquired_at_ns = ?, heartbeat_ns = ? WHERE lease_id = ? AND pid = 0",
                        (restore[0], restore[1], lease_id),
                    )
                    rewound.append({"lease_id": lease_id, "writer": writer, "token": token,
                                    "from": [acquired, heartbeat], "to": list(restore)})
        finally:
            connection.close()
    return {
        "command": command[1:],
        "stockctl": str(resolved(args.stockctl)),
        "stockctl_sha256": sha256_file(Path(args.stockctl)),
        "clock_path": "at-ns" if supports_at else "set-back (the command has no --at-ns)",
        "at_ns": at_ns if supports_at else None,
        "report": report,
        "lease_before": [list(row) for row in before],
        "lease_after": [list(row) for row in after],
        "lease_rewound": rewound,
    }


def cmd_prepare(args: argparse.Namespace) -> int:
    run, arm = args.run, args.arm
    out_root, work_root = resolved(args.out_root), resolved(args.work_root)
    out_dir, work_dir = out_root / run / arm, work_root / run / arm
    state = work_dir / "state"
    repo = resolved(args.repo)
    deploy_config = resolved(args.deploy_config)
    operator = resolved(args.operator)
    base = resolved(args.base) if args.base else (work_root / "L" / "base" if run == "L" else None)
    live = resolved(args.live_state) if args.live_state else None
    protected = [p for p in (base if run == "P" else None, live, deploy_config.parent) if p is not None]
    for name, path in (("--out-root", out_root), ("--work-root", work_root)):
        guard_writable(name, path, also=protected)
    if (out_dir / META).exists():
        raise Refused(f"{out_dir / META} exists; an arm is prepared once")
    if run in ("P", "L") and state.exists():
        raise Refused(f"{state} exists")
    if run == "P" and base is None:
        raise Refused("run P needs --base (the state_db.py backup directory)")
    from_ns = instant_ns(args.from_)
    until_ns = instant_ns(args.until)
    if args.pilot_minutes:
        until_ns = min(until_ns, from_ns + args.pilot_minutes * 60 * NS)
    if until_ns < from_ns:
        raise Refused("--until is before --from")
    until_text = rfc3339(until_ns, args.from_)
    commit = args.commit or git(repo, "rev-parse", "HEAD").decode("ascii").strip()
    commit = git(repo, "rev-parse", f"{commit}^{{commit}}").decode("ascii").strip()

    # ---- the config pair (design §3 (a)-(c))
    config_bytes = deploy_config.read_bytes()
    document = json.loads(config_bytes)
    boot_ref = document.get("boot") or {}
    boot_path = Path(boot_ref.get("path", ""))
    boot_bytes = boot_path.read_bytes()
    if sha256_bytes(boot_bytes) != boot_ref.get("sha256"):
        raise Refused(f"{boot_path} is not the boot document {deploy_config} pins")
    revision, parts = session_revision(repo, commit)
    new_boot, old_revision = rewrite_boot(boot_bytes, revision)
    priority_file, priority_bytes = setup_priority_of(repo, commit)
    priority_table = json.loads(priority_bytes)
    derivations = document.get("runner", {}).get("derivations", {})
    deployed_priority = derivations.get("setup_priority")
    priority_meta: dict[str, Any] = {"file": priority_file, "sha256": sha256_bytes(priority_bytes)}
    if deployed_priority is None:
        priority_meta["deployed"] = "absent (no setup package deployed): left absent"
    else:
        priority_meta.update(
            {
                "deployed_sha256": deployed_priority.get("sha256"),
                "deployed_path": deployed_priority.get("path"),
                "difference": priority_difference(deployed_priority.get("table"), priority_table),
                "arm_rows_sans_pm_sha256": sans_pm(priority_table),
                "deployed_rows_sans_pm_sha256": sans_pm(deployed_priority.get("table")),
            }
        )
        derivations["setup_priority"] = {
            "path": str(repo / priority_file),
            "sha256": priority_meta["sha256"],
            "table": priority_table,
        }
    paper = document.pop("paper", None)
    config_dir = out_dir / "config"
    # Without run_meta.json the arm was never prepared: an earlier refused attempt's pair is
    # written again.
    config_dir.mkdir(parents=True, exist_ok=True)
    arm_boot = config_dir / "boot.json"
    arm_boot.write_bytes(new_boot)
    document["boot"] = {"path": arm_boot.as_posix(), "sha256": sha256_bytes(new_boot)}
    arm_config = config_dir / "shadow_config.json"
    arm_config.write_text(json.dumps(document, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    meta: dict[str, Any] = {
        "schema": "replay_compare.run_meta.v1",
        "run": run,
        "arm": arm,
        "repo": str(repo),
        "commit": commit,
        "prepared_at_unix": int(time.time()),
        "window": {"from": args.from_, "until": until_text, "from_ns": from_ns, "until_ns": until_ns,
                   "step_ms": args.step_ms, "pilot_minutes": args.pilot_minutes},
        "deploy_config": {"path": str(deploy_config), "sha256": sha256_bytes(config_bytes)},
        "deploy_boot": {"path": str(boot_path), "sha256": sha256_bytes(boot_bytes)},
        "operator": {"path": str(operator), "sha256": sha256_file(operator), "members": operator_members(operator)},
        "config": {
            "path": str(arm_config),
            "sha256": sha256_file(arm_config),
            "sans_arm_keys_sha256": config_sans_arm_keys(document),
            "boot": {"path": str(arm_boot), "sha256_before": sha256_bytes(boot_bytes), "sha256_after": sha256_bytes(new_boot),
                     "session_revision_before": old_revision, "session_revision_after": revision, "parts": parts},
            "setup_priority": priority_meta,
            "paper_removed": [entry.get("account_id") for entry in paper] if isinstance(paper, list) else None,
            "accounts": [{"market": a.get("market"), "account_id": a.get("account_id")} for a in document.get("accounts", [])],
        },
        "out_dir": str(out_dir),
        "work_dir": str(work_dir),
    }

    # ---- the state copy
    env: dict[str, str] = {
        "SHADOW_REPLAY_CONFIG": str(arm_config),
        "SHADOW_REPLAY_FROM": args.from_,
        "SHADOW_REPLAY_UNTIL": until_text,
        "SHADOW_REPLAY_STEP_MS": str(args.step_ms),
        "SHADOW_REPLAY_OBSERVE": str(out_dir / OBSERVER_DB),
        "SHADOW_REPLAY_REPORT": str(out_dir / "report.jsonl"),
    }
    if run == "A":
        env["SHADOW_REPLAY_STATE"] = str(state)
        env["SHADOW_REPLAY_OPERATOR"] = str(operator)
        meta["state"] = {"dir": str(state), "kind": "empty"}
    else:
        assert base is not None
        made = None
        if run == "L" and not base.exists():
            made = make_live_base(args, base)
        manifest, entries = read_manifest(base)
        rehearsal = ensure_rehearsal(args, base, out_root / run, work_root) if run == "P" else None
        work_root.mkdir(parents=True, exist_ok=True)
        free = shutil.disk_usage(work_root).free
        size = sum(Path(entry["backup"]).stat().st_size for entry in entries.values())
        if free < size + 2 * GIB:
            raise Refused(f"{free / GIB:,.1f} GiB free under {work_root}, < {size / GIB:,.1f} GiB + 2 GiB")
        copied = copy_base(base, entries, state)
        facts = inspect_copy(state)
        heartbeats = [row["heartbeat_ns"] for name in (RUNTIME_DB, EXECUTION_DB) for row in (facts[name]["writer_lease"] or [])]
        if heartbeats and max(heartbeats) >= from_ns - LEASE_LEAD_NS:
            raise Refused("the base's lease heartbeat is not before the window's start: the replay's scripted claim would be refused (choose a later --from)")
        meta["state"] = {
            "dir": str(state),
            "kind": "copy",
            "base": str(base),
            "base_manifest_sha256": sha256_file(base / "backup_manifest.json"),
            "base_databases": {name: entry["sha256"] for name, entry in sorted(entries.items())},
            "base_state_dir": manifest.get("state_dir"),
            "made_by_state_db_backup": made,
            "migrate_rehearsal": rehearsal,
            "copied": copied,
            "facts": facts,
        }
        # The arm's own harness migrates the copy; then the undeclared accounts' rows go; then (new
        # arms) the lot-memory conversion. Both arms take the first two steps alike.
        meta["migration"] = migrate_copy(args, state, out_dir, args.from_)
        declared = {entry.get("account_id") for entry in document.get("accounts", [])}
        meta["absent_accounts"] = purge_absent_accounts(state, declared)
        connection = ro(state / RUNTIME_DB)
        try:
            lots_left = [row[0] for row in connection.execute("SELECT lot_id FROM position_state ORDER BY lot_id")]
        finally:
            connection.close()
        meta["state"]["inherited_lots"] = lots_left
        env["SHADOW_REPLAY_BASE"] = str(state)
        if run == "P" and not args.no_activate:
            env["SHADOW_REPLAY_ACTIVATE"] = "1"
            env["SHADOW_REPLAY_OPERATOR"] = str(operator)
            if args.retire:
                env["SHADOW_REPLAY_RETIRE"] = ",".join(args.retire)
        if arm.startswith("new") and lots_left:
            meta["lot_memory_conversion"] = convert_lot_memory(args, state, out_dir, from_ns)
        elif arm.startswith("new"):
            meta["lot_memory_conversion"] = "not needed: the copy holds no lot"
        else:
            meta["lot_memory_conversion"] = "not run: a tag arm reads the old shape"
    meta["harness_env"] = env
    write_json(out_dir / META, meta)
    return emit({"prepared": str(out_dir / META), "harness_env": env,
                 "kill_switch": meta.get("state", {}).get("facts", {}).get("kill_switch")}, 0)


# ── extract ──────────────────────────────────────────────────────────────────

SCHEMA = pa.schema(
    [
        ("arm", pa.string()),
        ("run", pa.string()),
        ("market", pa.string()),
        ("account_id", pa.string()),
        ("session_date", pa.string()),
        ("t_ns", pa.int64()),
        ("entity_kind", pa.string()),
        ("entity_id", pa.string()),
        ("entity_key", pa.string()),
        ("instrument_id", pa.string()),
        ("family", pa.string()),
        ("class", pa.string()),
        ("action", pa.string()),
        ("purpose", pa.string()),
        ("side", pa.string()),
        ("order_kind", pa.string()),
        ("tif", pa.string()),
        ("session", pa.string()),
        ("qty_raw", pa.int64()),
        ("qty_scale", pa.int32()),
        ("limit_raw", pa.int64()),
        ("price_scale", pa.int32()),
        ("stop_raw", pa.int64()),
        ("due_ns", pa.int64()),
        ("rungs", pa.string()),
        ("code", pa.string()),
        ("code_detail", pa.string()),
        ("ordinal", pa.int32()),
        ("text", pa.string()),
        ("src", pa.string()),
        ("raw_id", pa.string()),
    ]
)
COLUMNS = SCHEMA.names
SORT_KEYS = ["market", "account_id", "t_ns", "entity_key", "family", "action", "src"]
BATCH_ROWS = 100_000
TRAILING_NS = re.compile(r"@(\d+)")
CANDIDATE_PREFIXES = ("entry-arm:", "scenario-weakened:", "entry:", "buy:", "starter:", "lot:")


def to_scale(raw: int | None, scale: int | None, target: int, what: str) -> int | None:
    """A price brought to the market's scale exactly (``Fixed::normalize_to``); a finer value
    that would lose digits is refused, never rounded."""
    if raw is None:
        return None
    scale = int(scale or 0)
    if scale == target:
        return int(raw)
    if scale < target:
        return int(raw) * 10 ** (target - scale)
    factor = 10 ** (scale - target)
    if int(raw) % factor:
        raise ValueError(f"{what}: {raw}e-{scale} is finer than the market scale {target}")
    return int(raw) // factor


def split_at_ns(text: str) -> tuple[str, int | None]:
    """``<head>@<ns>[suffix]`` -> (head, ns); the last ``@`` whose tail starts with digits."""
    head, sep, tail = text.rpartition("@")
    if not sep:
        return text, None
    digits = re.match(r"\d+", tail)
    if not digits:
        return text, None
    return head, int(digits.group(0))


def candidate_of(identifier: str) -> tuple[str | None, int | None]:
    body = identifier
    for prefix in CANDIDATE_PREFIXES:
        if body.startswith(prefix):
            body = body[len(prefix):]
            break
    head, ns = split_at_ns(body)
    return (head if ns is not None else None), ns


def instrument_of_candidate(candidate: str) -> str | None:
    parts = candidate.rsplit(":", 4)
    return parts[0] if len(parts) == 5 else None


class Rows:
    """Column builders flushed to record batches: the rows are never all held as dicts."""

    def __init__(self, arm: str, run: str) -> None:
        self.arm, self.run = arm, run
        self.batches: list[pa.RecordBatch] = []
        self.columns: dict[str, list] = {name: [] for name in COLUMNS}
        self.count = 0
        self.by_family: dict[str, int] = defaultdict(int)

    def add(self, **row: Any) -> None:
        row.setdefault("arm", self.arm)
        row.setdefault("run", self.run)
        for name in COLUMNS:
            self.columns[name].append(row.get(name))
        self.count += 1
        self.by_family[f"{row['family']}/{row['class']}"] += 1
        if len(self.columns["arm"]) >= BATCH_ROWS:
            self.flush()

    def flush(self) -> None:
        if self.columns["arm"]:
            self.batches.append(pa.RecordBatch.from_pydict(self.columns, schema=SCHEMA))
            self.columns = {name: [] for name in COLUMNS}

    def table(self) -> pa.Table:
        self.flush()
        table = pa.Table.from_batches(self.batches, schema=SCHEMA) if self.batches else SCHEMA.empty_table()
        return table.sort_by([(key, "ascending") for key in SORT_KEYS])


class Context:
    """What every reader of one arm needs: window, markets, accounts, lot keys."""

    def __init__(self, meta: dict) -> None:
        config = read_json(Path(meta["config"]["path"]))
        self.from_ns = meta["window"]["from_ns"]
        self.until_ns = meta["window"]["until_ns"]
        self.instrument_market = {
            entry["instrument_id"]: entry["venue_symbol"]["market"] for entry in config.get("instruments", [])
        }
        self.account_market = {entry["account_id"]: entry["market"] for entry in config.get("accounts", [])}
        self.market_account = {entry["market"]: entry["account_id"] for entry in config.get("accounts", [])}
        self.inherited = set(meta.get("state", {}).get("inherited_lots", []))
        self.known_lots: set[str] = set()
        self.lot_keys: dict[str, str] = {}

    def in_window(self, t_ns: int | None) -> bool:
        return t_ns is not None and t_ns >= self.from_ns

    def market(self, account_id: str | None, instrument_id: str | None) -> str:
        if instrument_id and instrument_id in self.instrument_market:
            return self.instrument_market[instrument_id]
        if account_id and account_id in self.account_market:
            return self.account_market[account_id]
        if instrument_id:
            return "KR" if instrument_id.startswith(("KRX:", "KR:")) else "US" if instrument_id.startswith("US:") else "?"
        return "?"

    def account(self, account_id: str | None, market: str) -> str:
        return account_id or self.market_account.get(market, "")

    def session_date(self, market: str, t_ns: int) -> str:
        zone = MARKET_TZ.get(market, MARKET_TZ["KR"])
        return dt.datetime.fromtimestamp(t_ns // NS, tz=zone).date().isoformat()

    def learn_lots(self, lot_ids: Iterable[str]) -> None:
        """Entity keys: an inherited lot keeps its id; a lot the replay opened is
        ``<candidate_id>#<n>``, its candidate's n-th lot of the replay (design §5). Called once
        with every lot the arm's files name, before any row is emitted; the numbering is
        always over everything learned."""
        self.known_lots.update(lot_ids)
        self.lot_keys = {}
        by_candidate: dict[str, list[tuple[int, str]]] = defaultdict(list)
        for lot_id in sorted(self.known_lots):
            candidate, ns = candidate_of(lot_id) if lot_id.startswith("lot:") else (None, None)
            if lot_id in self.inherited or candidate is None or ns is None or ns < self.from_ns:
                self.lot_keys[lot_id] = lot_id
            else:
                by_candidate[candidate].append((ns, lot_id))
        for candidate, lots in by_candidate.items():
            for n, (_, lot_id) in enumerate(sorted(lots), start=1):
                self.lot_keys[lot_id] = f"{candidate}#{n}"

    def lot_key(self, lot_id: str) -> str:
        return self.lot_keys.get(lot_id, lot_id)


def intent_time(intent_id: str) -> tuple[int | None, str | None]:
    """The decision instant and code an intent id states: ``pm:<lot>:<CAUSE>:<ns>``,
    ``buy:``/``starter:<candidate>@<ns>``; other ids state their ``@<ns>`` only."""
    if intent_id.startswith("pm:"):
        head, _, ns = intent_id.rpartition(":")
        _, _, cause = head.rpartition(":")
        return (int(ns) if ns.isdigit() else None), cause
    prefix = intent_id.split(":", 1)[0] if ":" in intent_id else ""
    code = {"buy": "ENTRY", "starter": "STARTER"}.get(prefix, prefix.upper() or None)
    _, ns = split_at_ns(intent_id)
    return ns, code


def read_intents(connection: sqlite3.Connection, ctx: Context, rows: Rows) -> dict[str, dict]:
    """ORDER rows from ``execution_intents.request_json`` (``IntentHandoff``)."""
    first_event = dict(
        connection.execute("SELECT intent_id, min(occurred_at_ns) FROM execution_events GROUP BY intent_id")
    )
    index: dict[str, dict] = {}
    pending = []
    for intent_id, account_id, instrument_id, request_json, updated_at_ns in connection.execute(
        "SELECT intent_id, account_id, instrument_id, request_json, updated_at_ns FROM execution_intents ORDER BY intent_id"
    ):
        request = json.loads(request_json)
        plan, order = request.get("plan", {}), request.get("order", {})
        lots = [intent.get("lot_id") for intent in plan.get("intents", []) if intent.get("lot_id")]
        t_ns, code = intent_time(intent_id)
        source = "id"
        if t_ns is None:
            t_ns, source = (first_event.get(intent_id), "first_event") if first_event.get(intent_id) else (updated_at_ns, "updated_at")
        index[intent_id] = {"lot": lots[0] if lots else None, "account_id": account_id, "instrument_id": instrument_id}
        pending.append((intent_id, account_id, instrument_id, plan, order, lots, t_ns, code, source, request.get("mode")))
    # Lots only an intent names (no position_state row): learned before the first row is
    # emitted — this reader is the first to emit.
    unknown = {lot for item in pending for lot in item[5]} - ctx.known_lots
    if unknown:
        assert rows.count == 0, "read_intents must be the first reader that emits"
        ctx.learn_lots(unknown)
    for intent_id, account_id, instrument_id, plan, order, lots, t_ns, code, source, mode in pending:
        if not ctx.in_window(t_ns):
            continue
        market = ctx.market(account_id, instrument_id)
        limit = order.get("limit_price") or {}
        qty = order.get("qty") or {}
        lot = lots[0] if lots else None
        rows.add(
            market=market,
            account_id=ctx.account(account_id, market),
            session_date=ctx.session_date(market, t_ns),
            t_ns=t_ns,
            entity_kind="LOT" if lot else "INSTRUMENT",
            entity_id=lot or instrument_id,
            entity_key=ctx.lot_key(lot) if lot else instrument_id,
            instrument_id=instrument_id,
            family="ORDER",
            **{"class": "DECISION"},
            action=order.get("side"),
            purpose=plan.get("purpose"),
            side=order.get("side"),
            order_kind=order.get("kind"),
            tif=order.get("tif"),
            session=order.get("session") or plan.get("session") or "REGULAR",
            qty_raw=qty.get("raw"),
            qty_scale=qty.get("scale"),
            limit_raw=to_scale(limit.get("raw"), limit.get("scale"), MARKET_PRICE_SCALE.get(market, 0), intent_id) if limit else None,
            price_scale=MARKET_PRICE_SCALE.get(market, 0) if limit else None,
            code=code,
            code_detail=f"lots={len(lots)}" if len(lots) > 1 else None,
            text=f"mode={mode} t_from={source}",
            src=f"execution_intents:{intent_id}",
            raw_id=intent_id,
        )
    return index


def read_events(connection: sqlite3.Connection, ctx: Context, rows: Rows, intents: dict[str, dict]) -> None:
    """CANCEL rows: ``execution_events`` whose event is ``CancelRequested``."""
    for event_id, intent_id, event_json, occurred_at_ns in connection.execute(
        "SELECT event_id, intent_id, event_json, occurred_at_ns FROM execution_events ORDER BY causal_seq"
    ):
        if not ctx.in_window(occurred_at_ns):
            continue
        event = json.loads(event_json)
        variant = event if isinstance(event, str) else next(iter(event), None) if isinstance(event, dict) else None
        if variant != "CancelRequested":
            continue
        owner = intents.get(intent_id, {})
        lot = owner.get("lot")
        market = ctx.market(owner.get("account_id"), owner.get("instrument_id"))
        rows.add(
            market=market,
            account_id=ctx.account(owner.get("account_id"), market),
            session_date=ctx.session_date(market, occurred_at_ns),
            t_ns=occurred_at_ns,
            entity_kind="LOT" if lot else "INSTRUMENT",
            entity_id=lot or owner.get("instrument_id"),
            entity_key=ctx.lot_key(lot) if lot else (owner.get("instrument_id") or intent_id),
            instrument_id=owner.get("instrument_id"),
            family="CANCEL",
            **{"class": "DECISION"},
            action="CANCEL",
            code=intent_time(intent_id)[1],
            src=f"execution_events:{event_id}",
            raw_id=intent_id,
        )


def candidate_row(ctx: Context, rows: Rows, candidate: str, t_ns: int, family: str, klass: str, action: str, **extra: Any) -> None:
    instrument = instrument_of_candidate(candidate)
    market = ctx.market(None, instrument)
    rows.add(
        market=market,
        account_id=ctx.account(None, market),
        session_date=ctx.session_date(market, t_ns),
        t_ns=t_ns,
        entity_kind="CANDIDATE",
        entity_id=candidate,
        entity_key=candidate,
        instrument_id=instrument,
        family=family,
        **{"class": klass},
        action=action,
        **extra,
    )


def read_tape(connection: sqlite3.Connection, ctx: Context, rows: Rows) -> None:
    """ENTRY_STEP and SCENARIO rows from ``decision_tape_link``; the item's ``id`` is the
    decision (``scan.rs`` ids), the ordering keys and fingerprints are not compared."""
    parents: dict[str, str | None] = {}
    for run_id, link_id, parent_link_id, kind, item_json in connection.execute(
        "SELECT run_id, link_id, parent_link_id, kind, item_json FROM decision_tape_link "
        "WHERE kind IN ('CANDIDATE_TRANSITION', 'SCENARIO_REVISION') ORDER BY run_id, engine_delivery_seq, priority_class, source_seq, stable_id"
    ):
        item = json.loads(item_json)
        identifier = item.get("id", "")
        if kind == "CANDIDATE_TRANSITION":
            candidate, t_ns = candidate_of(identifier)
            parents[link_id] = candidate
            if candidate is None or not ctx.in_window(t_ns):
                continue
            if identifier.startswith("entry-arm:"):
                family, action = "ENTRY_STEP", "ARM"
            elif identifier.startswith("scenario-weakened:"):
                family, action = "SCENARIO", "WEAKEN"
            elif ":" in identifier.split("@", 1)[0] and identifier.split(":", 1)[0].islower():
                family, action = "ENTRY_STEP", identifier.split(":", 1)[0].upper()
            else:
                family, action = "ENTRY_STEP", "TRIGGER"
            candidate_row(ctx, rows, candidate, t_ns, family, "DECISION", action,
                          src=f"decision_tape_link:{run_id}:{link_id}", raw_id=identifier)
        else:
            head, t_ns = split_at_ns(identifier)
            scenario, _, revision = head.rpartition("@")
            candidate = parents.get(parent_link_id) if parent_link_id else None
            if t_ns is None or not ctx.in_window(t_ns):
                continue
            if candidate is None:
                market = "?"
                rows.add(market=market, account_id="", session_date=ctx.session_date("KR", t_ns), t_ns=t_ns,
                         entity_kind="SCENARIO", entity_id=scenario, entity_key=scenario, family="SCENARIO",
                         **{"class": "DECISION"}, action="REVISE", code=f"REV{revision}",
                         src=f"decision_tape_link:{run_id}:{link_id}", raw_id=identifier)
            else:
                candidate_row(ctx, rows, candidate, t_ns, "SCENARIO", "DECISION", "REVISE", code=f"REV{revision}",
                              src=f"decision_tape_link:{run_id}:{link_id}", raw_id=identifier)


def read_candidates(connection: sqlite3.Connection, ctx: Context, rows: Rows) -> None:
    """CANDIDATE rows: a discovery in the window (OPEN) and a close in the window (CLOSE)."""
    for candidate_id, created_at_ns, ended_at_ns, terminal_reason, axis, state in connection.execute(
        "SELECT candidate_id, created_at_ns, ended_at_ns, terminal_reason, discovery_axis, state FROM candidate_record ORDER BY candidate_id"
    ):
        if ctx.in_window(created_at_ns):
            candidate_row(ctx, rows, candidate_id, created_at_ns, "CANDIDATE", "DECISION", "OPEN", code=axis,
                          src=f"candidate_record:{candidate_id}:open", raw_id=candidate_id)
        if ended_at_ns is not None and ctx.in_window(ended_at_ns):
            candidate_row(ctx, rows, candidate_id, ended_at_ns, "CANDIDATE", "DECISION", "CLOSE", code=terminal_reason,
                          code_detail=state, src=f"candidate_record:{candidate_id}:close", raw_id=candidate_id)


def read_holds(connection: sqlite3.Connection, ctx: Context, rows: Rows) -> None:
    """HOLD rows (record class) from ``manage_hold_record``: reason = code, cause = detail."""
    for position_id, account_id, instrument_id, candidate_id, decided_at_ns, ordinal, cause, reason, detail_json in connection.execute(
        "SELECT position_id, account_id, instrument_id, candidate_id, decided_at_ns, ordinal, cause, reason, detail_json "
        "FROM manage_hold_record ORDER BY position_id, decided_at_ns, ordinal"
    ):
        if not ctx.in_window(decided_at_ns):
            continue
        detail = json.loads(detail_json)
        lot = position_id.split(":", 1)[1] if position_id.startswith(f"{account_id}:") else position_id
        gate = detail.get("gate") if isinstance(detail, dict) else None
        market = ctx.market(account_id, instrument_id)
        rows.add(
            market=market,
            account_id=account_id,
            session_date=ctx.session_date(market, decided_at_ns),
            t_ns=decided_at_ns,
            entity_kind="LOT",
            entity_id=lot,
            entity_key=ctx.lot_key(lot),
            instrument_id=instrument_id,
            family="HOLD",
            **{"class": "RECORD"},
            action="HOLD",
            code=reason,
            code_detail=cause + (f"|gate.{gate}" if isinstance(gate, str) else ""),
            ordinal=ordinal,
            text=detail.get("text") if isinstance(detail, dict) else None,
            src=f"manage_hold_record:{position_id}:{decided_at_ns}:{ordinal}",
            raw_id=candidate_id,
        )


def leading_code(text: str | None) -> str | None:
    if not text:
        return None
    match = re.match(r"[A-Za-z0-9_]+", text)
    return match.group(0) if match else None


def read_no_trades(connection: sqlite3.Connection, ctx: Context, rows: Rows) -> None:
    """NO_TRADE rows (record class): the reasons joined; the missing condition's leading code
    and the capital denial as detail."""
    for candidate_id, decided_at_ns, record_json in connection.execute(
        "SELECT candidate_id, decided_at_ns, record_json FROM no_trade_record ORDER BY candidate_id, decided_at_ns"
    ):
        if not ctx.in_window(decided_at_ns):
            continue
        record = json.loads(record_json)
        missing = record.get("missing_condition")
        denial = record.get("capital_denial")
        if isinstance(denial, str):
            denial_code = denial
        elif isinstance(denial, dict):
            denial_code = denial.get("code") or denial.get("reason") or canonical(denial)
        else:
            denial_code = None
        detail = "|".join(part for part in (leading_code(missing), denial_code) if part)
        candidate_row(ctx, rows, candidate_id, decided_at_ns, "NO_TRADE", "RECORD", "NO_TRADE",
                      code="+".join(record.get("reasons", [])), code_detail=detail or None, ordinal=0,
                      text=missing, src=f"no_trade_record:{candidate_id}:{decided_at_ns}", raw_id=record.get("order_ref"))


def read_allocations(connection: sqlite3.Connection, ctx: Context, rows: Rows) -> None:
    """ARBITRATION rows (record class): one per grant of each committed allocation."""
    for allocation_id, account_id, decided_at_ns, record_json in connection.execute(
        "SELECT allocation_id, account_id, decided_at_ns, record_json FROM capital_allocation ORDER BY account_id, decided_at_ns, allocation_id"
    ):
        if not ctx.in_window(decided_at_ns):
            continue
        record = json.loads(record_json)
        for ordinal, grant in enumerate(record.get("grants", [])):
            request_id = grant.get("request_id", "")
            candidate, _ = candidate_of(request_id)
            denial = grant.get("denial")
            granted = grant.get("granted") or {}
            kind = request_id.split(":", 1)[0].upper() if ":" in request_id else "REQUEST"
            instrument = instrument_of_candidate(candidate) if candidate else None
            market = ctx.market(account_id, instrument)
            rows.add(
                market=market,
                account_id=account_id,
                session_date=ctx.session_date(market, decided_at_ns),
                t_ns=decided_at_ns,
                entity_kind="CANDIDATE" if candidate else "REQUEST",
                entity_id=candidate or request_id,
                entity_key=candidate or request_id,
                instrument_id=instrument,
                family="ARBITRATION",
                **{"class": "RECORD"},
                action="DENY" if denial else "GRANT",
                qty_raw=granted.get("raw"),
                qty_scale=granted.get("scale"),
                code=denial if isinstance(denial, str) else (canonical(denial) if denial else None),
                code_detail=kind,
                ordinal=ordinal,
                src=f"capital_allocation:{allocation_id}:{ordinal}",
                raw_id=request_id,
            )


def normal_rungs(ladder: Any, market: str) -> tuple[str, str]:
    """A ladder as compared: each rung's id, kind, trigger (market scale), planned quantity,
    status and generation (absent = 0, before D3), and the quantities rule (absent =
    NON_INCREASING) — never the order progress (order ids)."""
    if not isinstance(ladder, dict):
        return canonical(None), "GEN0"
    target = MARKET_PRICE_SCALE.get(market, 0)
    rungs = []
    top = 0
    for rung in ladder.get("rungs", []):
        price = rung.get("trigger_price") or {}
        qty = rung.get("planned_qty") or {}
        generation = int(rung.get("generation", 0) or 0)
        top = max(top, generation)
        rungs.append(
            {
                "id": rung.get("id"),
                "kind": rung.get("kind"),
                "trigger_raw": to_scale(price.get("raw"), price.get("scale"), target, f"rung {rung.get('id')}"),
                "qty_raw": qty.get("raw"),
                "qty_scale": qty.get("scale"),
                "status": rung.get("status"),
                "generation": generation,
            }
        )
    return canonical({"rungs": rungs, "quantities": ladder.get("quantities", "NON_INCREASING")}), f"GEN{top}"


def read_observer(path: Path, ctx: Context, rows: Rows) -> dict:
    """STOP, DEADLINE, LADDER and LOT rows from the observer's lot steps; SKIP rows (record)."""
    if not path.is_file():
        return {"observer": "absent"}
    connection = ro(path)
    counted = {"lot_steps": 0, "skipped": 0}
    try:
        last: dict[str, dict] = {}
        for step_ns, position_id, account_id, instrument_id, lot_id, qty, stop, due, phase, ladder in connection.execute(
            "SELECT step_ns, position_id, account_id, instrument_id, lot_id, qty, stop, protection_due_ns, phase, ladder "
            "FROM lot_step ORDER BY position_id, step_ns"
        ):
            counted["lot_steps"] += 1
            market = ctx.market(account_id, instrument_id)
            target = MARKET_PRICE_SCALE.get(market, 0)
            stop_value = json.loads(stop)
            stop_raw = to_scale(stop_value.get("raw"), stop_value.get("scale"), target, f"{lot_id} stop") if isinstance(stop_value, dict) else None
            due_ns = json.loads(due)
            qty_value = json.loads(qty) or {}
            phase_value = json.loads(phase)
            rungs, generation = normal_rungs(json.loads(ladder), market)
            now = {"stop": stop_raw, "due": due_ns, "phase": phase_value, "rungs": rungs,
                   "qty": (qty_value.get("raw"), qty_value.get("scale"))}
            before = last.get(position_id)
            base = dict(market=market, account_id=account_id, session_date=ctx.session_date(market, step_ns), t_ns=step_ns,
                        entity_kind="LOT", entity_id=lot_id, entity_key=ctx.lot_key(lot_id), instrument_id=instrument_id,
                        src=f"observer:{position_id}:{step_ns}", raw_id=lot_id)
            if (before is None and stop_raw is not None) or (before is not None and before["stop"] != stop_raw):
                if before is None:
                    action = "SET"
                elif stop_raw is None:
                    action = "CLEAR"
                elif before["stop"] is None:
                    action = "SET"
                else:
                    action = "RAISE" if stop_raw > before["stop"] else "LOWER"
                rows.add(**base, family="STOP", **{"class": "DECISION"}, action=action, stop_raw=stop_raw,
                         price_scale=target if stop_raw is not None else None)
            if before is None or before["due"] != due_ns:
                if due_ns is not None and (before is None or before["due"] is None):
                    action = "ARM"
                elif due_ns is None:
                    action = "DISARM" if before is not None else None
                else:
                    action = "REARM"
                if action:
                    rows.add(**base, family="DEADLINE", **{"class": "DECISION"}, action=action, due_ns=due_ns)
            if before is None or before["rungs"] != rungs:
                rows.add(**base, family="LADDER", **{"class": "DECISION"}, action="SET" if before is None else "REVISE",
                         rungs=rungs, code=generation)
            if before is None or before["phase"] != phase_value:
                rows.add(**base, family="LOT", **{"class": "DECISION"}, action=str(phase_value),
                         qty_raw=now["qty"][0], qty_scale=now["qty"][1])
            elif before["qty"] != now["qty"]:
                rows.add(**base, family="LOT", **{"class": "OUTCOME"}, action="QTY",
                         qty_raw=now["qty"][0], qty_scale=now["qty"][1])
            last[position_id] = now
        for step_ns, ordinal, candidate_id, code, detail in connection.execute(
            "SELECT step_ns, ordinal, candidate_id, code, detail FROM skipped ORDER BY step_ns, ordinal"
        ):
            counted["skipped"] += 1
            candidate_row(ctx, rows, candidate_id, step_ns, "SKIP", "RECORD", "SKIP", code=code, ordinal=ordinal,
                          text=detail, src=f"observer.skipped:{step_ns}:{ordinal}", raw_id=candidate_id)
    finally:
        connection.close()
    return counted


def read_fills(path: Path, ctx: Context, rows: Rows, intents: dict[str, dict]) -> None:
    """FILL rows (outcome class): broker-side fills and the Shadow venue's three arms."""
    connection = ro(path)
    try:
        orders = dict(connection.execute("SELECT order_id, intent_id FROM orders"))
        for fill_id, order_id, account_id, instrument_id, side, qty_raw, qty_scale, price_raw, price_scale, occurred_at_ns in connection.execute(
            "SELECT fill_id, order_id, account_id, instrument_id, side, qty_raw, qty_scale, price_raw, price_scale, occurred_at_ns "
            "FROM fills ORDER BY occurred_at_ns, fill_id"
        ):
            if not ctx.in_window(occurred_at_ns):
                continue
            intent_id = orders.get(order_id, "")
            lot = intents.get(intent_id, {}).get("lot")
            market = ctx.market(account_id, instrument_id)
            target = MARKET_PRICE_SCALE.get(market, 0)
            rows.add(market=market, account_id=account_id, session_date=ctx.session_date(market, occurred_at_ns),
                     t_ns=occurred_at_ns, entity_kind="LOT" if lot else "INSTRUMENT", entity_id=lot or instrument_id,
                     entity_key=ctx.lot_key(lot) if lot else instrument_id, instrument_id=instrument_id, family="FILL",
                     **{"class": "OUTCOME"}, action=side, side=side, qty_raw=qty_raw, qty_scale=qty_scale,
                     limit_raw=to_scale(price_raw, price_scale, target, fill_id), price_scale=target,
                     code=intent_time(intent_id)[1], src=f"fills:{fill_id}", raw_id=fill_id)
        for intent_id, arm, filled_qty_raw, avg_fill_raw, price_scale, simulated_at_ns in connection.execute(
            "SELECT intent_id, arm, filled_qty_raw, avg_fill_raw, price_scale, simulated_at_ns FROM execution_shadow_results "
            "ORDER BY simulated_at_ns, intent_id, arm"
        ):
            if not ctx.in_window(simulated_at_ns):
                continue
            owner = intents.get(intent_id, {})
            lot = owner.get("lot")
            market = ctx.market(owner.get("account_id"), owner.get("instrument_id"))
            target = MARKET_PRICE_SCALE.get(market, 0)
            rows.add(market=market, account_id=ctx.account(owner.get("account_id"), market),
                     session_date=ctx.session_date(market, simulated_at_ns), t_ns=simulated_at_ns,
                     entity_kind="LOT" if lot else "INSTRUMENT", entity_id=lot or owner.get("instrument_id"),
                     entity_key=ctx.lot_key(lot) if lot else (owner.get("instrument_id") or intent_id),
                     instrument_id=owner.get("instrument_id"), family="FILL", **{"class": "OUTCOME"},
                     action=f"SHADOW_{arm}", qty_raw=filled_qty_raw,
                     limit_raw=to_scale(avg_fill_raw, price_scale, target, intent_id) if avg_fill_raw is not None else None,
                     price_scale=target if avg_fill_raw is not None else None, code=intent_time(intent_id)[1],
                     src=f"execution_shadow_results:{intent_id}:{arm}", raw_id=intent_id)
    finally:
        connection.close()


#: Design §5-2 (b): the decision tables, each digested in primary-key order.
DIGEST_TABLES = {
    RUNTIME_DB: (
        "decision_run", "decision_tape_link", "decision_tape_seal", "execution_intents", "execution_events",
        "manage_hold_record", "no_trade_record", "no_trade_reason", "candidate_record", "candidate_scenario_history",
        "position_state", "capital_allocation", "counterfactual_arm", "judge_view", "open_positions", "kill_switch",
    ),
    EXECUTION_DB: ("orders", "fills", "execution_shadow_results", "execution_would_submits"),
    OBSERVER_DB: ("lot_step", "skipped"),
}


def table_digest(connection: sqlite3.Connection, table: str) -> dict | None:
    if not table_exists(connection, table):
        return None
    info = connection.execute(f'PRAGMA table_info("{table}")').fetchall()
    keys = [row[1] for row in sorted((row for row in info if row[5]), key=lambda row: row[5])]
    order = ", ".join(f'"{key}"' for key in keys) if keys else "rowid"
    names = [row[1] for row in info]
    # A lot the new build's one-time conversion rewrote carries that command's machine-clock
    # `updated_at_ns` until the replay touches it: digested apart, so determinism can tell it.
    stamp = names.index("updated_at_ns") if "updated_at_ns" in names else None
    digest, sans = hashlib.sha256(), hashlib.sha256()
    count = 0
    for row in connection.execute(f'SELECT * FROM "{table}" ORDER BY {order}'):
        values = [{"hex": value.hex()} if isinstance(value, bytes) else value for value in row]
        digest.update((json.dumps(values, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8"))
        if stamp is not None:
            values[stamp] = None
            sans.update((json.dumps(values, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8"))
        count += 1
    found = {"rows": count, "sha256": digest.hexdigest()}
    if stamp is not None:
        found["sha256_sans_updated_at_ns"] = sans.hexdigest()
    return found


def journal_generations(connection: sqlite3.Connection) -> dict:
    """``RunCarry.generations`` of the newest ``CARRY`` record. SQLite reads the record kind
    and the ``$.state.runs`` fragment of that one row; no journal body comes into Python."""
    if not table_exists(connection, "runner_journal"):
        return {"carry": "no runner_journal"}
    seq = None
    # serde writes the internal tag first: `{"record":"CARRY",...` — only that prefix is read.
    for scanned, (journal_seq, head) in enumerate(
        connection.execute("SELECT journal_seq, substr(recorded_json, 1, 32) FROM runner_journal ORDER BY journal_seq DESC")
    ):
        if re.match(r'\{\s*"record"\s*:\s*"CARRY"', head or ""):
            seq = journal_seq
            break
        if scanned >= 20_000:
            break
    if seq is None:
        return {"carry": "none in the newest 20000 records"}
    runs = connection.execute(
        "SELECT json_extract(recorded_json, '$.state.runs') FROM runner_journal WHERE journal_seq = ?", (seq,)
    ).fetchone()[0]
    generations: set[str] = set()
    for carry in (json.loads(runs) if runs else {}).values():
        generations.update(carry.get("generations", []))
    return {"carry_journal_seq": seq, "generations": sorted(generations)}


def cmd_extract(args: argparse.Namespace) -> int:
    run_dir = resolved(args.run_dir)
    meta = read_json(run_dir / META)
    guard_writable("--run-dir", run_dir)
    state = Path(meta["state"]["dir"])
    if (run_dir / DECISIONS).exists():
        raise Refused(f"{run_dir / DECISIONS} exists; an arm is extracted once")
    for name in (RUNTIME_DB, EXECUTION_DB):
        if not (state / name).is_file():
            raise Refused(f"{state / name} is missing: the arm has not run (or its copy was deleted)")
    started = time.monotonic()
    ctx = Context(meta)
    rows = Rows(meta["arm"], meta["run"])
    observer = run_dir / OBSERVER_DB
    # Every lot the arm's files name, learned once before any row is emitted (entity keys).
    lots = set()
    if observer.is_file():
        connection = ro(observer)
        try:
            lots.update(row[0] for row in connection.execute("SELECT DISTINCT lot_id FROM lot_step"))
        finally:
            connection.close()
    connection = ro(state / RUNTIME_DB)
    try:
        lots.update(row[0] for row in connection.execute("SELECT lot_id FROM position_state"))
        for position_id, account_id in connection.execute("SELECT DISTINCT position_id, account_id FROM manage_hold_record"):
            lots.add(position_id.split(":", 1)[1] if position_id.startswith(f"{account_id}:") else position_id)
        ctx.learn_lots(lots)
        intents = read_intents(connection, ctx, rows)
        read_events(connection, ctx, rows, intents)
        read_tape(connection, ctx, rows)
        read_candidates(connection, ctx, rows)
        read_holds(connection, ctx, rows)
        read_no_trades(connection, ctx, rows)
        read_allocations(connection, ctx, rows)
        generations = journal_generations(connection)
    finally:
        connection.close()
    observed = read_observer(observer, ctx, rows)
    read_fills(state / EXECUTION_DB, ctx, rows, intents)
    table = rows.table()
    temporary = run_dir / (DECISIONS + ".tmp")
    pq.write_table(
        table,
        temporary,
        compression="zstd",
        compression_level=3,
        use_dictionary=True,
        write_statistics=True,
        row_group_size=1 << 20,
        version="2.6",
        data_page_version="1.0",
        store_schema=True,
    )
    os.replace(temporary, run_dir / DECISIONS)

    digests: dict[str, Any] = {}
    for name, tables in DIGEST_TABLES.items():
        path = run_dir / OBSERVER_DB if name == OBSERVER_DB else state / name
        if not path.is_file():
            digests[name] = None
            continue
        connection = ro(path)
        try:
            digests[name] = {table_name: table_digest(connection, table_name) for table_name in tables}
        finally:
            connection.close()
    write_json(run_dir / DIGESTS, digests)
    summary = {
        "rows": rows.count,
        "by_family": dict(sorted(rows.by_family.items())),
        "observer": observed,
        "journal": generations,
        "decisions_sha256": sha256_file(run_dir / DECISIONS),
        "seconds": round(time.monotonic() - started, 1),
    }
    if args.delete_state:
        work_dir = Path(meta["work_dir"])
        if meta["state"].get("kind") not in ("copy", "empty") or not inside(state, work_dir) or state.name != "state":
            raise Refused(f"{state} is not a copy this tool prepared")
        guard_writable("the state copy", state)
        freed = sum(item.stat().st_size for item in state.rglob("*") if item.is_file())
        shutil.rmtree(state)
        summary["deleted_state"] = {"dir": str(state), "freed_gib": round(freed / GIB, 2)}
    write_json(run_dir / EXTRACT, summary)
    return emit(summary, 0)


# ── compare ──────────────────────────────────────────────────────────────────

DECISION_COLUMNS = ("purpose", "side", "order_kind", "tif", "session", "qty_raw", "qty_scale", "limit_raw",
                    "price_scale", "stop_raw", "due_offset", "rungs")
OUTCOME_COLUMNS = ("qty_raw", "qty_scale", "limit_raw", "price_scale")
RECORD_COLUMNS = ("code", "code_detail")
ROOT_FAMILIES_FOR_CAPITAL = {"ORDER", "FILL", "CANCEL", "LOT"}


def boundary_ids(path: Path) -> set[str]:
    """The first column of every row of STAGE-BOUNDARIES §7 (one id per row; the section may
    hold more than one table)."""
    ids: set[str] = set()
    inside_section = False
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("## "):
            inside_section = line.startswith("## 7.")
            continue
        if not inside_section or not line.lstrip().startswith("|"):
            continue
        first = line.strip().strip("|").split("|")[0].strip()
        if not first or first == "id" or set(first) <= set("-: "):
            continue
        if first in ids:
            raise Refused(f"{path} §7: the id {first} is on two rows")
        ids.add(first)
    if not ids:
        raise Refused(f"{path}: no §7 table rows")
    return ids


def load_rules(intended: Path, manual: Path, ids: set[str]) -> tuple[list[dict], list[dict], set[str]]:
    rules_doc = tomllib.loads(intended.read_text(encoding="utf-8"))
    manual_doc = tomllib.loads(manual.read_text(encoding="utf-8"))
    rules = rules_doc.get("rule", [])
    labels = manual_doc.get("label", [])
    unknown = sorted({rule.get("id") for rule in rules} - ids) + sorted({label.get("id") for label in labels} - ids)
    if unknown:
        raise Refused(f"label ids not in STAGE-BOUNDARIES §7: {', '.join(map(str, unknown))}")
    for rule in rules:
        if rule.get("class") not in ("decision", "record"):
            raise Refused(f"rule {rule.get('id')}: class must be decision or record")
        for field in ("tag_code", "new_code", "any_code", "tag_detail", "new_detail", "any_detail", "entity"):
            if field in rule:
                rule[f"_{field}"] = re.compile(rule[field])
        companion = rule.get("same_tick")
        if isinstance(companion, dict) and "code" in companion:
            companion["_code"] = re.compile(companion["code"])
        multiplicity = rule.get("multiplicity")
        if isinstance(multiplicity, dict) and "new_code" in multiplicity:
            multiplicity["_new_code"] = re.compile(multiplicity["new_code"])
    for label in labels:
        if not label.get("key") or not label.get("evidence"):
            raise Refused(f"manual label {label}: key, id and evidence are required")
    capital = set(rules_doc.get("capital", {}).get("codes", []))
    return rules, labels, capital


def load_decisions(run_dir: Path) -> list[dict]:
    return pq.read_table(run_dir / DECISIONS).to_pylist()


def preconditions(tag_dir: Path, new_dir: Path, before: dict, after: dict) -> list[str]:
    tag, new = read_json(tag_dir / META), read_json(new_dir / META)
    failed = []

    def same(label: str, a: Any, b: Any) -> None:
        if a != b:
            failed.append(f"{label}: tag {a!r} != new {b!r}")

    same("run", tag["run"], new["run"])
    for key in ("from_ns", "until_ns", "step_ms"):
        same(f"window.{key}", tag["window"][key], new["window"][key])
    same("deploy config sha256", tag["deploy_config"]["sha256"], new["deploy_config"]["sha256"])
    same("deploy boot sha256", tag["deploy_boot"]["sha256"], new["deploy_boot"]["sha256"])
    same("operator members", tag["operator"]["members"], new["operator"]["members"])
    same("config without the arm keys", tag["config"]["sans_arm_keys_sha256"], new["config"]["sans_arm_keys_sha256"])
    tag_priority, new_priority = tag["config"]["setup_priority"], new["config"]["setup_priority"]
    if "arm_rows_sans_pm_sha256" in tag_priority or "arm_rows_sans_pm_sha256" in new_priority:
        same("setup_priority rows without pm", tag_priority.get("arm_rows_sans_pm_sha256"), new_priority.get("arm_rows_sans_pm_sha256"))
    same("base databases", tag.get("state", {}).get("base_databases"), new.get("state", {}).get("base_databases"))
    same("undeclared accounts purged", tag.get("absent_accounts", {}).get("absent"), new.get("absent_accounts", {}).get("absent"))
    same("lots inherited after the purge", tag.get("state", {}).get("inherited_lots"), new.get("state", {}).get("inherited_lots"))
    same("lake fingerprint (before the tag run, after the last new run)", before.get("digest"), after.get("digest"))
    tag_x, new_x = read_json(tag_dir / EXTRACT), read_json(new_dir / EXTRACT)
    tag_gen, new_gen = tag_x.get("journal", {}).get("generations"), new_x.get("journal", {}).get("generations")
    if tag_gen is not None and new_gen is not None:
        same("RunCarry.generations", tag_gen, new_gen)
    return failed


def decision_value(row: dict, column: str) -> Any:
    if column == "due_offset":
        return None if row.get("due_ns") is None else row["due_ns"] - row["t_ns"]
    return row.get(column)


def pair_decisions(tag_rows: list[dict], new_rows: list[dict], klass: str) -> list[dict]:
    """Design §5-1 step 1: (entity_key, family, action, n-th in the session); t is compared."""
    columns = DECISION_COLUMNS if klass == "DECISION" else OUTCOME_COLUMNS

    def grouped(rows: list[dict]) -> dict[tuple, list[dict]]:
        groups: dict[tuple, list[dict]] = defaultdict(list)
        for row in rows:
            if row["class"] == klass:
                groups[(row["market"], row["account_id"], row["session_date"], row["entity_key"], row["family"], row["action"])].append(row)
        for group in groups.values():
            group.sort(key=lambda row: (row["t_ns"], tuple(str(decision_value(row, c)) for c in columns)))
        return groups

    tags, news = grouped(tag_rows), grouped(new_rows)
    out = []
    for key in sorted(tags.keys() | news.keys(), key=lambda k: tuple(map(str, k))):
        left, right = tags.get(key, []), news.get(key, [])
        for n in range(max(len(left), len(right))):
            a = left[n] if n < len(left) else None
            b = right[n] if n < len(right) else None
            if a and b:
                changed = [c for c in columns if decision_value(a, c) != decision_value(b, c)]
                status = "CHANGED" if changed else ("SAME" if a["t_ns"] == b["t_ns"] else "TIME_SHIFT")
            else:
                changed, status = [], ("ONLY_TAG" if a else "ONLY_NEW")
            out.append({"kind": klass, "key": f"{klass[0]}|{'|'.join(map(str, key))}|{n}", "group": key, "n": n,
                        "tag": a, "new": b, "status": status, "changed": changed})
    return out


def pair_records(tag_rows: list[dict], new_rows: list[dict]) -> list[dict]:
    """Design §5-1 step 2: (entity_key, family, t, ordinal); code and detail compared."""

    def index(rows: list[dict]) -> dict[tuple, dict]:
        found = {}
        for row in rows:
            if row["class"] == "RECORD":
                key = (row["market"], row["account_id"], row["entity_key"], row["family"], row["t_ns"], row["ordinal"] or 0)
                while key in found:
                    key = (*key[:5], key[5] + 1000)
                found[key] = row
        return found

    tags, news = index(tag_rows), index(new_rows)
    out = []
    for key in sorted(tags.keys() | news.keys(), key=lambda k: tuple(map(str, k))):
        a, b = tags.get(key), news.get(key)
        if a and b:
            changed = [c for c in RECORD_COLUMNS if a.get(c) != b.get(c)]
            status = "CHANGED" if changed else "SAME"
        else:
            changed, status = [], ("ONLY_TAG" if a else "ONLY_NEW")
        out.append({"kind": "RECORD", "key": f"R|{'|'.join(map(str, key))}", "group": key, "n": key[5],
                    "tag": a, "new": b, "status": status, "changed": changed})
    return out


def when(diff: dict) -> int:
    return min(row["t_ns"] for row in (diff["tag"], diff["new"]) if row)


def side_of(diff: dict) -> dict:
    return diff["tag"] or diff["new"]


def codes_of(row: dict | None) -> set[str]:
    if not row:
        return set()
    found = set()
    for field in ("code", "code_detail"):
        for token in re.split(r"[+|]", row.get(field) or ""):
            if token:
                found.add(token.split(".", 1)[-1] if token.startswith("gate.") else token)
    return found


class RowIndex:
    """Each side's rows by (market, account, entity_key, t) and by (instrument, t)."""

    def __init__(self, rows: list[dict]) -> None:
        self.by_entity: dict[tuple, list[dict]] = defaultdict(list)
        self.by_instrument: dict[tuple, list[dict]] = defaultdict(list)
        for row in rows:
            self.by_entity[(row["market"], row["account_id"], row["entity_key"], row["t_ns"])].append(row)
            if row.get("instrument_id"):
                self.by_instrument[(row["instrument_id"], row["t_ns"])].append(row)


def rule_matches(rule: dict, diff: dict, sides: dict[str, RowIndex]) -> bool:
    row = side_of(diff)
    klass = "record" if diff["kind"] == "RECORD" else "decision"
    if rule["class"] != klass:
        allowed = rule.get("also_decision", [])
        if not any(row["family"] == item.get("family") and row["action"] in item.get("action", [row["action"]]) for item in allowed):
            return False
    if "family" in rule and row["family"] not in rule["family"]:
        return False
    if "action" in rule and row["action"] not in rule["action"]:
        return False
    if "status" in rule and diff["status"] not in rule["status"]:
        return False
    if "_entity" in rule and not rule["_entity"].search(row["entity_key"]):
        return False
    tag, new = diff["tag"], diff["new"]
    for field, source, column in (("_tag_code", tag, "code"), ("_new_code", new, "code"),
                                  ("_tag_detail", tag, "code_detail"), ("_new_detail", new, "code_detail")):
        if field in rule and not (source and rule[field].search(source.get(column) or "")):
            return False
    if "_any_code" in rule and not any(r and rule["_any_code"].search(r.get("code") or "") for r in (tag, new)):
        return False
    if "_any_detail" in rule and not any(r and rule["_any_detail"].search(r.get("code_detail") or "") for r in (tag, new)):
        return False
    if rule.get("tag_absent") and tag:
        return False
    if rule.get("new_absent") and new:
        return False
    if "shift_ns" in rule:
        if not (tag and new):
            return False
        low, high = rule["shift_ns"]
        if not low <= new["t_ns"] - tag["t_ns"] <= high:
            return False
    companion = rule.get("same_tick")
    if companion is True:
        if not (tag and new and tag["t_ns"] == new["t_ns"]):
            return False
    elif isinstance(companion, dict):
        index = sides[companion.get("side", "new")]
        t = when(diff)
        found = index.by_entity.get((row["market"], row["account_id"], row["entity_key"], t), [])
        if not any(
            other is not row
            and other["family"] in companion.get("family", [other["family"]])
            and ("_code" not in companion or any(companion["_code"].search(code) for code in codes_of(other)))
            for other in found
        ):
            return False
    multiplicity = rule.get("multiplicity")
    if multiplicity:
        instrument, t = row.get("instrument_id"), when(diff)
        if not instrument:
            return False
        tag_requests = [r for r in sides["tag"].by_instrument.get((instrument, t), []) if r["family"] == "ARBITRATION"]
        new_rows = sides["new"].by_instrument.get((instrument, t), [])
        new_requests = [r for r in new_rows if r["family"] == "ARBITRATION"]
        if len(tag_requests) < multiplicity.get("tag_requests_min", 2):
            return False
        if len(new_requests) != multiplicity.get("new_requests", 1):
            return False
        if "_new_code" in multiplicity and not any(
            multiplicity["_new_code"].search(code) for r in new_rows for code in codes_of(r)
        ):
            return False
    return True


def classify(diffs: list[dict], rules: list[dict], labels: list[dict], capital: set[str], sides: dict[str, RowIndex]) -> None:
    """Design §5-1 steps 3–5: roots, consequents, labels, verdicts."""
    manual: dict[str, list[dict]] = defaultdict(list)
    for label in labels:
        manual[label["key"]].append(label)
    differing = [d for d in diffs if d["status"] != "SAME"]
    by_entity: dict[tuple, list[dict]] = defaultdict(list)
    for diff in differing:
        row = side_of(diff)
        by_entity[(row["market"], row["account_id"], row["entity_key"])].append(diff)
    roots: dict[tuple, dict] = {}
    for entity, items in by_entity.items():
        items.sort(key=lambda d: (when(d), d["key"]))
        decisions = [d for d in items if d["kind"] == "DECISION"]
        root = decisions[0] if decisions else None
        if root:
            roots[entity] = root
        for diff in items:
            if diff is root:
                diff["role"] = "ROOT"
            elif root is not None and when(root) <= when(diff):
                diff["role"], diff["root"] = "CONSEQUENT", root["key"]
            elif diff["kind"] == "RECORD":
                diff["role"] = "RECORD_ONLY"
            elif diff["kind"] == "OUTCOME":
                diff["role"] = "OUTCOME_ONLY"
            else:
                diff["role"] = "ROOT"
    # Cross-entity: a capital-coded difference after another entity's order/fill root of the
    # same account follows that root (design §5-1 step 4).
    account_roots: dict[tuple, list[dict]] = defaultdict(list)
    for diff in differing:
        if diff.get("role") in ("ROOT", "OUTCOME_ONLY") and side_of(diff)["family"] in ROOT_FAMILIES_FOR_CAPITAL:
            row = side_of(diff)
            account_roots[(row["market"], row["account_id"])].append(diff)
    for items in account_roots.values():
        items.sort(key=lambda d: when(d))
    for diff in differing:
        if diff.get("role") not in ("ROOT", "RECORD_ONLY"):
            continue
        row = side_of(diff)
        t = when(diff)
        evidence = codes_of(diff["tag"]) | codes_of(diff["new"])
        for side in sides.values():
            for other in side.by_entity.get((row["market"], row["account_id"], row["entity_key"], t), []):
                if other["class"] == "RECORD":
                    evidence |= codes_of(other)
        if not evidence & capital:
            continue
        earlier = [
            r for r in account_roots.get((row["market"], row["account_id"]), [])
            if r is not diff and side_of(r)["entity_key"] != row["entity_key"] and when(r) <= t
        ]
        if earlier:
            diff["role"], diff["root"] = "CONSEQUENT_CAPITAL", earlier[-1]["key"]
    for diff in differing:
        ids = [label["id"] for label in manual.get(diff["key"], [])]
        if diff.get("role") in ("ROOT", "RECORD_ONLY"):
            ids += [rule["id"] for rule in rules if rule_matches(rule, diff, sides)]
        diff["labels"] = sorted(set(ids))
        if diff.get("role") in ("ROOT", "RECORD_ONLY", "OUTCOME_ONLY"):
            diff["verdict"] = "EXPLAINED" if diff["labels"] else "UNEXPLAINED"
        else:
            diff["verdict"] = "FOLLOWS_ROOT"


DIFF_SCHEMA = pa.schema(
    [
        ("key", pa.string()), ("kind", pa.string()), ("status", pa.string()), ("role", pa.string()),
        ("root", pa.string()), ("labels", pa.string()), ("verdict", pa.string()), ("market", pa.string()),
        ("account_id", pa.string()), ("entity_key", pa.string()), ("family", pa.string()), ("action", pa.string()),
        ("n", pa.int64()), ("t_tag", pa.int64()), ("t_new", pa.int64()), ("delta_ns", pa.int64()),
        ("changed", pa.string()), ("tag_code", pa.string()), ("new_code", pa.string()),
        ("tag_detail", pa.string()), ("new_detail", pa.string()), ("tag_src", pa.string()), ("new_src", pa.string()),
    ]
)


def cmd_compare(args: argparse.Namespace) -> int:
    tag_dir, new_dir, out = resolved(args.tag), resolved(args.new), resolved(args.out)
    guard_writable("--out", out)
    ids = boundary_ids(Path(args.boundaries))
    rules, labels, capital = load_rules(Path(args.intended), Path(args.manual), ids)
    before, after = read_json(Path(args.fingerprint_before)), read_json(Path(args.fingerprint_after))
    failed = preconditions(tag_dir, new_dir, before, after)
    if failed:
        return emit({"refused": "preconditions (design §5-1 step 0)", "failed": failed}, 2)
    tag_rows, new_rows = load_decisions(tag_dir), load_decisions(new_dir)
    diffs = pair_decisions(tag_rows, new_rows, "DECISION") + pair_decisions(tag_rows, new_rows, "OUTCOME") + pair_records(tag_rows, new_rows)
    sides = {"tag": RowIndex(tag_rows), "new": RowIndex(new_rows)}
    classify(diffs, rules, labels, capital, sides)
    strict_same = sum(1 for d in diffs if d["status"] == "SAME")
    loose_same = sum(1 for d in diffs if d["status"] in ("SAME", "TIME_SHIFT"))
    rows = []
    for diff in diffs:
        if diff["status"] == "SAME":
            continue
        a, b, row = diff["tag"], diff["new"], side_of(diff)
        rows.append({
            "key": diff["key"], "kind": diff["kind"], "status": diff["status"], "role": diff.get("role"),
            "root": diff.get("root"), "labels": ",".join(diff.get("labels", [])), "verdict": diff.get("verdict"),
            "market": row["market"], "account_id": row["account_id"], "entity_key": row["entity_key"],
            "family": row["family"], "action": row["action"], "n": diff["n"],
            "t_tag": a["t_ns"] if a else None, "t_new": b["t_ns"] if b else None,
            "delta_ns": (b["t_ns"] - a["t_ns"]) if a and b else None, "changed": ",".join(diff["changed"]),
            "tag_code": a.get("code") if a else None, "new_code": b.get("code") if b else None,
            "tag_detail": a.get("code_detail") if a else None, "new_detail": b.get("code_detail") if b else None,
            "tag_src": a.get("src") if a else None, "new_src": b.get("src") if b else None,
        })
    rows.sort(key=lambda r: (r["market"], r["account_id"], min(t for t in (r["t_tag"], r["t_new"]) if t is not None), r["key"]))
    out.mkdir(parents=True, exist_ok=True)
    table = pa.Table.from_pylist(rows, schema=DIFF_SCHEMA)
    pq.write_table(table, out / "diff.parquet", compression="zstd", compression_level=3, version="2.6")
    counts: dict[str, int] = defaultdict(int)
    for row in rows:
        counts[f"{row['role']}/{row['verdict']}"] += 1
    unexplained = [row for row in rows if row["verdict"] == "UNEXPLAINED"]
    by_label: dict[str, int] = defaultdict(int)
    for row in rows:
        for label in filter(None, row["labels"].split(",")):
            by_label[label] += 1
    summary = {
        "tag": str(tag_dir), "new": str(new_dir), "pairs": len(diffs), "same_strict": strict_same,
        "same_ignoring_time": loose_same, "differences": len(rows), "by_role_verdict": dict(sorted(counts.items())),
        "by_label": dict(sorted(by_label.items())), "unexplained": len(unexplained),
        "first_unexplained": unexplained[:20], "boundaries_ids": sorted(ids),
    }
    write_json(out / "summary.json", summary)
    emit({k: summary[k] for k in ("pairs", "same_strict", "same_ignoring_time", "differences", "by_role_verdict", "unexplained")}, 0)
    return 1 if unexplained else 0


# ── determinism ──────────────────────────────────────────────────────────────


def cmd_determinism(args: argparse.Namespace) -> int:
    a_dir, b_dir = resolved(args.a), resolved(args.b)
    a_table = pq.read_table(a_dir / DECISIONS).drop_columns(["arm"])
    b_table = pq.read_table(b_dir / DECISIONS).drop_columns(["arm"])
    findings: dict[str, Any] = {
        "decisions_equal_without_arm": a_table.equals(b_table),
        "decisions_rows": [a_table.num_rows, b_table.num_rows],
        "decisions_bytes_equal": (a_dir / DECISIONS).read_bytes() == (b_dir / DECISIONS).read_bytes(),
    }
    a_digests, b_digests = read_json(a_dir / DIGESTS), read_json(b_dir / DIGESTS)
    differing, stamped = [], []
    for database in sorted(set(a_digests) | set(b_digests)):
        left, right = a_digests.get(database) or {}, b_digests.get(database) or {}
        for table in sorted(set(left) | set(right)):
            a, b = left.get(table), right.get(table)
            if a == b:
                continue
            entry = {"database": database, "table": table, "a": a, "b": b}
            if a and b and a.get("sha256_sans_updated_at_ns") and a.get("sha256_sans_updated_at_ns") == b.get("sha256_sans_updated_at_ns"):
                stamped.append(entry)
            else:
                differing.append(entry)
    findings["digests_differing"] = differing
    # Only `updated_at_ns` differs: rows the replay never touched after the new build's one-time
    # lot-memory conversion, which ran on the machine clock before each arm (prepare). Reported,
    # not counted against the replay's determinism.
    findings["digests_differing_only_in_updated_at_ns"] = stamped
    findings["observer_equal"] = (a_digests.get(OBSERVER_DB) == b_digests.get(OBSERVER_DB))
    if not findings["decisions_equal_without_arm"] and a_table.num_rows == b_table.num_rows:
        for name in a_table.column_names:
            if not a_table.column(name).equals(b_table.column(name)):
                findings.setdefault("columns_differing", []).append(name)
    ok = findings["decisions_equal_without_arm"] and not differing
    findings["deterministic"] = ok
    findings["note"] = (
        "decisions.parquet carries the arm's name, so its bytes differ by construction; the rows are compared "
        "without that column. If not deterministic, run tag x tag2 to tell an old defect from a new one (design §5-2)."
    )
    if args.out:
        out = Path(args.out)
        guard_writable("--out", out)
        write_json(out, findings)
    emit(findings, 0)
    return 0 if ok else 1


# ── entry ────────────────────────────────────────────────────────────────────


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="replay_compare.py", description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("fingerprint")
    p.add_argument("--config", required=True)
    p.add_argument("--out", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("--run", required=True, choices=("P", "L", "A"))
    p.add_argument("--arm", required=True, choices=("tag", "new", "new2", "tag2"))
    p.add_argument("--repo", required=True, help="the arm's build tree (a git worktree)")
    p.add_argument("--commit", help="default: the tree's HEAD")
    p.add_argument("--deploy-config", required=True)
    p.add_argument("--operator", required=True, help="the deployed deploy.toml")
    p.add_argument("--from", dest="from_", required=True)
    p.add_argument("--until", required=True)
    p.add_argument("--pilot-minutes", type=int, default=0)
    p.add_argument("--step-ms", type=int, default=1000)
    p.add_argument("--out-root", required=True)
    p.add_argument("--work-root", required=True)
    p.add_argument("--base")
    p.add_argument("--live-state")
    p.add_argument("--live-copy-approved", action="store_true")
    p.add_argument("--rehearsal-log")
    p.add_argument("--rehearsal-target-dir")
    p.add_argument("--harness-exe")
    p.add_argument("--stockctl")
    p.add_argument("--retire", nargs="*", default=[])
    p.add_argument("--no-activate", action="store_true")
    p = sub.add_parser("extract")
    p.add_argument("--run-dir", required=True)
    p.add_argument("--delete-state", action="store_true")
    p = sub.add_parser("compare")
    p.add_argument("--tag", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--boundaries", required=True)
    p.add_argument("--intended", default=str(Path(__file__).with_name("replay_compare.intended.toml")))
    p.add_argument("--manual", default=str(Path(__file__).with_name("replay_compare.manual.toml")))
    p.add_argument("--fingerprint-before", required=True)
    p.add_argument("--fingerprint-after", required=True)
    p.add_argument("--out", required=True)
    p = sub.add_parser("determinism")
    p.add_argument("--a", required=True)
    p.add_argument("--b", required=True)
    p.add_argument("--out")
    args = parser.parse_args(argv)
    try:
        return {
            "fingerprint": cmd_fingerprint,
            "prepare": cmd_prepare,
            "extract": cmd_extract,
            "compare": cmd_compare,
            "determinism": cmd_determinism,
        }[args.command](args)
    except Refused as exc:
        return emit({"refused": str(exc)}, 2)
    except (OSError, sqlite3.Error, ValueError, KeyError) as exc:
        return emit({"error": f"{type(exc).__name__}: {exc}"}, 3)


if __name__ == "__main__":
    sys.exit(main())
