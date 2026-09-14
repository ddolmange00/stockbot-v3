"""W13 §3 서버 부하 수리 + §2-6 계좌 시장 분리 계약 테스트.

무엇을 잠그나:
  1. ``/api/desk/surface?sections=`` 화이트리스트 = 생산자 목록(``_SURFACE_SECTION_KEYS``) ·
     미지 키 400 · **파라미터 미지정은 종전과 동일한 전체 문서**(하위호환).
  2. 빠진 섹션을 이름으로 말한다(``sections_omitted``) — "요청 안 함"과 "생산자에 없음"이 화면에서
     구분돼야 조용한 빈칸이 생기지 않는다.
  3. ``/api/desk/surface/screens`` 화면→섹션 계약이 실제 섹션 어휘 안에 있다(드리프트 락).
  4. ``/api/ops`` 5초 서버 캐시(전수 프로세스 스캔 회피)와 조작 직후 무효화.
  5. 계좌 ``by_market`` 합산 항등식(KR + US×환율 = 합산)과 환율 부재 시 정직한 UNSUPPORTED.
"""
from __future__ import annotations

import json
import subprocess
import time
from datetime import UTC, datetime
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.shared.paths import external_broker_snapshot_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard import app as app_module
from stockbot.surface.dashboard.account_reader import build_account_by_market
from stockbot.surface.dashboard.app import _SURFACE_ALWAYS_KEYS, SCREEN_SECTIONS, create_app
from stockbot.surface.surface_export import _SURFACE_SECTION_KEYS

_SNAPSHOT_NAME = "surface_snapshot.json"


@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


@pytest.fixture
def snapshot_path(tmp_path):
    return tmp_path / "observe" / _SNAPSHOT_NAME


@pytest.fixture
def client(dirs, snapshot_path, tmp_path):
    state_dir, log_dir = dirs
    root = tmp_path / "repo"
    root.mkdir()
    return TestClient(create_app(
        state_dir, log_dir, surface_snapshot_path=snapshot_path, ops_root=root,
    ))


def _surface_doc() -> dict:
    """섹션 분할을 판정할 만큼만 채운 유효 스냅샷(생산자 형상 미러)."""
    return {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-09-04T00:31:00+00:00",
        "source_as_of": "2026-09-04T00:31:00+00:00",
        "snapshot_id": "surface_test0000000000000000",
        "producer_revision": "git:test",
        "data_status": "live",
        "data_freshness": {"level": "LIVE", "age_sec": 1},
        "section_health": {"positions": "LIVE", "candidates": "LIVE"},
        "producer_roots": {"state_layer_anomaly": False},
        "system": {"mode": "shadow", "loops": {}, "kill_switch_active": False},
        "positions": {"rows": [], "book_source": "shadow_book", "blank_reason": None,
                      "error": None},
        "scenarios": {"watching": [], "entered": [], "blank_reason": None, "error": None},
        "auto": {"status": "VALID", "count": 0, "lanes": {}, "errors": [], "blank_reason": None},
        "performance": {"daily_realized_pnl_krw": 0.0},
        "candidates": {"items": [{"symbol": "005930"}], "top": [], "count": 1},
        "watchlist": {"rows": [], "count": 0},
        "company_analysis": {"items": [{"symbol": "005930"}], "count": 1},
        "source_health": {"axes": []},
    }


