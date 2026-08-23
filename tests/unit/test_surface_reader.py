"""dashboard/surface_reader.py — 운영표면 스냅샷 직독(offline/broken 구분·name 조인).

오프라인 완결(tmp_path·네트워크 0). name_resolver=None 으로 이름해결 회피(코드 그대로).
"""
from __future__ import annotations

from trade.shared.utils.atomic_json import write_json

from dashboard.surface_reader import SurfaceReader


def _doc(**over):
    doc = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-06-15T05:00:00+00:00",
        "system": {"loop_running": True, "kill_switch_active": False, "error": None},
        "performance": {"daily_realized_pnl_krw": 1.0, "error": None},
        "positions": {"rows": [{"symbol": "005930"}], "error": None},
        "scenarios": {"watching": [{"symbol": "000660"}], "entered": [], "error": None},
        "watchlist": {"rows": [{"symbol": "005930"}], "error": None},
        "candidates": {"top": [{"symbol": "005930"}], "count": 1, "error": None},
        "stock_ownership_radar": {"rows": [{"symbol": "005930", "name": None}]},
    }
    doc.update(over)
    return doc


def test_offline_when_absent(tmp_path):
    r = SurfaceReader(tmp_path / "nope.json")
    snap = r.state()
    assert snap["data_status"] == "offline"
    assert snap["positions"]["rows"] == [] and snap["positions"]["error"] is None
    assert snap["positions"]["blank_reason"]  # honest-blank
    assert snap["system"]["loop_running"] is False
    assert snap["snapshot_id"] is None
    assert snap["producer_revision"] is None
    assert snap["positions"]["health"] == "OFFLINE"
    assert snap["positions"]["error_code"] == "SNAPSHOT_OFFLINE"
    assert snap["section_health"]["positions"] == "OFFLINE"


def test_offline_mirror_section_keys_match_producer(tmp_path):
    """W6 §6 락: offline 미러(_offline_snapshot·_SECTION_KEYS)가 producer 스냅샷과 동일한 최상위 섹션을
    갖는다 — 봇-off 렌더가 producer 형상에서 발산하지 않도록(누락 섹션=빈 패널 위장 방지)."""
    from trade.infra import surface_export
    from trade.shared.utils.env_loader import Settings

    settings = Settings(
        {
            "TRADE_MODE": "shadow",
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "SCAN_MARKET": "KR",
        },
        source="test",
    )
    produced = surface_export.build_surface_snapshot(
        settings, allow_network_enrichment=False
    )
    offline = SurfaceReader(tmp_path / "nope.json").state()
    # producer 의 모든 섹션이 offline 미러에 존재(data_status 는 reader 전용 키라 제외).
    for key in produced:
        assert key in offline, f"offline 미러에 producer 섹션 '{key}' 누락(§6 mirror drift)"
    # W6-S4: 신규 intake_funnel 섹션이 offline 미러에서도 honest-blank(빈 패널 위장 방지).
    assert offline["intake_funnel"]["candidates"] is None
    assert offline["intake_funnel"]["skipped_by_reason"] == {}
    assert offline["intake_funnel"]["blank_reason"]


def test_offline_mirror_keeps_both_scorecard_lanes(tmp_path):
    """producer(build_signal_scorecard_section)는 정책 레인과 LLM 가산 레인을 **항상 나란히** 낸다.

    미러가 ``llm_summary``/``llm_policy_version`` 을 빼면 화면이 "LLM 레인이 아직 없는 것"과
    "표본이 0인 것"을 구분하지 못한다(§6 mirror drift)."""
    from trade.application.external_context_features import build_signal_scorecard_section

    produced = build_signal_scorecard_section(
        learning_dir=tmp_path / "learning", policy_version="external-context-policy.v1"
    )
    offline = SurfaceReader(tmp_path / "nope.json").state()["signal_scorecard"]

    for key in produced:
        assert key in offline, f"offline 미러에 scorecard 키 '{key}' 누락"
    assert offline["llm_summary"] is None and offline["llm_policy_version"] is None


def test_broken_when_corrupt(tmp_path):
    p = tmp_path / "s.json"
    p.write_text("{ not json", encoding="utf-8")
    snap = SurfaceReader(p).state()
    assert snap["data_status"] == "broken"
    assert snap["positions"]["error"] is not None
    assert snap["system"]["error"] is not None


def test_broken_when_wrong_schema(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, {"schema_version": "surface_snapshot.v9"})
    snap = SurfaceReader(p).state()
    assert snap["data_status"] == "broken"


def test_live_passthrough(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, _doc())
    snap = SurfaceReader(p).state()
    assert snap["data_status"] == "live"
    assert snap["positions"]["rows"][0]["symbol"] == "005930"
    assert snap["scenarios"]["watching"][0]["symbol"] == "000660"


def test_us_watchlist_is_merged_with_explicit_market_identity(tmp_path):
    snapshot = tmp_path / "surface.json"
    us_watchlist = tmp_path / "us" / "state" / "watchlist.json"
    write_json(snapshot, _doc())
    write_json(us_watchlist, {
        "version": 1,
        "records": {
            "TSLA": {
                "symbol": "TSLA", "registered_at": "2026-08-09",
                "registration_source": "manual", "registration_reason": "desk",
                "last_seen": "2026-08-09", "active": True,
            },
        },
    })

    snap = SurfaceReader(snapshot, us_watchlist_path=us_watchlist).state()

    assert [(row["symbol"], row.get("market", "KR")) for row in snap["watchlist"]["rows"]] == [
        ("005930", "KR"), ("TSLA", "US"),
    ]
    assert snap["watchlist"]["count"] == 2


def test_us_watchlist_merge_does_not_surface_inactive_audit_records(tmp_path):
    snapshot = tmp_path / "surface.json"
    us_watchlist = tmp_path / "us" / "state" / "watchlist.json"
    write_json(snapshot, _doc())
    write_json(us_watchlist, {
        "version": 1,
        "records": {
            "TSLA": {
                "symbol": "TSLA", "registered_at": "2026-08-01",
                "registration_source": "auto", "registration_reason": "us_scan:SWING_TREND",
                "last_seen": "2026-08-01", "active": False,
                "removed_at": "2026-08-08", "removal_reason": "stale:7d",
            },
        },
    })

    snap = SurfaceReader(snapshot, us_watchlist_path=us_watchlist).state()

    assert [(row["symbol"], row.get("market", "KR")) for row in snap["watchlist"]["rows"]] == [
        ("005930", "KR"),
    ]
    assert snap["watchlist"]["count"] == 1


def test_section_accessor(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, _doc())
    r = SurfaceReader(p)
    assert r.section("candidates")["count"] == 1
    assert r.section("missing") == {}


class _StubResolver:
    def name_map(self, symbols):
        return {"005930": "삼성전자", "000660": "SK하이닉스"}


def test_name_join(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, _doc())
    snap = SurfaceReader(p, name_resolver=_StubResolver()).state()
    assert snap["positions"]["rows"][0]["name"] == "삼성전자"
    assert snap["watchlist"]["rows"][0]["name"] == "삼성전자"
    assert snap["candidates"]["top"][0]["name"] == "삼성전자"
    assert snap["scenarios"]["watching"][0]["name"] == "SK하이닉스"
    assert snap["stock_ownership_radar"]["rows"][0]["name"] == "삼성전자"
