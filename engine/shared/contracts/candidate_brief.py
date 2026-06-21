"""V3 candidate_brief.v1 contract — a human-readable BRIEFING of a scan candidate (P8-1).

WHAT THIS IS (대표님 "선정 이유 간단 설명"): a fixed 7-section explanation of WHY a candidate
was surfaced and WHAT to watch — produced by the scanner side, consumed by the Discord bot /
dashboard for display. It is an OBSERVATION/EXPLANATION artifact, NOT a trade instruction.

WHAT THIS IS NOT (the same boundary candidate.v1 enforces — security.md "매수 신호 아님"):
this carries NO order intent. There is deliberately NO action/buy/sell/order field, NO
EntryAction, and this module imports NOTHING from v3_trader. The LLM's role is description
ONLY (architecture.md "Ollama = Advisor. 최종 주문권자 아님") — so even the optional
``llm_summary`` is prose, never a directive. The 7 sections are DETERMINISTIC (built from the
candidate's own facts); the LLM summary is an OPTIONAL natural-language restatement that is
None whenever ollama is unavailable (fail-soft), so a brief is always complete without it.

7 FIXED SECTIONS (PHASES P8-1): 판단 / 근거 / 진입조건 / 무효화 / 리스크 / 데이터품질 / 다음관찰.
Each is a plain string, ALWAYS present (deterministic). Empty facts yield an honest "정보 없음"
rather than a fabricated claim (원칙 A).

SEAM: engine/shared/contracts/ (PHASES.md:207 권고). v3_discord (scanner) WRITES it, the Discord bot
and dashboard READ it — neither the trader's order path nor candidate.v1's trade boundary is
touched. Persisted via atomic_json like candidate.v1; older files parse forward (optional fields).
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

__all__ = [
    "SCHEMA_VERSION",
    "BriefFile",
    "CandidateBrief",
    "CandidateBriefError",
]

SCHEMA_VERSION = "candidate_brief.v1"


class CandidateBriefError(ValueError):
    """Raised when a CandidateBrief/BriefFile fails a construction or parse invariant."""


# Fields that would turn a briefing into a trade instruction — forbidden, mirroring candidate.v1's
# _FORBIDDEN_FIELDS EXACTLY (candidate_schema.py; security.md "Candidate 파일 계약" 금지 필드).
# Includes order_type (Codex: a brief must reject the same trade fields candidate.v1 does). A
# brief explains; it never orders.
_FORBIDDEN_KEYS = frozenset(
    {
        "action", "buy", "sell", "order_side", "trade_eligible",
        "entry_signal", "buy_signal", "order_type",
    }
)


def _req_str(d: dict[str, Any], key: str) -> str:
    """Require a real string (reject None/number/bool). ``str(None)`` would smuggle a "None"
    section past the non-empty check, and ``str(1)`` would coerce a number — fail loud instead."""
    v = d[key]
    if not isinstance(v, str):
        raise CandidateBriefError(f"{key} must be a string, got {type(v).__name__}")
    return v


def _req_rank(d: dict[str, Any]) -> int:
    """Require an integer rank (reject bool: ``int(True)`` would silently become 1)."""
    v = d["rank"]
    if isinstance(v, bool) or not isinstance(v, int):
        raise CandidateBriefError(f"rank must be an int, got {v!r}")
    return v


@dataclass(frozen=True)
class CandidateBrief:
    """A 7-section human-readable briefing for one candidate. Display-only, no order intent."""

    symbol: str
    rank: int
    # --- the 7 fixed deterministic sections (always present) ---
    verdict: str            # 판단 — observation-state summary (NOT a buy/sell call)
    rationale: str          # 근거 — which signals/votes surfaced it
    entry_conditions: str   # 진입조건 — activation gates + level geometry to watch
    invalidation: str       # 무효화 — what would kill the thesis
    risks: str              # 리스크 — risk_flags + data warnings
    data_quality: str       # 데이터품질 — freshness/provider honesty
    next_watch: str         # 다음관찰 — what to monitor next
    # --- optional LLM natural-language summary (None when ollama unavailable) ---
    llm_summary: str | None = None
    generated_at_utc: str = ""

    def __post_init__(self) -> None:
        if not self.symbol.strip():
            raise CandidateBriefError("symbol must be non-empty")
        if not (isinstance(self.rank, int) and not isinstance(self.rank, bool) and self.rank >= 1):
            raise CandidateBriefError(f"rank must be int >= 1, got {self.rank!r}")
        for name in (
            "verdict", "rationale", "entry_conditions", "invalidation",
            "risks", "data_quality", "next_watch",
        ):
            val = getattr(self, name)
            if not isinstance(val, str) or not val.strip():
                raise CandidateBriefError(f"section {name!r} must be a non-empty string")

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "symbol": self.symbol,
            "rank": self.rank,
            "verdict": self.verdict,
            "rationale": self.rationale,
            "entry_conditions": self.entry_conditions,
            "invalidation": self.invalidation,
            "risks": self.risks,
            "data_quality": self.data_quality,
            "next_watch": self.next_watch,
            "generated_at_utc": self.generated_at_utc,
        }
        if self.llm_summary is not None:  # omitted when absent (older-file byte stability)
            out["llm_summary"] = self.llm_summary
        return out

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> CandidateBrief:
        forbidden = _FORBIDDEN_KEYS & set(d)
        if forbidden:
            # A brief that smuggled an order field is corrupt by contract — reject it.
            raise CandidateBriefError(f"brief carries forbidden trade field(s): {sorted(forbidden)}")
        try:
            return cls(
                symbol=_req_str(d, "symbol"),
                rank=_req_rank(d),
                verdict=_req_str(d, "verdict"),
                rationale=_req_str(d, "rationale"),
                entry_conditions=_req_str(d, "entry_conditions"),
                invalidation=_req_str(d, "invalidation"),
                risks=_req_str(d, "risks"),
                data_quality=_req_str(d, "data_quality"),
                next_watch=_req_str(d, "next_watch"),
                llm_summary=(None if d.get("llm_summary") is None else str(d["llm_summary"])),
                generated_at_utc=str(d.get("generated_at_utc", "")),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise CandidateBriefError(f"corrupt CandidateBrief: {exc}") from exc


@dataclass(frozen=True)
class BriefFile:
    """Root document: the briefings for one scan's candidates, written atomically.

    Mirrors candidate.v1's file shape (provenance + a list) so the bot/dashboard read it the
    same way. Carries the same market/mode/date provenance so a brief is traceable to its scan.
    """

    schema_version: str
    market: str
    mode: str
    scan_kst_date: str
    generated_at_utc: str
    briefs: tuple[CandidateBrief, ...]

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "market": self.market,
            "mode": self.mode,
            "scan_kst_date": self.scan_kst_date,
            "generated_at_utc": self.generated_at_utc,
            "briefs": [b.to_dict() for b in self.briefs],
        }

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> BriefFile:
        # Fail loud on a wrong/old/future schema version (candidate.v1 does the same) — an
        # unrecognized file must not parse as if it were a valid current contract.
        version = str(d.get("schema_version", ""))
        if version != SCHEMA_VERSION:
            raise CandidateBriefError(
                f"schema_version must be {SCHEMA_VERSION!r}, got {version!r}"
            )
        try:
            briefs = tuple(CandidateBrief.from_dict(x) for x in d["briefs"])
            return cls(
                schema_version=version,
                market=str(d["market"]),
                mode=str(d["mode"]),
                scan_kst_date=str(d["scan_kst_date"]),
                generated_at_utc=str(d["generated_at_utc"]),
                briefs=briefs,
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise CandidateBriefError(f"corrupt BriefFile: {exc}") from exc
