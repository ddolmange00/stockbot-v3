"""Tests for brief_writer (deterministic 7-section) + OllamaAdvisor fail-soft (P8-1)."""
from __future__ import annotations

import ollama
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
from stockbot.surface.discord.llm.ollama_advisor import OllamaAdvisor, OllamaAdvisorParams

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
# advisor integration (duck-typed)
# --------------------------------------------------------------------------- #
class _StubAdvisor:
    def __init__(self, reply: str | None) -> None:
        self.reply = reply
        self.seen: str | None = None

    def summarize(self, facts: str) -> str | None:
        self.seen = facts
        return self.reply


def test_advisor_summary_attached() -> None:
    adv = _StubAdvisor("이 종목은 지지선 근처에서 관찰 대상입니다.")
    b = build_candidate_brief(_item(), generated_at_utc=_NOW, advisor=adv)
    assert b.llm_summary == "이 종목은 지지선 근처에서 관찰 대상입니다."
    # advisor saw ONLY the deterministic facts
    assert adv.seen is not None and "005930" in adv.seen


def test_advisor_none_leaves_summary_none() -> None:
    adv = _StubAdvisor(None)  # offline/failure path
    b = build_candidate_brief(_item(), generated_at_utc=_NOW, advisor=adv)
    assert b.llm_summary is None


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


# --------------------------------------------------------------------------- #
# OllamaAdvisor fail-soft
# --------------------------------------------------------------------------- #
def test_advisor_params_validation() -> None:
    with pytest.raises(ValueError):
        OllamaAdvisorParams(model="")
    with pytest.raises(ValueError):
        OllamaAdvisorParams(timeout_sec=0)
    with pytest.raises(ValueError):
        OllamaAdvisorParams(max_tokens=0)


def test_advisor_params_default_model_installed_tag() -> None:
    # default must be an installed tag (not bare "llama3" which resolves to the un-pulled latest)
    assert OllamaAdvisorParams().model == "llama3.1:8b"


def test_advisor_params_from_settings() -> None:
    from stockbot.shared.utils.env_loader import Settings
    s = Settings(
        {"OLLAMA_MODEL": "qwen2.5:7b", "OLLAMA_BASE_URL": "http://h:1", "OLLAMA_TIMEOUT_SEC": "5"},
        "test",
    )
    p = OllamaAdvisorParams.from_settings(s)
    assert p.model == "qwen2.5:7b"
    assert p.host == "http://h:1"
    assert p.timeout_sec == 5.0


def test_advisor_params_from_settings_defaults() -> None:
    from stockbot.shared.utils.env_loader import Settings
    p = OllamaAdvisorParams.from_settings(Settings({}, "test"))
    assert p.model == "llama3.1:8b"
    assert p.host is None
    assert p.timeout_sec == 20.0


def test_advisor_params_from_settings_bad_timeout() -> None:
    from stockbot.shared.utils.env_loader import Settings
    p = OllamaAdvisorParams.from_settings(Settings({"OLLAMA_TIMEOUT_SEC": "abc"}, "test"))
    assert p.timeout_sec == 20.0  # fall back, no crash


def test_advisor_empty_facts_returns_none() -> None:
    assert OllamaAdvisor().summarize("   ") is None


def _patch_client(monkeypatch, chat_impl) -> None:
    class _Client:
        def __init__(self, **kw):
            pass

        def chat(self, **kw):
            return chat_impl(**kw)

    monkeypatch.setattr(ollama, "Client", _Client)


def test_advisor_response_error_failsoft(monkeypatch) -> None:
    def boom(**kw):
        raise ollama.ResponseError("model not found")

    _patch_client(monkeypatch, boom)
    assert OllamaAdvisor().summarize("facts") is None


def test_advisor_transport_error_failsoft(monkeypatch) -> None:
    def boom(**kw):
        raise ConnectionError("refused")

    _patch_client(monkeypatch, boom)
    assert OllamaAdvisor().summarize("facts") is None


def test_advisor_unexpected_error_failsoft(monkeypatch) -> None:
    def boom(**kw):
        raise RuntimeError("weird")

    _patch_client(monkeypatch, boom)
    assert OllamaAdvisor().summarize("facts") is None


def test_advisor_success(monkeypatch) -> None:
    class _Msg:
        content = "관찰 설명문입니다."

    class _Resp:
        message = _Msg()

    _patch_client(monkeypatch, lambda **kw: _Resp())
    assert OllamaAdvisor().summarize("facts") == "관찰 설명문입니다."


def test_advisor_caps_long_output(monkeypatch) -> None:
    class _Msg:
        content = "가" * 5000

    class _Resp:
        message = _Msg()

    _patch_client(monkeypatch, lambda **kw: _Resp())
    out = OllamaAdvisor(OllamaAdvisorParams(chars_cap=100)).summarize("facts")
    assert out is not None and len(out) <= 101  # 100 + ellipsis


def test_advisor_empty_generation_returns_none(monkeypatch) -> None:
    class _Msg:
        content = "   "

    class _Resp:
        message = _Msg()

    _patch_client(monkeypatch, lambda **kw: _Resp())
    assert OllamaAdvisor().summarize("facts") is None
