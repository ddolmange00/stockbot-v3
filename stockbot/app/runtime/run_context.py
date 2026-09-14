"""Run provenance context (Phase 5D-2b-2).

Every persisted artifact (order, fill, decision, dashboard snapshot, counterfactual
result) carries a RunContext so it is traceable to exactly WHICH run produced it.
This is the second contamination defense after the mode partition: the partition
keeps modes in disjoint trees, and the provenance stamp lets us tell apart records
WITHIN reach of analysis (live vs counterfactual, orchestrator vs manual probe,
which broker, which account, which market). V2 died because records could not be
told apart after the fact (memory: feedback-traceability) — this makes every
record self-identifying.

Provenance keys (operator-requested):
  run_id        — mode-stamped id (from run_mode.make_run_id)
  mode          — paper / counterfactual (RunMode)
  broker        — kis_paper (kis_prod is Phase 6)
  account_hash  — sha256(account_no)[:12]; the raw account number is NEVER stored
                  or logged, only this stable non-reversible fingerprint
  market        — KR (US later)
  source        — which producer emitted the record (orchestrator / manual_probe / ...)

Pure: stdlib only, no network, no secrets at rest (account is hashed).
"""
from __future__ import annotations

import hashlib
from dataclasses import dataclass
from enum import StrEnum

from stockbot.app.runtime.run_mode import RunMode, mode_of_run_id


class RunContextError(Exception):
    """Raised when a run context is internally inconsistent (fail-closed)."""


class RunSource(StrEnum):
    """Which producer emitted a record — keeps manual probes out of the strategy tape."""

    ORCHESTRATOR = "orchestrator"   # the autonomous trading loop
    MANUAL_PROBE = "manual_probe"   # operator-driven one-off (e.g. the 빙그레 buy)
    EXIT_MANAGER = "exit_manager"   # protective/exit path
    RECONCILER = "reconciler"       # broker-truth reconciliation
    COUNTERFACTUAL = "counterfactual"  # offline what-if analyzer


# KR-cash, long-only today. US is a future market on the same seam.
KNOWN_MARKETS = frozenset({"KR", "US"})
# "kis_paper" = mock-account read-only credential (paper/counterfactual runs); "kis" = real-money
# prod account (RunMode.LIVE, S4 F5). Each broker label is derived from the run mode in live_boot.
KNOWN_BROKERS = frozenset({"kis_paper", "kis"})


def account_fingerprint(account_no: str) -> str:
    """Non-reversible, stable fingerprint of an account number (never store raw)."""
    if not account_no or not account_no.strip():
        raise RunContextError("account_no must be non-empty for fingerprinting")
    return hashlib.sha256(account_no.strip().encode("utf-8")).hexdigest()[:12]


@dataclass(frozen=True)
class RunContext:
    """Immutable provenance carried by every persisted record of a run."""

    run_id: str
    mode: RunMode
    broker: str
    account_hash: str
    market: str
    source: RunSource

    def to_dict(self) -> dict[str, str]:
        return {
            "run_id": self.run_id,
            "mode": self.mode.value,
            "broker": self.broker,
            "account_hash": self.account_hash,
            "market": self.market,
            "source": self.source.value,
        }

    def with_source(self, source: RunSource) -> RunContext:
        """Same run, different producer (e.g. orchestrator -> exit_manager)."""
        return RunContext(
            run_id=self.run_id, mode=self.mode, broker=self.broker,
            account_hash=self.account_hash, market=self.market, source=source,
        )


def build_run_context(
    *,
    run_id: str,
    broker: str,
    account_no: str,
    market: str,
    source: RunSource,
) -> RunContext:
    """Build a validated RunContext. Fail-closed on any inconsistency.

    The mode is derived from the run_id prefix (single source of truth) rather
    than passed separately, so the stamp can never disagree with the id.
    account_no is hashed immediately and not retained.
    """
    mode = mode_of_run_id(run_id)  # raises if run_id is not mode-stamped
    if broker not in KNOWN_BROKERS:
        raise RunContextError(f"unknown broker {broker!r}; allowed: {sorted(KNOWN_BROKERS)}")
    if market not in KNOWN_MARKETS:
        raise RunContextError(f"unknown market {market!r}; allowed: {sorted(KNOWN_MARKETS)}")
    if not isinstance(source, RunSource):
        raise RunContextError(f"source must be a RunSource, got {type(source).__name__}")
    return RunContext(
        run_id=run_id,
        mode=mode,
        broker=broker,
        account_hash=account_fingerprint(account_no),
        market=market,
        source=source,
    )
