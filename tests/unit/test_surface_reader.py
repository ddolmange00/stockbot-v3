"""dashboard/surface_reader.py — 운영표면 스냅샷 직독(offline/broken 구분·name 조인).

오프라인 완결(tmp_path·네트워크 0). name_resolver=None 으로 이름해결 회피(코드 그대로).
"""
from __future__ import annotations

from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.surface_reader import SurfaceReader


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
    from stockbot.shared.utils.env_loader import Settings
    from stockbot.surface import surface_export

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


#: 봇-off 미러가 producer 보다 **적게** 내는 하위키의 실측 baseline(HEAD 기준·DK-18 S9-e).
#: 최상위 섹션만 보던 구 가드가 못 보던 자리다 — 지우지 않고 적어 두고(부채를 숨기지 않는다),
#: 목록이 **늘어나면** red 로 만든다. 각 항목은 "봇-off 화면이 이 키를 못 읽는다"는 뜻이며,
#: 소비자가 ``x||{}`` 로 접고 있어 당장 렌더는 깨지지 않지만 사유는 사라진다(§3-O②).
#: 해소는 각 섹션 소유 슬라이스 소관이고, 여기서 줄어들면(=고치면) stale 로 잡혀 목록에서 빠진다.
_KNOWN_MIRROR_SUBKEY_GAPS: dict[str, set[str]] = {
    "system": {"runtime", "scan_supervision"},
    "performance": {"capital_halt", "journal_health", "book_persist_health"},
    "positions": {"trade_event_error"},
    "scenarios": {"inactive", "inactive_count", "lane_blank_reasons"},
    "auto": {"errors"},
    "market_flows": {"source_contract", "computed_at_utc", "freshness"},
    "analysis_jobs": {"errors"},
    "company_analysis": {"errors"},
    "instrument_workspaces": {"warnings"},
    "chart_series": {"errors"},
    "command_receipts": {"status", "count", "items", "errors"},
    "market_briefs": {
        "status", "session_date", "kinds", "non_trading_session", "non_trading_dates", "errors",
    },
    "sector_flow": {"status"},
    "market_flow_analysis": {"price_date", "flow_date"},
    "intake_funnel": {"scenario_attempts"},
    "us_market": {
        "schema_version", "market_data_at_utc", "futures_live", "index_live", "sectors_live",
    },
    "kr_index_live": {"status"},
    "stock_ownership_radar": {"registration_error"},
}

#: producer 는 dict 를 내지만 미러는 **의도적으로** 다른 타입을 내는 자리.
#: ``producer_roots`` = 미러 None(스냅샷이 없으면 "루트를 안다"고 위장하지 않는다 — SC-0 재발 가드).
_MIRROR_NON_DICT_SECTIONS = {"producer_roots"}


def _produced_snapshot(tmp_path):
    from stockbot.shared.utils.env_loader import Settings
    from stockbot.surface import surface_export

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
    return surface_export.build_surface_snapshot(settings, allow_network_enrichment=False)


def test_offline_mirror_subkeys_match_producer(tmp_path):
    """§6 mirror drift **하위키** 락(DK-18 S9-e).

    구 가드는 최상위 섹션만 봐서, 생산자가 섹션 **안에** 새 키를 실어도(S9-c 의 ``grade_vocab``·
    ``grade_note``·``screener_receipts``) 통과했다 — 봇-off 화면은 그 자리를 영원히 못 읽는데도
    테스트는 green 이었다. 여기서는 섹션마다 하위키 집합을 대조하고, 이미 벌어져 있던 자리만
    :data:`_KNOWN_MIRROR_SUBKEY_GAPS` 로 명시한다(새 드리프트 = red · 목록이 낡으면 = red).
    """
    produced = _produced_snapshot(tmp_path)
    offline = SurfaceReader(tmp_path / "nope.json").state()

    new_gaps: dict[str, list[str]] = {}
    stale: dict[str, list[str]] = {}
    for key, produced_section in produced.items():
        if not isinstance(produced_section, dict):
            continue
        mirror_section = offline.get(key)
        if not isinstance(mirror_section, dict):
            assert key in _MIRROR_NON_DICT_SECTIONS, (
                f"offline 미러의 '{key}' 가 dict 가 아니다(형상 발산): {type(mirror_section).__name__}"
            )
            continue
        gap = set(produced_section) - set(mirror_section)
        allowed = _KNOWN_MIRROR_SUBKEY_GAPS.get(key, set())
        if gap - allowed:
            new_gaps[key] = sorted(gap - allowed)
        if allowed - gap:
            stale[key] = sorted(allowed - gap)
    assert not new_gaps, f"봇-off 미러가 producer 하위키를 새로 놓쳤다(§6 mirror drift): {new_gaps}"
    assert not stale, f"baseline 이 낡았다 — 이 키들은 이미 미러에 있다(목록에서 제거): {stale}"