class TestSurfaceSectionSplit:
    def test_no_parameter_keeps_the_whole_document(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        payload = client.get("/api/desk/surface").json()

        assert payload["candidates"]["count"] == 1
        assert payload["company_analysis"]["count"] == 1
        # 투영 라벨이 붙으면 그것만으로 응답 바이트가 달라진다 — 하위호환 계약 위반.
        assert "projection" not in payload
        assert "sections_requested" not in payload
        assert "sections_omitted" not in payload

    def test_the_full_path_never_runs_the_projection(
        self, client, snapshot_path, monkeypatch
    ):
        """구조 락: 파라미터가 없으면 투영 함수를 **부르지도** 않는다(바이트 동일 보장)."""
        write_json(snapshot_path, _surface_doc())

        def _boom(payload, sections):  # pragma: no cover - 호출되면 red
            raise AssertionError("전체 요청이 섹션 투영을 탔다")

        monkeypatch.setattr(app_module, "project_surface_sections", _boom)

        assert client.get("/api/desk/surface").status_code == 200

    def test_requested_sections_drop_everything_else(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        payload = client.get("/api/desk/surface?sections=positions,scenarios").json()

        assert payload["projection"] == "DESK_SURFACE_SECTIONS_V1"
        assert payload["sections_requested"] == ["positions", "scenarios"]
        assert payload["sections_included"] == ["positions", "scenarios"]
        assert "positions" in payload and "scenarios" in payload
        assert "candidates" not in payload
        assert "company_analysis" not in payload
        # 상태바·신선도 축은 화면 불문 항상 실린다(빠지면 전 화면이 "미확인"이 된다).
        # 목록을 그대로 되읽지 않고 **이름을 적어** 잠근다 — 상수를 지우면 여기서 red 가 난다.
        for key in ("system", "data_freshness", "data_status", "generated_at_utc",
                    "section_health", "producer_roots", "snapshot_id", "source_as_of",
                    "schema_version", "producer_revision"):
            assert key in payload, key
        assert set(_SURFACE_ALWAYS_KEYS) >= {"system", "data_freshness"}

    def test_omitted_sections_are_named_not_silently_missing(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        payload = client.get("/api/desk/surface?sections=positions").json()

        omitted = payload["sections_omitted"]
        assert "candidates" in omitted and "company_analysis" in omitted
        assert "positions" not in omitted
        # 문서에 아예 없는 섹션은 "생략"이 아니다 — 그 구분이 사라지면 화면이 원인을 못 말한다.
        assert "kr_earnings" not in omitted

    def test_unknown_section_is_a_400_not_a_silent_empty_screen(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        response = client.get("/api/desk/surface?sections=positions,positionz")

        assert response.status_code == 400
        body = response.json()
        assert body["error_code"] == "UNKNOWN_SURFACE_SECTION"
        assert "positionz" in body["error"]
        assert "positions" in body["known_sections"]

    def test_duplicate_and_blank_tokens_are_tolerated(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        payload = client.get("/api/desk/surface?sections=positions,,positions, scenarios").json()

        assert payload["sections_requested"] == ["positions", "scenarios"]

    def test_sections_apply_to_the_offline_fallback_document_too(self, client, snapshot_path):
        """생산자 스냅샷이 없어도(offline) 섹션 요청이 500 이 되지 않는다."""
        response = client.get("/api/desk/surface?sections=positions")

        assert response.status_code == 200


class TestScreenSectionContract:
    def test_screens_route_publishes_the_contract(self, client):
        payload = client.get("/api/desk/surface/screens").json()

        assert payload["schema_version"] == "desk_surface_screens.v1"
        assert payload["always_keys"] == list(_SURFACE_ALWAYS_KEYS)
        assert payload["screens"]["auto"] == list(SCREEN_SECTIONS["auto"])
        assert set(payload["known_sections"]) == set(_SURFACE_SECTION_KEYS)

    def test_every_screen_section_exists_in_the_producer_vocabulary(self):
        """드리프트 락: 화면 목록이 생산자에 없는 섹션을 요청하면 그 화면은 영원히 빈칸이 된다."""
        unknown = {
            name: [key for key in keys if key not in _SURFACE_SECTION_KEYS]
            for name, keys in SCREEN_SECTIONS.items()
        }
        assert not any(unknown.values()), unknown

    def test_the_auto_screen_asks_for_nothing_because_its_blocks_read_one_api(self):
        """W13 C2 이후 자동매매 8블록의 소스는 ``/api/auto`` 단일 조립기다.

        구 계약은 표면 4섹션(auto·scenarios·positions·performance)을 함께 실었지만 ``renderAuto``
        는 그 어느 것도 읽지 않는다(블록 payload 는 전부 조립기가 만든다). 안 읽는 섹션을 계약에
        남기면 화면을 열 때마다 그만큼이 전송된다 — 상태바가 쓰는 메타 키는 항상 실리므로
        빈 계약이 화면을 빈칸으로 만들지 않는다. 렌더러 실주사 대조는
        ``test_desk_auto_screen.py::test_every_screen_requests_the_sections_its_renderers_actually_read``
        가 소유한다(그쪽이 red 면 여기 빈 계약이 틀린 것이다)."""
        assert SCREEN_SECTIONS["auto"] == ()
        assert "system" in _SURFACE_ALWAYS_KEYS

    def test_no_screen_asks_for_the_five_heaviest_sections_it_does_not_render(self):
        """분할의 목적 락 — 실측 상위 5섹션(전체의 78%)이 **읽는 화면에만** 실린다.

        크기 임계를 여기서 단정하지 않는다(테스트 fixture 는 실물이 아니다). 대신 "누가 이 무거운
        섹션을 요청하는가"를 고정한다 — 목록이 늘어나면 분할 효과가 조용히 사라진다.
        """
        # W13 C3: 구 미장 전용 화면(``us``)은 폐기됐고 그 카드는 브리핑·포트폴리오 US 탭이
        # 가져갔다 — 도달 경로가 0 인 계약 키를 남기면 "이 화면이 무거운 섹션을 요청한다"는
        # 목록이 사실과 어긋난다. 검색식·태그(``screener``)는 후보 파일만 읽는다.
        heavy_readers = {
            "company_analysis": {"brief", "portfolio", "search"},
            "stock_ownership_radar": {"brief"},
            "analysis_jobs": {"search"},
            "candidates": {"brief", "scan", "screener", "search"},
            "external_context_features": {"brief"},
        }
        for section, allowed in heavy_readers.items():
            actual = {name for name, keys in SCREEN_SECTIONS.items() if section in keys}
            assert actual == allowed, f"{section} 요청 화면이 바뀌었다: {actual}"


class TestOpsCache:
    def test_repeated_polls_reuse_one_process_scan(self, client, monkeypatch):
        from stockbot.surface.dashboard.ops_reader import OpsReader

        calls = {"n": 0}

        def _fake_snapshot(self):
            calls["n"] += 1
            return {"schema_version": "ops_status.v2", "call": calls["n"]}

        monkeypatch.setattr(OpsReader, "snapshot", _fake_snapshot)

        first = client.get("/api/ops")
        second = client.get("/api/ops")

        assert calls["n"] == 1
        assert first.json() == second.json()
        assert first.headers["cache-control"] == "max-age=5"
        assert int(second.headers["x-ops-cache-age-ms"]) >= 0

    def test_cache_expires_after_the_ttl(self, client, monkeypatch):
        from stockbot.surface.dashboard.ops_reader import OpsReader

        calls = {"n": 0}
        clock = {"t": 1000.0}
        monkeypatch.setattr(OpsReader, "snapshot", lambda self: dict(calls, n=calls.__setitem__(
            "n", calls["n"] + 1) or calls["n"]))
        monkeypatch.setattr(time, "monotonic", lambda: clock["t"])

        client.get("/api/ops")
        client.get("/api/ops")
        assert calls["n"] == 1

        clock["t"] += app_module._OPS_TTL_SECONDS + 0.1
        client.get("/api/ops")

        assert calls["n"] == 2

    def test_runner_lifecycle_delegation_drops_the_cache(
        self, dirs, snapshot_path, tmp_path, monkeypatch
    ):
        """정지/기동 위임 직후의 폴링이 5초짜리 옛 사실을 보여주면 버튼과 배지가 어긋난다."""
        from stockbot.surface.dashboard.dev_reader import DevStatusReader
        from stockbot.surface.dashboard.ops_reader import OpsReader

        calls = {"n": 0}

        def _fake_snapshot(self):
            calls["n"] += 1
            return {"schema_version": "ops_status.v2", "call": calls["n"]}

        monkeypatch.setattr(OpsReader, "snapshot", _fake_snapshot)
        monkeypatch.setattr(DevStatusReader, "status", lambda self: {"processes": [
            {"name": "trade_runner", "alive": False},
        ]})
        spawns: list[list[str]] = []
        monkeypatch.setattr(
            subprocess, "Popen", lambda argv, **kwargs: spawns.append(list(argv)) or object(),
        )
        state_dir, log_dir = dirs
        root = tmp_path / "repo"
        root.mkdir()
        client = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path, ops_root=root,
        ))

        client.get("/api/ops")
        assert calls["n"] == 1
        client.post("/api/control/bot", json={"on": True, "reason": "test"})
        client.get("/api/ops")

        assert spawns, "런처 위임이 일어나지 않았다(테스트 전제 붕괴)"
        assert calls["n"] == 2


_BROKER_ROW = {
    "position_id": "external_pos_kr",
    "symbol": "005930",
    "name": "삼성전자",
    "market": "KR",
    "currency": "KRW",
    "quantity": "10",
    "current_price": "71000",
    "actual_avg_entry": "70000",
    "market_value": {"purchase_amount": "700000", "amount": "710000",
                     "amount_after_cost": "710000"},
    "profit_loss": {"amount": "10000", "amount_after_cost": "10000", "rate": "0.0142",
                    "rate_after_cost": "0.0142"},
    "daily_profit_loss": {"amount": "1000", "rate": "0.0014"},
    "cost": {"commission": "0", "tax": None},
    "ownership": "MANUAL_EXTERNAL",
    "execution_authority": "ADVISORY_ONLY",
}
_BROKER_ROW_US = {
    **_BROKER_ROW,
    "position_id": "external_pos_us",
    "symbol": "AAPL",
    "name": "애플",
    "market": "US",
    "currency": "USD",
    "quantity": "2",
    "current_price": "200",
    "actual_avg_entry": "190",
    "market_value": {"purchase_amount": "380", "amount": "400", "amount_after_cost": "400"},
    "profit_loss": {"amount": "20", "amount_after_cost": "20", "rate": "0.0526",
                    "rate_after_cost": "0.0526"},
    "daily_profit_loss": {"amount": "2", "rate": "0.005"},
}


def _lane(**over) -> dict:
    lane = {
        "status": "LIVE",
        "items": [dict(_BROKER_ROW), dict(_BROKER_ROW_US)],
        "cash": {"krw": "1500000", "usd": "220.50"},
        "usdkrw": "1300",
        "fx_source": "kr_night_live",
    }
    lane.update(over)
    return lane


class TestAccountByMarket:
    def test_holdings_split_by_market_and_counts_add_up(self):
        block = build_account_by_market(_lane())

        assert block["KR"]["holdings_count"] == 1
        assert block["US"]["holdings_count"] == 1
        assert block["UNKNOWN"]["holdings_count"] == 0
        assert block["row_count"] == 2
        assert block["KR"]["holdings"][0]["symbol"] == "005930"
        assert block["US"]["holdings"][0]["symbol"] == "AAPL"

    def test_cash_has_three_slots_and_reserved_stays_honest(self):
        block = build_account_by_market(_lane())

        assert block["KR"]["cash"]["available"] == "1500000"
        assert block["US"]["cash"]["available"] == "220.50"
        assert block["KR"]["cash"]["evaluation"] == "710000"
        assert block["US"]["cash"]["evaluation"] == "400"
        # 예약 잔고는 브로커 계약에 없다 — 0 이 아니라 미제공이라고 말한다.
        assert block["KR"]["cash"]["reserved"] is None
        assert block["KR"]["cash"]["reserved_status"] == "UNSUPPORTED"
        assert "없습니다" in block["KR"]["cash"]["reserved_reason"]

    def test_total_is_the_exact_sum_of_the_two_markets(self):
        block = build_account_by_market(_lane())

        total = block["total"]
        assert total["status"] == "MEASURED"
        assert total["kr_market_value_krw"] == "710000"
        assert total["us_market_value_krw"] == "520000"      # 400 × 1300
        assert total["market_value_krw"] == "1230000"        # 항등식
        assert total["usdkrw"] == "1300" and total["fx_source"] == "kr_night_live"

    def test_missing_fx_is_unsupported_not_zero(self):
        block = build_account_by_market(_lane(usdkrw=None))

        total = block["total"]
        assert total["status"] == "UNSUPPORTED"
        assert total["market_value_krw"] is None
        assert "환율" in total["blank_reason"]
        # 시장별 값은 그대로 읽힌다(합산만 불가).
        assert total["kr_market_value_krw"] == "710000"

    def test_rows_without_a_market_label_stay_visible(self):
        row = {**_BROKER_ROW, "position_id": "x", "market": "", "currency": ""}
        block = build_account_by_market(_lane(items=[row]))

        assert block["UNKNOWN"]["holdings_count"] == 1
        assert "결손" in block["UNKNOWN"]["blank_reason"]
        assert block["total"]["kr_market_value_krw"] is None

    def test_route_exposes_by_market_without_dropping_the_legacy_keys(
        self, client, dirs, snapshot_path
    ):
        doc = _surface_doc()
        doc["positions"]["lanes"] = {
            "BOT_SHADOW": {"status": "SUPPORTED", "items": []},
            "MANUAL_EXTERNAL": {"status": "NOT_WIRED", "items": [], "error": None,
                                "blank_reason": "토스 수동포지션 snapshot이 아직 발행되지 않았습니다."},
        }
        write_json(snapshot_path, doc)
        write_json(external_broker_snapshot_path(dirs[0]), {
            "schema_version": "external_broker_snapshot.v1",
            "snapshot_id": "external_snapshot_0123456789abcdef01234567",
            "broker": "TOSS",
            "account_id": "toss_acct_0123456789abcdef01234567",
            "observed_at": datetime.now(UTC).isoformat(),
            "status": "LIVE",
            "positions": [dict(_BROKER_ROW), dict(_BROKER_ROW_US)],
            "cash": {"krw": "1500000", "usd": "220.50"},
            "totals": {"purchase_krw": "1194000", "market_krw": "1230000", "pnl_krw": "36000",
                       "pnl_rate": "0.03", "daily_pnl_krw": "3600", "daily_pnl_rate": "0.003"},
        })

        lane = client.get("/api/surface").json()["positions"]["lanes"]["MANUAL_EXTERNAL"]

        # 기존 키(구 화면 소비)는 그대로 살아 있다.
        assert lane["status"] == "LIVE" and len(lane["items"]) == 2
        assert lane["cash"] == {"krw": "1500000", "usd": "220.50"}
        by_market = lane["by_market"]
        assert by_market["schema_version"] == "account_by_market.v1"
        assert by_market["KR"]["holdings_count"] == 1
        assert by_market["US"]["holdings_count"] == 1
        assert by_market["row_count"] == len(lane["items"])


class TestAutoRoute:
    def test_auto_route_serves_the_eight_blocks(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        payload = client.get("/api/auto?market=KR").json()

        assert payload["schema_version"] == "auto_desk.v1"
        assert payload["market"] == "KR"
        for name in payload["block_order"]:
            assert name in payload
            assert "blank_reason" in payload[name]

    def test_auto_route_serves_the_us_tab_with_the_same_blocks(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())

        kr = client.get("/api/auto?market=KR").json()
        us = client.get("/api/auto?market=us").json()

        assert us["market"] == "US"
        assert us["block_order"] == kr["block_order"]

    def test_unknown_market_is_400(self, client):
        response = client.get("/api/auto?market=JP")

        assert response.status_code == 400
        assert response.json()["error_code"] == "UNKNOWN_MARKET"

    def test_auto_payload_carries_no_unrelated_surface_sections(self, client, snapshot_path):
        """자동매매 payload 는 블록 계약이지 스냅샷 사본이 아니다(무거운 섹션 재전송 금지)."""
        write_json(snapshot_path, _surface_doc())

        payload = client.get("/api/auto?market=KR").json()

        for section in ("company_analysis", "candidates", "watchlist", "stock_ownership_radar"):
            assert section not in payload, section


def test_reader_files_do_not_import_the_order_path():
    """새 판독기 3종이 order-path·스캔·큐 mutation 에 닿지 않는다(경계 회귀 락)."""
    forbidden = (
        "stockbot.execution", "stockbot.risk", "stockbot.app.runtime", "stockbot.app.runner",
        "stockbot.app.scan.scan_runner", "stockbot.app.scan.scan_orchestration",
        "stockbot.app.scan", "stockbot.scenario.scenario_queue",
        # 표면 export producer 는 전이적으로 order-path 를 끌어온다(baseline 부채).
        "stockbot.surface.surface_export",
    )
    root = Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard"
    for name in ("auto_desk_reader.py", "us_entry_deny_reader.py", "account_reader.py"):
        source = (root / name).read_text(encoding="utf-8")
        for module in forbidden:
            assert f"import {module}" not in source, f"{name} → {module}"
            assert f"from {module}" not in source, f"{name} → {module}"


def test_reader_ledger_stems_mirror_the_producer_literals():
    """값 미러 drift 락 — 파일명이 갈리면 화면이 빈 원장을 읽고도 "사건 0건"이라 말한다."""
    from stockbot.app.us_shadow_runner import US_SHADOW_BOOK_FILENAME
    from stockbot.entry.us_entry_band import US_BAND_TRANSITION_STEM
    from stockbot.learning.deny_ledger import SCHEMA_VERSION as DENY_SCHEMA
    from stockbot.shared.paths import BAND_TRANSITION_LOG_FILENAME, ENTRY_DENY_LOG_FILENAME
    from stockbot.surface.dashboard import auto_desk_reader, us_entry_deny_reader

    assert auto_desk_reader._BAND_STEM["KR"] == Path(BAND_TRANSITION_LOG_FILENAME).stem
    assert auto_desk_reader._BAND_STEM["US"] == US_BAND_TRANSITION_STEM
    assert Path(ENTRY_DENY_LOG_FILENAME).stem == auto_desk_reader._DENY_STEM
    assert us_entry_deny_reader._BAND_STEM == US_BAND_TRANSITION_STEM
    assert us_entry_deny_reader._DENY_SCHEMA == DENY_SCHEMA
    assert us_entry_deny_reader._BOOK_FILENAME == US_SHADOW_BOOK_FILENAME


def test_screen_sections_json_contract_is_serialisable(client):
    """화면이 이 응답을 그대로 파싱한다 — 튜플/집합이 새면 클라이언트가 깨진다."""
    payload = client.get("/api/desk/surface/screens").json()

    assert json.loads(json.dumps(payload)) == payload
    assert all(isinstance(value, list) for value in payload["screens"].values())
