"""load_report -- scan shared/candidates/ once and classify every file.

This is the v3_trader INPUT boundary: it consumes the candidate.v1 files written by
v3_discord and decides which are safe to build today's watchlist from. It is the natural
home of the market-routing seam -- a KR-only trader passes markets={"KR"} and US files are
SKIPPED (not rejected), so the same directory can serve multiple market processes later
without any core change.

Pure read-only + deterministic: it never writes, never mutates shared/, and sorts files so
the report order is stable. Side effects (Telegram notify, watchlist build) belong to the
caller. Branch order per file (architecture rule H -- enumerate before computing):

  C1 sample_ prefix          -> SKIP  sample_fixture
  C2 read_json raises        -> REJECT unreadable_json
  C3 parse_candidate_file    -> REJECT schema_invalid
  C4 markets filter mismatch -> SKIP  other_market
  C5 trading_date != today   -> REJECT stale_trading_date
  C6 expired                 -> REJECT expired
  C7 data_quality CORRUPT    -> REJECT data_corrupt
  C8 data_quality STALE      -> REJECT data_stale
  C9 candidates empty        -> REJECT no_candidates
  C10 otherwise              -> ACCEPT

A missing/empty directory is not an error (the loop may poll before any scan ran): it yields
an empty report. The market check runs before the date/expiry checks so another market's file
is quietly skipped rather than logged as a stale-date rejection.
"""
from __future__ import annotations

import json
from datetime import datetime
from pathlib import Path

from engine.activation.candidate_loader.models import (
    LoadReport,
    RejectedFile,
    RejectReason,
    SkippedFile,
    SkipReason,
)
from engine.shared.contracts.candidate_schema import CandidateFile, parse_candidate_file
from engine.shared.contracts.grant_reconstruction import compare_grants
from engine.shared.utils.atomic_json import read_json
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import is_expired, trading_date_str, utc_now_iso

log = get_logger(__name__)

_SAMPLE_PREFIX = "sample_"


def load_report(
    candidates_dir: str | Path,
    *,
    today: str | None = None,
    markets: frozenset[str] | None = None,
    now: datetime | None = None,
) -> LoadReport:
    """Scan candidates_dir once and classify every *.json file.

    today: trading date to require (YYYY-MM-DD); defaults to the current UTC trading date.
    markets: if given, only files whose `market` is in this set are considered; others are
             SKIPPED. None means accept any market.
    now: reference clock for the C6 expiry check; defaults to wall-clock utc_now (production
         intake). Injectable so the expiry gate is deterministic in tests and clock-consistent
         with callers (mirrors ``today`` for the C5 date gate; order_tick/observe_loop already
         inject their loop clock into ``is_expired``, this closes the same seam at loader intake).
    """
    today = today or trading_date_str()
    candidates_dir = Path(candidates_dir)

    accepted: list[CandidateFile] = []
    rejected: list[RejectedFile] = []
    skipped: list[SkippedFile] = []

    if not candidates_dir.is_dir():
        log.warning("candidates_dir_missing", extra={"dir": str(candidates_dir)})
        return LoadReport(
            loaded_at_utc=utc_now_iso(), accepted=(), rejected=(), skipped=()
        )

    for path in sorted(candidates_dir.glob("*.json")):
        outcome = _classify(path, today=today, markets=markets, now=now)
        if isinstance(outcome, CandidateFile):
            accepted.append(outcome)
        elif isinstance(outcome, RejectedFile):
            rejected.append(outcome)
        else:
            skipped.append(outcome)

    report = LoadReport(
        loaded_at_utc=utc_now_iso(),
        accepted=tuple(accepted),
        rejected=tuple(rejected),
        skipped=tuple(skipped),
    )
    log.info(
        "candidate_load_report",
        extra={
            "dir": str(candidates_dir),
            "today": today,
            "accepted": len(accepted),
            "rejected": len(rejected),
            "skipped": len(skipped),
            # Provenance trace: tie each accepted file back to its producing run.
            # None for legacy files written before provenance stamping existed.
            "accepted_run_ids": [
                cf.provenance.run_id if cf.provenance is not None else None
                for cf in accepted
            ],
        },
    )
    # 배선 ②-s2 (measurement-only): trader-side re-derives each candidate's playbook grant from its
    # carried evidence and compares to the FILE grant (dual-run). Pure observation — the file grant
    # stays authoritative for consumption (this call reads the same accepted files, mutates nothing).
    # The cutover is a separate slice, gated on shadow divergence == 0.
    _measure_grant_divergence(accepted)
    return report


