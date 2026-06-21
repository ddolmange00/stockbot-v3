"""Candidate-loader data models -- the boundary record between v3_discord and v3_trader.

v3_discord writes shared/candidates/{market}_{scan_mode}_{date}.json; the loader reads that
directory and turns it into a LoadReport. The report surfaces BOTH accepted files and the
reason each rejected file was dropped, so a downstream notifier can explain "왜 제외됐는지".

A rejection is NOT an error -- it is the loader doing its job as the watchlist garbage filter
(scanner 원칙: 쓰레기 거르기 우선). SKIP differs from REJECT: skipped files are simply not this
process's responsibility (a dev `sample_` fixture, or another market's file), so they carry no
reason and never reach the trader.
"""
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from engine.shared.contracts.candidate_schema import CandidateFile


class RejectReason(StrEnum):
    UNREADABLE_JSON = "unreadable_json"        # file is not valid JSON / unreadable
    SCHEMA_INVALID = "schema_invalid"          # parse_candidate_file raised
    STALE_TRADING_DATE = "stale_trading_date"  # built for a different trading day
    EXPIRED = "expired"                        # expires_at is in the past
    DATA_CORRUPT = "data_corrupt"              # data_quality.status == CORRUPT
    DATA_STALE = "data_stale"                  # data_quality.status == STALE
    NO_CANDIDATES = "no_candidates"            # parsed OK but the list is empty


class SkipReason(StrEnum):
    SAMPLE_FIXTURE = "sample_fixture"          # filename starts with sample_
    OTHER_MARKET = "other_market"              # file.market not in the requested set


@dataclass(frozen=True)
class RejectedFile:
    path: str
    reason: RejectReason
    detail: str
    market: str | None = None  # None when the file could not be parsed far enough to know

    def to_dict(self) -> dict[str, Any]:
        return {
            "path": self.path,
            "reason": self.reason.value,
            "detail": self.detail,
            "market": self.market,
        }


@dataclass(frozen=True)
class SkippedFile:
    path: str
    reason: SkipReason

    def to_dict(self) -> dict[str, Any]:
        return {"path": self.path, "reason": self.reason.value}


@dataclass(frozen=True)
class LoadReport:
    """Outcome of scanning the candidates directory once.

    accepted: files that passed every gate and are safe to build a watchlist from.
    rejected: files that failed a gate, each with a machine reason + human detail.
    skipped:  files that are not this process's concern (fixtures / other markets).
    """

    loaded_at_utc: str
    accepted: tuple[CandidateFile, ...]
    rejected: tuple[RejectedFile, ...]
    skipped: tuple[SkippedFile, ...]

    def to_dict(self) -> dict[str, Any]:
        return {
            "loaded_at_utc": self.loaded_at_utc,
            "accepted": [f.to_dict() for f in self.accepted],
            "rejected": [r.to_dict() for r in self.rejected],
            "skipped": [s.to_dict() for s in self.skipped],
        }
