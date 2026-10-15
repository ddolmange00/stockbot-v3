"""Institutional holdings of a US security (SEC Form 13F) — the company analysis's
``institutional_ownership`` section.

Read from the analysis lake's ``sec_13f_filings.v1`` / ``sec_13f_holdings.v1`` through
``stockcore.sec_13f_ownership`` (Rust ``stock_analysis::sec_13f::ownership``, which now holds the rules
this module's ``build_institutional_ownership`` held: a report usable from the UTC day after its filing
date, amendments replayed — ``NEW HOLDINGS`` adds to the manager's report, any other report restates it —,
a quarter counted 48 days after its end, the two latest compared over the managers that filed both). One
rule is new: a quarter counts only when the lake's filing windows cover its whole filing deadline (period
end + 1 … + 45 days), so late filings in a later window never pass for a quarter's holdings; a quarter
withheld for that reason is named (``withheld_periods``) and stated in the section's evidence.

The Rust producer ``stock-filings sec-13f`` keeps the lake current; the legacy SQLite index
(``data/observe/sec_13f``, two windows read by hand on 2026-08-13 with ``scripts/ingest_sec_13f.py``) is
no longer read.
"""
from __future__ import annotations

import json
import re
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path

from stockbot.shared.contracts.company_analysis import InstitutionalOwnershipSnapshot

_CUSIP_RE = re.compile(r"^[A-Z0-9]{9}$")
_EPOCH = datetime(1970, 1, 1, tzinfo=UTC)


def _canonical_cusip(value: object) -> str:
    cusip = str(value or "").strip().upper()
    if not _CUSIP_RE.fullmatch(cusip):
        raise ValueError(f"CUSIP must be exactly 9 alphanumeric characters, got {value!r}")
    return cusip


def cutoff_ns(pit_cutoff: str | None) -> int:
    """The analysis cutoff (ISO, ``Z`` allowed; ``None`` = now) as UTC nanoseconds, exactly."""
    cutoff = (
        datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
        if pit_cutoff else datetime.now(UTC)
    )
    return (cutoff - _EPOCH) // timedelta(microseconds=1) * 1_000


@dataclass(frozen=True)
class Sec13FRead:
    """One ``stockcore.sec_13f_ownership`` answer."""

    snapshot: InstitutionalOwnershipSnapshot | None
    #: The filing windows read (``YYYY-MM-DD_YYYY-MM-DD``), oldest first.
    windows: tuple[str, ...] = ()
    #: Quarters not counted because the windows do not cover their filing deadline.
    withheld_periods: tuple[str, ...] = ()

    def withheld_note(self) -> str | None:
        """Why a quarter is missing, or ``None``."""
        if not self.withheld_periods:
            return None
        return (
            f"13F 분기 {', '.join(self.withheld_periods)} 미집계 — lake 의 13F 데이터셋 창이 그 분기의 "
            "제출 기한(분기말+1~45일)을 다 덮지 않음(sec_13f_filings.v1 — stock-filings sec-13f)"
        )


class Sec13FCacheClient:
    """``institutional_ownership`` from the analysis lake ``analysis_root`` (``…/lake/analysis``)."""

    def __init__(self, analysis_root: Path) -> None:
        self.analysis_root = Path(analysis_root).resolve()

    def read(self, cusip: str, *, pit_cutoff: str | None = None) -> Sec13FRead:
        target = _canonical_cusip(cusip)
        import stockcore

        if not hasattr(stockcore, "sec_13f_ownership"):
            raise RuntimeError(
                "설치된 stockcore 에 sec_13f_ownership 바인딩이 없음 — rust/stock-py 를 다시 설치해야 한다"
            )
        answer = json.loads(stockcore.sec_13f_ownership(
            str(self.analysis_root), target, cutoff_ns(pit_cutoff),
        ))
        raw = answer.get("snapshot")
        return Sec13FRead(
            snapshot=InstitutionalOwnershipSnapshot.from_dict(raw) if isinstance(raw, dict) else None,
            windows=tuple(
                str(row.get("window")) for row in answer.get("windows") or () if isinstance(row, dict)
            ),
            withheld_periods=tuple(str(period) for period in answer.get("withheld_periods") or ()),
        )

    def fetch(
        self, cusip: str, *, pit_cutoff: str | None = None,
    ) -> InstitutionalOwnershipSnapshot | None:
        return self.read(cusip, pit_cutoff=pit_cutoff).snapshot


__all__ = ["Sec13FCacheClient", "Sec13FRead", "cutoff_ns"]