def test_offline_mirror_carries_the_candidate_grade_and_receipt_subkeys(tmp_path):
    """DK-18 S9-c 신설 키가 봇-off 미러에도 **사유와 함께** 선다(S9-e 수리 지점의 직접 락).

    빈 목록·None 은 "어휘를 재현하지 않는다"는 뜻이고, 사유 문자열은 왜 셀 수 없었는지를 말한다 —
    키 자체가 없어서 화면이 ``undefined`` 를 보는 상태와 구분된다.
    """
    candidates = SurfaceReader(tmp_path / "nope.json").state()["candidates"]

    assert candidates["grade_vocab"] == [] and candidates["grade_note"] is None
    receipts = candidates["screener_receipts"]
    assert receipts["status"] == "UNSUPPORTED" and receipts["rows"] == []
    assert receipts["blank_reason"]
    assert candidates["scan_evidence_status"] == "UNSUPPORTED"
    assert candidates["market_context"]["blank_reason"] and candidates["news_digest"] == []


def test_offline_mirror_carries_the_market_context_breadth_subkeys(tmp_path):
    """W6-e 신설 축이 봇-off 미러에도 선다(§6 mirror drift).

    상위 가드는 **섹션 1단계** 하위키만 본다 — ``candidates.market_context`` 안쪽은 그 그물에
    걸리지 않으므로 여기서 직접 잠근다. 키가 아예 없으면 화면이 "내부지표 축이 없는 옛 스냅샷"과
    "봇 off"를 구분하지 못하고 ``undefined`` 를 본다.
    """
    from stockbot.surface import surface_export

    produced = _produced_snapshot(tmp_path)["candidates"]["market_context"]
    mirror = SurfaceReader(tmp_path / "nope.json").state()["candidates"]["market_context"]

    assert set(produced) - set(mirror) == set(), "봇-off 미러가 market_context 하위키를 놓쳤다"
    assert mirror["breadth_internals"] is None and mirror["unsupported_axes"] is None
    assert "breadth_internals" in surface_export._read_market_context(None)


def test_offline_mirror_subkey_guard_is_not_vacuous(tmp_path, monkeypatch):
    """가드 자기검증(뮤테이션): 생산자가 후보 섹션에 키를 하나 더 실으면 위 락이 red 가 된다."""
    import pytest

    from stockbot.surface import surface_export

    original = surface_export.build_candidates_section

    def _extra(*args, **kwargs):
        section = original(*args, **kwargs)
        section["grade_vocab_v2"] = []
        return section

    monkeypatch.setattr(surface_export, "build_candidates_section", _extra)
    with pytest.raises(AssertionError, match="grade_vocab_v2"):
        test_offline_mirror_subkeys_match_producer(tmp_path)


def test_offline_mirror_keeps_both_scorecard_lanes(tmp_path):
    """producer(build_signal_scorecard_section)는 정책 레인과 LLM 가산 레인을 **항상 나란히** 낸다.

    미러가 ``llm_summary``/``llm_policy_version`` 을 빼면 화면이 "LLM 레인이 아직 없는 것"과
    "표본이 0인 것"을 구분하지 못한다(§6 mirror drift)."""
    from stockbot.analysis.external_context_features import build_signal_scorecard_section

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


# ── S13 ④: 같은 소스면 재파싱 0(캐시) ─────────────────────────────────────────────────────
def _count_snapshot_reads(monkeypatch, path):
    """``read_json_or_none`` 중 *path* 판독 횟수를 세는 카운터를 심고 돌려준다."""
    from stockbot.surface.dashboard import surface_reader as module

    original = module.read_json_or_none
    counter = {"reads": 0}

    def _counted(target, *args, **kwargs):
        if str(target) == str(path):
            counter["reads"] += 1
        return original(target, *args, **kwargs)

    monkeypatch.setattr(module, "read_json_or_none", _counted)
    return counter