def _measure_grant_divergence(accepted: tuple[CandidateFile, ...]) -> None:
    """Dual-run measurement stamp: reconstruct vs file grant, aggregated over accepted candidates.

    MEASUREMENT-ONLY — logs a structured stamp (homolog of ``candidate_load_report``), touches no
    consumption path, mutates nothing. Aggregates three axes across all accepted candidates:
      • agree                — reconstruction grant set == file grant set (excluding unreconstructable)
      • divergence           — they differ (a candidate is counted once if either side has an extra)
      • unreconstructable    — candidates whose file grant carries a ranker-composite playbook that
                               the reconstruction structurally cannot judge (excluded from divergence)
    A per-candidate divergence sample (symbol + the honest symmetric difference) is emitted so a
    shadow run can see WHICH strategy diverged. Silent when nothing accepted (no candidates to judge).
    """
    total = 0
    agree = 0
    divergent = 0
    unreconstructable = 0
    samples: list[dict[str, object]] = []
    for cf in accepted:
        for item in cf.candidates:
            total += 1
            cmp = compare_grants(item)
            if cmp.unreconstructable:
                unreconstructable += 1
            if cmp.agree:
                agree += 1
            else:
                divergent += 1
                samples.append({
                    "symbol": item.symbol,
                    "missing_in_reconstruction": list(cmp.missing_in_reconstruction),
                    "extra_in_reconstruction": list(cmp.extra_in_reconstruction),
                })
    if total == 0:
        return
    log.info(
        "grant_reconstruction_dual_run",
        extra={
            "candidates": total,
            "agree": agree,
            "divergence": divergent,
            "unreconstructable": unreconstructable,
            "divergence_samples": samples,
        },
    )


def _classify(
    path: Path, *, today: str, markets: frozenset[str] | None, now: datetime | None = None
) -> CandidateFile | RejectedFile | SkippedFile:
    p = str(path)

    # C1: dev fixture -- never a trader concern
    if path.name.startswith(_SAMPLE_PREFIX):
        return SkippedFile(path=p, reason=SkipReason.SAMPLE_FIXTURE)

    # C2: must be readable JSON
    try:
        raw = read_json(path)
    except (FileNotFoundError, json.JSONDecodeError, OSError) as exc:
        return RejectedFile(p, RejectReason.UNREADABLE_JSON, str(exc))

    # C3: must satisfy the candidate.v1 contract
    try:
        cf = parse_candidate_file(raw)
    except Exception as exc:  # CandidateSchemaError (ValueError subclass) -- detail kept
        return RejectedFile(p, RejectReason.SCHEMA_INVALID, str(exc))

    # C4: market routing seam -- another market's file is not this process's responsibility
    if markets is not None and cf.market not in markets:
        return SkippedFile(path=p, reason=SkipReason.OTHER_MARKET)

    # C5: must be for today's session
    if cf.trading_date != today:
        return RejectedFile(
            p, RejectReason.STALE_TRADING_DATE,
            f"trading_date {cf.trading_date} != today {today}", market=cf.market,
        )

    # C6: must not be past its expiry
    if is_expired(cf.expires_at, now=now):
        return RejectedFile(
            p, RejectReason.EXPIRED, f"expired at {cf.expires_at}", market=cf.market
        )

    # C7/C8: must not be built on corrupt/stale scan data
    if cf.data_quality.status == "CORRUPT":
        return RejectedFile(
            p, RejectReason.DATA_CORRUPT, "data_quality.status=CORRUPT", market=cf.market
        )
    if cf.data_quality.status == "STALE":
        return RejectedFile(
            p, RejectReason.DATA_STALE, "data_quality.status=STALE", market=cf.market
        )

    # C9: an empty watchlist is nothing to trade
    if not cf.candidates:
        return RejectedFile(
            p, RejectReason.NO_CANDIDATES, "candidates list is empty", market=cf.market
        )

    # C10: safe to build a watchlist from
    return cf
