"""브리핑 포매터 테스트 (Phase 1-B).

CandidateFile → Discord embed dict. Discord 하드 리밋 강제 + None-safe + 결정론(now 주입).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
    Provenance,
)
from stockbot.surface.discord.formatters.discord_scan_formatter import format_scan_embed

NOW = datetime(2026, 6, 1, 3, 30, tzinfo=UTC)


def _item(rank: int, symbol: str, *, types=("INTRADAY_MOMENTUM",), playbooks=(),
          risk=(), levels=None, ctx=50.0, intr=40.0, swg=30.0) -> CandidateItem:
    return CandidateItem(
        symbol=symbol,
        rank=rank,
        context_score=ctx,
        intraday_potential_score=intr,
        swing_context_score=swg,
        candidate_types=types,
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=playbooks,
        key_levels=levels or KeyLevels(),
        activation_required=(),
        risk_flags=risk,
        engine_votes=(),
    )


def _file(items, *, status="OK", stale=(), market="KR", mode="INTRADAY",
          date="2026-06-01", run_id="paper:r1") -> CandidateFile:
    return CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=date,
        market=market,
        scan_mode=mode,
        created_at_utc="2026-06-01T00:00:00+00:00",
        expires_at="2026-06-01T07:00:00+00:00",
        data_quality=DataQuality(status=status, provider="fake", stale_symbols=stale),
        candidates=tuple(items),
        provenance=Provenance(run_id=run_id, generator="test"),
    )


def test_happy_path_renders_fields():
    f = _file([_item(1, "005930"), _item(2, "000660")])
    e = format_scan_embed(f, top_n=5, now=NOW)
    assert e["title"] == "📊 KR INTRADAY — 2026-06-01"
    assert e["description"].startswith("✅ Data: OK")
    assert e["description"].endswith("Top 2/2 candidates")
    assert len(e["fields"]) == 2
    assert e["fields"][0]["name"] == "#1 005930"
    assert "SCOUT:50" in e["fields"][0]["value"]
    assert "INTRADAY_MOMENTUM" in e["fields"][0]["value"]
    assert e["color"] == 0x00C853


def test_now_injection_is_deterministic():
    e = format_scan_embed(_file([_item(1, "X")]), now=NOW)
    assert e["timestamp"] == NOW.isoformat()
    assert e["footer"]["text"] == "STOCKBOT V3 · 03:30 UTC"


def test_empty_candidates_honest_embed():
    e = format_scan_embed(_file([], status="STALE"), top_n=5, now=NOW)
    assert e["fields"] == []
    assert "Top 0/0 candidates" in e["description"]
    assert e["description"].startswith("🕐 Data: STALE")


def test_corrupt_status_emoji_color_and_stale_note():
    e = format_scan_embed(_file([], status="CORRUPT", stale=("BAD1", "BAD2")), now=NOW)
    assert e["color"] == 0xD50000
    assert "❌ Data: CORRUPT (2 stale)" in e["description"]


def test_field_count_capped_at_discord_25():
    items = [_item(i + 1, f"S{i:03d}") for i in range(30)]
    e = format_scan_embed(_file(items), top_n=30, now=NOW)
    assert len(e["fields"]) == 25  # Discord 하드 리밋
    assert "Top 25/30 candidates" in e["description"]


def test_top_n_respected_below_cap():
    items = [_item(i + 1, f"S{i:03d}") for i in range(10)]
    e = format_scan_embed(_file(items), top_n=3, now=NOW)
    assert len(e["fields"]) == 3


def test_key_levels_none_safe_omitted():
    e = format_scan_embed(_file([_item(1, "X", levels=KeyLevels())]), now=NOW)
    assert "🎯" not in e["fields"][0]["value"]  # 모든 level None → 생략


def test_key_levels_partial_shows_only_present():
    lv = KeyLevels(resistance=10500.0, support=9800.0)
    e = format_scan_embed(_file([_item(1, "X", levels=lv)]), now=NOW)
    val = e["fields"][0]["value"]
    assert "🎯 R 10,500 · S 9,800" in val
    assert "V " not in val  # vwap None → 미표시


def test_playbooks_and_risk_rendered_when_present():
    e = format_scan_embed(_file([_item(1, "X", playbooks=("ORB_BREAK",), risk=("WIDE_SPREAD",))]), now=NOW)
    val = e["fields"][0]["value"]
    assert "📋 ORB_BREAK" in val
    assert "⚠️ WIDE_SPREAD" in val


def test_playbooks_and_risk_omitted_when_empty():
    e = format_scan_embed(_file([_item(1, "X")]), now=NOW)
    val = e["fields"][0]["value"]
    assert "📋" not in val
    assert "⚠️" not in val


def test_field_value_truncated_at_1024():
    huge = tuple(f"RISK_FLAG_LONG_{i:04d}" for i in range(200))
    e = format_scan_embed(_file([_item(1, "X", risk=huge)]), now=NOW)
    assert len(e["fields"][0]["value"]) <= 1024


def test_field_name_truncated_at_256():
    e = format_scan_embed(_file([_item(1, "X" * 500)]), now=NOW)
    assert len(e["fields"][0]["name"]) <= 256


def test_no_secret_or_provenance_in_embed():
    """embed는 표시용 — run_id/provenance/생성자 비밀이 새지 않아야."""
    f = _file([_item(1, "005930")], run_id="paper:super-secret-run-id")
    e = format_scan_embed(f, now=NOW)
    blob = json.dumps(e, ensure_ascii=False)
    assert "super-secret-run-id" not in blob
    assert "provenance" not in blob


def test_warn_status_unknown_falls_back_gracefully():
    e = format_scan_embed(_file([_item(1, "X")], status="WARN"), now=NOW)
    assert e["color"] == 0xFFD600
    assert "⚠️ Data: WARN" in e["description"]
