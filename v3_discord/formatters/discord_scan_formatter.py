"""Format CandidateFile as Discord embed payload (plain dict).

Returns a dict compatible with discord.Embed(**payload) or direct JSON sending.
Bot commands handle the discord.Embed conversion.
"""
from __future__ import annotations

from common.contracts.candidate_schema import CandidateFile
from common.utils.time_utils import utc_now

_STATUS_EMOJI = {"OK": "✅", "WARN": "⚠️", "STALE": "🕐", "CORRUPT": "❌"}
_STATUS_COLOR = {
    "OK": 0x00C853,
    "WARN": 0xFFD600,
    "STALE": 0xFF6F00,
    "CORRUPT": 0xD50000,
}


def format_scan_embed(candidate_file: CandidateFile, top_n: int = 5) -> dict:
    """Build Discord embed dict for scan results.

    Fields are capped at 1024 chars to respect Discord mobile limits.
    """
    now = utc_now()
    dq = candidate_file.data_quality
    emoji = _STATUS_EMOJI.get(dq.status, "❓")
    color = _STATUS_COLOR.get(dq.status, 0x9E9E9E)
    total = len(candidate_file.candidates)

    fields = []
    for c in candidate_file.candidates[:top_n]:
        types_str = " / ".join(c.candidate_types)
        scores_str = f"CTX:{c.context_score:.0f} INT:{c.intraday_potential_score:.0f} SWG:{c.swing_context_score:.0f}"
        risk_str = f"\n⚠️ {', '.join(c.risk_flags)}" if c.risk_flags else ""
        value = f"`{scores_str}`\n{types_str}{risk_str}"
        fields.append({
            "name": f"#{c.rank} {c.symbol}",
            "value": value[:1024],
            "inline": False,
        })

    stale_note = f" ({len(dq.stale_symbols)} stale)" if dq.stale_symbols else ""

    return {
        "title": f"📊 {candidate_file.market} {candidate_file.scan_mode} — {candidate_file.trading_date}",
        "description": f"{emoji} Data: {dq.status}{stale_note} | Top {min(top_n, total)}/{total} candidates",
        "color": color,
        "fields": fields,
        "footer": {"text": f"v3_discord · {now.strftime('%H:%M UTC')}"},
        "timestamp": now.isoformat(),
    }
