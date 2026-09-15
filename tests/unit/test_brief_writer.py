"""Tests for brief_writer — 결정론 7섹션 (P8-1 · STR-18 LLM 서술 비활성)."""
from __future__ import annotations

import pytest

from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.surface.discord.brief_writer import (
    build_brief_file,
    build_candidate_brief,
    render_brief_facts,
)

_NOW = "2026-06-15T00:00:00+00:00"


def _item(
    *,
    symbol="005930",
    rank=1,
    votes=(),
    risk_flags=(),
    acts=(),
    pbs=(),
    kl=None,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol,
        rank=rank,
        context_score=1.0,
        intraday_potential_score=1.0,
        swing_context_score=1.0,
        candidate_types=("SWING",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=pbs,
        key_levels=kl or KeyLevels(support=55000.0),
        activation_required=acts,
        risk_flags=risk_flags,
        engine_votes=votes,
    )


# --------------------------------------------------------------------------- #
# deterministic sections
# --------------------------------------------------------------------------- #
def test_all_sections_nonempty() -> None:
    b = build_candidate_brief(_item(), generated_at_utc=_NOW)
    for attr in ("verdict", "rationale", "entry_conditions", "invalidation",
                 "risks", "data_quality", "next_watch"):
        assert getattr(b, attr).strip()
    assert b.llm_summary is None


def test_rationale_filters_noise_votes() -> None:
    b = build_candidate_brief(
        _item(votes=("VCP_NEAR_PIVOT", "NOT_IMPLEMENTED:foo", "MTF_ALIGNED_EVALUATED_FALSE")),
        generated_at_utc=_NOW,
    )
    assert "VCP_NEAR_PIVOT" in b.rationale
    assert "NOT_IMPLEMENTED" not in b.rationale
    assert "EVALUATED_FALSE" not in b.rationale


def test_rationale_no_votes() -> None:
    b = build_candidate_brief(_item(votes=()), generated_at_utc=_NOW)
    assert "스카우트" in b.rationale


def test_entry_conditions_includes_activation_and_levels() -> None:
    b = build_candidate_brief(
        _item(acts=("spread_ok", "level_respect"), pbs=("SWING_TREND_FOLLOW",)),
        generated_at_utc=_NOW,
    )
    assert "spread_ok" in b.entry_conditions
    assert "SWING_TREND_FOLLOW" in b.entry_conditions
    assert "55,000" in b.entry_conditions  # support level formatted


def test_support_zone_rendered_as_range() -> None:
    kl = KeyLevels(support_zone_lo=55000.0, support_zone_hi=55800.0, support_zone_count=3)
    b = build_candidate_brief(_item(kl=kl), generated_at_utc=_NOW)
    assert "55,000~55,800" in b.entry_conditions


def test_degenerate_zone_single_line() -> None:
    kl = KeyLevels(support_zone_lo=55000.0, support_zone_hi=55000.0)
    b = build_candidate_brief(_item(kl=kl), generated_at_utc=_NOW)
    assert "지지 55,000" in b.entry_conditions


def test_risks_reflect_flags() -> None:
    b = build_candidate_brief(_item(risk_flags=("WIDE_SPREAD",)), generated_at_utc=_NOW)
    assert "WIDE_SPREAD" in b.risks
    assert "무효" in b.invalidation


def test_data_quality_marks_stale_symbol() -> None:
    dq = DataQuality(status="stale", provider="krx", stale_symbols=("005930",))
    b = build_candidate_brief(_item(symbol="005930"), generated_at_utc=_NOW, data_quality=dq)
    assert "stale" in b.data_quality


def test_no_data_quality_honest() -> None:
    b = build_candidate_brief(_item(), generated_at_utc=_NOW, data_quality=None)
    assert "정보 없음" in b.data_quality


def test_render_facts_has_symbol() -> None:
    b = build_candidate_brief(_item(), generated_at_utc=_NOW)
    facts = render_brief_facts(b)
    assert "005930" in facts
    assert "판단:" in facts


# --------------------------------------------------------------------------- #
# STR-18: LLM 서술 비활성 — 주입구 자체가 없다
# --------------------------------------------------------------------------- #
def test_no_llm_injection_point_on_the_builders() -> None:
    """``advisor`` 인자와 ``surface.discord.llm`` 패키지가 모두 사라졌다(선정 표면 LLM 0)."""
    import importlib
    import inspect

    for fn in (build_candidate_brief, build_brief_file):
        assert "advisor" not in inspect.signature(fn).parameters
    with pytest.raises(ModuleNotFoundError):
        importlib.import_module("stockbot.surface.discord.llm")


def test_llm_summary_is_always_none_from_this_producer() -> None:
    assert build_candidate_brief(_item(), generated_at_utc=_NOW).llm_summary is None


def test_build_brief_file() -> None:
    bf = build_brief_file(
        [_item(symbol="005930", rank=1), _item(symbol="000660", rank=2)],
        market="KR",
        mode="CLOSE",
        scan_kst_date="2026-06-15",
        generated_at_utc=_NOW,
    )
    assert len(bf.briefs) == 2
    assert bf.briefs[0].symbol == "005930"
