"""Live trading runtime boot (Phase 5D-2b-3 / b3-①).

Assembles the per-run facts the live KIS paper loop needs, and — critically —
secures the mode partition BEFORE anything writes to it. This is the single place
the contamination firewall (run_mode) and the provenance stamp (run_context) are
wired together at boot. It performs NO order submission and NO network call (the
token manager is constructed but not exercised; auth is probed by the loop, b3-②).

Order of operations is deliberate:
  1. import kis_auth at module load → its httpx/httpcore logger muting takes
     effect before any KIS HTTP call later in the process (Risk Reviewer MINOR-1).
  2. KisConfig.from_settings → paper-only fail-closed (prod refused until Phase 6).
  3. mode-stamped run_id (run_mode is single live mode = PAPER in 5D; counterfactual
     is a separate offline entrypoint and never boots here).
  4. resolve + SECURE the mode partition (fail-closed if a foreign/unmarked
     partition is present) — no shared write may happen before this returns.
  5. RunContext provenance (account hashed, never stored raw).

Pure of hidden clocks/randomness: the caller injects now_iso + nonce (so the
run_id is deterministic in tests) and may inject the httpx.Client (MockTransport
in tests). Nothing here is mutated after construction.
"""
from __future__ import annotations

import re
from dataclasses import dataclass

import httpx

from common.utils.env_loader import Settings

# kis_auth imported first so its logger muting is active before any KIS HTTP.
from v3_trader.execution.kis_auth import KisTokenManager
from v3_trader.execution.kis_config import KisConfig, from_settings
from v3_trader.runtime.run_context import RunContext, RunSource, build_run_context
from v3_trader.runtime.run_mode import (
    ModePartition,
    ModePartitionGuard,
    RunMode,
    make_run_id,
    resolve_partition,
)

__all__ = ["LiveRuntime", "build_live_runtime"]

# 5D market is KR-cash, long-only. US is a future market on the same seam.
_MARKET = "KR"
_BROKER = "kis_paper"


def _compact_stamp(now_iso: str) -> str:
    """Compact an ISO timestamp into a run_id-safe stamp (digits only, YYYYMMDDHHMMSS)."""
    digits = re.sub(r"\D", "", now_iso)
    if len(digits) < 8:
        raise ValueError(f"now_iso does not contain a usable timestamp: {now_iso!r}")
    return digits[:14]


@dataclass(frozen=True)
class LiveRuntime:
    """The assembled, partition-secured facts for one live paper run. No orders here."""

    config: KisConfig          # holds secrets; has a redacted __repr__
    run_id: str                # mode-stamped (paper-...)
    mode: RunMode
    partition: ModePartition   # secured: state_dir / log_dir under <root>/paper/
    run_context: RunContext    # provenance stamped onto every persisted record
    http: httpx.Client
    token_manager: KisTokenManager

    def redacted(self) -> dict[str, object]:
        """Secret-free boot summary (safe to log)."""
        return {
            "run_id": self.run_id,
            "mode": self.mode.value,
            "state_dir": str(self.partition.state_dir),
            "log_dir": str(self.partition.log_dir),
            "provenance": self.run_context.to_dict(),
            "config": self.config.redacted(),
        }


def build_live_runtime(
    settings: Settings,
    *,
    now_iso: str,
    nonce: str,
    http: httpx.Client | None = None,
) -> LiveRuntime:
    """Assemble + partition-secure the live paper runtime. No network, no orders.

    Assumes TraderEnvGuard.check(settings) already ran at process boot. Raises
    (KisConfigError / RunModeError / RunContextError) fail-closed on any
    inconsistency so the process refuses to start rather than trade misconfigured.
    """
    config = from_settings(settings)                 # paper-only fail-closed
    mode = RunMode.PAPER                              # single live mode in 5D

    run_id = make_run_id(mode, _compact_stamp(now_iso), nonce)

    state_root = settings.get("SHARED_STATE_DIR", "shared/state") or "shared/state"
    log_root = settings.get("SHARED_LOG_DIR", "shared/logs") or "shared/logs"
    partition = resolve_partition(mode, state_root=state_root, log_root=log_root)
    # Tie the run_id we will stamp on every persisted record to the partition we are about to
    # secure: the run_id's embedded mode MUST equal the partition's mode. run_id (make_run_id) and
    # partition (resolve_partition) derive their mode independently from `mode`, so this catches a
    # future drift between the two derivations before a single cross-mode record can be written —
    # the record-level half of the mode firewall (the V2 dual-mode-ledger 死 the keystone prevents).
    ModePartitionGuard.assert_run_id_mode(run_id, partition.mode)
    ModePartitionGuard.secure(partition, now_iso=now_iso)  # fail-closed before any write

    run_context = build_run_context(
        run_id=run_id,
        broker=_BROKER,
        account_no=config.account_no,
        market=_MARKET,
        source=RunSource.ORCHESTRATOR,
    )

    client = http if http is not None else httpx.Client(timeout=15.0)
    token_manager = KisTokenManager(config, client)

    return LiveRuntime(
        config=config,
        run_id=run_id,
        mode=mode,
        partition=partition,
        run_context=run_context,
        http=client,
        token_manager=token_manager,
    )
