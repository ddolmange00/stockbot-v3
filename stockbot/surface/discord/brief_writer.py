"""brief_writer — build a deterministic 7-section CandidateBrief, optionally LLM-enriched (P8-1).

The 7 sections (판단/근거/진입조건/무효화/리스크/데이터품질/다음관찰) are built PURELY from the
candidate's own facts (CandidateItem + DataQuality) — no network, no model, no fabrication. Empty
facts render an honest "정보 없음" rather than an invented claim (원칙 A). The OPTIONAL LLM
``llm_summary`` is a fail-soft restatement of those same facts; when no advisor is supplied (or it
returns None) the brief is still complete.

trade-inert / scanner-side: imports only surface.discord.contracts + the (surface-local) OllamaAdvisor.
No v3_trader import, no order intent, no family_scores. The brief EXPLAINS a candidate; it never
instructs a trade (the CandidateBrief contract forbids order fields).
"""
from __future__ import annotations

from collections.abc import Iterable, Sequence

from stockbot.shared.contracts.candidate_schema import CandidateItem, DataQuality, KeyLevels
from stockbot.surface.discord.contracts.candidate_brief import (
    SCHEMA_VERSION,
    BriefFile,
    CandidateBrief,
)

__all__ = ["build_brief_file", "build_candidate_brief", "render_brief_facts"]

_VOTE_NOISE_PREFIX = "NOT_IMPLEMENTED:"
_VOTE_NOISE_SUFFIX = "_EVALUATED_FALSE"


def _signal_votes(votes: Iterable[object]) -> list[str]:
    """Fired soft-signal votes only (drop not-implemented / evaluated-false noise)."""
    out: list[str] = []
    for v in votes:
        if not isinstance(v, str):
            continue
        if v.startswith(_VOTE_NOISE_PREFIX) or v.endswith(_VOTE_NOISE_SUFFIX):
            continue
        out.append(v)
    return out


def _price(x: float | None) -> str | None:
    if x is None:
        return None
    try:
        xf = float(x)
    except (TypeError, ValueError):
        return None
    if xf != xf or xf in (float("inf"), float("-inf")):  # NaN/inf
        return None
    return f"{xf:,.0f}"


def _support_text(kl: KeyLevels) -> str | None:
    """Support as a zone when present (lo~hi), else the single support level."""
    lo = _price(kl.support_zone_lo)
    hi = _price(kl.support_zone_hi)
    if lo is not None and hi is not None:
        if lo == hi:
            return f"지지 {lo}"
        return f"지지 구간 {lo}~{hi}"
    s = _price(kl.support)
    return f"지지 {s}" if s is not None else None


def _section_verdict(item: CandidateItem) -> str:
    types = ", ".join(str(t) for t in item.candidate_types) or "미분류"
    return f"관찰 후보 (rank {item.rank}) — 유형: {types}. 매매 지시가 아닌 관찰 대상입니다."


def _section_rationale(item: CandidateItem) -> str:
    votes = _signal_votes(item.engine_votes)
    if votes:
        return "발화 신호: " + ", ".join(votes)
    return "특이 발화 신호 없음 — 스카우트 점수(거래대금·레벨 근접) 기반 선정."


def _section_entry_conditions(item: CandidateItem) -> str:
    parts: list[str] = []
    acts = [str(a) for a in item.activation_required]
    if acts:
        parts.append("활성화 요건: " + ", ".join(acts))
    pbs = [str(p) for p in item.allowed_playbooks]
    if pbs:
        parts.append("플레이북: " + ", ".join(pbs))
    sup = _support_text(item.key_levels)
    res = _price(item.key_levels.resistance)
    lvl_bits = [b for b in (sup, (f"저항 {res}" if res else None)) if b]
    if lvl_bits:
        parts.append(" · ".join(lvl_bits))
    return " / ".join(parts) if parts else "진입 조건 정보 없음."


def _section_invalidation(item: CandidateItem) -> str:
    parts: list[str] = []
    lo = _price(item.key_levels.support_zone_lo) or _price(item.key_levels.support)
    if lo is not None:
        parts.append(f"지지({lo}) 하회 시 셋업 무효")
    flags = [str(f) for f in item.risk_flags]
    if flags:
        parts.append("리스크 플래그 발생: " + ", ".join(flags))
    return " / ".join(parts) if parts else "명시적 무효화 레벨 정보 없음."