def test_state_reuses_the_projection_until_a_source_file_changes(tmp_path, monkeypatch):
    """같은 파일이면 재판독·재파싱 0, 내용이 바뀌면 즉시 다시 읽는다.

    스냅샷은 실측 수십~170MB 라 요청마다 파싱하면 데스크 한 화면 부팅이 초 단위로 늘어난다.
    캐시는 **소스 신원**(크기·mtime_ns)에 묶여 있어야 하고, US 관심종목 원장처럼 같은 투영이
    합치는 **다른 파일**이 바뀐 경우도 놓치면 안 된다(봇 off 여서 스냅샷이 영원히 안 바뀌는
    상태에서 US 등록이 화면에 영영 안 뜨는 사고).
    """
    snapshot = tmp_path / "s.json"
    us_watchlist = tmp_path / "us_watchlist.json"
    write_json(snapshot, _doc())
    write_json(us_watchlist, {"version": 1, "records": {}})
    reader = SurfaceReader(snapshot, us_watchlist_path=us_watchlist)
    counter = _count_snapshot_reads(monkeypatch, snapshot)

    first = reader.state()
    second = reader.state()
    assert counter["reads"] == 1
    assert first["candidates"]["count"] == second["candidates"]["count"] == 1

    write_json(snapshot, _doc(candidates={"top": [], "count": 7, "error": None}))
    assert reader.state()["candidates"]["count"] == 7
    assert counter["reads"] == 2

    write_json(us_watchlist, {"version": 1, "records": {
        "AAPL": {"active": True, "registered_at": "2026-06-15T05:00:00+00:00"},
    }})
    rows = reader.state()["watchlist"]["rows"]
    assert [row["symbol"] for row in rows if row.get("market") == "US"] == ["AAPL"]
    assert counter["reads"] == 3

    # 재판독 뒤에도 US 행이 **누적되지 않는다**(캐시 재사용이 병합을 반복하면 중복이 쌓인다).
    again = reader.state()
    assert len([row for row in again["watchlist"]["rows"] if row.get("market") == "US"]) == 1
    assert counter["reads"] == 3


def test_state_hands_out_a_document_whose_top_level_the_caller_may_own(tmp_path, monkeypatch):
    """호출부가 최상위 키를 덮어써도 캐시가 오염되지 않는다."""
    snapshot = tmp_path / "s.json"
    write_json(snapshot, _doc())
    reader = SurfaceReader(snapshot)
    counter = _count_snapshot_reads(monkeypatch, snapshot)

    first = reader.state()
    first["candidates"] = {"count": 999}
    first["data_status"] = "tampered"

    second = reader.state()
    assert counter["reads"] == 1              # 여전히 캐시 히트
    assert second["candidates"]["count"] == 1
    assert second["data_status"] == "live"


def test_offline_mirror_delivery_strings_match_the_producer_contract(tmp_path):
    """미러의 delivery 문자열 **사본**이 생산자 상수와 같은 값이어야 한다(S13 드리프트 락).

    판독기는 ``trade.infra.surface_export`` 를 import 하지 않는다(표면 무주문 능력 floor 의 전이
    가드가 red 가 된다) — 그래서 값이 복제돼 있고, 그 복제가 갈리는 것을 여기서 잡는다.
    """
    from stockbot.surface import surface_export
    from stockbot.surface.dashboard import surface_reader as module

    assert module._CHART_SERIES_BARS_DELIVERY == surface_export.CHART_SERIES_BARS_DELIVERY
    assert module._MARKET_BRIEF_HISTORY_DELIVERY == surface_export.MARKET_BRIEF_HISTORY_DELIVERY
    assert (
        module._COMPANY_ANALYSIS_BODY_DELIVERY
        == surface_export.COMPANY_ANALYSIS_BODY_DELIVERY
    )

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert offline["chart_series"]["bars_delivery"] == surface_export.CHART_SERIES_BARS_DELIVERY
    assert (
        offline["market_briefs"]["history_delivery"]
        == surface_export.MARKET_BRIEF_HISTORY_DELIVERY
    )
    # S13-3: 봇-off 미러도 "리포트 본문은 판독 API 소유"를 말한다(§6 mirror drift).
    assert (
        offline["company_analysis"]["body_delivery"]
        == surface_export.COMPANY_ANALYSIS_BODY_DELIVERY
    )
