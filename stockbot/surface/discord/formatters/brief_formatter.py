"""Channel formatters for a CandidateBrief (P8-1): Discord embed dict + plain text.

Same pattern as discord_scan_formatter: build a plain dict (discord.Embed(**payload)-compatible)
so formatting is testable without importing discord, and a plain-text rendering for Telegram /
dashboard / logs. Display-only — a brief carries no order intent, and these formatters add none.
"""
from __future__ import annotations

from stockbot.analysis.analyze_symbol import QuickAnalysisView
from stockbot.surface.discord.contracts.candidate_brief import CandidateBrief

__all__ = ["format_analysis_brief_embed", "format_brief_embed", "format_brief_text"]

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


def _financial_text(view: QuickAnalysisView) -> str:
    item = view.latest_financial
    if item is None:
        return "지원 정보 없음"
    return (
        f"{item.period} · 매출 {item.revenue if item.revenue is not None else '—'} · "
        f"영업이익 {item.operating_profit if item.operating_profit is not None else '—'} · "
        f"순이익 {item.net_income if item.net_income is not None else '—'} "
        f"{item.currency} (unit={item.unit}, coverage={item.coverage})"
    )


def format_analysis_brief_embed(view: QuickAnalysisView) -> dict:
    """Render only stored CompanyAnalysis facts; do not explain candidate scores or trade levels."""
    health = ", ".join(f"{section}={status}" for section, status in view.section_health)
    missing = ", ".join(view.missing_capabilities) or "없음"
    fields = [
        {"name": "사업", "value": view.business_summary or "지원 정보 없음"},
        {"name": "최근 재무", "value": _financial_text(view)},
        {"name": "데이터 품질", "value": f"{health or '정보 없음'} · missing={missing}"},
        {
            "name": "분석 identity",
            "value": (
                f"analysis_id={view.analysis_id}\nrevision={view.revision}\n"
                f"evidence_set_id={view.evidence_set_id}\npit_cutoff={view.pit_cutoff}"
            ),
        },
    ]
    return {
        "title": f"📋 {view.identity.symbol} {view.identity.name} — 저장된 종목분석"[:_FIELD_NAME_MAX],
        "description": "매매 시나리오와 분리된 CompanyAnalysis 요약",
        "color": 0x5B8DEF,
        "fields": [
            {"name": item["name"][:_FIELD_NAME_MAX], "value": item["value"][:_FIELD_VALUE_MAX]}
            for item in fields
        ],
    }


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
