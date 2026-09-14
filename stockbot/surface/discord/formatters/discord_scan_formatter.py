"""Format CandidateFile as Discord embed payload (plain dict).

Returns a dict compatible with discord.Embed(**payload) or direct JSON sending.
Bot commands handle the discord.Embed conversion.

이 모듈은 표현 계층(브리핑)이다. candidate 파일의 사실만 렌더하고 날조하지 않는다:
없는 key level/playbook은 생략(None-safe), 비밀은 애초에 embed에 안 담는다(provenance 제외).
Discord 하드 리밋(field value 1024·name 256·최대 25 field)을 강제해 봇이 거부당하지 않게 한다.
"""
from __future__ import annotations

from datetime import datetime

from stockbot.shared.contracts.candidate_schema import CandidateFile
from stockbot.shared.utils.time_utils import utc_now

_STATUS_EMOJI = {"OK": "✅", "WARN": "⚠️", "STALE": "🕐", "CORRUPT": "❌"}
_STATUS_COLOR = {
    "OK": 0x00C853,
    "WARN": 0xFFD600,
    "STALE": 0xFF6F00,
    "CORRUPT": 0xD50000,
}

# Discord embed 하드 리밋(초과시 API가 embed 전체를 거부).
_FIELD_VALUE_MAX = 1024
_FIELD_NAME_MAX = 256
_MAX_FIELDS = 25

# key_levels 중 브리핑에 보여줄 우선순위(라벨, 속성). 진입 참조에 유용한 순.
_LEVEL_DISPLAY = (
    ("R", "resistance"),
    ("S", "support"),
    ("V", "vwap"),
    ("PH", "prior_high"),
    ("OH", "orb_high"),
)
_MAX_LEVELS_SHOWN = 4


def _key_levels_line(key_levels: object) -> str:
    """비-None key level만 compact 렌더(없으면 빈 문자열). 날조 금지."""
    parts: list[str] = []
    for label, attr in _LEVEL_DISPLAY:
        val = getattr(key_levels, attr, None)
        if val is not None:
            parts.append(f"{label} {val:,.0f}")
        if len(parts) >= _MAX_LEVELS_SHOWN:
            break
    return " · ".join(parts)


def _candidate_field(c: object) -> dict:
    types_str = " / ".join(c.candidate_types)
    # Stage-1 정직 표시: 랭킹=scout_score(측정 실신호)이고 context/intraday/swing 3필드는
    # 동일값(분별자 미측정). conviction처럼 3개 보여주면 오해 → 단일 SCOUT로 표시.
    scores_str = f"SCOUT:{c.context_score:.0f}"
    lines = [f"`{scores_str}`", types_str]

    levels = _key_levels_line(c.key_levels)
    if levels:
        lines.append(f"🎯 {levels}")
    if c.allowed_playbooks:
        lines.append(f"📋 {' / '.join(c.allowed_playbooks)}")
    if c.risk_flags:
        lines.append(f"⚠️ {', '.join(c.risk_flags)}")

    value = "\n".join(lines)
    name = f"#{c.rank} {c.symbol}"
    return {
        "name": name[:_FIELD_NAME_MAX],
        "value": value[:_FIELD_VALUE_MAX],
        "inline": False,
    }


def format_scan_embed(
    candidate_file: CandidateFile,
    top_n: int = 5,
    *,
    now: datetime | None = None,
) -> dict:
    """Build Discord embed dict for scan results.

    now 주입(기본 utc_now): 결정론 테스트 가능. field value/name/count는 Discord 리밋 강제.
    candidates 0개(STALE/CORRUPT 등)면 field 없는 정직한 embed를 반환한다.
    """
    if now is None:
        now = utc_now()
    dq = candidate_file.data_quality
    emoji = _STATUS_EMOJI.get(dq.status, "❓")
    color = _STATUS_COLOR.get(dq.status, 0x9E9E9E)
    total = len(candidate_file.candidates)

    # field 수는 top_n과 Discord 25-field 리밋 둘 다 존중.
    limit = max(0, min(top_n, _MAX_FIELDS))
    fields = [_candidate_field(c) for c in candidate_file.candidates[:limit]]
    shown = len(fields)

    stale_note = f" ({len(dq.stale_symbols)} stale)" if dq.stale_symbols else ""

    return {
        "title": (
            f"📊 {candidate_file.market} {candidate_file.scan_mode} "
            f"— {candidate_file.trading_date}"
        )[:_FIELD_NAME_MAX],
        "description": f"{emoji} Data: {dq.status}{stale_note} | Top {shown}/{total} candidates",
        "color": color,
        "fields": fields,
        "footer": {"text": f"STOCKBOT V3 · {now.strftime('%H:%M UTC')}"},
        "timestamp": now.isoformat(),
    }
