"""Tests for candidate_brief.v1 contract + brief_formatter (P8-1)."""
from __future__ import annotations

import pytest

from stockbot.surface.discord.contracts.candidate_brief import (
    SCHEMA_VERSION,
    BriefFile,
    CandidateBrief,
    CandidateBriefError,
)
from stockbot.surface.discord.formatters.brief_formatter import (
    format_brief_embed,
    format_brief_text,
)


def _brief(**kw) -> CandidateBrief:
    base = {
        "symbol": "005930",
        "rank": 1,
        "verdict": "관찰 후보 (rank 1)",
        "rationale": "발화 신호: VCP_NEAR_PIVOT",
        "entry_conditions": "활성화 요건: spread_ok",
        "invalidation": "지지 55,000 하회 시 무효",
        "risks": "특이 리스크 플래그 없음.",
        "data_quality": "상태: ok · 제공: krx",
        "next_watch": "지지 접근 관찰.",
    }
    base.update(kw)
    return CandidateBrief(**base)


# --------------------------------------------------------------------------- #
# contract invariants
# --------------------------------------------------------------------------- #
def test_valid_brief() -> None:
    b = _brief()
    assert b.symbol == "005930"
    assert b.llm_summary is None


def test_empty_section_rejected() -> None:
    with pytest.raises(CandidateBriefError, match="verdict"):
        _brief(verdict="   ")


def test_rank_must_be_positive_int() -> None:
    with pytest.raises(CandidateBriefError):
        _brief(rank=0)
    with pytest.raises(CandidateBriefError):
        _brief(rank=True)


def test_roundtrip_without_llm() -> None:
    b = _brief()
    d = b.to_dict()
    assert "llm_summary" not in d  # omitted when None
    assert CandidateBrief.from_dict(d) == b


def test_roundtrip_with_llm() -> None:
    b = _brief(llm_summary="간단 설명문")
    d = b.to_dict()
    assert d["llm_summary"] == "간단 설명문"
    assert CandidateBrief.from_dict(d) == b


@pytest.mark.parametrize("field", ["action", "buy", "sell", "order_side", "order_type",
                                   "trade_eligible", "entry_signal", "buy_signal"])
def test_from_dict_rejects_forbidden_trade_field(field: str) -> None:
    d = _brief().to_dict()
    d[field] = "x"  # smuggled order field
    with pytest.raises(CandidateBriefError, match="forbidden"):
        CandidateBrief.from_dict(d)


def test_from_dict_rejects_bool_rank() -> None:
    d = _brief().to_dict()
    d["rank"] = True  # int(True)==1 would silently pass
    with pytest.raises(CandidateBriefError):
        CandidateBrief.from_dict(d)


def test_from_dict_rejects_null_section() -> None:
    d = _brief().to_dict()
    d["verdict"] = None  # str(None)=="None" would smuggle a fake section past non-empty check
    with pytest.raises(CandidateBriefError):
        CandidateBrief.from_dict(d)


def test_from_dict_corrupt_raises() -> None:
    with pytest.raises(CandidateBriefError):
        CandidateBrief.from_dict({"symbol": "X"})  # missing sections


def test_brief_file_rejects_wrong_schema() -> None:
    bf = BriefFile(
        schema_version=SCHEMA_VERSION, market="KR", mode="CLOSE",
        scan_kst_date="2026-06-15", generated_at_utc="2026-06-15T00:00:00+00:00",
        briefs=(_brief(),),
    )
    d = bf.to_dict()
    d["schema_version"] = "candidate_brief.v999"
    with pytest.raises(CandidateBriefError, match="schema_version"):
        BriefFile.from_dict(d)


# --------------------------------------------------------------------------- #
# BriefFile
# --------------------------------------------------------------------------- #
def test_brief_file_roundtrip() -> None:
    bf = BriefFile(
        schema_version=SCHEMA_VERSION,
        market="KR",
        mode="CLOSE",
        scan_kst_date="2026-06-15",
        generated_at_utc="2026-06-15T00:00:00+00:00",
        briefs=(_brief(), _brief(symbol="000660", rank=2)),
    )
    assert BriefFile.from_dict(bf.to_dict()) == bf


# --------------------------------------------------------------------------- #
# formatters
# --------------------------------------------------------------------------- #
def test_format_text_has_all_sections() -> None:
    txt = format_brief_text(_brief())
    for label in ("판단", "근거", "진입조건", "무효화", "리스크", "데이터품질", "다음관찰"):
        assert label in txt


def test_formatters_never_render_the_legacy_llm_summary() -> None:
    """STR-18: 후보 선정 표면의 LLM 서술은 폐기됐다 — 필드는 구 파일 하위호환으로만 남고
    **화면에는 나오지 않는다**. 구 brief 파일의 값도 다시 띄우지 않는다(더는 유지·검증되지
    않는 문장이라 화면이 오래된 서술을 사실처럼 말하게 된다)."""
    legacy = _brief(llm_summary="요약")
    assert "요약" not in format_brief_text(legacy)
    assert format_brief_embed(legacy)["description"] == ""


def test_format_embed_seven_fields() -> None:
    emb = format_brief_embed(_brief())
    assert len(emb["fields"]) == 7
    assert "005930" in emb["title"]


def test_format_embed_has_no_description() -> None:
    emb = format_brief_embed(_brief())
    assert emb["description"] == ""
