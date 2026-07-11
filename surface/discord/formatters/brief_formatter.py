"""Channel formatters for a CandidateBrief (P8-1): Discord embed dict + plain text.

Same pattern as discord_scan_formatter: build a plain dict (discord.Embed(**payload)-compatible)
so formatting is testable without importing discord, and a plain-text rendering for Telegram /
dashboard / logs. Display-only — a brief carries no order intent, and these formatters add none.
"""
from __future__ import annotations

from surface.discord.contracts.candidate_brief import CandidateBrief

__all__ = ["format_brief_embed", "format_brief_text"]

# Discord limits (mirror discord_scan_formatter).
_FIELD_VALUE_MAX = 1024
_FIELD_NAME_MAX = 256
_DESC_MAX = 4096

_SECTIONS: tuple[tuple[str, str], ...] = (
    ("판단", "verdict"),
    ("근거", "rationale"),
    ("진입조건", "entry_conditions"),
    ("무효화", "invalidation"),
    ("리스크", "risks"),
    ("데이터품질", "data_quality"),
    ("다음관찰", "next_watch"),
)


def format_brief_text(brief: CandidateBrief) -> str:
    """Plain-text rendering (Telegram / dashboard / logs). 7 sections + optional LLM summary."""
    lines = [f"📋 {brief.symbol} 브리핑 (rank {brief.rank})"]
    for label, attr in _SECTIONS:
        lines.append(f"• {label}: {getattr(brief, attr)}")
    if brief.llm_summary:
        lines.append(f"💬 요약(LLM): {brief.llm_summary}")
    return "\n".join(lines)


def format_brief_embed(brief: CandidateBrief) -> dict:
    """Discord embed payload dict: one field per section, LLM summary in the description."""
    fields = [
        {"name": label[:_FIELD_NAME_MAX], "value": (getattr(brief, attr) or "—")[:_FIELD_VALUE_MAX]}
        for label, attr in _SECTIONS
    ]
    description = ""
    if brief.llm_summary:
        description = (f"💬 {brief.llm_summary}")[:_DESC_MAX]
    return {
        "title": f"📋 {brief.symbol} — rank {brief.rank}"[:_FIELD_NAME_MAX],
        "description": description,
        "color": 0x5B8DEF,
        "fields": fields,
    }