def _section_risks(item: CandidateItem) -> str:
    flags = [str(f) for f in item.risk_flags]
    if flags:
        return "리스크 플래그: " + ", ".join(flags)
    return "특이 리스크 플래그 없음."


def _section_data_quality(item: CandidateItem, dq: DataQuality | None) -> str:
    if dq is None:
        return "데이터 품질 정보 없음."
    stale = item.symbol in tuple(dq.stale_symbols)
    base = f"상태: {dq.status} · 제공: {dq.provider}"
    return base + (" · ⚠️ 이 종목 데이터 stale" if stale else "")


def _section_next_watch(item: CandidateItem) -> str:
    sup = _support_text(item.key_levels)
    if sup is not None:
        return f"{sup} 접근 및 활성화 요건 충족 여부를 관찰합니다."
    return "활성화 요건 충족 여부 및 가격 흐름을 관찰합니다."


def render_brief_facts(brief: CandidateBrief) -> str:
    """Render the 7 deterministic sections into a single block — the fact corpus an LLM
    restates. Kept separate so the LLM sees EXACTLY the deterministic facts, nothing else."""
    return (
        f"종목: {brief.symbol} (rank {brief.rank})\n"
        f"판단: {brief.verdict}\n"
        f"근거: {brief.rationale}\n"
        f"진입조건: {brief.entry_conditions}\n"
        f"무효화: {brief.invalidation}\n"
        f"리스크: {brief.risks}\n"
        f"데이터품질: {brief.data_quality}\n"
        f"다음관찰: {brief.next_watch}"
    )


def build_candidate_brief(
    item: CandidateItem,
    *,
    generated_at_utc: str,
    data_quality: DataQuality | None = None,
    advisor: object | None = None,
) -> CandidateBrief:
    """Build the deterministic brief for one candidate; optionally attach an LLM summary.

    ``advisor`` (duck-typed: any object with ``summarize(str) -> str | None``) is best-effort —
    a None return (offline/timeout/error) leaves ``llm_summary`` None and the brief stands on its
    deterministic sections. The advisor sees ONLY the rendered deterministic facts.
    """
    brief = CandidateBrief(
        symbol=item.symbol,
        rank=item.rank,
        verdict=_section_verdict(item),
        rationale=_section_rationale(item),
        entry_conditions=_section_entry_conditions(item),
        invalidation=_section_invalidation(item),
        risks=_section_risks(item),
        data_quality=_section_data_quality(item, data_quality),
        next_watch=_section_next_watch(item),
        llm_summary=None,
        generated_at_utc=generated_at_utc,
    )
    if advisor is not None:
        summary = advisor.summarize(render_brief_facts(brief))  # type: ignore[attr-defined]
        if summary:
            brief = CandidateBrief(
                symbol=brief.symbol,
                rank=brief.rank,
                verdict=brief.verdict,
                rationale=brief.rationale,
                entry_conditions=brief.entry_conditions,
                invalidation=brief.invalidation,
                risks=brief.risks,
                data_quality=brief.data_quality,
                next_watch=brief.next_watch,
                llm_summary=summary,
                generated_at_utc=brief.generated_at_utc,
            )
    return brief


def build_brief_file(
    items: Sequence[CandidateItem],
    *,
    market: str,
    mode: str,
    scan_kst_date: str,
    generated_at_utc: str,
    data_quality: DataQuality | None = None,
    advisor: object | None = None,
) -> BriefFile:
    """Build a BriefFile for a scan's candidates (deterministic, LLM optional per item)."""
    briefs = tuple(
        build_candidate_brief(
            it,
            generated_at_utc=generated_at_utc,
            data_quality=data_quality,
            advisor=advisor,
        )
        for it in items
    )
    return BriefFile(
        schema_version=SCHEMA_VERSION,
        market=market,
        mode=mode,
        scan_kst_date=scan_kst_date,
        generated_at_utc=generated_at_utc,
        briefs=briefs,
    )
