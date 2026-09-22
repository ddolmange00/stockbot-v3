"""Live trading runtime boot (Phase 5D-2b-3 / b3-①).

Assembles the per-run facts the live KIS paper loop needs, and — critically —
secures the mode partition BEFORE anything writes to it. This is the single place
the contamination firewall (run_mode) and the provenance stamp (run_context) are
wired together at boot. It performs NO order submission and NO network call (the
token manager is constructed but not exercised; auth is probed by the loop, b3-②).

Order of operations is deliberate:
  1. import kis_auth at module load → its httpx/httpcore logger muting takes
     effect before any KIS HTTP call later in the process (Risk Reviewer MINOR-1).
  2. KisConfig.from_settings → paper (shadow read-only) | prod (live-order-capable),
     each fail-closed on an env/URL mismatch. The two live gates (ENABLE_TRADING +
     CONFIRM_LIVE_TRADING) are enforced downstream at KisOrderClient construction.
  3. mode-stamped run_id: order_loop routes KIS_ENV=prod → RunMode.LIVE (live partition,
     F5) and paper → RunMode.PAPER; the launcher's shadow runner boots COUNTERFACTUAL.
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

from stockbot.app.runtime.run_context import RunContext, RunSource, build_run_context
from stockbot.app.runtime.run_mode import (
    ModePartition,
    ModePartitionGuard,
    RunMode,
    make_run_id,
    resolve_partition,
)

# stockbot.shared.kis.auth imported first so its logger muting is active before any KIS HTTP.
from stockbot.shared.kis.auth import KisTokenManager, token_cache_path
from stockbot.shared.kis.config import (
    KisConfig,
    KisQuoteOnlyConfig,
    from_settings,
    from_trader_quote_settings,
)
from stockbot.shared.kis.rate_limiter import KisRateLimiter, parse_calls_per_sec, shared_limiter
from stockbot.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR
from stockbot.shared.utils.env_loader import Settings

__all__ = ["LiveRuntime", "QuoteStack", "build_live_runtime", "build_quote_stack"]

# 5D market is KR-cash, long-only. US is a future market on the same seam — the run's home
# market system is env-driven (``TRADER_MARKET``, domain = run_context.KNOWN_MARKETS {"KR","US"})
# so us_flow can boot the same runtime. Default "KR" keeps current behavior byte-identical when
# the env is unset; an out-of-domain value fails closed in build_run_context (RunContextError).
_DEFAULT_MARKET = "KR"
# Broker label is derived from the run mode (S4 F5): a LIVE (prod) run tapes as the real-money
# "kis" broker; paper/counterfactual runs use the mock-account read-only "kis_paper" credential.
# Domain enforced by run_context.KNOWN_BROKERS; an unlisted mode fails closed there.
_BROKER_BY_MODE: dict[RunMode, str] = {
    RunMode.LIVE: "kis",
    RunMode.PAPER: "kis_paper",
    RunMode.COUNTERFACTUAL: "kis_paper",
}


def _compact_stamp(now_iso: str) -> str:
    """Compact an ISO timestamp into a run_id-safe stamp (digits only, YYYYMMDDHHMMSS)."""
    digits = re.sub(r"\D", "", now_iso)
    if len(digits) < 8:
        raise ValueError(f"now_iso does not contain a usable timestamp: {now_iso!r}")
    return digits[:14]


@dataclass(frozen=True)
class LiveRuntime:
    """The assembled, partition-secured facts for one live run. No orders here."""

    config: KisConfig          # holds secrets; has a redacted __repr__
    run_id: str                # mode-stamped (live-… / paper-… / counterfactual-…)
    mode: RunMode
    partition: ModePartition   # secured: state_dir / log_dir under <root>/<mode>/
    run_context: RunContext    # provenance stamped onto every persisted record
    http: httpx.Client
    token_manager: KisTokenManager
    # P2-4: one KIS call throttle + counter for THIS process, shared by the read-only
    # client and the order client (both built from this runtime) so they draw on ONE
    # throttle/counter, not one each. NOTE: this is per-process only — it does NOT
    # coordinate across the scanner/observe/order processes; each throttles itself to
    # its own KIS_CALLS_PER_SEC share (cross-process budget = P2-6, future). None only
    # in legacy/test runtimes built directly.
    rate_limiter: KisRateLimiter | None = None

    def redacted(self) -> dict[str, object]:
        """Secret-free boot summary (safe to log)."""
        return {
            "run_id": self.run_id,
            "mode": self.mode.value,
            "state_dir": str(self.partition.state_dir),
            "log_dir": str(self.partition.log_dir),
            "provenance": self.run_context.to_dict(),
            "config": self.config.redacted(),
            "kis_rate_cap": (
                self.rate_limiter.proactive_cap_enabled
                if self.rate_limiter is not None
                else None
            ),
        }


@dataclass(frozen=True)
class QuoteStack:
    """Optional SECOND quote-only KIS stack for the trader process (P2-6 Option A).

    Account-less by construction (KisQuoteOnlyConfig has no account field — building an
    order client from it is structurally impossible), so the split moves ONLY read-only
    snapshot/quote traffic onto the second app key; balance/order/reconcile stay on the
    main paper credential. Own token manager (fingerprint-keyed disk cache, P2-3 동형)
    and own rate limiter (env ``KIS_QUOTE_CALLS_PER_SEC``) — a throttle is per-app-key,
    so the two keys must NOT share one limiter.
    """

    config: KisQuoteOnlyConfig   # holds secrets — never log (redacted __repr__)
    token_manager: KisTokenManager
    rate_limiter: KisRateLimiter

    def redacted(self) -> dict[str, object]:
        """Secret-free boot summary (safe to log)."""
        return {
            "config": self.config.redacted(),
            "kis_quote_rate_cap": self.rate_limiter.proactive_cap_enabled,
        }


def build_quote_stack(
    settings: Settings,
    *,
    http: httpx.Client,
    probe_auth: bool = False,
) -> QuoteStack | None:
    """Assemble the optional quote-split stack from ``KIS_QUOTE_*`` env (None = not configured).

    Fail-closed on a HALF-configured namespace (missing secret / env / wrong host →
    KisConfigError from the config builder propagates: the operator just edited env,
    that is the moment to fail loudly). ``probe_auth=True`` eagerly issues the token so
    a TOTAL quote-auth failure surfaces at boot as :class:`KisAuthError` — the caller
    decides whether to fall back to the single-key path (observe/order mains do, with a
    CRITICAL log: a transient KIS outage must not kill the whole data day) or abort.

    The httpx client is SHARED with the main runtime (connection pooling across hosts is
    safe); the token cache is fingerprint-keyed (P2-3) so the second credential gets its
    own cache file and never clobbers the paper token.
    """
    config = from_trader_quote_settings(settings)
    if config is None:
        return None
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, http, cache_path=token_cache)
    if probe_auth:
        token_manager.token()  # raises KisAuthError on total auth failure (값 캡처 금지)
    # F-8: 앱키당 limiter 1개 — 스캔 스레드(build_quote_client)와 같은 quote 앱키 공유.
    rate_limiter = shared_limiter(
        config.app_key,
        max_calls_per_sec=parse_calls_per_sec(settings.get("KIS_QUOTE_CALLS_PER_SEC")),
    )
    return QuoteStack(config=config, token_manager=token_manager, rate_limiter=rate_limiter)


def build_live_runtime(
    settings: Settings,
    *,
    now_iso: str,
    nonce: str,
    http: httpx.Client | None = None,
    mode: RunMode = RunMode.PAPER,
) -> LiveRuntime:
    """Assemble + partition-secure the live runtime. No network, no orders.

    Assumes TraderEnvGuard.check(settings) already ran at process boot. Raises
    (KisConfigError / RunModeError / RunContextError) fail-closed on any
    inconsistency so the process refuses to start rather than trade misconfigured.

    ``mode`` selects the write partition + run_id stamp + broker label (``_BROKER_BY_MODE``):
    order_loop passes LIVE for a prod (real-money) run → ``<root>/live/`` partition + broker "kis"
    (S4 F5), or PAPER for a mock-account run → ``<root>/paper/``. ``observe_loop`` (the launcher's
    no-order shadow runner) passes COUNTERFACTUAL so its faithful-shadow trade_events land in a
    physically-disjoint ``<root>/counterfactual/`` partition — never a trading ledger (the V2
    dual-mode-ledger 死 firewall, run_mode.py). The KIS ``config`` is whatever ``from_settings``
    resolves from KIS_ENV (paper read-only | prod live); mode only changes the run_id stamp, the
    write partition, and the broker label. flow/10/plan/03 D0-S1.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    config = from_settings(settings)                 # paper (shadow) | prod (live), fail-closed on env/URL

    run_id = make_run_id(mode, _compact_stamp(now_iso), nonce)

    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    log_root = settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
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
        broker=_BROKER_BY_MODE[mode],
        account_no=config.account_no,
        market=settings.get("TRADER_MARKET", _DEFAULT_MARKET) or _DEFAULT_MARKET,
        source=RunSource.ORCHESTRATOR,
    )

    client = http if http is not None else httpx.Client(timeout=15.0)
    # P2-3: shared on-disk token cache under DATA_STATE_DIR (NOT the mode partition)
    # so the scanner + observe + order processes that share the paper app key reuse ONE
    # issuance. Keyed by env AND credential fingerprint, so different keys never clobber
    # one file (the fingerprint binding inside also refuses a foreign token). atomic
    # write -> file mode 0600 (mkstemp).
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, client, cache_path=token_cache)
    # P2-4: proactive cap is opt-in (env KIS_CALLS_PER_SEC, per-process share);
    # unset = cap disabled, leaving the reactive cooldown + call counter active.
    rate_limiter = shared_limiter(
        config.app_key,
        max_calls_per_sec=parse_calls_per_sec(settings.get("KIS_CALLS_PER_SEC")),
    )

    return LiveRuntime(
        config=config,
        run_id=run_id,
        mode=mode,
        partition=partition,
        run_context=run_context,
        http=client,
        token_manager=token_manager,
        rate_limiter=rate_limiter,
    )
