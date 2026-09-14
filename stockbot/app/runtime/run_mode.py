"""Run-mode partition firewall (Phase 5D).

The single hard lesson from V2: a live paper-trading writer and a shadow/
counterfactual writer shared one ledger file, separated only by a `mode` flag
inside each record. The flag was insufficient — phantom fills and mixed-mode
P&L bled across the boundary and the system became un-triageable. (See V2
`utils/trade_logger.py` mode-mixed ledger + `engine/reconciler.py` auto-backfill.)

V3's rule is STRUCTURAL, not advisory:

  Every shared artifact path is resolved through exactly one RunMode, and the two
  modes write to physically disjoint subtrees:

      <state_root>/<mode>/...      e.g. shared/state/paper/, shared/state/counterfactual/
      <log_root>/<mode>/...        e.g. shared/logs/paper/,  shared/logs/counterfactual/

  Live PAPER data and offline COUNTERFACTUAL data can never name the same file.
  Each partition directory carries a `.run_mode` sentinel recording its owning
  mode; opening a partition under a different mode (or an unmarked partition that
  already holds data) is a FAIL-CLOSED boot error. run_id values are mode-stamped
  so every persisted record's provenance names its mode unambiguously.

This module is pure: stdlib + atomic_json only, no network, no hidden clock
(callers pass `now_iso`). It is the keystone of the 5D contamination guarantee;
nothing else in 5D may write to a shared partition that has not been secured here.

Branch table — ModePartitionGuard.secure() per directory (principle H):

  dir is a symlink                    -> raise RunModeError                  REDIRECT GUARD
  dir absent                          -> mkdir + write sentinel(mode)        OK (fresh)
  dir present, not a directory        -> raise RunModeError                  FAIL-CLOSED
  sentinel is a symlink               -> raise RunModeError                  REDIRECT GUARD
  dir present, sentinel matches mode  -> no-op                               OK
  dir present, sentinel != mode       -> raise RunModeError                  CONTAMINATION
  dir present, sentinel corrupt       -> raise RunModeError                  FAIL-CLOSED
  dir present, no sentinel, empty     -> write sentinel(mode)                OK (adopt)
  dir present, no sentinel, non-empty -> raise RunModeError                  FAIL-CLOSED (unproven)
"""
from __future__ import annotations

import json
import re
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path

from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

SENTINEL_NAME = ".run_mode"

# run_id format: "<mode>-<stamp>-<nonce>", e.g. "paper-20260529T031500Z-a1b2".
# Anchored so a malformed/unstamped id cannot accidentally resolve to a mode.
_RUN_ID_RE = re.compile(r"^(?P<mode>[a-z]+)-(?P<rest>[^-].*)$")


class RunModeError(Exception):
    """Raised when a run mode is invalid or a partition is opened under the wrong mode.

    Always fail-closed: the trader must refuse to boot rather than risk writing
    live and counterfactual records into the same place (the V2 failure).
    """


class RunMode(StrEnum):
    """Which writer owns the shared artifacts of a run.

    LIVE          — real-money KIS prod orders (KIS_ENV=prod, order-capable). Writes to the
                    disjoint ``<root>/live/`` partition so a live tape can never name the same
                    file as a paper/counterfactual one (S4 S2-1 firewall).
    PAPER         — KIS mock-account orders (legacy shadow-era boot path). Retained for the mode
                    firewall's partition semantics; with the order gate now prod-only (S4 E2) a
                    paper order run cannot build an order client, so this partition is inert for
                    orders (the launcher's shadow runner is COUNTERFACTUAL, an observe path).
    COUNTERFACTUAL — offline-only "what if we had done X" replay over recorded real results.
                     Never runs concurrently with a trading mode (V2 died from exactly that).
                     Reads real history read-only and writes ONLY under its own partition.
    """

    LIVE = "live"
    PAPER = "paper"
    COUNTERFACTUAL = "counterfactual"


def parse_mode(value: str) -> RunMode:
    """Fail-closed mode parse. Unknown/blank -> RunModeError (never a silent default)."""
    raw = (value or "").strip().lower()
    for mode in RunMode:
        if mode.value == raw:
            return mode
    allowed = ", ".join(m.value for m in RunMode)
    raise RunModeError(f"unknown run mode {value!r}; allowed: {allowed}")


def make_run_id(mode: RunMode, stamp: str, nonce: str) -> str:
    """Build a mode-stamped run_id: '<mode>-<stamp>-<nonce>'.

    `stamp` is a caller-supplied timestamp token (e.g. utc compact ISO) and
    `nonce` a short uniqueness token; neither may be empty or contain '-' in a
    way that would break `mode_of_run_id`. The mode prefix makes every persisted
    record self-identifying as to which partition produced it.
    """
    s = stamp.strip()
    n = nonce.strip()
    if not s or not n:
        raise RunModeError("run_id stamp and nonce must both be non-empty")
    if s.startswith("-"):
        raise RunModeError(f"run_id stamp must not start with '-': {stamp!r}")
    run_id = f"{mode.value}-{s}-{n}"
    # Self-check: the id we built must parse back to the same mode.
    if mode_of_run_id(run_id) is not mode:
        raise RunModeError(f"constructed run_id does not round-trip: {run_id!r}")
    return run_id


def mode_of_run_id(run_id: str) -> RunMode:
    """Parse the mode prefix of a run_id. Fail-closed on missing/unknown prefix.

    A record whose run_id does not name a known mode must not be written, so an
    unstamped or malformed id raises rather than defaulting.
    """
    m = _RUN_ID_RE.match(run_id or "")
    if not m:
        raise RunModeError(f"run_id is not mode-stamped: {run_id!r}")
    return parse_mode(m.group("mode"))


@dataclass(frozen=True)
class ModePartition:
    """The disjoint shared subtree owned by one run mode."""

    mode: RunMode
    state_dir: Path
    log_dir: Path


def resolve_partition(
    mode: RunMode,
    *,
    state_root: str | Path,
    log_root: str | Path,
) -> ModePartition:
    """Resolve the mode-scoped state/log directories under the given roots.

    Pure path arithmetic — does not touch the filesystem. The mode subdirectory
    is what makes paper and counterfactual artifacts physically disjoint.
    """
    return ModePartition(
        mode=mode,
        state_dir=Path(state_root) / mode.value,
        log_dir=Path(log_root) / mode.value,
    )


def _read_sentinel_mode(sentinel: Path) -> RunMode:
    """Read and validate a partition sentinel. Corrupt/unknown -> RunModeError."""
    try:
        data = read_json_or_none(sentinel)
    except json.JSONDecodeError as exc:
        raise RunModeError(f"partition sentinel corrupt: {sentinel}") from exc
    if data is None:
        raise RunModeError(f"partition sentinel unreadable: {sentinel}")
    raw = data.get("mode")
    if not isinstance(raw, str):
        raise RunModeError(f"partition sentinel missing 'mode' field: {sentinel}")
    return parse_mode(raw)


def _has_payload(directory: Path) -> bool:
    """True if the directory holds anything other than the sentinel itself."""
    return any(child.name != SENTINEL_NAME for child in directory.iterdir())


def _secure_dir(directory: Path, mode: RunMode, now_iso: str) -> None:
    sentinel = directory / SENTINEL_NAME

    # Refuse a symlinked partition directory outright. A symlink could redirect
    # one mode's partition into another mode's tree (or anywhere), defeating the
    # physical disjointness the firewall depends on. is_symlink() does NOT follow
    # the link, so it must be checked before exists()/is_dir() (which both DO
    # follow) — otherwise a link to a valid dir would pass silently. This closes
    # the practical symlink/redirect vector; full O_NOFOLLOW atomicity is
    # unnecessary under the single-writer-per-mode invariant (paper and
    # counterfactual never run concurrently).
    if directory.is_symlink():
        raise RunModeError(
            f"partition path is a symlink, refusing to follow: {directory}"
        )

    if not directory.exists():
        directory.mkdir(parents=True, exist_ok=True)
        write_json(sentinel, {"mode": mode.value, "secured_at": now_iso})
        return

    if not directory.is_dir():
        raise RunModeError(f"partition path exists but is not a directory: {directory}")

    if sentinel.is_symlink():
        raise RunModeError(
            f"partition sentinel is a symlink, refusing to follow: {sentinel}"
        )

    if sentinel.exists():
        owner = _read_sentinel_mode(sentinel)
        if owner is not mode:
            raise RunModeError(
                f"partition {directory} is owned by mode {owner.value!r} but was "
                f"opened as {mode.value!r} — refusing to mix modes (V2 contamination guard)"
            )
        return

    # No sentinel. Adopt only if provably empty; otherwise refuse (cannot prove
    # the pre-existing data belongs to this mode).
    if _has_payload(directory):
        raise RunModeError(
            f"partition {directory} holds unmarked data (no {SENTINEL_NAME}) — "
            f"refusing to claim it for mode {mode.value!r}; initialize a clean partition"
        )
    write_json(sentinel, {"mode": mode.value, "secured_at": now_iso})


class ModePartitionGuard:
    """Fail-closed boot guard that secures a run's shared partition.

    Call `secure()` once at trader boot, before any module writes to the
    partition's state_dir/log_dir. After it returns the partition is proven to
    belong to `partition.mode`; if it cannot prove that, it raises and the
    trader must not boot.
    """

    @staticmethod
    def secure(partition: ModePartition, *, now_iso: str) -> None:
        _secure_dir(partition.state_dir, partition.mode, now_iso)
        _secure_dir(partition.log_dir, partition.mode, now_iso)

    @staticmethod
    def assert_run_id_mode(run_id: str, mode: RunMode) -> None:
        """Guard that a run_id belongs to the active partition mode.

        Called at boot (``build_live_runtime``) right before the partition is secured, so the
        run_id stamped on every record this run persists is verified to match the partition's
        mode before any write happens — the record-level half of the mode firewall, complementing
        the directory-level ``secure`` guard. A mismatch means make_run_id / resolve_partition
        derived different modes (a wiring regression); fail closed rather than risk a cross-mode
        record landing in this partition.
        """
        actual = mode_of_run_id(run_id)
        if actual is not mode:
            raise RunModeError(
                f"run_id {run_id!r} is mode {actual.value!r} but partition is "
                f"{mode.value!r} — refusing cross-mode write"
            )
